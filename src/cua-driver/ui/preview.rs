//! Floating, resizable preview of the virtual screen on the user's own screen.
use super::{
    host_socket,
    naming::{world_label, world_name},
    paint::{
        fill_circle, line, load_font, rounded_coverage, rounded_rect, text, text_width, Canvas,
    },
};
use crate::{capture, overlay::Overlay};
use fontdue::Font;
use image::{imageops::FilterType, ImageFormat, RgbaImage};
use serde_json::Value;
use std::{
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
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;

pub const MAX_WIDTH: i32 = 760;
pub const MIN_WIDTH: i32 = 320;
pub const MAX_CONTENT_H: i32 = 640;
pub const STRIP: i32 = 26;
pub const GRIP: i32 = 26;
pub const MARGIN: i32 = 24;
const PANEL: [u8; 4] = [17, 24, 39, 235];
const ACCENT: [u8; 4] = [37, 99, 235, 255];
const BUTTON_LEFT: u32 = 0x110;

pub fn clamp_width(width: f64) -> i32 {
    width.max(f64::from(MIN_WIDTH)).min(f64::from(MAX_WIDTH)) as i32
}

pub fn panel_size(content_width: i32, ratio: f64, strip: i32) -> (i32, i32) {
    (
        content_width,
        strip + ((f64::from(content_width) * ratio).round_ties_even() as i32).max(1),
    )
}

/// Logical size for one captured rectangle. Never upscales beyond 1:1.
pub fn content_for(width: i64, height: i64, pixel_scale: i64) -> (i32, i32) {
    let width = width.max(1);
    let height = height.max(1);
    let scale = pixel_scale.max(1) as f64;
    let mut content_w = clamp_width((width as f64 / scale).min(f64::from(MAX_WIDTH)));
    let mut content_h =
        (((content_w as f64) * height as f64 / width as f64).round_ties_even() as i32).max(1);
    if content_h > MAX_CONTENT_H {
        content_h = MAX_CONTENT_H;
        content_w =
            clamp_width((f64::from(content_h) * width as f64 / height as f64).round_ties_even());
        content_h =
            (((content_w as f64) * height as f64 / width as f64).round_ties_even() as i32).max(1);
    }
    (content_w, content_h)
}

pub fn screen_title(width: i64, height: i64) -> String {
    format!("{} {width}×{height}", world_label(true, false))
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Null) | None => false,
        Some(Value::Bool(value)) => *value,
        Some(Value::Number(value)) => value.as_f64().is_some_and(|number| number != 0.0),
        Some(Value::String(value)) => !value.is_empty(),
        Some(Value::Array(value)) => !value.is_empty(),
        Some(Value::Object(value)) => !value.is_empty(),
    }
}

