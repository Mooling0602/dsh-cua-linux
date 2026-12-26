//! Isolated prototype for an Umbriel-specific adapter. The default test is
//! ignored because it starts a private headless compositor. It never connects
//! to the user's display server, IPC socket, D-Bus, or input devices.
#[path = "fixtures/private_seat.rs"]
mod private_seat;
#[path = "fixtures/umbriel_adapter.rs"]
mod umbriel_adapter;
#[path = "fixtures/umbriel_ipc.rs"]
mod umbriel_ipc;
#[path = "fixtures/umbriel_probe.rs"]
mod umbriel_probe;

#[test]
#[ignore]
fn fixture_probe_client() {
    if std::env::var_os("DSH_UMBRIEL_PROBE_TITLE").is_none() {
        panic!("fixture_probe_client is spawned only by the private adapter test");
    }
    umbriel_probe::run_probe().unwrap();
}

mod private_test {
    use super::umbriel_adapter::{Adapter, AdapterError, Geometry, SystemInputApproval, TIMEOUT};
    use super::umbriel_ipc::{
        ipc_focus_window, ipc_outputs, ipc_windows, CapturedImage, IpcWindow,
    };
    use serde_json::Value;
    use std::{
        env,
        ffi::OsString,
        fs::{self, File},
        os::unix::{
            fs::{DirBuilderExt, FileTypeExt},
            net::UnixStream,
            process::CommandExt,
        },
        path::{Path, PathBuf},
        process::{Child, Command, Stdio},
        thread,
        time::{Duration, Instant},
    };

    const ALPHA: &str = "DSH IPC Probe Alpha";
    const BETA: &str = "DSH IPC Probe Beta";
    const GAMMA: &str = "DSH IPC Probe Gamma";
    const APP_ID: &str = "dev.dsh.umbriel-ipc-probe";
    const RUNTIME_PREFIX: &str = "dsh-cua-umbriel-ipc-";
    type IpcWindowRow = (u32, String, i32, i32, i32, i32);

    struct EnvValueGuard {
        key: &'static str,
        previous: Option<OsString>,
    }

