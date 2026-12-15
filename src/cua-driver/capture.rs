//! A frame is a one-use proof of placement, not a reusable pointer permission.
use crate::{apps::Failure, world::WorldId};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{ImageFormat, ImageReader};
use serde_json::{json, Value};
use std::{
    env,
    io::{Cursor, Read},
    os::unix::{fs::FileTypeExt, process::CommandExt},
    path::PathBuf,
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

pub fn umbriel() -> Option<PathBuf> {
    let display = env::var("WAYLAND_DISPLAY").ok()?;
    let suffix = display.strip_prefix("wayland-")?;
    if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let runtime = PathBuf::from(env::var_os("XDG_RUNTIME_DIR")?);
    let socket = PathBuf::from(env::var_os("UMBRIEL_SOCKET")?);
    if !runtime.is_absolute()
        || socket != runtime.join(format!("umbriel-{display}.sock"))
        || !socket.symlink_metadata().ok()?.file_type().is_socket()
    {
        return None;
    }
    // Resolved from PATH only; Nix wrappers are responsible for putting
    // optional external tools on PATH.
    crate::apps::executable("umbriel")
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
    fn parse(v: &Value) -> Option<Self> {
        let pid = u32::try_from(v["pid"].as_u64()?).ok()?;
        if pid == 0 {
            return None;
        }
        let title = v
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let x: i32 = v
            .get("x")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .try_into()
            .ok()?;
        let y: i32 = v
            .get("y")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .try_into()
            .ok()?;
        let width: u32 = v
            .get("w")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .try_into()
            .ok()?;
        let height: u32 = v
            .get("h")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .try_into()
            .ok()?;
        let id = v
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| {
                id.len() == 32
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
            })
            .map(str::to_owned)
            .unwrap_or_else(|| {
                crate::world::digest(&[
                    "umbriel-fallback",
                    &title,
                    &x.to_string(),
                    &y.to_string(),
                    &width.to_string(),
                    &height.to_string(),
                ])
            });
        Some(Self {
            id,
            pid,
            title,
            app: v["app_id"]
                .as_str()
                .or_else(|| v["app"].as_str())
                .unwrap_or_default()
                .to_owned(),
            x,
            y,
            width,
            height,
            visible: v.get("visible").and_then(Value::as_bool).unwrap_or(true)
                && !v.get("minimized").and_then(Value::as_bool).unwrap_or(false),
            native: !v.get("xwayland").and_then(Value::as_bool).unwrap_or(false),
        })
    }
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

fn query_value(kind: &str, check: Check<'_>) -> Result<Value, Failure> {
    let mut command = Command::new(umbriel().ok_or(UNSUPPORTED)?);
    let data = output(
        command.args([kind, "--json"]),
        4 << 20,
        Duration::from_secs(2),
        check,
    )?;
    serde_json::from_slice(&data).map_err(|_| FAILED)
}

fn query(kind: &str, check: Check<'_>) -> Result<Vec<Value>, Failure> {
    query_value(kind, check)?.as_array().cloned().ok_or(FAILED)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowFocus {
    pub id: String,
    pub pid: u32,
}

/// The window Umbriel currently reports as focused on the user's desktop.
pub fn focused_window(check: Check<'_>) -> Result<Option<WindowFocus>, Failure> {
    let value = query_value("focused-window", check)?;
    let object = match value.as_object() {
        Some(object) if !object.is_empty() => object,
        _ => return Ok(None),
    };
    if object.get("focused").and_then(Value::as_bool) != Some(true) {
        return Ok(None);
    }
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or(FAILED)?
        .to_owned();
    let pid = object
        .get("pid")
        .and_then(Value::as_u64)
        .and_then(|pid| u32::try_from(pid).ok())
        .filter(|pid| *pid > 0)
        .ok_or(FAILED)?;
    Ok(Some(WindowFocus { id, pid }))
}

/// Ask Umbriel to focus an exact window. Callers verify the new focus state.
pub fn focus_window(id: &str, check: Check<'_>) -> Result<(), Failure> {
    if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err(FAILED);
    }
    let mut command = Command::new(umbriel().ok_or(UNSUPPORTED)?);
    command.args(["msg", "window-focus", id]);
    output(&mut command, 1 << 20, Duration::from_secs(2), check)?;
    Ok(())
}

pub fn windows(check: Check<'_>) -> Result<Vec<Placement>, Failure> {
    let rows = query("windows", check)?;
    Ok(rows.iter().filter_map(Placement::parse).collect())
}

pub fn desktop_point(x: f64, y: f64, check: Check<'_>) -> Result<(f64, f64), Failure> {
    normalize(&query("outputs", check)?, x, y)
}

fn normalize(rows: &[Value], x: f64, y: f64) -> Result<(f64, f64), Failure> {
    let (mut left, mut top, mut right, mut bottom) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    let mut inside = false;
    for row in rows {
        if !row["enabled"].as_bool().ok_or(UNSUPPORTED)? {
            continue;
        }
        let position = row
            .get("logical_position")
            .or_else(|| row.get("position"))
            .unwrap_or(row);
        let coord = |axis: usize, k: &str| {
            match position {
                Value::Array(values) => values.get(axis).and_then(Value::as_i64),
                _ => position[k].as_i64(),
            }
            .and_then(|n| i32::try_from(n).ok())
            .map(f64::from)
            .ok_or(UNSUPPORTED)
        };
        let size = |k: &str| {
            row["logical_size"][k]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0)
                .map(f64::from)
                .ok_or(UNSUPPORTED)
        };
        let (l, t) = (coord(0, "x")?, coord(1, "y")?);
        let (r, b) = (l + size("width")?, t + size("height")?);
        inside |= (l..r).contains(&x) && (t..b).contains(&y);
        left = left.min(l);
        top = top.min(t);
        right = right.max(r);
        bottom = bottom.max(b);
    }
    if !inside {
        return Err(CHANGED);
    }
    Ok(((x - left) / (right - left), (y - top) / (bottom - top)))
}

