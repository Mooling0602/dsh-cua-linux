//! A frame is a one-use proof of placement, not a reusable pointer permission.
use crate::{apps::Failure, world::WorldId};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{ImageFormat, ImageReader};
use serde_json::{json, Value};
use std::{
    io::{Cursor, Read},
    os::unix::process::CommandExt,
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

pub type Check<'a> = &'a dyn Fn() -> Result<(), Failure>;
pub const FAILED: Failure = ("SCREENSHOT_FAILED", "Cannot read a verified window image");
pub const CHANGED: Failure = ("WINDOW_CHANGED", "Refresh the selected window");
pub const REQUIRED: Failure = (
    "SCREENSHOT_REQUIRED",
    "Capture a fresh verified window image",
);
pub const UNSUPPORTED: Failure = ("UNSUPPORTED_OPERATION", "No trusted window provider");
pub const LIMIT: Failure = ("NATIVE_RESPONSE_LIMIT", "Image exceeds response limit");
const INVALID_PNG: Failure = ("SCREENSHOT_FAILED", "Invalid or oversized screenshot PNG");
const PNG_SIZE: Failure = (
    "WINDOW_CHANGED",
    "Screenshot PNG dimensions do not match the selected window's proportions",
);

/// Drain stdout in parallel. A descendant cannot keep the caller waiting on a pipe.
pub fn output(
    cmd: &mut Command,
    limit: usize,
    timeout: Duration,
    check: Check<'_>,
) -> Result<Vec<u8>, Failure> {
    check()?;
    let start = Instant::now();
    let mut child = cmd
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| FAILED)?;
    let stdout = child.stdout.take().ok_or(FAILED)?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut data = Vec::new();
        let result = stdout
            .take((limit as u64).saturating_add(1))
            .read_to_end(&mut data)
            .map_err(|_| FAILED)
            .and_then(|n| if n > limit { Err(LIMIT) } else { Ok(data) });
        let _ = tx.send(result);
    });
    let mut bytes = None;
    let failure = loop {
        if let Err(err) = check() {
            break err;
        }
        if start.elapsed() >= timeout {
            break ("NATIVE_TIMEOUT", "External command timed out");
        }
        if bytes.is_none() {
            match rx.recv_timeout(Duration::from_millis(5)) {
                Ok(Ok(data)) => bytes = Some(data),
                Ok(Err(err)) => break err,
                Err(mpsc::RecvTimeoutError::Disconnected) => break FAILED,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
            }
        }
        match child.try_wait() {
            Ok(Some(s)) if s.success() => return bytes.ok_or(FAILED),
            Ok(Some(_)) => return Err(FAILED),
            Err(_) => break FAILED,
            Ok(None) => std::thread::sleep(Duration::from_millis(2)),
        }
    };
    // SAFETY: a newly created process group with an unreaped leader belongs to this call.
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    let _ = child.wait();
    Err(failure)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub id: String,
    pub pid: u32,
    pub title: String,
    pub app: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub visible: bool,
    pub native: bool,
}
impl Placement {
    pub fn bounds(&self) -> Value {
        json!({"x":self.x,"y":self.y,"width":self.width,"height":self.height})
    }
    pub fn verify(&self) -> Result<(), Failure> {
        if self.visible && self.native && self.width > 0 && self.height > 0 {
            Ok(())
        } else {
            Err(CHANGED)
        }
    }
}

pub fn windows(check: Check<'_>) -> Result<Vec<Placement>, Failure> {
    crate::x11::windows(check)
}

/// Match an accessibility window to one unambiguous, visible native surface.
pub fn placement_for<'a>(rows: &'a [Placement], pid: u32, row: &Value) -> Option<&'a Placement> {
    let mut matches = rows.iter().filter(|r| {
        r.pid == pid
            && row["title"] == r.title
            && row["bounds"]["width"] == r.width
            && row["bounds"]["height"] == r.height
    });
    let found = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    found.verify().ok()?;
    Some(found)
}

