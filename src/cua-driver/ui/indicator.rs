//! Screen indicator: a cobalt frame around the operated window and a virtual
//! pointer at the action point, painted by a separate process.
use super::{
    host_socket,
    paint::{fill_circle, stroke_circle, Canvas},
};
use crate::{capture, overlay::Overlay};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    env, fs,
    io::{self, Read},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub const COBALT: [u8; 4] = [37, 99, 235, 255];
const BORDER_IDLE: Duration = Duration::from_secs(60);
const POINTER_IDLE: Duration = Duration::from_secs(30);
const POINTER_SIZE: u32 = 96;
const POINTER_CENTER: i32 = 48;
const RIPPLE_SECONDS: f64 = 0.55;
const POLL_INTERVAL: Duration = Duration::from_millis(200);

/// Cobalt frame with a soft glow and a crisp inner outline, without touching
/// the pixels in the middle of the window.
pub fn border_rgba(width: u32, height: u32) -> Vec<u8> {
    let (width, height) = (width as usize, height as usize);
    let mut pixels = vec![0; width * height * 4];
    let radius = 14.0_f32;
    for y in 0..height {
        for x in 0..width {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let half_w = width as f32 / 2.0;
            let half_h = height as f32 / 2.0;
            let r = radius.min(half_w).min(half_h);
            let qx = (px - half_w).abs() - (half_w - r);
            let qy = (py - half_h).abs() - (half_h - r);
            let distance = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
            let outer = (0.5 - distance).clamp(0.0, 1.0);
            let line = outer * (distance + 3.5).clamp(0.0, 1.0);
            let glow = (120.0 / 255.0) * (-((distance + 5.0).powi(2)) / (2.0 * 6.0 * 6.0)).exp();
            let alpha = (glow + line * (1.0 - glow)).clamp(0.0, 1.0);
            let alpha = (alpha * 255.0).round() as u8;
            if alpha > 0 {
                let index = (y * width + x) * 4;
                pixels[index..index + 4].copy_from_slice(&[37, 99, 235, alpha]);
            }
        }
    }
    pixels
}

/// Cursor dot, optionally ringed by a fading click ripple.
pub fn pointer_rgba(radius: Option<i32>, alpha: u8) -> Vec<u8> {
    let mut canvas = Canvas::new(POINTER_SIZE as usize, POINTER_SIZE as usize);
    let center = POINTER_SIZE as f32 / 2.0;
    if let Some(radius) = radius {
        let fade = (f32::from(alpha) * (1.0 - radius as f32 / (center - 4.0)).max(0.0)) as u8;
        if fade > 0 {
            stroke_circle(
                &mut canvas,
                center,
                center,
                radius as f32,
                3.0,
                [COBALT[0], COBALT[1], COBALT[2], fade],
            );
        }
    }
    fill_circle(&mut canvas, center, center, 9.0, [37, 99, 235, 235]);
    stroke_circle(
        &mut canvas,
        center,
        center,
        8.75,
        1.75,
        [255, 255, 255, 245],
    );
    canvas.into_rgba()
}

/// Best-effort window listing for following the operated window.
pub fn windows() -> Vec<Value> {
    let command = env::var("DSH_CUA_UMBRIEL")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "umbriel".into());
    let mut process = Command::new(command);
    process.args(["windows", "--json"]);
    let Ok(output) = capture::output(
        &mut process,
        4 * 1024 * 1024,
        Duration::from_secs(2),
        &|| Ok(()),
    ) else {
        return Vec::new();
    };
    let Ok(Value::Array(rows)) = serde_json::from_slice::<Value>(&output) else {
        return Vec::new();
    };
    rows.into_iter().filter(Value::is_object).collect()
}

fn remove_socket(path: &Path) {
    let _ = fs::remove_file(path);
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    pid: i64,
    title: String,
    width: i64,
    height: i64,
}

pub struct Indicator {
    overlay: Overlay,
    frame: u32,
    pointer: u32,
    target: Option<Target>,
    target_since: Instant,
    pointer_at: Option<(f64, f64)>,
    pointer_since: Instant,
    ripple_started: Option<Instant>,
    border_shown: bool,
    pointer_shown: bool,
    pointer_frames: HashMap<i32, Vec<u8>>,
    frame_rect: Option<(i32, i32, u32, u32)>,
    last_poll: Option<Instant>,
    server: UnixListener,
    connection: Option<UnixStream>,
    buffer: Vec<u8>,
    socket_path: Option<PathBuf>,
}

impl Indicator {
    pub fn new(socket_path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let display_socket = host_socket().ok_or("no Wayland display for indicator")?;
        let mut overlay = Overlay::connect(&display_socket)?;
        let frame = overlay.add_surface(1, 1, 0, 0, false)?;
        let pointer = overlay.add_surface(POINTER_SIZE, POINTER_SIZE, 0, 0, false)?;
        remove_socket(socket_path);
        let server = UnixListener::bind(socket_path)?;
        fs::set_permissions(socket_path, fs::Permissions::from_mode(0o600))?;
        server.set_nonblocking(true)?;
        Ok(Self {
            overlay,
            frame,
            pointer,
            target: None,
            target_since: Instant::now(),
            pointer_at: None,
            pointer_since: Instant::now(),
            ripple_started: None,
            border_shown: false,
            pointer_shown: false,
            pointer_frames: HashMap::new(),
            frame_rect: None,
            last_poll: None,
            server,
            connection: None,
            buffer: Vec::new(),
            socket_path: Some(socket_path.to_owned()),
        })
    }

