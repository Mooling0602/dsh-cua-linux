//! Virtual Screen mirror. Capture and decoding run independently of xdg-shell.
mod window;
use super::{
    host_socket,
    naming::{world_label, world_name},
};
use crate::capture;
use image::{ImageFormat, ImageReader};
use serde_json::Value;
use std::{
    fs,
    io::{self, Cursor, Read},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use window::{Frame, Window};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
}

pub fn screen_title(width: i64, height: i64) -> String {
    format!("{} {width}×{height}", world_label(true, false))
}

fn grab(display: &str, runtime: &str, region: Bounds, cancel: &AtomicBool) -> Option<Frame> {
    let Bounds {
        x,
        y,
        width,
        height,
    } = region;
    let mut process = Command::new("grim");
    process
        .args(["-g", &format!("{x},{y} {width}x{height}"), "-l", "1", "-"])
        .env("WAYLAND_DISPLAY", display)
        .env("XDG_RUNTIME_DIR", runtime)
        .env_remove("WAYLAND_SOCKET")
        .env_remove("SWAYSOCK");
    let png = capture::output(&mut process, 64 << 20, Duration::from_secs(2), &|| {
        if cancel.load(Ordering::Relaxed) {
            Err(capture::FAILED)
        } else {
            Ok(())
        }
    })
    .ok()?;
    let size = ImageReader::with_format(Cursor::new(&png), ImageFormat::Png)
        .into_dimensions()
        .ok()?;
    if (i64::from(size.0), i64::from(size.1)) != (width, height) {
        return None;
    }
    let mut pixels = image::load_from_memory_with_format(&png, ImageFormat::Png)
        .ok()?
        .into_rgba8();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Frame::new((width as i32, height as i32), &pixels).ok()
}

pub struct Preview {
    screen: Bounds,
    region: Bounds,
    title: String,
    display: String,
    runtime: String,
    control: Option<PathBuf>,
    server: Option<UnixListener>,
    connection: Option<UnixStream>,
    pending: Vec<u8>,
    window: Window,
}

impl Preview {
    pub fn new(
        display: &str,
        runtime: &str,
        width: i64,
        height: i64,
        control: Option<&Path>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        if !(1..=16384).contains(&width)
            || !(1..=16384).contains(&height)
            || width * height > 40_000_000
        {
            return Err("invalid preview dimensions".into());
        }
        let title = screen_title(width, height);
        let screen = Bounds {
            x: 0,
            y: 0,
            width,
            height,
        };
        let socket = host_socket().ok_or("no Wayland display for preview")?;
        let window = Window::new(&socket, &title, (width as i32, height as i32))?;
        let server = if let Some(path) = control {
            let listener = UnixListener::bind(path)?;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
            listener.set_nonblocking(true)?;
            Some(listener)
        } else {
            None
        };
        Ok(Self {
            screen,
            region: screen,
            title,
            display: display.to_owned(),
            runtime: runtime.to_owned(),
            control: control.map(Path::to_owned),
            server,
            connection: None,
            pending: Vec::new(),
            window,
        })
    }

    fn receive(&mut self, message: &Value) {
        let (region, title) = match message["kind"].as_str() {
            Some("click") => {
                if let (Some(x), Some(y)) = (message["x"].as_i64(), message["y"].as_i64()) {
                    let r = self.region;
                    if (r.x..r.x + r.width).contains(&x) && (r.y..r.y + r.height).contains(&y) {
                        self.window.click((x - r.x) as i32, (y - r.y) as i32);
                    }
                }
                return;
            }
            Some("focus") => {
                let read = |key: &str| message[key].as_i64().unwrap_or_default();
                let region = Bounds {
                    x: read("x"),
                    y: read("y"),
                    width: read("width"),
                    height: read("height"),
                };
                if region.width <= 0
                    || region.height <= 0
                    || region.width > self.screen.width
                    || region.height > self.screen.height
                    || region.x < 0
                    || region.y < 0
                    || region.x > self.screen.width - region.width
                    || region.y > self.screen.height - region.height
                {
                    return;
                }
                let title = world_name(message["name"].as_str(), &world_label(true, false));
                (
                    region,
                    title
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(160)
                        .collect(),
                )
            }
            Some("screen") => (
                self.screen,
                screen_title(self.screen.width, self.screen.height),
            ),
            _ => return,
        };
        if self.region != region || self.title != title {
            self.title = title;
            self.region = region;
            self.window.retarget(self.title.clone());
        }
    }

    fn poll_control(&mut self) {
        if self.connection.is_none() {
            let Some(server) = &self.server else {
                return;
            };
            let Ok((stream, _)) = server.accept() else {
                return;
            };
            if stream.set_nonblocking(true).is_err() {
                return;
            }
            self.connection = Some(stream);
        }
        let Some(connection) = self.connection.as_mut() else {
            return;
        };
        let mut chunk = [0u8; 4096];
        let count = match connection.read(&mut chunk) {
            Ok(n) => n,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                return
            }
            Err(_) => 0,
        };
        if count == 0 || self.pending.len() + count > 4 * 1024 * 1024 {
            self.pending.clear();
            self.connection = None;
            return;
        }
        self.pending.extend_from_slice(&chunk[..count]);
        while let Some(end) = self.pending.iter().position(|b| *b == b'\n') {
            let message = serde_json::from_slice::<Value>(&self.pending[..end]);
            self.pending.drain(..=end);
            if let Ok(message) = message {
                self.receive(&message);
            }
        }
    }

    pub fn run(&mut self, stop: &AtomicBool) -> Result<(), Box<dyn std::error::Error>> {
        // SAFETY: getppid only observes process ancestry.
        let parent = unsafe { libc::getppid() };
        let (requests, work) = mpsc::sync_channel::<Bounds>(1);
        let (frames, results) = mpsc::channel();
        let cancel = AtomicBool::new(false);
        let display = self.display.clone();
        let runtime = self.runtime.clone();
        thread::scope(|scope| {
            let cancelled = &cancel;
            scope.spawn(move || {
                while let Ok(bounds) = work.recv() {
                    let frame = grab(&display, &runtime, bounds, cancelled);
                    if frames.send((bounds, frame)).is_err() {
                        break;
                    }
                }
            });
            let mut busy = false;
            let mut next = Instant::now();
            let result = (|| {
                while !stop.load(Ordering::Relaxed) && self.window.pump()? {
                    // SAFETY: as above.
                    if unsafe { libc::getppid() } != parent {
                        break;
                    }
                    let old = self.region;
                    self.poll_control();
                    if old != self.region {
                        next = Instant::now();
                    }
                    if let Ok((bounds, frame)) = results.try_recv() {
                        busy = false;
                        if bounds == self.region {
                            if let Some(frame) = frame {
                                self.window.present(frame);
                            }
                        }
                    }
                    // At most one grab in flight. Back off when the compositor
                    // stops sending frame callbacks for an invisible window.
                    if !busy && self.window.ready() && Instant::now() >= next {
                        requests.send(self.region)?;
                        busy = true;
                        next = Instant::now() + Duration::from_millis(100);
                    }
                }
                Ok(())
            })();
            cancel.store(true, Ordering::Relaxed);
            drop(requests);
            result
        })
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
    use std::env;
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
}
