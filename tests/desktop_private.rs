//! Offscreen Umbriel regressions. Every process here belongs to a private
//! runtime directory and private session/accessibility buses. The test never
//! connects to the user's compositor or buses, creates a kernel input device,
//! or emits an input event.
use dsh_cua_linux_driver::{
    apps::Failure,
    atspi::{self, Bus},
    desktop::{self, Window},
    focus::{self, NOT_FOCUSED},
    launch::Registry,
    uinput,
    world::{nonce, Target},
};
use serde_json::{json, Value};
#[path = "fixtures/portal.rs"]
mod portal_fixture;
use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt},
        net::UnixStream,
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const ALPHA_TITLE: &str = "DSH CUA Headless Alpha";
const BETA_TITLE: &str = "DSH CUA Headless Beta";
const PRIVATE_PREFIX: &str = "dsh-cua-umbriel-";
const ENV_KEYS: &[&str] = &[
    "AT_SPI_BUS_ADDRESS",
    "DBUS_SESSION_BUS_ADDRESS",
    "DBUS_STARTER_ADDRESS",
    "DBUS_STARTER_BUS_TYPE",
    "DISPLAY",
    "GDK_BACKEND",
    "GSETTINGS_BACKEND",
    "GTK_A11Y",
    "NO_AT_BRIDGE",
    "UMBRIEL_SOCKET",
    "WAYLAND_DISPLAY",
    "WAYLAND_SOCKET",
    "XAUTHORITY",
    "XDG_CURRENT_DESKTOP",
    "XDG_RUNTIME_DIR",
    "XDG_SESSION_DESKTOP",
    "XDG_SESSION_TYPE",
];

fn checked() -> Result<(), Failure> {
    Ok(())
}

struct EnvGuard {
    saved: Vec<(&'static str, Option<OsString>)>,
}

impl EnvGuard {
    fn new(keys: &[&'static str]) -> Self {
        Self {
            saved: keys.iter().map(|key| (*key, env::var_os(key))).collect(),
        }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (key, value) in &self.saved {
            match value {
                Some(value) => env::set_var(key, value),
                None => env::remove_var(key),
            }
        }
    }
}

fn find_tool(name: &str) -> PathBuf {
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path)
        .map(|directory| directory.join(name))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| panic!("{name} is required on PATH for the private Umbriel regression"))
}

fn wait_until<T>(what: &str, timeout: Duration, mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(value) = probe() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(25));
    }
}

fn backend_windows() -> Result<Vec<Window>, Failure> {
    let mut backend = desktop::open(&checked)?;
    backend.windows(&checked)
}

fn active_windows(rows: &[Window]) -> Vec<&Window> {
    rows.iter().filter(|window| window.active).collect()
}

struct Process {
    name: &'static str,
    child: Child,
    exited: bool,
}

struct PrivateDesktop {
    _environment: EnvGuard,
    runtime: PathBuf,
    wayland_socket: PathBuf,
    path: OsString,
    session_address: String,
    atspi_address: String,
    dbus: PathBuf,
    umbriel: PathBuf,
    zenity: PathBuf,
    processes: Vec<Process>,
}

impl PrivateDesktop {
    fn start() -> Self {
        let dbus = find_tool("dbus-daemon");
        let umbriel = find_tool("umbriel");
        let zenity = find_tool("zenity");
        let services = env::var_os("DSH_CUA_ATSPI_SERVICES")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/usr/share/dbus-1/accessibility-services"));
        assert!(
            services.is_dir(),
            "AT-SPI services directory {} is missing; set DSH_CUA_ATSPI_SERVICES",
            services.display()
        );
        let runtime = PathBuf::from(format!("/tmp/{PRIVATE_PREFIX}{}", nonce().unwrap()));
        fs::DirBuilder::new().mode(0o700).create(&runtime).unwrap();
        for directory in ["home", "config", "cache", "data"] {
            fs::create_dir(runtime.join(directory)).unwrap();
        }
        let environment = EnvGuard::new(ENV_KEYS);
        let mut desktop = Self {
            _environment: environment,
            wayland_socket: runtime.join("wayland-0"),
            path: env::var_os("PATH").unwrap_or_default(),
            session_address: format!("unix:path={}/session", runtime.display()),
            atspi_address: format!("unix:path={}/accessibility", runtime.display()),
            dbus,
            umbriel,
            zenity,
            runtime,
            processes: vec![],
        };
        desktop.apply_environment();
        desktop.start_buses(&services);
        // Exercise the temporary portal before GTK clients start probing it.
        portal_fixture::exercise(&desktop);
        desktop.start_compositor();
        desktop
    }