    fn accept(&mut self) {
        match self.server.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(true);
                self.connection = Some(stream);
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) => {}
            Err(_) => {}
        }
    }

    fn read_events(&mut self) -> bool {
        let Some(connection) = self.connection.as_mut() else {
            return false;
        };
        let mut chunk = [0u8; 65536];
        let count = match connection.read(&mut chunk) {
            Ok(count) => count,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                return true;
            }
            Err(_) => 0,
        };
        if count == 0 {
            return false;
        }
        self.buffer.extend_from_slice(&chunk[..count]);
        if self.buffer.len() > 4 * 1024 * 1024 {
            self.buffer.clear();
            return false;
        }
        let mut events = Vec::new();
        while let Some(position) = self.buffer.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = self.buffer.drain(..=position).collect();
            if let Ok(event) = serde_json::from_slice::<Value>(&line[..line.len() - 1]) {
                events.push(event);
            }
        }
        for event in events {
            self.handle(&event);
        }
        true
    }

    fn handle(&mut self, event: &Value) {
        match event["kind"].as_str() {
            Some("window") => {
                let (Some(pid), Some(title), Some(width), Some(height)) = (
                    event["pid"].as_i64(),
                    event["title"].as_str(),
                    event["width"].as_i64(),
                    event["height"].as_i64(),
                ) else {
                    return;
                };
                self.target = Some(Target {
                    pid,
                    title: title.to_owned(),
                    width,
                    height,
                });
                self.target_since = Instant::now();
                if !self.border_shown {
                    if let Some(hint) = event.get("hint").and_then(Value::as_array) {
                        if hint.len() >= 4 {
                            let coordinates: Option<Vec<i64>> = hint[..4]
                                .iter()
                                .map(|value| value.as_f64().map(|number| number as i64))
                                .collect();
                            if let Some([x, y, width, height]) = coordinates
                                .as_deref()
                                .and_then(|v| <&[i64; 4]>::try_from(v).ok())
                            {
                                self.show_border(*x, *y, *width, *height);
                            }
                        }
                    }
                }
            }
            Some("pointer") => {
                let (Some(x), Some(y)) = (event["x"].as_f64(), event["y"].as_f64()) else {
                    return;
                };
                let now = Instant::now();
                self.pointer_at = Some((x, y));
                self.pointer_since = now;
                self.ripple_started = if matches!(event["action"].as_str(), Some("click" | "down"))
                {
                    Some(now)
                } else {
                    None
                };
                self.show_pointer();
            }
            Some("clear") => {
                self.hide_border();
                self.hide_pointer();
            }
            _ => {}
        }
    }

    fn show_border(&mut self, x: i64, y: i64, width: i64, height: i64) {
        let width = width.max(8);
        let height = height.max(8);
        let (Ok(x), Ok(y), Ok(width), Ok(height)) = (
            i32::try_from(x),
            i32::try_from(y),
            u32::try_from(width),
            u32::try_from(height),
        ) else {
            return;
        };
        if width > 8192 || height > 8192 {
            return;
        }
        if self
            .overlay
            .geometry(self.frame, x, y, width, height)
            .is_err()
        {
            return;
        }
        let rgba = border_rgba(width, height);
        let bgra = crate::overlay::premultiplied_bgra(&rgba);
        if self
            .overlay
            .paint(self.frame, width, height, &bgra)
            .is_err()
        {
            return;
        }
        self.border_shown = true;
        self.frame_rect = Some((x, y, width, height));
    }

    fn hide_border(&mut self) {
        if self.border_shown {
            let _ = self.overlay.clear(self.frame);
            self.border_shown = false;
        }
        self.target = None;
    }

    fn show_pointer(&mut self) {
        let Some((x, y)) = self.pointer_at else {
            return;
        };
        let x = x as i32 - POINTER_CENTER;
        let y = y as i32 - POINTER_CENTER;
        if self.overlay.move_to(self.pointer, x, y).is_err() {
            return;
        }
        let rgba = self.pointer_frame();
        let bgra = crate::overlay::premultiplied_bgra(&rgba);
        if self
            .overlay
            .paint(self.pointer, POINTER_SIZE, POINTER_SIZE, &bgra)
            .is_ok()
        {
            self.pointer_shown = true;
        }
    }

    fn pointer_frame(&mut self) -> Vec<u8> {
        let Some(started) = self.ripple_started else {
            return pointer_rgba(None, 255);
        };
        let elapsed = Instant::now().duration_since(started).as_secs_f64();
        if elapsed > RIPPLE_SECONDS {
            self.ripple_started = None;
            return pointer_rgba(None, 255);
        }
        let radius =
            (10.0 + (POINTER_SIZE as f64 / 2.0 - 16.0) * (elapsed / RIPPLE_SECONDS)) as i32;
        self.pointer_frames
            .entry(radius)
            .or_insert_with(|| pointer_rgba(Some(radius), 255))
            .clone()
    }

    fn hide_pointer(&mut self) {
        if self.pointer_shown {
            let _ = self.overlay.clear(self.pointer);
            self.pointer_shown = false;
        }
        self.pointer_at = None;
        self.ripple_started = None;
    }

    fn follow(&mut self, now: Instant) {
        let Some(target) = self.target.clone() else {
            return;
        };
        if self
            .last_poll
            .is_some_and(|last| now.duration_since(last) < POLL_INTERVAL)
        {
            return;
        }
        self.last_poll = Some(now);
        let rows = windows();
        let candidates: Vec<&Value> = rows
            .iter()
            .filter(|row| {
                row.get("pid").and_then(Value::as_i64) == Some(target.pid)
                    && row.get("title").and_then(Value::as_str) == Some(target.title.as_str())
                    && row.get("visible") == Some(&Value::Bool(true))
                    && row.get("minimized") != Some(&Value::Bool(true))
            })
            .collect();
        if candidates.is_empty() {
            return;
        }
        let exact = candidates.iter().find(|row| {
            row.get("w").and_then(Value::as_i64) == Some(target.width)
                && row.get("h").and_then(Value::as_i64) == Some(target.height)
        });
        let row = exact.copied().unwrap_or(candidates[0]);
        let (Some(x), Some(y), Some(w), Some(h)) = (
            row.get("x").and_then(Value::as_i64),
            row.get("y").and_then(Value::as_i64),
            row.get("w").and_then(Value::as_i64),
            row.get("h").and_then(Value::as_i64),
        ) else {
            return;
        };
        let position_changed = self
            .frame_rect
            .is_none_or(|(fx, fy, _, _)| (i64::from(fx), i64::from(fy)) != (x, y));
        let size_changed = self
            .frame_rect
            .is_none_or(|(_, _, fw, fh)| (i64::from(fw), i64::from(fh)) != (w.max(8), h.max(8)));
        if !self.border_shown || position_changed || size_changed {
            self.show_border(x, y, w, h);
        }
    }

    fn tick(&mut self, now: Instant) {
        if self.border_shown && now.duration_since(self.target_since) > BORDER_IDLE {
            self.hide_border();
        }
        if self.pointer_shown && now.duration_since(self.pointer_since) > POINTER_IDLE {
            self.hide_pointer();
        } else if self.ripple_started.is_some() {
            let rgba = self.pointer_frame();
            let bgra = crate::overlay::premultiplied_bgra(&rgba);
            let _ = self
                .overlay
                .paint(self.pointer, POINTER_SIZE, POINTER_SIZE, &bgra);
        }
        self.follow(now);
    }

    pub fn run(&mut self, stop: &AtomicBool) {
        while !stop.load(Ordering::Relaxed) {
            if self.connection.is_none() {
                self.accept();
            } else if !self.read_events() {
                break;
            }
            self.overlay.pump(Duration::from_millis(40));
            if self.overlay.is_closed(self.frame) || self.overlay.is_closed(self.pointer) {
                break;
            }
            let now = Instant::now();
            self.tick(now);
        }
    }

    pub fn close(&mut self) {
        self.connection = None;
        if let Some(path) = self.socket_path.take() {
            remove_socket(&path);
        }
    }
}