pub fn resolve(rows: &[Placement], pid: u32, row: &Value) -> Result<Placement, Failure> {
    placement_for(rows, pid, row).cloned().ok_or(CHANGED)
}

/// Both axes must agree on a single scale after rounding to the nearest pixel.
/// A change on only one axis is a resize, not evidence of a different scale.
pub(crate) fn matches_scaled_size((width, height): (u32, u32), (w, h): (u32, u32)) -> bool {
    if width == 0 || height == 0 || w == 0 || h == 0 || w.cmp(&width) != h.cmp(&height) {
        return false;
    }
    // The intervals (w ± 0.5) / width and (h ± 0.5) / height must overlap.
    // Widen before doubling the cross product; no floating-point tolerance.
    let [width, height, w, h] = [width, height, w, h].map(u128::from);
    2 * (w * height).abs_diff(h * width) < width + height
}

/// Encoded dimensions are screenshot pixels; `bounds` and `coordinateSpace`
/// are the compositor-native window points in which this driver accepts input.
/// The DSH Host scales screenshot pixels into those window points first.
pub fn screenshot(bytes: &[u8], window: &Value) -> Result<Value, Failure> {
    let reader = || ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let (w, h) = reader().into_dimensions().map_err(|_| INVALID_PNG)?;
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 40_000_000 {
        return Err(INVALID_PNG);
    }
    let width = window["bounds"]["width"]
        .as_u64()
        .and_then(|x| u32::try_from(x).ok())
        .ok_or(CHANGED)?;
    let height = window["bounds"]["height"]
        .as_u64()
        .and_then(|x| u32::try_from(x).ok())
        .ok_or(CHANGED)?;
    if !matches_scaled_size((width, height), (w, h)) {
        return Err(PNG_SIZE);
    }
    reader().decode().map_err(|_| INVALID_PNG)?;
    Ok(
        json!({"mimeType":"image/png","data":STANDARD.encode(bytes),"pixelWidth":w,"pixelHeight":h,"bounds":window["bounds"],"windowId":window["windowId"],"coordinateSpace":"window-points"}),
    )
}

/// Validate a frame from the user-selected output capture.
///
/// Its bounds describe the output in compositor coordinates. They do not
/// attest a window, application, or focus relationship.
pub fn output_screenshot(bytes: &[u8], window_id: &str, bounds: &Value) -> Result<Value, Failure> {
    let reader = || ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let (w, h) = reader().into_dimensions().map_err(|_| INVALID_PNG)?;
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 40_000_000 {
        return Err(INVALID_PNG);
    }
    let valid = |key: &str| bounds[key].as_f64().is_some_and(|value| value.is_finite());
    if !["x", "y", "width", "height"].iter().all(|key| valid(key))
        || bounds["width"]
            .as_f64()
            .zip(bounds["height"].as_f64())
            .is_none_or(|(width, height)| width <= 0.0 || height <= 0.0)
    {
        return Err(CHANGED);
    }
    reader().decode().map_err(|_| INVALID_PNG)?;
    Ok(
        json!({"mimeType":"image/png","data":STANDARD.encode(bytes),"pixelWidth":w,"pixelHeight":h,"bounds":bounds,"windowId":window_id,"coordinateSpace":"window-points"}),
    )
}