    fn apply_environment(&self) {
        for key in [
            "DBUS_STARTER_ADDRESS",
            "DBUS_STARTER_BUS_TYPE",
            "DISPLAY",
            "UMBRIEL_SOCKET",
            "WAYLAND_DISPLAY",
            "WAYLAND_SOCKET",
            "XAUTHORITY",
        ] {
            env::remove_var(key);
        }
        for (key, value) in [
            ("AT_SPI_BUS_ADDRESS", self.atspi_address.as_str()),
            ("DBUS_SESSION_BUS_ADDRESS", self.session_address.as_str()),
            ("GDK_BACKEND", "wayland"),
            ("GSETTINGS_BACKEND", "memory"),
            ("GTK_A11Y", "atspi"),
            ("NO_AT_BRIDGE", "0"),
            ("XDG_CURRENT_DESKTOP", "umbriel"),
            ("XDG_SESSION_DESKTOP", "umbriel"),
            ("XDG_SESSION_TYPE", "wayland"),
        ] {
            env::set_var(key, value);
        }
        env::set_var("XDG_RUNTIME_DIR", &self.runtime);
    }

    fn base_command(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("PATH", &self.path)
            .env("HOME", self.runtime.join("home"))
            .env("XDG_RUNTIME_DIR", &self.runtime)
            .env("XDG_CONFIG_HOME", self.runtime.join("config"))
            .env("XDG_CACHE_HOME", self.runtime.join("cache"))
            .env("XDG_DATA_HOME", self.runtime.join("data"))
            .env("DBUS_SESSION_BUS_ADDRESS", &self.session_address)
            .env("AT_SPI_BUS_ADDRESS", &self.atspi_address)
            .env("XDG_SESSION_TYPE", "wayland")
            .env("XDG_CURRENT_DESKTOP", "umbriel")
            .env("XDG_SESSION_DESKTOP", "umbriel")
            .env("GTK_A11Y", "atspi")
            .env("NO_AT_BRIDGE", "0")
            .env("GDK_BACKEND", "wayland")
            .env("GSETTINGS_BACKEND", "memory");
        command
    }

    fn spawn_logged(
        &mut self,
        name: &'static str,
        mut command: Command,
        stdout: Stdio,
        stderr: Stdio,
    ) -> u32 {
        command
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(stderr)
            .process_group(0);
        let child = command
            .spawn()
            .unwrap_or_else(|error| panic!("cannot start {name}: {error}"));
        let pid = child.id();
        self.processes.push(Process {
            name,
            child,
            exited: false,
        });
        pid
    }

    fn spawn(&mut self, name: &'static str, command: Command) -> u32 {
        let log = File::create(self.runtime.join(format!("{name}.log"))).unwrap();
        let stdout = log.try_clone().unwrap();
        self.spawn_logged(name, command, stdout.into(), log.into())
    }