    impl EnvValueGuard {
        fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
            let previous = env::var_os(key);
            env::set_var(key, value);
            Self { key, previous }
        }
    }

    impl Drop for EnvValueGuard {
        fn drop(&mut self) {
            match &self.previous {
                Some(value) => env::set_var(self.key, value),
                None => env::remove_var(self.key),
            }
        }
    }

    struct ChildRecord {
        name: String,
        child: Child,
    }

    struct Probe {
        pid: u32,
        title: &'static str,
        log: PathBuf,
    }

    struct PrivateUmbriel {
        runtime: PathBuf,
        socket: PathBuf,
        ipc: PathBuf,
        current_exe: PathBuf,
        children: Vec<ChildRecord>,
        probes: Vec<Probe>,
    }

    impl PrivateUmbriel {
        fn start() -> Self {
            let current_exe = env::current_exe().expect("current integration test binary");
            let umbriel = find_tool("umbriel");
            let dbus = find_tool("dbus-daemon");
            let xkbcli = find_tool("xkbcli");
            let _xkb = EnvValueGuard::set("DSH_CUA_XKBCLI", &xkbcli);
            let runtime = PathBuf::from(format!(
                "/tmp/{RUNTIME_PREFIX}{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .expect("clock")
                    .as_nanos()
            ));
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&runtime)
                .expect("create isolated runtime");
            for directory in ["home", "config", "cache", "data", "logs"] {
                fs::create_dir(runtime.join(directory)).expect("runtime subdirectory");
            }
            let mut desktop = Self {
                runtime,
                socket: PathBuf::new(),
                ipc: PathBuf::new(),
                current_exe,
                children: vec![],
                probes: vec![],
            };
            let bus_config = desktop.runtime.join("bus.conf");
            fs::write(
                &bus_config,
                format!(
                    "<busconfig><type>session</type><listen>unix:path={}/session</listen>\
                     <auth>EXTERNAL</auth><policy context=\"default\"><allow user=\"*\"/>\
                     <allow send_destination=\"*\"/><allow receive_sender=\"*\"/>\
                     <allow own=\"*\"/></policy></busconfig>",
                    desktop.runtime.display()
                ),
            )
            .expect("write private bus config");
            let mut bus = desktop.base_command(&dbus);
            bus.arg("--nofork")
                .arg(format!("--config-file={}", bus_config.display()));
            desktop.spawn("dbus-daemon", &mut bus);
            wait_until("private D-Bus socket", Duration::from_secs(5), || {
                UnixStream::connect(desktop.runtime.join("session"))
                    .ok()
                    .map(drop)
            });
            let config = desktop.runtime.join("umbriel.toml");
            fs::write(
                &config,
                "[general]\nxwayland = false\nautostart = []\nshow_cheatsheet = false\n",
            )
            .expect("write private Umbriel config");
            let mut compositor = desktop.base_command(&umbriel);
            compositor
                .arg("-c")
                .arg(&config)
                .env("WLR_BACKENDS", "headless")
                .env("WLR_HEADLESS_OUTPUTS", "1")
                .env("WLR_LIBINPUT_NO_DEVICES", "1")
                .env("WLR_RENDERER_ALLOW_SOFTWARE", "1")
                .env("LIBGL_ALWAYS_SOFTWARE", "1");
            desktop.spawn("umbriel", &mut compositor);
            let socket = wait_until(
                "private headless Wayland socket",
                Duration::from_secs(15),
                || {
                    desktop.ensure_alive();
                    fs::read_dir(&desktop.runtime)
                        .ok()?
                        .flatten()
                        .find(|entry| {
                            entry.file_name().to_string_lossy().starts_with("wayland-")
                                && entry.file_type().is_ok_and(|kind| kind.is_socket())
                        })
                        .map(|entry| entry.path())
                },
            );
            let socket_name = socket
                .file_name()
                .expect("Wayland socket has a file name")
                .to_string_lossy();
            let ipc = desktop.runtime.join(format!("umbriel-{socket_name}.sock"));
            desktop.socket = socket;
            desktop.ipc = ipc;
            wait_until("private Umbriel IPC", Duration::from_secs(8), || {
                desktop.ensure_alive();
                ipc_outputs(&desktop.ipc, TIMEOUT).is_ok().then_some(())
            });
            let outputs = ipc_outputs(&desktop.ipc, TIMEOUT).expect("private output geometry");
            eprintln!(
                "private Umbriel ready: runtime={} socket={} ipc={} outputs={outputs:?}",
                desktop.runtime.display(),
                desktop.socket.display(),
                desktop.ipc.display(),
            );
            desktop
        }

        fn base_command(&self, program: &Path) -> Command {
            let mut command = Command::new(program);
            command
                .env_clear()
                .env("PATH", env::var_os("PATH").unwrap_or_default())
                .env("HOME", self.runtime.join("home"))
                .env("XDG_RUNTIME_DIR", &self.runtime)
                .env("XDG_CONFIG_HOME", self.runtime.join("config"))
                .env("XDG_CACHE_HOME", self.runtime.join("cache"))
                .env("XDG_DATA_HOME", self.runtime.join("data"))
                .env(
                    "DBUS_SESSION_BUS_ADDRESS",
                    format!("unix:path={}/session", self.runtime.display()),
                )
                .env("XDG_SESSION_TYPE", "wayland")
                .env("XDG_CURRENT_DESKTOP", "umbriel")
                .env("XDG_SESSION_DESKTOP", "umbriel")
                .env("LANG", "C.UTF-8")
                .stdin(Stdio::null());
            command
        }

        fn spawn(&mut self, name: &str, command: &mut Command) -> u32 {
            let log_path = self.runtime.join("logs").join(format!("{name}.log"));
            let stdout = File::create(&log_path).expect("create child stdout log");
            let stderr = stdout.try_clone().expect("clone child log handle");
            command
                .stdout(Stdio::from(stdout))
                .stderr(Stdio::from(stderr))
                .process_group(0);
            let child = command
                .spawn()
                .unwrap_or_else(|error| panic!("cannot spawn private {name}: {error}"));
            let pid = child.id();
            self.children.push(ChildRecord {
                name: name.to_owned(),
                child,
            });
            pid
        }

        fn ensure_alive(&mut self) {
            let mut exited = None;
            for record in &mut self.children {
                match record.child.try_wait() {
                    Ok(Some(status)) => {
                        exited = Some((record.name.clone(), status));
                        break;
                    }
                    Ok(None) => {}
                    Err(error) => panic!("could not observe private {}: {error}", record.name),
                }
            }
            if let Some((name, status)) = exited {
                panic!(
                    "private {name} exited early: {status}\n{}",
                    self.diagnostics()
                );
            }
        }

        fn launch_probe(&mut self, suffix: &str, title: &'static str) {
            let log = self.runtime.join(format!("events-{suffix}.jsonl"));
            let mut command = self.base_command(&self.current_exe);
            command
                .env("WAYLAND_DISPLAY", &self.socket)
                .env("DSH_UMBRIEL_PROBE_TITLE", title)
                .env("DSH_UMBRIEL_PROBE_APP_ID", APP_ID)
                .env("DSH_UMBRIEL_PROBE_LOG", &log)
                .args([
                    "--exact",
                    "fixture_probe_client",
                    "--ignored",
                    "--nocapture",
                    "--test-threads=1",
                ]);
            let pid = self.spawn(&format!("probe-{suffix}"), &mut command);
            self.probes.push(Probe { pid, title, log });
        }

        fn windows(&self) -> Vec<IpcWindow> {
            wait_until("IPC windows", Duration::from_secs(3), || {
                ipc_windows(&self.ipc, TIMEOUT).ok()
            })
        }

        fn focus(&mut self, title: &'static str, pid: u32) {
            let identifier = self
                .windows()
                .into_iter()
                .find(|row| row.title == title && row.pid == Some(pid))
                .expect("probe window to focus")
                .identifier;
            ipc_focus_window(&self.ipc, &identifier, TIMEOUT).expect("private window-focus");
            wait_until("private fixture focus", Duration::from_secs(3), || {
                self.ensure_alive();
                let rows = ipc_windows(&self.ipc, TIMEOUT).ok()?;
                rows.iter()
                    .find(|row| row.identifier == identifier)
                    .filter(|row| row.pid == Some(pid) && row.active && row.focused)
                    .map(drop)
            });
        }

        fn wait_for_settled_geometry(&mut self) -> Vec<IpcWindow> {
            wait_until(
                "probe windows in private Umbriel",
                Duration::from_secs(10),
                || {
                    self.ensure_alive();
                    let rows = ipc_windows(&self.ipc, TIMEOUT).ok()?;
                    self.probes
                        .iter()
                        .all(|probe| {
                            rows.iter().any(|row| {
                                row.title == probe.title
                                    && row.pid == Some(probe.pid)
                                    && row.app_id == APP_ID
                                    && row.width > 0
                                    && row.height > 0
                            })
                        })
                        .then_some(rows)
                },
            );
            let mut last: Option<Vec<IpcWindowRow>> = None;
            let mut since = Instant::now();
            loop {
                self.ensure_alive();
                let rows = ipc_windows(&self.ipc, TIMEOUT).expect("stable IPC query");
                let geometry: Vec<_> = self
                    .probes
                    .iter()
                    .map(|probe| {
                        let row = window(&rows, probe);
                        (
                            probe.pid,
                            row.identifier.clone(),
                            row.x,
                            row.y,
                            row.width,
                            row.height,
                        )
                    })
                    .collect();
                if last.as_ref() != Some(&geometry) {
                    last = Some(geometry);
                    since = Instant::now();
                } else if since.elapsed() >= Duration::from_millis(250) {
                    return rows;
                }
                thread::sleep(Duration::from_millis(20));
            }
        }

        fn events(&self, probe_index: usize) -> Vec<Value> {
            let probe = &self.probes[probe_index];
            let bytes = fs::read(&probe.log).unwrap_or_default();
            String::from_utf8_lossy(&bytes)
                .lines()
                .filter(|line| !line.is_empty())
                .map(|line| serde_json::from_str(line).expect("probe event JSON"))
                .collect()
        }

        fn diagnostics(&self) -> String {
            let mut output = String::new();
            for path in fs::read_dir(self.runtime.join("logs"))
                .into_iter()
                .flatten()
                .flatten()
            {
                output.push_str(&format!(
                    "\n--- {} ---\n{}",
                    path.path().display(),
                    String::from_utf8_lossy(&fs::read(path.path()).unwrap_or_default())
                ));
            }
            for index in 0..self.probes.len() {
                output.push_str(&format!(
                    "\n--- probe {index} events ---\n{:?}\n",
                    self.events(index)
                ));
            }
            output
        }
    }

    impl Drop for PrivateUmbriel {
        fn drop(&mut self) {
            let panicking = thread::panicking();
            if panicking {
                eprintln!("{}", self.diagnostics());
            }
            for record in &self.children {
                let pgid = record.child.id() as i32;
                // SAFETY: process_group(0) made this child its process-group leader.
                unsafe {
                    libc::kill(-pgid, libc::SIGTERM);
                }
            }
            let deadline = Instant::now() + Duration::from_millis(700);
            while Instant::now() < deadline {
                let mut pending = false;
                for record in &mut self.children {
                    match record.child.try_wait() {
                        Ok(Some(_)) => {}
                        Ok(None) => pending = true,
                        Err(_) => {}
                    }
                }
                if !pending {
                    break;
                }
                thread::sleep(Duration::from_millis(15));
            }
            for record in &mut self.children {
                if record.child.try_wait().ok().flatten().is_none() {
                    let pgid = record.child.id() as i32;
                    // SAFETY: leader is not reaped and still names its process group.
                    unsafe {
                        libc::kill(-pgid, libc::SIGKILL);
                    }
                    let _ = record.child.wait();
                }
            }
            let clean = self.runtime.parent() == Some(Path::new("/tmp"))
                && self
                    .runtime
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with(RUNTIME_PREFIX));
            if clean {
                let _ = fs::remove_dir_all(&self.runtime);
            }
        }
    }

    fn find_tool(name: &str) -> PathBuf {
        env::split_paths(&env::var_os("PATH").unwrap_or_default())
            .map(|directory| directory.join(name))
            .find(|candidate| candidate.is_file())
            .unwrap_or_else(|| panic!("{name} must be on PATH for the private IPC prototype"))
    }

    fn wait_until<T>(what: &str, timeout: Duration, mut probe: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(value) = probe() {
                return value;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn wait_for_events(
        desktop: &mut PrivateUmbriel,
        probe_index: usize,
        count: usize,
    ) -> Vec<Value> {
        wait_until("probe pointer events", Duration::from_secs(5), || {
            desktop.ensure_alive();
            let events = desktop.events(probe_index);
            (events.len() >= count).then_some(events)
        })
    }

    fn assert_no_new_events(desktop: &PrivateUmbriel) {
        let before: Vec<_> = (0..desktop.probes.len())
            .map(|index| desktop.events(index).len())
            .collect();
        thread::sleep(Duration::from_millis(150));
        for (index, before) in before.iter().enumerate() {
            assert_eq!(
                desktop.events(index).len(),
                *before,
                "unexpected event on probe {index}"
            );
        }
    }

    fn rgba(image: &CapturedImage, x: u32, y: u32) -> [u8; 4] {
        assert!(
            x < image.width && y < image.height,
            "pixel is outside capture"
        );
        let offset = ((y * image.width + x) * 4) as usize;
        image.pixels[offset..offset + 4]
            .try_into()
            .expect("four RGBA bytes")
    }

    fn verify_pattern(image: &CapturedImage) {
        let (w, h) = (image.width, image.height);
        assert!(
            w > 64 && h > 64,
            "probe capture unexpectedly small: {w}x{h}"
        );
        assert_eq!(rgba(image, 0, 0), [255, 0, 0, 255], "top-left red");
        assert_eq!(rgba(image, w - 1, 0), [0, 255, 0, 255], "top-right green");
        assert_eq!(rgba(image, 0, h - 1), [0, 0, 255, 255], "bottom-left blue");
        assert_eq!(
            rgba(image, w - 1, h - 1),
            [255, 255, 255, 255],
            "bottom-right white"
        );
        assert_eq!(
            rgba(image, w / 2, h / 2),
            [0x20, 0x20, 0x20, 255],
            "background"
        );
    }

    fn save_evidence(name: &str, image: &CapturedImage) -> PathBuf {
        let directory =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/umbriel-ipc-evidence");
        fs::create_dir_all(&directory).expect("evidence directory");
        let path = directory.join(format!("{name}.png"));
        image.rgba().save(&path).expect("save capture evidence");
        path
    }

    fn window<'a>(rows: &'a [IpcWindow], probe: &Probe) -> &'a IpcWindow {
        rows.iter()
            .find(|row| row.title == probe.title && row.pid == Some(probe.pid))
            .expect("probe IPC window")
    }

    fn geometry(window: &IpcWindow) -> Geometry {
        Geometry {
            x: window.x,
            y: window.y,
            width: window.width as u32,
            height: window.height as u32,
        }
    }

    fn assert_click_event(
        event: &Value,
        probe: &Probe,
        width: u32,
        height: u32,
        local_x: u32,
        local_y: u32,
    ) {
        assert_eq!(
            event["pid"], probe.pid,
            "click delivered to another process"
        );
        assert_eq!(event["kind"], "button");
        assert_eq!(event["button"], 272, "left button");
        assert_eq!(event["surface_x"], f64::from(local_x), "surface x mismatch");
        assert_eq!(event["surface_y"], f64::from(local_y), "surface y mismatch");
        assert_eq!(event["width"], width);
        assert_eq!(event["height"], height);
    }

    pub(super) fn private_umbriel_ipc_capture_coordinates_and_consent() {
        let mut desktop = PrivateUmbriel::start();
        desktop.launch_probe("alpha", ALPHA);
        desktop.launch_probe("beta", BETA);
        let rows = desktop.wait_for_settled_geometry();
        for row in &rows {
            eprintln!(
                "IPC window: title={:?} app_id={:?} pid={:?} id={:?} geometry={},{} {}x{} active={} focused={}",
                row.title, row.app_id, row.pid, row.identifier, row.x, row.y, row.width, row.height, row.active, row.focused
            );
        }
        let alpha_pid = desktop.probes[0].pid;
        let beta_pid = desktop.probes[1].pid;
        let alpha = window(&rows, &desktop.probes[0]).clone();
        let beta = window(&rows, &desktop.probes[1]).clone();
        assert_ne!(
            alpha.identifier, beta.identifier,
            "toplevel identifiers collide"
        );
        assert_ne!(geometry(&alpha), geometry(&beta), "tiled windows overlap");

        let mut adapter = Adapter::new(&desktop.socket, &desktop.ipc).expect("adapter layout");
        assert_eq!(
            adapter.capture(999, &alpha.identifier).unwrap_err(),
            AdapterError::InvalidGrant
        );
        let alpha_grant = adapter.grant(alpha_pid).expect("alpha grant");
        let beta_grant = adapter.grant(beta_pid).expect("beta grant");
        let alpha_proof = adapter
            .capture(alpha_grant, &alpha.identifier)
            .expect("capture granted alpha");
        assert_eq!(
            adapter.capture(alpha_grant, &beta.identifier).unwrap_err(),
            AdapterError::TargetNotOwned
        );
        let beta_proof = adapter
            .capture(beta_grant, &beta.identifier)
            .expect("capture granted beta");
        eprintln!(
            "capture evidence: alpha {}x{} at {}; beta {}x{} at {}",
            alpha_proof.image.width,
            alpha_proof.image.height,
            save_evidence("alpha-before", &alpha_proof.image).display(),
            beta_proof.image.width,
            beta_proof.image.height,
            save_evidence("beta-before", &beta_proof.image).display(),
        );
        verify_pattern(&alpha_proof.image);
        verify_pattern(&beta_proof.image);
        assert!(
            alpha_proof.image.presentation_time_ns > 0 && beta_proof.image.presentation_time_ns > 0,
            "capture must report a presentation time"
        );
        eprintln!(
            "capture timestamps: alpha={}ns beta={}ns",
            alpha_proof.image.presentation_time_ns, beta_proof.image.presentation_time_ns
        );
        assert!(desktop.events(0).is_empty() && desktop.events(1).is_empty());

        let alpha_x = alpha_proof.geometry.width / 3;
        let alpha_y = alpha_proof.geometry.height / 2;
        assert_eq!(
            adapter
                .click(&alpha_proof, alpha_x, alpha_y, SystemInputApproval::Denied)
                .unwrap_err(),
            AdapterError::InputNotApproved
        );
        assert_eq!(
            adapter.seat_connections(),
            0,
            "denial opened a virtual input device"
        );
        assert_no_new_events(&desktop);

        desktop.focus(ALPHA, alpha_pid);
        let dispatched = adapter
            .click(
                &alpha_proof,
                alpha_x,
                alpha_y,
                SystemInputApproval::ApprovedOnce,
            )
            .expect("approved alpha click");
        assert_eq!(dispatched.local_x, alpha_x);
        assert_eq!(dispatched.local_y, alpha_y);
        assert_eq!(
            dispatched.absolute_x,
            alpha_proof.geometry.x + alpha_x as i32
        );
        assert_eq!(
            dispatched.absolute_y,
            alpha_proof.geometry.y + alpha_y as i32
        );
        assert_eq!(adapter.seat_connections(), 1);
        let events = wait_for_events(&mut desktop, 0, 1);
        assert_eq!(events.len(), 1);
        assert_click_event(
            events.last().unwrap(),
            &desktop.probes[0],
            alpha.width as u32,
            alpha.height as u32,
            alpha_x,
            alpha_y,
        );
        assert!(desktop.events(1).is_empty());

        let after_alpha = adapter
            .capture(alpha_grant, &alpha.identifier)
            .expect("capture alpha after click");
        assert_eq!(
            rgba(&after_alpha.image, alpha_x, alpha_y),
            [255, 0, 255, 255]
        );
        eprintln!(
            "alpha click delivered {} and marked {}",
            events.last().unwrap(),
            save_evidence("alpha-after-click", &after_alpha.image).display()
        );

        // A fresh successful call requires a fresh approval; reusing only the
        // old proof is insufficient once denied.
        assert_eq!(
            adapter
                .click(&alpha_proof, alpha_x, alpha_y, SystemInputApproval::Denied)
                .unwrap_err(),
            AdapterError::InputNotApproved
        );
        assert_eq!(adapter.seat_connections(), 1);
        assert_no_new_events(&desktop);

        desktop.focus(BETA, beta_pid);
        let beta_x = beta_proof.geometry.width / 2;
        let beta_y = beta_proof.geometry.height / 3;
        let dispatched = adapter
            .click(
                &beta_proof,
                beta_x,
                beta_y,
                SystemInputApproval::ApprovedOnce,
            )
            .expect("approved beta click");
        assert_eq!(dispatched.absolute_x, beta_proof.geometry.x + beta_x as i32);
        assert_eq!(dispatched.absolute_y, beta_proof.geometry.y + beta_y as i32);
        assert_eq!(adapter.seat_connections(), 2);
        let events = wait_for_events(&mut desktop, 1, 1);
        assert_eq!(events.len(), 1);
        assert_click_event(
            events.last().unwrap(),
            &desktop.probes[1],
            beta.width as u32,
            beta.height as u32,
            beta_x,
            beta_y,
        );
        assert_eq!(desktop.events(0).len(), 1);
        let after_beta = adapter
            .capture(beta_grant, &beta.identifier)
            .expect("capture beta after click");
        assert_eq!(rgba(&after_beta.image, beta_x, beta_y), [255, 0, 255, 255]);
        eprintln!(
            "beta click delivered {} and marked {}",
            events.last().unwrap(),
            save_evidence("beta-after-click", &after_beta.image).display()
        );

        // Revocation takes effect for both capture and input and does not
        // revoke the other app's still-live grant.
        assert!(adapter.revoke(alpha_grant));
        assert!(!adapter.revoke(alpha_grant));
        assert_eq!(
            adapter.capture(alpha_grant, &alpha.identifier).unwrap_err(),
            AdapterError::InvalidGrant
        );
        assert_eq!(
            adapter
                .click(
                    &alpha_proof,
                    alpha_x,
                    alpha_y,
                    SystemInputApproval::ApprovedOnce
                )
                .unwrap_err(),
            AdapterError::InvalidGrant
        );
        assert_eq!(adapter.seat_connections(), 2);
        assert_no_new_events(&desktop);
        assert_eq!(
            adapter
                .capture(beta_grant, &beta.identifier)
                .expect("beta remains granted")
                .image
                .width,
            beta_proof.image.width
        );

        // Re-tile by adding a third window; old capture geometry must not be
        // used for a click even with a new one-shot approval.
        desktop.launch_probe("gamma", GAMMA);
        let rows = desktop.wait_for_settled_geometry();
        let beta_index = 1;
        let moved = geometry(window(&rows, &desktop.probes[beta_index]));
        assert_ne!(
            moved, beta_proof.geometry,
            "third window did not re-tile beta"
        );
        eprintln!(
            "retile evidence: beta old={:?} new={moved:?}",
            beta_proof.geometry
        );
        desktop.focus(BETA, beta_pid);
        assert_eq!(
            adapter
                .click(
                    &beta_proof,
                    beta_x,
                    beta_y,
                    SystemInputApproval::ApprovedOnce
                )
                .unwrap_err(),
            AdapterError::CoordinatesStale
        );
        assert_eq!(adapter.seat_connections(), 2);
        assert_no_new_events(&desktop);

        let fresh_beta_proof = adapter
            .capture(beta_grant, &beta.identifier)
            .expect("fresh beta capture after resize");
        assert_eq!(fresh_beta_proof.geometry, moved);
        verify_pattern(&fresh_beta_proof.image);
        let fresh_x = fresh_beta_proof.geometry.width / 2;
        let fresh_y = fresh_beta_proof.geometry.height / 2;
        let dispatched = adapter
            .click(
                &fresh_beta_proof,
                fresh_x,
                fresh_y,
                SystemInputApproval::ApprovedOnce,
            )
            .expect("approved click after fresh capture");
        assert_eq!(dispatched.absolute_x, moved.x + fresh_x as i32);
        assert_eq!(dispatched.absolute_y, moved.y + fresh_y as i32);
        assert_eq!(adapter.seat_connections(), 3);
        let events = wait_for_events(&mut desktop, 1, 2);
        assert_click_event(
            events.last().unwrap(),
            &desktop.probes[1],
            fresh_beta_proof.geometry.width,
            fresh_beta_proof.geometry.height,
            fresh_x,
            fresh_y,
        );
        assert_eq!(desktop.events(0).len(), 1);
        assert_eq!(desktop.events(2).len(), 0);
        let after_resize = adapter
            .capture(beta_grant, &beta.identifier)
            .expect("capture beta after resize click");
        assert_eq!(
            rgba(&after_resize.image, fresh_x, fresh_y),
            [255, 0, 255, 255]
        );
        eprintln!(
            "post-resize click {} marked {}",
            events.last().unwrap(),
            save_evidence("beta-after-resize-click", &after_resize.image).display()
        );
    }
}

#[test]
#[ignore]
fn private_umbriel_ipc_capture_coordinates_and_consent() {
    private_test::private_umbriel_ipc_capture_coordinates_and_consent();
}
