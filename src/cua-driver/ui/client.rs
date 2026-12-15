//! Best-effort clients for the two optional UI processes.
//!
//! The driver never paints from its own request loop. Failures are counted
//! locally and never change the result of the operation being annotated.
use super::preview::Bounds;
use serde_json::{json, Value};
use std::{
    env,
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::{net::UnixStream, process::CommandExt},
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

fn disabled(name: &str) -> bool {
    env::var(name)
        .ok()
        .is_some_and(|value| matches!(value.to_ascii_lowercase().as_str(), "0" | "false" | "off"))
}

fn daemon_binary() -> io::Result<PathBuf> {
    if let Some(path) = env::var_os("DSH_CUA_UI_BIN") {
        if !path.is_empty() {
            return Ok(PathBuf::from(path));
        }
    }
    let executable = env::current_exe()?;
    let sibling = executable
        .parent()
        .ok_or_else(|| io::Error::other("no executable directory"))?
        .join("dsh-cua-ui");
    if sibling.is_file() {
        Ok(sibling)
    } else {
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "dsh-cua-ui is not installed beside the driver",
        ))
    }
}

fn spawn_daemon(args: &[&str]) -> io::Result<Child> {
    let binary = daemon_binary()?;
    let mut command = Command::new(binary);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    if let Some(log) = env::var_os("DSH_CUA_DAEMON_LOG") {
        command.stderr(OpenOptions::new().create(true).append(true).open(log)?);
    } else {
        command.stderr(Stdio::null());
    }
    // SAFETY: setsid has no memory preconditions and runs between fork/exec.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.spawn()
}

fn kill_now(child: &mut Child) {
    // SAFETY: the pid belongs to our unreaped child.
    unsafe {
        libc::kill(child.id() as i32, libc::SIGKILL);
    }
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return,
            Ok(None) => thread::sleep(Duration::from_millis(10)),
        }
    }
    let _ = child.wait();
}

fn terminate(child: &mut Child, grace: Duration) {
    // SAFETY: the pid belongs to our unreaped child.
    unsafe {
        libc::kill(child.id() as i32, libc::SIGTERM);
    }
    let deadline = Instant::now() + grace;
    loop {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return,
            Ok(None) if Instant::now() >= deadline => break,
            Ok(None) => thread::sleep(Duration::from_millis(10)),
        }
    }
    kill_now(child);
}

fn write_event(connection: &mut UnixStream, payload: &Value) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(payload)?;
    bytes.push(b'\n');
    connection.write_all(&bytes)
}

fn remove_socket(path: &PathBuf) {
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(_) => {}
    }
}

/// Events for the click-through frame and pointer on the user's desktop.
#[derive(Default)]
pub struct Annotations {
    disabled: bool,
    connection: Option<UnixStream>,
    process: Option<Child>,
    path: Option<PathBuf>,
    failures: u8,
}

impl Annotations {
    pub fn new() -> Self {
        Self {
            disabled: disabled("DSH_CUA_INDICATOR"),
            connection: None,
            process: None,
            path: None,
            failures: 0,
        }
    }

    pub fn available(&self) -> bool {
        !self.disabled && self.failures < 3
    }