#[test]
fn logical_outputs_reject_gaps() {
    let rows = [
        json!({"enabled":true,"x":-800,"y":0,"logical_size":{"width":800,"height":600}}),
        json!({"enabled":true,"position":{"x":0,"y":-200},"logical_size":{"width":1200,"height":800}}),
        json!({"enabled":true,"logical_position":[-200,100],"logical_size":{"width":200,"height":100}}),
        json!({"enabled":false}),
    ];
    assert_eq!(normalize(&rows, 0., 200.), Ok((0.4, 0.5)));
    assert_eq!(normalize(&rows, -300., 150.), Ok((0.25, 0.4375)));
    assert_eq!(normalize(&rows, -400., -50.), Err(CHANGED));
    assert_eq!(normalize(&rows, 1200., 0.), Err(CHANGED));
    assert_eq!(
        normalize(&[json!({"enabled":true})], 0., 0.),
        Err(UNSUPPORTED)
    );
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

pub fn grim(row: &Placement, limit: usize, check: Check<'_>) -> Result<Vec<u8>, Failure> {
    row.verify()?;
    if env::var("DSH_CUA_CAPTURE").is_ok_and(|mode| mode != "verified") {
        return Err(UNSUPPORTED);
    }
    output(
        Command::new("grim").args(["-T", &row.id, "-"]),
        limit,
        Duration::from_secs(60),
        check,
    )
}

/// Encoded dimensions are screenshot pixels; `bounds` and `coordinateSpace`
/// are the compositor-native window points in which this driver accepts input.
/// The DSH Host scales screenshot pixels into those window points first.
pub fn screenshot(bytes: &[u8], window: &Value) -> Result<Value, Failure> {
    let reader = || ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let (w, h) = reader().into_dimensions().map_err(|_| FAILED)?;
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 40_000_000 {
        return Err(FAILED);
    }
    let width = window["bounds"]["width"]
        .as_u64()
        .and_then(|x| u32::try_from(x).ok())
        .ok_or(CHANGED)?;
    let height = window["bounds"]["height"]
        .as_u64()
        .and_then(|x| u32::try_from(x).ok())
        .ok_or(CHANGED)?;
    if width == 0
        || height == 0
        || (u64::from(w) * u64::from(height)).abs_diff(u64::from(h) * u64::from(width))
            > u64::from(width.max(height))
    {
        return Err(CHANGED);
    }
    reader().decode().map_err(|_| FAILED)?;
    Ok(
        json!({"mimeType":"image/png","data":STANDARD.encode(bytes),"pixelWidth":w,"pixelHeight":h,"bounds":window["bounds"],"windowId":window["windowId"],"coordinateSpace":"window-points"}),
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
        Placement::parse(&json!({"pid":123,"id":"a".repeat(32),"title":"Editor","x":-50,"y":10,"w":100,"h":80,"visible":true,"minimized":false,"xwayland":false})).unwrap()
    }
    #[test]
    fn compositor_missing_fields_use_documented_defaults() {
        let sparse = Placement::parse(&json!({"pid":7,"title":"Sparse","w":10,"h":20})).unwrap();
        assert_eq!(sparse.id.len(), 64);
        assert!(sparse.visible && sparse.native);
        assert_eq!(sparse.bounds(), json!({"x":0,"y":0,"width":10,"height":20}));
        let hidden = Placement::parse(&json!({"pid":7,"minimized":true,"xwayland":true})).unwrap();
        assert!(!hidden.visible && !hidden.native);
        assert_eq!(hidden.title, "");
        assert_eq!(Placement::parse(&json!({"pid":0})), None);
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
        assert_eq!(screenshot(&[0; 64], &window), Err(FAILED));
        window["bounds"]["height"] = json!(50);
        assert_eq!(screenshot(data.get_ref(), &window), Err(CHANGED));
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
}