    fn start_buses(&mut self, services: &Path) {
        let session_config = self.runtime.join("session.conf");
        fs::write(
            &session_config,
            format!(
                "<busconfig><type>session</type><listen>{}</listen><auth>EXTERNAL</auth>\
                 <policy context=\"default\"><allow user=\"*\"/><allow send_destination=\"*\"/>\
                 <allow receive_sender=\"*\"/><allow own=\"*\"/></policy></busconfig>",
                self.session_address
            ),
        )
        .unwrap();
        let escaped = services
            .to_string_lossy()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let accessibility_config = self.runtime.join("accessibility.conf");
        fs::write(
            &accessibility_config,
            format!(
                "<busconfig><type>accessibility</type><listen>{}</listen><auth>EXTERNAL</auth>\
                 <servicedir>{escaped}</servicedir><policy context=\"default\"><allow user=\"*\"/>\
                 <allow send_destination=\"*\"/><allow receive_sender=\"*\"/>\
                 <allow own=\"*\"/></policy></busconfig>",
                self.atspi_address
            ),
        )
        .unwrap();
        for (name, config) in [
            ("session-bus", session_config),
            ("accessibility-bus", accessibility_config),
        ] {
            let mut command = self.base_command(&self.dbus);
            command
                .arg("--nofork")
                .arg(format!("--config-file={}", config.display()));
            self.spawn(name, command);
        }
        for (name, address) in [
            ("private session bus", &self.session_address),
            ("private accessibility bus", &self.atspi_address),
        ] {
            let path = address
                .strip_prefix("unix:path=")
                .expect("private bus uses a path address");
            wait_until(name, Duration::from_secs(5), || {
                UnixStream::connect(path).ok().map(drop)
            });
        }
    }

    fn socket(&self) -> Option<PathBuf> {
        let mut sockets: Vec<_> = fs::read_dir(&self.runtime)
            .ok()?
            .flatten()
            .filter(|entry| {
                entry.file_name().to_string_lossy().starts_with("wayland-")
                    && entry.file_type().is_ok_and(|kind| kind.is_socket())
            })
            .map(|entry| entry.path())
            .collect();
        sockets.sort();
        sockets.into_iter().next()
    }

    fn start_compositor(&mut self) {
        let config = self.runtime.join("umbriel.toml");
        fs::write(&config, "[general]\nxwayland = false\nautostart = []\n").unwrap();
        let mut command = self.base_command(&self.umbriel);
        command
            .arg("-c")
            .arg(&config)
            .env("WLR_BACKENDS", "headless")
            .env("WLR_HEADLESS_OUTPUTS", "1")
            .env("WLR_LIBINPUT_NO_DEVICES", "1")
            .env("WLR_RENDERER_ALLOW_SOFTWARE", "1")
            .env("LIBGL_ALWAYS_SOFTWARE", "1");
        self.spawn("umbriel", command);
        let socket = wait_until(
            "headless Umbriel Wayland socket",
            Duration::from_secs(15),
            || {
                self.ensure_running("umbriel");
                self.socket()
            },
        );
        assert!(
            socket.is_absolute(),
            "Umbriel did not create a Wayland socket in the private runtime"
        );
        self.wayland_socket = socket;
        env::set_var("WAYLAND_DISPLAY", &self.wayland_socket);
        wait_until("private wlroots backend", Duration::from_secs(8), || {
            self.ensure_running("umbriel");
            backend_windows().ok().map(drop)
        });
    }

    fn launch_zenity(&mut self, name: &'static str, title: &str, text: &str) -> u32 {
        let mut command = self.base_command(&self.zenity);
        command.env("WAYLAND_DISPLAY", &self.wayland_socket).args([
            "--entry",
            &format!("--title={title}"),
            &format!("--text={text}"),
            "--width=380",
            "--height=170",
        ]);
        self.spawn(name, command)
    }