    fn spawn(&mut self) -> io::Result<()> {
        let runtime = env::var_os("XDG_RUNTIME_DIR")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        let path = runtime.join(format!("dsh-cua-indicator-{}.sock", std::process::id()));
        remove_socket(&path);
        self.path = Some(path.clone());
        let path_text = path
            .to_str()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "non-UTF8 socket path"))?
            .to_owned();
        let child = spawn_daemon(&["indicator", &path_text])?;
        self.process = Some(child);
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if self
                .process
                .as_mut()
                .is_some_and(|child| matches!(child.try_wait(), Ok(Some(_)) | Err(_)))
            {
                return Err(io::Error::other("indicator exited"));
            }
            match UnixStream::connect(&path) {
                Ok(connection) => {
                    self.connection = Some(connection);
                    return Ok(());
                }
                Err(_) => thread::sleep(Duration::from_millis(50)),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "indicator did not start",
        ))
    }

    fn send(&mut self, payload: Value) {
        if !self.available() {
            return;
        }
        for attempt in 0..2 {
            let sent = (|| -> io::Result<()> {
                if self.connection.is_none() {
                    self.spawn()?;
                }
                let connection = self
                    .connection
                    .as_mut()
                    .ok_or_else(|| io::Error::other("missing indicator connection"))?;
                write_event(connection, &payload)
            })();
            if sent.is_ok() {
                return;
            }
            self.connection = None;
            if let Some(mut child) = self.process.take() {
                kill_now(&mut child);
            }
            if attempt == 1 {
                self.failures = self.failures.saturating_add(1);
            }
        }
    }

    pub fn window(&mut self, pid: i64, title: &str, size: (u32, u32)) {
        self.send(json!({
            "kind": "window", "pid": pid, "title": title,
            "width": size.0, "height": size.1
        }));
    }

    pub fn pointer(&mut self, x: f64, y: f64, action: &str) {
        self.send(json!({
            "kind": "pointer",
            "x": x.round_ties_even() as i64,
            "y": y.round_ties_even() as i64,
            "action": action
        }));
    }

    pub fn clear(&mut self) {
        self.send(json!({"kind": "clear"}));
    }

    pub fn close(&mut self) {
        if let Some(mut connection) = self.connection.take() {
            let _ = write_event(&mut connection, &json!({"kind": "clear"}));
        }
        if let Some(mut child) = self.process.take() {
            terminate(&mut child, Duration::from_secs(1));
        }
        if let Some(path) = self.path.take() {
            remove_socket(&path);
        }
    }
}

impl Drop for Annotations {
    fn drop(&mut self) {
        self.close();
    }
}

/// Client for the floating preview panel of the virtual screen.
#[derive(Default)]
pub struct Preview {
    disabled: bool,
    process: Option<Child>,
    display: Option<String>,
    path: Option<PathBuf>,
    connection: Option<UnixStream>,
}

impl Preview {
    pub fn new() -> Self {
        Self {
            disabled: disabled("DSH_CUA_PREVIEW"),
            process: None,
            display: None,
            path: None,
            connection: None,
        }
    }

    pub fn running(&mut self) -> bool {
        let Some(child) = self.process.as_mut() else {
            return false;
        };
        match child.try_wait() {
            Ok(None) => true,
            Ok(Some(_)) | Err(_) => {
                self.process = None;
                false
            }
        }
    }

    pub fn start(&mut self, display: &str, runtime: &str, width: u32, height: u32) {
        if self.disabled {
            return;
        }
        if env::var_os("WAYLAND_DISPLAY").is_none_or(|value| value.is_empty()) {
            return;
        }
        if self.running() && self.display.as_deref() == Some(display) {
            return;
        }
        self.close();
        let runtime = if runtime.is_empty() { "/tmp" } else { runtime };
        let path =
            PathBuf::from(runtime).join(format!("dsh-cua-preview-{}.sock", std::process::id()));
        let Some(path_text) = path.to_str() else {
            return;
        };
        let width = width.to_string();
        let height = height.to_string();
        match spawn_daemon(&["preview", display, runtime, &width, &height, path_text]) {
            Ok(child) => {
                self.process = Some(child);
                self.path = Some(path);
                self.display = Some(display.to_owned());
            }
            Err(_) => {
                self.process = None;
                self.path = None;
            }
        }
    }