fn output_info() -> Option<(i32, i32, f64)> {
    let command = env::var("DSH_CUA_UMBRIEL")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "umbriel".into());
    let mut process = Command::new(command);
    process.args(["outputs", "--json"]);
    let output = capture::output(
        &mut process,
        4 * 1024 * 1024,
        Duration::from_secs(2),
        &|| Ok(()),
    )
    .ok()?;
    let rows = serde_json::from_slice::<Value>(&output).ok()?;
    let rows = rows.as_array()?;
    for row in rows {
        if !(truthy(row.get("focused")) || truthy(row.get("enabled"))) {
            continue;
        }
        let Some(size) = row.get("logical_size").and_then(Value::as_object) else {
            continue;
        };
        let width = size.get("width");
        let height = size.get("height");
        if !(truthy(width) && truthy(height)) {
            continue;
        }
        let width = width?.as_f64()? as i32;
        let height = height?.as_f64()? as i32;
        let scale = row
            .get("scale")
            .filter(|value| truthy(Some(value)))
            .and_then(Value::as_f64)
            .unwrap_or(1.0);
        if width > 0 && height > 0 && scale.is_finite() {
            return Some((width, height, scale));
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    name: String,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    Move {
        start_x: f64,
        start_y: f64,
        origin_x: i32,
        origin_y: i32,
    },
    Resize {
        start_x: f64,
        origin_width: i32,
    },
}

fn drag_start(
    pointer: (f64, f64),
    panel: (i32, i32),
    position: (i32, i32),
    content: (i32, i32),
) -> Option<Drag> {
    let (x, y) = pointer;
    if x >= f64::from(panel.0 - GRIP) && y >= f64::from(panel.1 - GRIP) {
        Some(Drag::Resize {
            start_x: x,
            origin_width: content.0,
        })
    } else if y < f64::from(STRIP) {
        Some(Drag::Move {
            start_x: x,
            start_y: y,
            origin_x: position.0,
            origin_y: position.1,
        })
    } else {
        None
    }
}

fn drag_move(
    origin: (i32, i32),
    delta: (f64, f64),
    panel: (i32, i32),
    screen: Option<(i32, i32)>,
) -> (i32, i32) {
    let mut x = (f64::from(origin.0) + delta.0).max(0.0);
    let mut y = (f64::from(origin.1) + delta.1).max(0.0);
    if let Some((screen_w, screen_h)) = screen {
        x = x.min(f64::from((screen_w - panel.0 - MARGIN).max(0)));
        y = y.min(f64::from((screen_h - panel.1 - MARGIN).max(0)));
    }
    (x as i32, y as i32)
}

fn render_canvas(
    scale: i32,
    panel: (i32, i32),
    content: (i32, i32),
    title: &str,
    font: Option<&Font>,
    frame: Option<&RgbaImage>,
) -> Vec<u8> {
    let scale = scale.max(1);
    let mut canvas = Canvas::new(
        (MAX_WIDTH * scale) as usize,
        ((STRIP + MAX_CONTENT_H) * scale) as usize,
    );
    let panel_w = panel.0 * scale;
    let panel_h = panel.1 * scale;
    rounded_rect(
        &mut canvas,
        0.0,
        0.0,
        panel_w as f32,
        panel_h as f32,
        (10 * scale) as f32,
        PANEL,
    );
    let centre = ((STRIP * scale) / 2) as f32;
    fill_circle(
        &mut canvas,
        (14 * scale) as f32,
        centre,
        (4 * scale) as f32,
        ACCENT,
    );
    if let Some(font) = font {
        text(
            &mut canvas,
            font,
            title,
            (24 * scale) as f32,
            (4 * scale) as f32,
            (13 * scale) as f32,
            [226, 232, 240, 235],
        );
    }
    let content_w = content.0 * scale;
    let content_h = content.1 * scale;
    let content_top = STRIP * scale;
    let radius = (8 * scale) as f32;
    if let Some(frame) = frame {
        let resized = if frame.width() as i32 == content_w && frame.height() as i32 == content_h {
            frame.clone()
        } else {
            image::imageops::resize(
                frame,
                content_w.max(1) as u32,
                content_h.max(1) as u32,
                FilterType::Lanczos3,
            )
        };
        for y in 0..content_h.min(canvas.height as i32) {
            for x in 0..content_w.min(canvas.width as i32) {
                let coverage = rounded_coverage(
                    x as f32 + 0.5,
                    content_top as f32 + y as f32 + 0.5,
                    0.0,
                    content_top as f32,
                    content_w as f32,
                    content_h as f32,
                    radius,
                );
                if coverage <= 0.0 {
                    continue;
                }
                let pixel = resized.get_pixel(x as u32, y as u32).0;
                canvas.blend(x, content_top + y, pixel, coverage);
            }
        }
    } else {
        rounded_rect(
            &mut canvas,
            0.0,
            content_top as f32,
            content_w as f32,
            content_h as f32,
            radius,
            [31, 41, 55, 255],
        );
        if let Some(font) = font {
            let label = "等待画面";
            let px = (13 * scale) as f32;
            let label_width = text_width(font, label, px);
            let x = ((content_w as f32 - label_width) / 2.0).max(0.0);
            let label_center = content_top as f32 + content_h as f32 / 2.0;
            text(
                &mut canvas,
                font,
                label,
                x,
                label_center - px * 0.56,
                px,
                [148, 163, 184, 255],
            );
        }
    }
    let right = (panel_w - 6 * scale) as f32;
    let bottom = (panel_h - 6 * scale) as f32;
    for step in 0..3 {
        let offset = (step * 5 * scale) as f32;
        line(
            &mut canvas,
            right - offset,
            bottom,
            right,
            bottom - offset,
            scale.max(1) as f32,
            [148, 163, 184, 200],
        );
    }
    canvas.into_rgba()
}

pub struct Preview {
    width: i64,
    height: i64,
    buffer_scale: i32,
    screen: Option<(i32, i32)>,
    ratio: f64,
    content: (i32, i32),
    panel: (i32, i32),
    title: String,
    target: Option<Target>,
    position: (i32, i32),
    drag: Option<Drag>,
    pointer: (f64, f64),
    frame: Option<RgbaImage>,
    font: Option<Font>,
    display: String,
    runtime: String,
    control: Option<PathBuf>,
    server: Option<UnixListener>,
    connection: Option<UnixStream>,
    pending: Vec<u8>,
    overlay: Overlay,
    surface: u32,
}

impl Preview {
    pub fn new(
        display: &str,
        runtime: &str,
        width: i64,
        height: i64,
        control: Option<&Path>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        if width <= 0 || height <= 0 {
            return Err("preview dimensions must be positive".into());
        }
        let info = output_info();
        let buffer_scale = info
            .map(|(_, _, scale)| (scale.round_ties_even() as i32).max(1))
            .unwrap_or(1);
        let screen = info.map(|(width, height, _)| (width, height));
        let ratio = height as f64 / width as f64;
        let content = content_for(width, height, i64::from(buffer_scale));
        let panel = panel_size(content.0, ratio, STRIP);
        let title = screen_title(width, height);
        let position = match screen {
            Some((screen_w, screen_h)) => {
                (screen_w - panel.0 - MARGIN, screen_h - panel.1 - MARGIN)
            }
            None => (MARGIN, MARGIN),
        };
        let font = load_font();
        let socket = host_socket().ok_or("no Wayland display for preview")?;
        let mut overlay = Overlay::connect(&socket)?;
        let surface = overlay.add_layer_surface(
            MAX_WIDTH as u32,
            (STRIP + MAX_CONTENT_H) as u32,
            position.0,
            position.1,
            true,
            Layer::Top,
            buffer_scale as u32,
        )?;
        overlay.input_rect(surface, 0, 0, panel.0, panel.1)?;
        let mut server = None;
        let mut control_path = None;
        if let Some(path) = control {
            let _ = fs::remove_file(path);
            if let Ok(listener) = UnixListener::bind(path) {
                let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
                if listener.set_nonblocking(true).is_ok() {
                    server = Some(listener);
                    control_path = Some(path.to_owned());
                } else {
                    let _ = fs::remove_file(path);
                }
            }
        }
        Ok(Self {
            width,
            height,
            buffer_scale,
            screen,
            ratio,
            content,
            panel,
            title,
            target: None,
            position,
            drag: None,
            pointer: (0.0, 0.0),
            frame: None,
            font,
            display: display.to_owned(),
            runtime: runtime.to_owned(),
            control: control_path,
            server,
            connection: None,
            pending: Vec::new(),
            overlay,
            surface,
        })
    }

    fn place(&mut self, x: i32, y: i32) {
        self.position = (x, y);
        let _ = self.overlay.move_to(self.surface, x, y);
    }

    fn grab(&self) -> Option<RgbaImage> {
        let region = if let Some(target) = &self.target {
            format!(
                "{},{} {}x{}",
                target.x, target.y, target.width, target.height
            )
        } else {
            format!("0,0 {}x{}", self.width, self.height)
        };
        let mut process = Command::new("grim");
        process
            .args(["-g", &region, "-"])
            .env("WAYLAND_DISPLAY", &self.display)
            .env("XDG_RUNTIME_DIR", &self.runtime)
            .env_remove("SWAYSOCK");
        let png = capture::output(
            &mut process,
            64 * 1024 * 1024,
            Duration::from_secs(2),
            &|| Ok(()),
        )
        .ok()?;
        if png.is_empty() {
            return None;
        }
        image::load_from_memory_with_format(&png, ImageFormat::Png)
            .ok()
            .map(|image| image.to_rgba8())
    }

    fn paint_canvas(&mut self, rgba: &[u8]) {
        let bgra = crate::overlay::premultiplied_bgra(rgba);
        let width = (MAX_WIDTH * self.buffer_scale) as u32;
        let height = ((STRIP + MAX_CONTENT_H) * self.buffer_scale) as u32;
        let _ = self.overlay.paint(self.surface, width, height, &bgra);
    }

    fn paint(&mut self) {
        self.frame = self.grab();
        let canvas = self.render(self.frame.as_ref());
        self.paint_canvas(&canvas);
    }

    fn render(&self, frame: Option<&RgbaImage>) -> Vec<u8> {
        render_canvas(
            self.buffer_scale,
            self.panel,
            self.content,
            &self.title,
            self.font.as_ref(),
            frame,
        )
    }

    fn settle(&mut self) {
        self.panel = panel_size(self.content.0, self.ratio, STRIP);
        let (mut x, mut y) = self.position;
        if let Some((screen_w, screen_h)) = self.screen {
            x = x.min(screen_w - self.panel.0 - MARGIN).max(0);
            y = y.min(screen_h - self.panel.1 - MARGIN).max(0);
        }
        self.place(x, y);
        let _ = self
            .overlay
            .input_rect(self.surface, 0, 0, self.panel.0, self.panel.1);
        let canvas = self.render(self.frame.as_ref());
        self.paint_canvas(&canvas);
    }

    pub fn resize(&mut self, width: f64) {
        let mut width = clamp_width(width);
        let mut height = ((f64::from(width) * self.ratio).round_ties_even() as i32).max(1);
        if height > MAX_CONTENT_H {
            width = clamp_width((f64::from(MAX_CONTENT_H) / self.ratio).round_ties_even());
            height = ((f64::from(width) * self.ratio).round_ties_even() as i32).max(1);
        }
        if (width, height) == self.content {
            return;
        }
        self.content = (width, height);
        self.settle();
    }

    fn show_screen(&mut self) {
        self.target = None;
        self.ratio = self.height as f64 / self.width as f64;
        self.content = content_for(self.width, self.height, i64::from(self.buffer_scale));
        self.title = screen_title(self.width, self.height);
    }

    /// Show one application window, or the whole screen when bounds is None
    /// or empty (zero width or height).
    pub fn show(&mut self, name: Option<&str>, bounds: Option<Bounds>) {
        let before = self.panel;
        if let Some(bounds) = bounds.filter(|bounds| bounds.width > 0 && bounds.height > 0) {
            let (Ok(x), Ok(y), Ok(width), Ok(height)) = (
                i32::try_from(bounds.x),
                i32::try_from(bounds.y),
                i32::try_from(bounds.width),
                i32::try_from(bounds.height),
            ) else {
                self.show_screen();
                return self.finish_show(before);
            };
            self.target = Some(Target {
                name: name.unwrap_or_default().to_owned(),
                x,
                y,
                width,
                height,
            });
            self.ratio = f64::from(height) / f64::from(width);
            self.content = content_for(
                i64::from(width),
                i64::from(height),
                i64::from(self.buffer_scale),
            );
            self.title = world_name(name, &world_label(true, false));
        } else {
            self.show_screen();
        }
        self.finish_show(before);
    }

    fn finish_show(&mut self, before: (i32, i32)) {
        // Keep the far corner in place while the content changes size.
        self.position = (
            self.position.0 + before.0 - self.panel.0,
            self.position.1 + before.1 - self.panel.1,
        );
        self.frame = self.grab();
        self.settle();
    }

    fn on_entered(&mut self, x: f64, y: f64) {
        self.pointer = (x, y);
    }

    fn on_moved(&mut self, x: f64, y: f64) {
        self.pointer = (x, y);
        let Some(drag) = self.drag else {
            return;
        };
        match drag {
            Drag::Move {
                start_x,
                start_y,
                origin_x,
                origin_y,
            } => {
                let (nx, ny) = drag_move(
                    (origin_x, origin_y),
                    (x - start_x, y - start_y),
                    self.panel,
                    self.screen,
                );
                self.place(nx, ny);
            }
            Drag::Resize {
                start_x,
                origin_width,
            } => {
                self.resize(f64::from(origin_width) + x - start_x);
            }
        }
    }

    fn on_pressed(&mut self, button: u32, pressed: bool) {
        if button != BUTTON_LEFT {
            return;
        }
        if !pressed {
            self.drag = None;
            return;
        }
        self.drag = drag_start(self.pointer, self.panel, self.position, self.content);
    }

    fn process_pointer_events(&mut self) {
        while let Some(event) = self.overlay.state.events.pop_front() {
            match event {
                crate::overlay::PointerEvent::Enter(id, x, y) if id == self.surface => {
                    self.on_entered(x, y);
                }
                crate::overlay::PointerEvent::Motion(x, y) => self.on_moved(x, y),
                crate::overlay::PointerEvent::Button(button, pressed) => {
                    self.on_pressed(button, pressed);
                }
                _ => {}
            }
        }
    }

    fn receive(&mut self, message: &Value) {
        match message.get("kind").and_then(Value::as_str) {
            Some("focus") => {
                let width = message.get("width").and_then(Value::as_f64).unwrap_or(0.0) as i64;
                let height = message.get("height").and_then(Value::as_f64).unwrap_or(0.0) as i64;
                let bounds = if width > 0 && height > 0 {
                    let x = message.get("x").and_then(Value::as_f64).unwrap_or(0.0) as i64;
                    let y = message.get("y").and_then(Value::as_f64).unwrap_or(0.0) as i64;
                    Some(Bounds {
                        x,
                        y,
                        width,
                        height,
                    })
                } else {
                    None
                };
                self.show(message.get("name").and_then(Value::as_str), bounds);
            }
            Some("screen") => self.show(None, None),
            _ => {}
        }
    }

    fn poll_control(&mut self) {
        if self.server.is_none() {
            return;
        }
        if self.connection.is_none() {
            match self.server.as_ref().unwrap().accept() {
                Ok((stream, _)) => {
                    if stream.set_nonblocking(true).is_ok() {
                        self.connection = Some(stream);
                    }
                }
                Err(_) => return,
            }
        }
        let Some(connection) = self.connection.as_mut() else {
            return;
        };
        let mut chunk = [0u8; 4096];
        let count = match connection.read(&mut chunk) {
            Ok(count) => count,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                return;
            }
            Err(_) => 0,
        };
        if count == 0 {
            self.connection = None;
            return;
        }
        self.pending.extend_from_slice(&chunk[..count]);
        if self.pending.len() > 4 * 1024 * 1024 {
            self.pending.clear();
            return;
        }
        let mut messages = Vec::new();
        while let Some(position) = self.pending.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=position).collect();
            let line = &line[..line.len() - 1];
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            if let Ok(message) = serde_json::from_slice::<Value>(line) {
                if message.is_object() {
                    messages.push(message);
                }
            }
        }
        for message in messages {
            self.receive(&message);
        }
    }

    pub fn run(&mut self, stop: &AtomicBool) {
        // SAFETY: getppid is always safe and only observes process ancestry.
        let parent = unsafe { libc::getppid() };
        let mut last: Option<Instant> = None;
        while !stop.load(Ordering::Relaxed) {
            // SAFETY: as above.
            if unsafe { libc::getppid() } != parent {
                return;
            }
            self.overlay.pump(Duration::from_millis(10));
            self.process_pointer_events();
            self.poll_control();
            if self.overlay.is_closed(self.surface) {
                return;
            }
            let now = Instant::now();
            if last.is_none_or(|last| now.duration_since(last) >= Duration::from_millis(250)) {
                last = Some(now);
                self.paint();
            }
        }
    }

    pub fn close(&mut self) {
        self.connection = None;
        self.server = None;
        if let Some(path) = self.control.take() {
            let _ = fs::remove_file(path);
        }
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_keeps_content_aspect() {
        assert_eq!(panel_size(420, 720.0 / 1280.0, STRIP).1 - STRIP, 236);
    }

    #[test]
    fn width_is_clamped() {
        assert_eq!(clamp_width(100.0), MIN_WIDTH);
        assert_eq!(clamp_width(5000.0), MAX_WIDTH);
        assert_eq!(clamp_width(500.0), 500);
    }

    #[test]
    fn content_never_upscales_or_exceeds_height_cap() {
        assert_eq!(content_for(1000, 700, 2), (500, 350));
        assert_eq!(content_for(1280, 720, 2), (640, 360));
        assert_eq!(content_for(800, 1600, 2), (320, 640));
    }

    #[test]
    fn title_bar_drag_moves_and_grip_resizes() {
        let panel = (420, 262);
        let position = (24, 30);
        let content = (420, 236);
        assert_eq!(
            drag_start((40.0, 12.0), panel, position, content),
            Some(Drag::Move {
                start_x: 40.0,
                start_y: 12.0,
                origin_x: 24,
                origin_y: 30,
            })
        );
        assert_eq!(
            drag_start((400.0, 250.0), panel, position, content),
            Some(Drag::Resize {
                start_x: 400.0,
                origin_width: 420,
            })
        );
        assert_eq!(drag_start((200.0, 100.0), panel, position, content), None);
    }

    #[test]
    fn dragging_stays_on_screen_and_resize_is_clamped() {
        let panel = (420, 262);
        assert_eq!(
            drag_move((24, 30), (20.0, 15.0), panel, Some((1280, 720))),
            (44, 45)
        );
        assert_eq!(
            drag_move((24, 30), (-1000.0, -1000.0), panel, Some((1280, 720))),
            (0, 0)
        );
        assert_eq!(
            drag_move((24, 30), (5000.0, 5000.0), panel, Some((1280, 720))),
            (836, 434)
        );
        // A panel wider than the screen must not acquire a negative margin.
        assert_eq!(
            drag_move((0, 0), (100.0, 100.0), (900, 500), Some((800, 480))),
            (0, 0)
        );
        assert_eq!(clamp_width(420.0 + (900.0 - 400.0)), MAX_WIDTH);
        assert_eq!(clamp_width(420.0 + (10.0 - 400.0)), MIN_WIDTH);
    }

    #[test]
    fn screen_title_follows_message_locale() {
        let _guard = crate::ui::ENV_LOCK.lock().unwrap();
        let saved: Vec<_> = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .map(|key| (*key, env::var_os(key)))
            .collect();
        env::remove_var("LC_ALL");
        env::remove_var("LC_MESSAGES");
        env::set_var("LANG", "zh_CN.UTF-8");
        assert_eq!(screen_title(1280, 720), "虚拟屏 1280×720");
        env::set_var("LC_MESSAGES", "en_GB.UTF-8");
        assert_eq!(screen_title(1280, 720), "Virtual Screen 1280×720");
        for (key, value) in saved {
            match value {
                Some(value) => env::set_var(key, value),
                None => env::remove_var(key),
            }
        }
    }

    #[test]
    fn rendered_canvas_keeps_transparent_margin_and_rounded_corners() {
        let canvas = render_canvas(1, (420, 262), (420, 236), "Preview", None, None);
        assert_eq!(
            canvas.len(),
            MAX_WIDTH as usize * (STRIP + MAX_CONTENT_H) as usize * 4
        );
        let pixel = |x: usize, y: usize| {
            let at = (y * MAX_WIDTH as usize + x) * 4;
            [canvas[at], canvas[at + 1], canvas[at + 2], canvas[at + 3]]
        };
        assert_eq!(pixel(0, 0)[3], 0);
        assert_eq!(pixel(759, 665)[3], 0);
        assert_eq!(pixel(200, 100)[3], 255);
        assert!(pixel(100, 20)[3] > 0);
        assert_eq!(pixel(430, 100)[3], 0);
    }

    #[test]
    fn rendered_canvas_accepts_a_captured_frame() {
        let frame = RgbaImage::from_pixel(64, 48, image::Rgba([200, 80, 20, 255]));
        let canvas = render_canvas(1, (420, 262), (420, 236), "Preview", None, Some(&frame));
        let at = ((STRIP + 40) * MAX_WIDTH + 50) as usize * 4;
        assert_eq!(&canvas[at..at + 4], &[200, 80, 20, 255]);
        // The transparent content corner is masked rather than overwriting
        // the panel's rounded outer corner.
        let corner = (STRIP as usize * MAX_WIDTH as usize) * 4;
        assert!(canvas[corner + 3] > 0);
    }
}