    // Run the packaged Host against the same disposable windows. Beta is
    // active; Alpha must be activated by the plugin and closed via AT-SPI.
    fn exercise_plugin(&mut self, plugin: &Path, alpha_pid: u32) {
        assert!(plugin.is_absolute() && plugin.join("dist/index.js").is_file());
        let mut command = self.base_command(&find_tool("node"));
        command
            .env("WAYLAND_DISPLAY", &self.wayland_socket)
            .env("TMPDIR", &self.runtime)
            .env("LANG", "C.UTF-8")
            .env(
                "XDG_DATA_DIRS",
                self.zenity.parent().unwrap().join("../share"),
            )
            .current_dir(&self.runtime)
            .arg("--expose-internals")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../tests/integration.mjs"
            ))
            .arg(plugin)
            .arg(alpha_pid.to_string())
            .arg("--private-focus");
        self.spawn_logged("plugin", command, Stdio::inherit(), Stdio::inherit());
        let status = wait_until("packaged Host", Duration::from_secs(75), || {
            self.ensure_running("umbriel");
            self.ensure_running("zenity-beta");
            self.exit_status("plugin")
        });
        assert!(status.success(), "packaged Host exited with {status}");
        let exit = wait_until("Zenity OK", Duration::from_secs(5), || {
            self.exit_status("zenity-alpha")
        });
        assert!(exit.success(), "Zenity exited with {exit}");
        self.ensure_running("zenity-beta");
    }

    fn exit_status(&mut self, name: &str) -> Option<std::process::ExitStatus> {
        let process = self
            .processes
            .iter_mut()
            .find(|process| process.name == name)?;
        if !process.exited {
            if let Ok(Some(status)) = process.child.try_wait() {
                process.exited = true;
                return Some(status);
            }
        }
        None
    }

    fn ensure_running(&mut self, name: &str) {
        if let Some(status) = self.exit_status(name) {
            panic!("private {name} exited early with {status}");
        }
    }

    fn wait_for_windows(&mut self, titles: &[&str]) -> Vec<Window> {
        wait_until("two wlroots toplevels", Duration::from_secs(12), || {
            self.ensure_running("umbriel");
            let rows = backend_windows().ok()?;
            titles
                .iter()
                .all(|title| rows.iter().any(|window| window.title == *title))
                .then_some(rows)
        })
    }

    fn wait_for_active(&mut self, title: &str) -> Vec<Window> {
        wait_until(
            "updated active wlroots toplevel",
            Duration::from_secs(4),
            || {
                self.ensure_running("umbriel");
                let rows = backend_windows().ok()?;
                let active = active_windows(&rows);
                (active.len() == 1 && active[0].title == title).then_some(rows)
            },
        )
    }

    fn wait_for_applications(&mut self, pids: &[u32]) -> Vec<atspi::Running> {
        let bus = Bus::connect(&self.atspi_address).expect("private accessibility bus");
        let mut worlds = Registry::default();
        worlds.current.connect(bus);
        wait_until("accessible Zenity windows", Duration::from_secs(12), || {
            self.ensure_running("umbriel");
            for pid in pids {
                let process = self
                    .processes
                    .iter_mut()
                    .find(|process| process.child.id() == *pid)
                    .expect("tracked fixture");
                if let Ok(Some(status)) = process.child.try_wait() {
                    process.exited = true;
                    panic!("fixture {pid} exited early with {status}");
                }
            }
            let rows = atspi::running(&mut worlds.current, &checked).ok()?;
            pids.iter()
                .all(|pid| {
                    rows.iter().any(|row| {
                        row.pid == *pid
                            && row.world == dsh_cua_linux_driver::world::WorldId::CurrentDesktop
                    })
                })
                .then_some(rows)
        })
    }

    fn logs(&self) -> String {
        let mut output = String::new();
        for process in &self.processes {
            let path = self.runtime.join(format!("{}.log", process.name));
            if let Ok(bytes) = fs::read(path) {
                output.push_str(&format!(
                    "\n--- {} ---\n{}",
                    process.name,
                    String::from_utf8_lossy(&bytes)
                ));
            }
        }
        output
    }

    fn stop_processes(&mut self) {
        for process in &self.processes {
            if !process.exited {
                let pgid = process.child.id() as i32;
                // SAFETY: process_group(0) made this unreaped child its group leader.
                unsafe {
                    libc::kill(-pgid, libc::SIGTERM);
                }
            }
        }
        let deadline = Instant::now() + Duration::from_millis(700);
        while Instant::now() < deadline {
            let mut pending = false;
            for process in &mut self.processes {
                if !process.exited {
                    match process.child.try_wait() {
                        Ok(Some(_)) => process.exited = true,
                        Ok(None) => pending = true,
                        Err(_) => {}
                    }
                }
            }
            if !pending {
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }
        for process in &mut self.processes {
            if process.exited {
                continue;
            }
            let pgid = process.child.id() as i32;
            // SAFETY: the leader remains unreaped until its process group exits.
            unsafe {
                libc::kill(-pgid, libc::SIGKILL);
            }
            let _ = process.child.wait();
            process.exited = true;
        }
    }

    fn shutdown(&mut self) {
        self.stop_processes();
        if self.runtime.parent() == Some(Path::new("/tmp"))
            && self
                .runtime
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(PRIVATE_PREFIX))
        {
            let _ = fs::remove_dir_all(&self.runtime);
        }
    }
}