    fn connect(&mut self) -> Option<&mut UnixStream> {
        if self.connection.is_none() {
            let path = self.path.as_ref()?;
            let deadline = Instant::now() + Duration::from_secs(1);
            loop {
                match UnixStream::connect(path) {
                    Ok(connection) => {
                        self.connection = Some(connection);
                        break;
                    }
                    Err(_) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(50));
                    }
                    Err(_) => return None,
                }
            }
        }
        self.connection.as_mut()
    }

    fn send(&mut self, payload: Value) {
        if self.disabled {
            return;
        }
        for _ in 0..2 {
            let Some(connection) = self.connect() else {
                return;
            };
            if write_event(connection, &payload).is_ok() {
                return;
            }
            self.connection = None;
        }
    }

    pub fn focus(&mut self, name: &str, bounds: &Bounds) {
        self.send(json!({
            "kind": "focus", "name": name,
            "x": bounds.x, "y": bounds.y,
            "width": bounds.width, "height": bounds.height
        }));
    }

    pub fn screen(&mut self) {
        self.send(json!({"kind": "screen"}));
    }

    pub fn close(&mut self) {
        self.connection = None;
        if let Some(mut child) = self.process.take() {
            terminate(&mut child, Duration::from_secs(1));
        }
        self.display = None;
        if let Some(path) = self.path.take() {
            remove_socket(&path);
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
    use std::{ffi::OsStr, io::Read};

    struct Env<'a> {
        saved: Vec<(&'a str, Option<std::ffi::OsString>)>,
    }
    impl<'a> Env<'a> {
        fn new(keys: &[&'a str]) -> Self {
            Self {
                saved: keys.iter().map(|key| (*key, env::var_os(key))).collect(),
            }
        }
        fn set(&self, key: &str, value: Option<&OsStr>) {
            match value {
                Some(value) => env::set_var(key, value),
                None => env::remove_var(key),
            }
        }
    }
    impl Drop for Env<'_> {
        fn drop(&mut self) {
            for (key, value) in &self.saved {
                match value {
                    Some(value) => env::set_var(key, value),
                    None => env::remove_var(key),
                }
            }
        }
    }

    fn read_event(connection: &mut UnixStream) -> Value {
        connection
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut bytes = Vec::new();
        let mut byte = [0u8; 1];
        while connection.read(&mut byte).unwrap() == 1 {
            if byte[0] == b'\n' {
                break;
            }
            bytes.push(byte[0]);
        }
        serde_json::from_slice(&bytes).unwrap()
    }

    #[test]
    fn disabled_indicator_never_starts_a_daemon() {
        let _guard = crate::ui::ENV_LOCK.lock().unwrap();
        let env = Env::new(&["DSH_CUA_INDICATOR", "DSH_CUA_UI_BIN"]);
        env.set("DSH_CUA_INDICATOR", Some(OsStr::new("false")));
        env.set(
            "DSH_CUA_UI_BIN",
            Some(OsStr::new("/nonexistent/dsh-cua-ui")),
        );
        let mut client = Annotations::new();
        client.window(1, "app", (100, 100));
        assert!(!client.available());
        assert!(client.process.is_none());
        assert!(client.connection.is_none());
        assert!(client.path.is_none());
    }

    #[test]
    fn repeated_spawn_failures_stop_further_attempts() {
        let _guard = crate::ui::ENV_LOCK.lock().unwrap();
        let env = Env::new(&["DSH_CUA_INDICATOR", "DSH_CUA_UI_BIN", "XDG_RUNTIME_DIR"]);
        env.set("DSH_CUA_INDICATOR", None);
        env.set(
            "DSH_CUA_UI_BIN",
            Some(OsStr::new("/nonexistent/dsh-cua-ui")),
        );
        env.set("XDG_RUNTIME_DIR", Some(OsStr::new("/tmp")));
        let mut client = Annotations::new();
        for _ in 0..3 {
            client.window(1, "app", (10, 10));
        }
        assert_eq!(client.failures, 3);
        assert!(!client.available());
        assert!(client.process.is_none());
        // Further calls do not even try to spawn another process.
        client.pointer(1.0, 2.0, "click");
        assert_eq!(client.failures, 3);
    }

    #[test]
    fn repeated_daemon_exits_are_counted_and_bounded() {
        let _guard = crate::ui::ENV_LOCK.lock().unwrap();
        let env = Env::new(&["DSH_CUA_INDICATOR", "DSH_CUA_UI_BIN", "XDG_RUNTIME_DIR"]);
        let script = env::temp_dir().join(format!("dsh-cua-ui-exit-{}.sh", std::process::id()));
        fs::write(&script, "#!/bin/sh\nexit 1\n").unwrap();
        let mut permissions = fs::metadata(&script).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
        fs::set_permissions(&script, permissions).unwrap();
        env.set("DSH_CUA_INDICATOR", None);
        env.set("DSH_CUA_UI_BIN", Some(script.as_os_str()));
        env.set("XDG_RUNTIME_DIR", Some(OsStr::new("/tmp")));
        let mut client = Annotations::new();
        for _ in 0..3 {
            client.window(1, "app", (10, 10));
            // The child was observed and reaped, never left as a zombie.
            assert!(client.process.is_none());
            assert!(client.connection.is_none());
        }
        assert_eq!(client.failures, 3);
        assert!(!client.available());
        client.close();
        let _ = fs::remove_file(script);
    }

    #[test]
    fn indicator_events_are_json_lines() {
        let _guard = crate::ui::ENV_LOCK.lock().unwrap();
        let env = Env::new(&["DSH_CUA_INDICATOR"]);
        env.set("DSH_CUA_INDICATOR", None);
        let mut client = Annotations::new();
        let (left, mut right) = UnixStream::pair().unwrap();
        client.connection = Some(left);
        client.pointer(12.4, 30.6, "click");
        assert_eq!(
            read_event(&mut right),
            json!({"kind":"pointer","x":12,"y":31,"action":"click"})
        );
        client.window(7, "微信", (800, 600));
        assert_eq!(
            read_event(&mut right),
            json!({"kind":"window","pid":7,"title":"微信","width":800,"height":600})
        );
        client.clear();
        assert_eq!(read_event(&mut right), json!({"kind":"clear"}));
    }

    #[test]
    fn preview_requires_a_host_session_and_can_be_disabled() {
        let _guard = crate::ui::ENV_LOCK.lock().unwrap();
        let env = Env::new(&["DSH_CUA_PREVIEW", "WAYLAND_DISPLAY", "DSH_CUA_UI_BIN"]);
        env.set(
            "DSH_CUA_UI_BIN",
            Some(OsStr::new("/nonexistent/dsh-cua-ui")),
        );
        env.set("WAYLAND_DISPLAY", Some(OsStr::new("wayland-0")));
        env.set("DSH_CUA_PREVIEW", Some(OsStr::new("off")));
        let mut panel = Preview::new();
        panel.start("wayland-1", "/tmp", 1280, 720);
        assert!(panel.process.is_none());
        assert!(panel.path.is_none());
        env.set("DSH_CUA_PREVIEW", None);
        env.set("WAYLAND_DISPLAY", None);
        let mut panel = Preview::new();
        panel.start("wayland-1", "/tmp", 1280, 720);
        assert!(panel.process.is_none());
        assert!(panel.path.is_none());
    }

    #[test]
    fn preview_focus_message_carries_the_window_rectangle() {
        let _guard = crate::ui::ENV_LOCK.lock().unwrap();
        let env = Env::new(&["DSH_CUA_PREVIEW"]);
        env.set("DSH_CUA_PREVIEW", None);
        let mut panel = Preview::new();
        let (left, mut right) = UnixStream::pair().unwrap();
        panel.connection = Some(left);
        panel.focus(
            "KWrite",
            &Bounds {
                x: 10,
                y: 20,
                width: 300,
                height: 200,
            },
        );
        assert_eq!(
            read_event(&mut right),
            json!({"kind":"focus","name":"KWrite","x":10,"y":20,"width":300,"height":200})
        );
        panel.screen();
        assert_eq!(read_event(&mut right), json!({"kind":"screen"}));
    }

    #[test]
    fn closing_preview_kills_and_reaps_a_daemon_ignoring_sigterm() {
        let _guard = crate::ui::ENV_LOCK.lock().unwrap();
        let env = Env::new(&["DSH_CUA_PREVIEW"]);
        env.set("DSH_CUA_PREVIEW", None);
        let uuid = format!("dsh-cua-preview-close-{}", std::process::id());
        let ready = env::temp_dir().join(format!("{uuid}.ready"));
        let _ = fs::remove_file(&ready);
        let child = Command::new("sh")
            .args([
                "-c",
                "trap '' TERM; printf ready > \"$1\"; while :; do :; done",
                "sh",
                ready.to_str().unwrap(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let started = Instant::now();
        while !ready.exists() {
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "preview fixture did not install its signal handler"
            );
            thread::sleep(Duration::from_millis(5));
        }
        let _ = fs::remove_file(&ready);
        let path = env::temp_dir().join(format!("{uuid}.sock"));
        fs::write(&path, b"").unwrap();
        let mut panel = Preview::new();
        panel.process = Some(child);
        panel.path = Some(path.clone());
        panel.display = Some("test".into());

        let started = Instant::now();
        panel.close();

        assert!(
            started.elapsed() >= Duration::from_millis(900),
            "close must wait for the grace period before escalating to SIGKILL"
        );
        assert!(panel.process.is_none());
        assert!(!path.exists());
        // SAFETY: probe only the pid of the child this test just reaped.
        let alive = unsafe { libc::kill(pid as i32, 0) } == 0;
        assert!(!alive, "preview child {pid} survived close");
        let error = io::Error::last_os_error();
        assert_eq!(error.raw_os_error(), Some(libc::ESRCH));
    }
}