impl Drop for Indicator {
    fn drop(&mut self) {
        self.close();
    }
}

/// Parse one control message in isolation (also useful for protocol tests).
pub fn pointer_message(x: f64, y: f64, action: &str) -> Value {
    json!({"kind": "pointer", "x": x, "y": y, "action": action})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn border_keeps_size_and_middle_transparent() {
        let (width, height) = (300u32, 200u32);
        let frame = border_rgba(width, height);
        assert_eq!(frame.len(), width as usize * height as usize * 4);
        let alpha = |x: usize, y: usize| frame[(y * width as usize + x) * 4 + 3];
        assert_eq!(alpha(150, 100), 0);
        assert!(alpha(150, 1) > 0);
    }

    #[test]
    fn pointer_ripple_uses_same_canvas() {
        let dot = pointer_rgba(None, 255);
        let ripple = pointer_rgba(Some(30), 255);
        assert_eq!(dot.len(), 96 * 96 * 4);
        assert_eq!(ripple.len(), dot.len());
        assert!(dot != ripple);
        assert_eq!(pointer_rgba(Some(44), 255), pointer_rgba(None, 255));
    }

    #[test]
    fn broken_window_listing_is_empty() {
        let _guard = crate::ui::ENV_LOCK.lock().unwrap();
        let previous = env::var_os("DSH_CUA_UMBRIEL");
        env::set_var("DSH_CUA_UMBRIEL", "/nonexistent/dsh-cua-umbriel");
        assert!(windows().is_empty());
        match previous {
            Some(value) => env::set_var("DSH_CUA_UMBRIEL", value),
            None => env::remove_var("DSH_CUA_UMBRIEL"),
        }
    }
}