impl Drop for PrivateDesktop {
    fn drop(&mut self) {
        let diagnostics = thread::panicking().then(|| self.logs());
        self.shutdown();
        if let Some(logs) = diagnostics {
            eprintln!("private headless Umbriel logs:{logs}");
        }
    }
}

struct Driver {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    sequence: u32,
}

impl Driver {
    fn start(desktop: &PrivateDesktop) -> Self {
        let log = File::create(desktop.runtime.join("driver.log")).unwrap();
        let mut command = desktop.base_command(Path::new(env!("CARGO_BIN_EXE_dsh-cua-atspi")));
        command
            .env("WAYLAND_DISPLAY", &desktop.wayland_socket)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(log)
            .process_group(0);
        let mut child = command.spawn().expect("private driver binary");
        let mut input = child.stdin.take().unwrap();
        let hello = json!({"type":"hello", "protocol":1, "config":{
            "axTimeoutMs":3000,"maxResponseBytes":33554432,"screenshotTimeoutMs":30000,
            "indicator":false,"preview":false,
            "virtualScreen":{"width":800,"height":600}
        }});
        writeln!(input, "{hello}").unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            input: Some(input),
            output,
            sequence: 0,
        }
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        self.sequence += 1;
        let id = format!("umbriel-private-{}", self.sequence);
        let frame = json!({"id": id, "method": method, "params": params});
        let input = self.input.as_mut().expect("driver input");
        writeln!(input, "{frame}").unwrap();
        input.flush().unwrap();
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        assert!(!line.is_empty(), "driver closed stdout after {method}");
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["id"], id);
        assert!(
            response.get("error").is_none(),
            "{method} failed in the private desktop: {}",
            response["error"]
        );
        response["result"].clone()
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        self.input.take();
        if self.child.try_wait().ok().flatten().is_none() {
            let pgid = self.child.id() as i32;
            // SAFETY: process_group(0) made this unreaped driver its group leader.
            unsafe {
                libc::kill(-pgid, libc::SIGTERM);
            }
            let deadline = Instant::now() + Duration::from_millis(600);
            while Instant::now() < deadline && self.child.try_wait().ok().flatten().is_none() {
                thread::sleep(Duration::from_millis(15));
            }
            if self.child.try_wait().ok().flatten().is_none() {
                // SAFETY: the driver has not been reaped and still owns its process group.
                unsafe {
                    libc::kill(-pgid, libc::SIGKILL);
                }
                let _ = self.child.wait();
            }
        }
    }
}

struct Fixture {
    title: &'static str,
    pid: u32,
    handle: String,
    window_id: String,
}