#[derive(Debug)]
pub struct Frame {
    pub world: WorldId,
    pub window: String,
    pub placement: Placement,
    pub bounds: Value,
}
impl Frame {
    /// Validate native window-point coordinates after the DSH Host has mapped
    /// screenshot pixels or relative ratios into the window's native size.
    pub fn point(
        &self,
        params: &Value,
        world: WorldId,
        current: &Placement,
        bounds: &Value,
    ) -> Result<(f64, f64), Failure> {
        if world != self.world
            || current != &self.placement
            || bounds != &self.bounds
            || (!params["windowId"].is_null() && params["windowId"] != self.window)
        {
            return Err(REQUIRED);
        }
        let axis = |key: &str, max: u32, origin: i32| {
            let invalid = ("INVALID_ARGUMENT", "Point outside the window");
            let mut value = params[key].as_f64().ok_or(invalid)?;
            if params["relative"] == true {
                value *= f64::from(max);
            }
            if !(0.0..f64::from(max)).contains(&value) {
                return Err(invalid);
            }
            Ok(value + f64::from(origin))
        };
        Ok((
            axis("x", current.width, current.x)?,
            axis("y", current.height, current.y)?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row() -> Placement {
        Placement {
            id: "native".into(),
            pid: 123,
            title: "Editor".into(),
            app: "editor".into(),
            x: -50,
            y: 10,
            width: 100,
            height: 80,
            visible: true,
            native: true,
        }
    }
    #[test]
    fn reject_ambiguous_and_changed_windows() {
        let r = row();
        let window = json!({"title":r.title,"bounds":r.bounds()});
        assert_eq!(resolve(&[r.clone(), r.clone()], 123, &window), Err(CHANGED));
        let frame = || Frame {
            world: WorldId::CurrentDesktop,
            window: "w".into(),
            placement: r.clone(),
            bounds: r.bounds(),
        };
        let point = json!({"x":0.5,"y":0.5,"relative":true});
        assert_eq!(
            frame().point(&point, WorldId::CurrentDesktop, &r, &r.bounds()),
            Ok((0., 50.))
        );
        let mut moved = r.clone();
        moved.x += 1;
        assert_eq!(
            frame().point(&point, WorldId::CurrentDesktop, &moved, &r.bounds()),
            Err(REQUIRED)
        );
        assert_eq!(
            frame().point(&point, WorldId::VirtualScreen, &r, &r.bounds()),
            Err(REQUIRED)
        );
    }
    #[test]
    fn reject_invalid_and_misshapen_images() {
        let mut data = Cursor::new(vec![]);
        image::RgbaImage::new(200, 160)
            .write_to(&mut data, ImageFormat::Png)
            .unwrap();
        let mut window = json!({"bounds":row().bounds(),"windowId":"w"});
        assert_eq!(
            screenshot(data.get_ref(), &window).unwrap()["pixelWidth"],
            200
        );
        assert_eq!(screenshot(&[0; 64], &window), Err(INVALID_PNG));
        window["bounds"]["height"] = json!(50);
        assert_eq!(screenshot(data.get_ref(), &window), Err(PNG_SIZE));
    }
    #[test]
    fn fractional_scale_requires_one_common_ratio() {
        let logical = (843, 914);
        for size in [
            logical,
            (1264, 1371),
            (1265, 1371),
            (1686, 1828),
            (422, 457),
        ] {
            assert!(matches_scaled_size(logical, size), "{size:?}");
        }
        for size in [(1266, 1371), (1265, 1370), (843, 915), (844, 913), (0, 0)] {
            assert!(!matches_scaled_size(logical, size), "{size:?}");
        }
        assert!(!matches_scaled_size((320, 200), (321, 200)));
        assert!(!matches_scaled_size((0, 0), (0, 0)));
        assert!(!matches_scaled_size((u32::MAX, 2), (u32::MAX - 1, 1)));
    }
    #[test]
    fn fractional_png_keeps_rounded_pixels_and_logical_bounds() {
        let mut data = Cursor::new(vec![]);
        image::GrayImage::new(1265, 1371)
            .write_to(&mut data, ImageFormat::Png)
            .unwrap();
        let mut window = json!({"bounds":{"x":857,"y":40,"width":843,"height":914},"windowId":"w"});
        let result = screenshot(data.get_ref(), &window).unwrap();
        assert_eq!(result["bounds"], window["bounds"]);
        assert_eq!(result["pixelWidth"], 1265);
        assert_eq!(result["pixelHeight"], 1371);
        assert_eq!(result["coordinateSpace"], "window-points");
        window["bounds"]["width"] = json!(842);
        assert_eq!(screenshot(data.get_ref(), &window), Err(PNG_SIZE));
    }
    #[test]
    fn scaled_screenshot_keeps_native_window_points() {
        let mut data = Cursor::new(vec![]);
        image::RgbaImage::new(1240, 1344)
            .write_to(&mut data, ImageFormat::Png)
            .unwrap();
        let bounds = json!({"x":857,"y":40,"width":843,"height":914});
        let window = json!({"bounds":bounds.clone(),"windowId":"w"});
        let result = screenshot(data.get_ref(), &window).unwrap();
        assert_eq!(result["coordinateSpace"], "window-points");
        assert_eq!(result["bounds"], bounds);
        assert_eq!(result["pixelWidth"], 1240);
        assert_eq!(result["pixelHeight"], 1344);

        let placement = Placement {
            id: "native".into(),
            pid: 7,
            title: "Editor".into(),
            app: "kde".into(),
            x: 857,
            y: 40,
            width: 843,
            height: 914,
            visible: true,
            native: true,
        };
        let frame = Frame {
            world: WorldId::CurrentDesktop,
            window: "w".into(),
            placement: placement.clone(),
            bounds: bounds.clone(),
        };
        // The Host maps a screenshot pixel to native window points before
        // dispatch; Frame::point validates those native coordinates.
        let native_x = 620.0 * 843.0 / 1240.0;
        let native_y = 672.0 * 914.0 / 1344.0;
        let native = json!({"x":native_x,"y":native_y});
        let (x, y) = frame
            .point(&native, WorldId::CurrentDesktop, &placement, &bounds)
            .unwrap();
        assert!((x - (857.0 + native_x)).abs() < 1e-9);
        assert!((y - (40.0 + native_y)).abs() < 1e-9);

        let raw_pixel = json!({"x":1240.0,"y":672.0});
        assert_eq!(
            frame.point(&raw_pixel, WorldId::CurrentDesktop, &placement, &bounds),
            Err(("INVALID_ARGUMENT", "Point outside the window"))
        );
    }
    #[test]
    fn external_limits() {
        assert_eq!(
            output(
                Command::new("printf").arg("abcdef"),
                4,
                Duration::from_secs(1),
                &|| Ok(())
            ),
            Err(LIMIT)
        );
        assert_eq!(
            output(
                Command::new("sleep").arg("30"),
                4,
                Duration::from_millis(20),
                &|| Ok(())
            )
            .unwrap_err()
            .0,
            "NATIVE_TIMEOUT"
        );
    }

    #[test]
    fn output_frame_uses_compositor_bounds_without_window_ownership() {
        let mut data = Cursor::new(vec![]);
        image::RgbaImage::new(1280, 720)
            .write_to(&mut data, ImageFormat::Png)
            .unwrap();
        let bounds = json!({"x":1920,"y":0,"width":1280,"height":720});
        let result = output_screenshot(data.get_ref(), "display", &bounds).unwrap();
        assert_eq!(result["windowId"], "display");
        assert_eq!(result["bounds"], bounds);
        assert_eq!(result["pixelWidth"], 1280);
        assert_eq!(result["coordinateSpace"], "window-points");
        let frame = Frame {
            world: WorldId::CurrentDesktop,
            window: "display".into(),
            placement: Placement {
                id: "display".into(),
                pid: 0,
                title: "Selected display".into(),
                app: "editor".into(),
                x: 1920,
                y: 0,
                width: 1280,
                height: 720,
                visible: true,
                native: true,
            },
            bounds: bounds.clone(),
        };
        assert_eq!(
            frame.point(
                &json!({"windowId":"display","x":100.0,"y":50.0}),
                WorldId::CurrentDesktop,
                &frame.placement,
                &bounds
            ),
            Ok((2020.0, 50.0))
        );
        assert_eq!(
            frame.point(
                &json!({"windowId":"other","x":100.0,"y":50.0}),
                WorldId::CurrentDesktop,
                &frame.placement,
                &bounds
            ),
            Err(REQUIRED)
        );
        assert_eq!(
            output_screenshot(
                data.get_ref(),
                "display",
                &json!({"x":0,"y":0,"width":0,"height":720})
            ),
            Err(CHANGED)
        );
        assert_eq!(
            output_screenshot(&[0; 32], "display", &bounds),
            Err(INVALID_PNG)
        );
    }
}