fn foreground(apps: &[atspi::Running], bus: &Bus, pid: u32) -> Result<(), Failure> {
    let app = apps
        .iter()
        .find(|app| app.pid == pid)
        .expect("accessible fixture application");
    let Target::Atspi {
        peer, executable, ..
    } = &app.target
    else {
        panic!("fixture is not an AT-SPI application");
    };
    focus::require_foreground(
        Some(bus),
        peer,
        &app.name,
        app.pid,
        executable,
        None,
        &checked,
    )
}

fn assert_foreground(apps: &[atspi::Running], bus: &Bus, active: &Fixture, other: &Fixture) {
    assert_eq!(foreground(apps, bus, active.pid), Ok(()));
    assert_eq!(foreground(apps, bus, other.pid), Err(NOT_FOCUSED));
}

#[test]
#[ignore = "requires headless Umbriel, Zenity, dbus-daemon and at-spi2-core on PATH"]
fn private_headless_umbriel_activates_and_verifies_only_the_foreground_window() {
    let mut desktop = PrivateDesktop::start();
    let runtime = desktop.runtime.clone();
    let alpha_pid = desktop.launch_zenity("zenity-alpha", ALPHA_TITLE, "Alpha input");
    let beta_pid = desktop.launch_zenity("zenity-beta", BETA_TITLE, "Beta input");

    let rows = desktop.wait_for_windows(&[ALPHA_TITLE, BETA_TITLE]);
    let alpha = rows
        .iter()
        .find(|window| window.title == ALPHA_TITLE)
        .unwrap()
        .clone();
    let beta = rows
        .iter()
        .find(|window| window.title == BETA_TITLE)
        .unwrap();
    for window in [&alpha, beta] {
        assert!(
            window.id.starts_with("wlr:"),
            "unexpected backend id: {}",
            window.id
        );
        assert!(
            window.app_id.as_deref().is_some_and(|id| !id.is_empty()),
            "missing app_id for {}",
            window.title
        );
        assert!(window.pid.is_none(), "foreign-toplevel has no PID");
        assert!(window.width.is_none() && window.height.is_none());
        assert!(!window.minimized);
    }
    assert!(
        active_windows(&rows).len() <= 1,
        "at most one active window expected: {rows:?}"
    );
    let initial = active_windows(&rows)
        .first()
        .map(|window| window.title.clone());
    println!(
        "wlroots: alpha={:?}/{:?}, beta={:?}/{:?}, initial active={initial:?}",
        alpha.app_id, alpha.id, beta.app_id, beta.id
    );

    let apps = desktop.wait_for_applications(&[alpha_pid, beta_pid]);
    let mut driver = Driver::start(&desktop);
    let status = driver.call("permissionStatus", json!({}));
    let kernel_input = uinput::available();
    let backend_available = desktop::available(&checked);
    println!(
        "capabilities: kernel input={kernel_input}, private backend={backend_available}, driver={status}"
    );
    assert_eq!(status["accessibility"], true, "{status}");
    assert_eq!(
        status["systemInput"],
        kernel_input && backend_available,
        "systemInput must follow kernel access and the private desktop backend: {status}"
    );
    assert!(
        backend_available,
        "private headless wlroots backend must be available"
    );
    assert_eq!(status["screenRecording"], false, "{status}");
    let capabilities = driver.call("getCapabilities", json!({}));
    assert_eq!(capabilities["permissions"], status_3(&status));

    let mut fixtures = Vec::new();
    for (title, pid) in [(ALPHA_TITLE, alpha_pid), (BETA_TITLE, beta_pid)] {
        let app = driver.call("getApp", json!({"selector": pid.to_string()}));
        let handle = app["appHandle"].as_str().expect("app handle").to_owned();
        assert_eq!(app["running"], true);
        let windows = wait_until(title, Duration::from_secs(6), || {
            let windows = driver.call("listWindows", json!({"appHandle": handle}));
            windows
                .as_array()
                .filter(|windows| !windows.is_empty())
                .cloned()
        });
        let row = windows
            .iter()
            .find(|row| row["title"] == title && row["isOnScreen"] == true)
            .unwrap_or_else(|| panic!("accessible window {title} missing: {windows:?}"));
        fixtures.push(Fixture {
            title,
            pid,
            handle,
            window_id: row["windowId"].as_str().unwrap().to_owned(),
        });
    }
    let alpha_fixture = &fixtures[0];
    let beta_fixture = &fixtures[1];
    let bus = Bus::connect(&desktop.atspi_address).expect("private accessibility bus");

    // A headless seat may start without a focused window, and Umbriel can
    // assign initial focus while the fixtures settle. Establish Beta as the
    // foreground window before checking a real transition to Alpha.
    let warmup = driver.call("activate", json!({"appHandle": beta_fixture.handle}));
    if warmup["dispatched"] == true {
        assert_eq!(warmup["foregroundChanged"], true, "{warmup}");
    } else {
        assert_eq!(warmup["dispatched"], false, "{warmup}");
        assert_eq!(warmup["foregroundChanged"], false, "{warmup}");
    }
    desktop.wait_for_active(beta_fixture.title);
    assert_foreground(&apps, &bus, beta_fixture, alpha_fixture);

    let activation = driver.call("activate", json!({"appHandle": alpha_fixture.handle}));
    assert_eq!(activation["dispatched"], true, "{activation}");
    assert_eq!(activation["foregroundChanged"], true, "{activation}");
    assert_eq!(activation["windowId"], alpha_fixture.window_id.as_str());
    let rows = desktop.wait_for_active(alpha_fixture.title);
    assert_eq!(
        active_windows(&rows)[0].id,
        rows.iter()
            .find(|w| w.title == alpha_fixture.title)
            .unwrap()
            .id
    );
    assert_foreground(&apps, &bus, alpha_fixture, beta_fixture);

    let repeated = driver.call("activate", json!({"appHandle": alpha_fixture.handle}));
    assert_eq!(repeated["dispatched"], false, "{repeated}");
    assert_eq!(repeated["foregroundChanged"], false, "{repeated}");
    assert_eq!(repeated["windowId"], alpha_fixture.window_id.as_str());
    assert_foreground(&apps, &bus, alpha_fixture, beta_fixture);

    let switch = driver.call("activate", json!({"appHandle": beta_fixture.handle}));
    assert_eq!(switch["dispatched"], true, "{switch}");
    assert_eq!(switch["foregroundChanged"], true, "{switch}");
    assert_eq!(switch["windowId"], beta_fixture.window_id.as_str());
    desktop.wait_for_active(beta_fixture.title);
    assert_foreground(&apps, &bus, beta_fixture, alpha_fixture);

    drop(driver);
    if let Some(plugin) = env::var_os("DSH_CUA_TEST_PLUGIN") {
        desktop.exercise_plugin(Path::new(&plugin), alpha_pid);
    }
    // Even with its source temporarily unavailable, the preview must be a
    // managed window on the host, not a layer-shell object. Never use a real
    // display as the source. Pixel and resize checks live in ui_private.
    let mut preview = desktop.base_command(Path::new(env!("CARGO_BIN_EXE_dsh-cua-ui")));
    preview
        .env("WAYLAND_DISPLAY", &desktop.wayland_socket)
        .args(["preview", "wayland-missing"])
        .arg(&runtime)
        .args(["1280", "720"]);
    desktop.spawn("preview", preview);
    wait_until("managed preview on Umbriel", Duration::from_secs(6), || {
        desktop.ensure_running("preview");
        backend_windows().ok()?.into_iter().find(|row| {
            row.app_id.as_deref() == Some("dsh-cua-preview") && row.title.contains("1280×720")
        })
    });
    desktop.shutdown();
    assert!(
        !runtime.exists(),
        "private headless desktop left files behind"
    );
}

#[test]
#[ignore = "requires headless Umbriel, Zenity, dbus-daemon and at-spi2-core on PATH"]
fn private_headless_umbriel_refreshes_new_windows_on_an_existing_backend() {
    let mut desktop = PrivateDesktop::start();
    let mut backend = desktop::open(&checked).expect("private wlroots backend");
    let before = backend.windows(&checked).expect("initial window snapshot");
    assert!(before.iter().all(|window| window.title != ALPHA_TITLE));

    desktop.launch_zenity(
        "zenity-refresh",
        ALPHA_TITLE,
        "New window on existing backend",
    );
    let rows = wait_until(
        "new wlroots toplevel on an existing backend",
        Duration::from_secs(5),
        || {
            desktop.ensure_running("umbriel");
            desktop.ensure_running("zenity-refresh");
            let rows = backend.windows(&checked).ok()?;
            rows.iter()
                .any(|window| window.title == ALPHA_TITLE)
                .then_some(rows)
        },
    );
    let alpha = rows
        .iter()
        .find(|window| window.title == ALPHA_TITLE)
        .expect("new title in refreshed rows");
    assert!(alpha.id.starts_with("wlr:"));
    assert!(!alpha.app_id.as_deref().unwrap_or_default().is_empty());
    assert!(alpha.pid.is_none());
    desktop.shutdown();
}

#[test]
#[ignore = "requires headless Umbriel, Zenity, dbus-daemon and at-spi2-core on PATH"]
fn private_headless_umbriel_launches_a_current_desktop_visual_window() {
    const TITLE: &str = "DSH CUA Launch Fixture";
    let mut desktop = PrivateDesktop::start();
    let zenity = find_tool("zenity");
    let applications = desktop.runtime.join("data/applications");
    fs::create_dir_all(&applications).unwrap();
    fs::write(
        applications.join("dsh-cua-launch-fixture.desktop"),
        format!(
            "[Desktop Entry]\nType=Application\nName={TITLE}\nExec=\"{}\" --info --title=\"{TITLE}\" --text=\"Launched through cua\" --timeout=4\n",
            zenity.display()
        ),
    )
    .unwrap();

    let mut driver = Driver::start(&desktop);
    let payload = json!({
        "selector": "dsh-cua-launch-fixture",
        "mode": "current",
        "interaction": "visual",
    })
    .to_string();
    let selector: String = payload.bytes().map(|byte| format!("{byte:02x}")).collect();
    let pending = driver.call(
        "getApp",
        json!({"selector": format!("@linux-cua:getApp:1:{selector}")}),
    );
    assert_eq!(pending["running"], false, "{pending}");
    let handle = pending["appHandle"].as_str().expect("pending handle");

    let started = Instant::now();
    let launched = driver.call(
        "launchApp",
        json!({"appHandle": handle, "mode": "current", "interaction": "visual"}),
    );
    println!(
        "current visual launch returned in {:?}: {launched}",
        started.elapsed()
    );
    assert_eq!(launched["running"], true, "{launched}");
    assert_eq!(launched["appHandle"], handle, "{launched}");
    assert_eq!(launched["name"], TITLE, "{launched}");
    let windows = driver.call("listWindows", json!({"appHandle": handle}));
    assert!(
        windows.as_array().is_some_and(|rows| !rows.is_empty()),
        "launched visual handle has no observation surface: {windows}"
    );

    // Zenity owns this fixture and exits after --timeout; wait for the
    // compositor to drop it before tearing down the private desktop.
    wait_until("launch fixture to close", Duration::from_secs(8), || {
        desktop.ensure_running("umbriel");
        let rows = backend_windows().ok()?;
        rows.iter()
            .all(|window| window.title != TITLE)
            .then_some(())
    });
    desktop.shutdown();
}

fn status_3(status: &Value) -> Value {
    json!({
        "accessibility": status["accessibility"],
        "screenRecording": status["screenRecording"],
        "systemInput": status["systemInput"],
    })
}
