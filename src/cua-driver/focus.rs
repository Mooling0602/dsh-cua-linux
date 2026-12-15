//! Foreground activation and verification for system input on the host desktop.
use crate::{
    apps::Failure,
    capture::{self, Check, Placement, WindowFocus},
    launch::Registry,
    tree, visual,
    world::{Target, WorldId},
};
use serde_json::{json, Value};
use std::{
    thread,
    time::{Duration, Instant},
};

const ACCESS: Failure = ("APP_ACCESS_REQUIRED", "Select the application first");
const LOST: Failure = ("APP_ACCESS_REVOKED", "Select the application again");
const MISSING: Failure = ("WINDOW_NOT_FOUND", "Select one application window");
const FOCUS_UNAVAILABLE: Failure = (
    "UNSUPPORTED_OPERATION",
    "Cannot verify the foreground window; this requires an Umbriel session",
);
const FOCUS_FAILED: Failure = (
    "FOREGROUND_FAILED",
    "Could not bring the selected window to the foreground",
);
pub const NOT_FOCUSED: Failure = (
    "WINDOW_NOT_FOCUSED",
    "Target window is not in the foreground; call app.activate() before sending input",
);

fn observe(check: Check<'_>) -> Result<Option<WindowFocus>, Failure> {
    match capture::focused_window(check) {
        Ok(focus) => Ok(focus),
        Err(error @ ("NATIVE_CANCELLED" | "NATIVE_TIMEOUT", _)) => Err(error),
        Err(_) => Err(FOCUS_UNAVAILABLE),
    }
}

fn matches(focused: Option<&WindowFocus>, pid: u32, window: Option<&str>) -> bool {
    focused.is_some_and(|focused| {
        focused.pid == pid && window.is_none_or(|window| window == focused.id)
    })
}

/// Reject an operation before opening an input device if it cannot be
/// delivered to the selected application or window.
pub(crate) fn require_foreground(
    pid: u32,
    window: Option<&str>,
    check: Check<'_>,
) -> Result<(), Failure> {
    if matches(observe(check)?.as_ref(), pid, window) {
        Ok(())
    } else {
        Err(NOT_FOCUSED)
    }
}

fn action(dispatched: bool, changed: bool, window: Option<Value>) -> Value {
    let mut result = json!({"dispatched": dispatched, "foregroundChanged": changed});
    if let Some(window) = window {
        result["windowId"] = window;
    }
    result
}

fn largest<'a>(rows: impl Iterator<Item = &'a Placement>) -> Option<&'a Placement> {
    rows.filter(|row| row.verify().is_ok())
        .max_by_key(|row| u64::from(row.width) * u64::from(row.height))
}

fn wait_for(id: &str, check: Check<'_>) -> Result<(), Failure> {
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        check()?;
        if observe(check)?
            .as_ref()
            .is_some_and(|focused| focused.id == id)
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(FOCUS_FAILED);
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// Bring an application's selected window to the foreground on the Current
/// Desktop. Only succeeds after Umbriel reports that exact window as focused.
pub fn activate(worlds: &mut Registry, params: &Value, check: Check<'_>) -> Result<Value, Failure> {
    let handle = params["appHandle"].as_str().ok_or(ACCESS)?;
    let world = worlds.owner(handle).ok_or(ACCESS)?;
    if world.id() != WorldId::CurrentDesktop {
        return Err((
            "UNSUPPORTED_OPERATION",
            "Activation is available only on the Current Desktop",
        ));
    }
    let (bus, app) = world.resolve(handle).ok_or(ACCESS)?;
    let name = app.name.clone();
    let authorization = app.authorization.clone();
    let target = app.target.clone();
    match target {
        Target::Pending { .. } => Err(ACCESS),
        Target::Visual { .. } => {
            let pid = visual::verify(&target)?;
            let rows = capture::windows(check)?;
            if let Some(focused) = observe(check)?.filter(|focused| focused.pid == pid) {
                let window = rows.iter().find_map(|row| {
                    (row.pid == pid && row.id == focused.id).then(|| {
                        visual::contract(WorldId::CurrentDesktop, &authorization, &name, row)
                            ["windowId"]
                            .clone()
                    })
                });
                return Ok(action(false, false, window));
            }
            let placement = largest(rows.iter().filter(|row| row.pid == pid)).ok_or(MISSING)?;
            capture::focus_window(&placement.id, check)?;
            wait_for(&placement.id, check)?;
            let window =
                visual::contract(WorldId::CurrentDesktop, &authorization, &name, placement)
                    ["windowId"]
                    .clone();
            Ok(action(true, true, Some(window)))
        }
        Target::Atspi {
            peer,
            path: _,
            pid,
            executable,
        } => {
            let bus = bus.ok_or(LOST)?;
            if bus.identity(&peer) != Some((pid, executable)) {
                return Err(LOST);
            }
            let rows = tree::window_rows(bus, &peer, &name, check)?;
            let placements = capture::windows(check)?;
            if let Some(focused) = observe(check)?.filter(|focused| focused.pid == pid) {
                let window = rows.iter().find_map(|row| {
                    let placement = capture::placement_for(&placements, pid, row)?;
                    (placement.id == focused.id).then(|| row["windowId"].clone())
                });
                return Ok(action(false, false, window));
            }
            let (row, placement) = rows
                .iter()
                .filter(|row| row["isOnScreen"] == true)
                .filter_map(|row| {
                    capture::resolve(&placements, pid, row)
                        .ok()
                        .map(|placement| (row, placement))
                })
                .max_by_key(|(_, placement)| {
                    u64::from(placement.width) * u64::from(placement.height)
                })
                .ok_or(MISSING)?;
            capture::focus_window(&placement.id, check)?;
            wait_for(&placement.id, check)?;
            Ok(action(true, true, Some(row["windowId"].clone())))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        env, fs,
        os::unix::{fs::PermissionsExt, net::UnixListener},
        path::PathBuf,
    };
    const WORK: &str = "0123456789abcdef0123456789abcdef";

    struct Env {
        saved: Vec<(&'static str, Option<std::ffi::OsString>)>,
    }
    impl Env {
        fn new() -> Self {
            let keys = [
                "PATH",
                "WAYLAND_DISPLAY",
                "XDG_RUNTIME_DIR",
                "UMBRIEL_SOCKET",
                "UMBRIEL_TEST_LOG",
                "UMBRIEL_TEST_FOCUS",
                "UMBRIEL_TEST_WINDOWS",
            ];
            Self {
                saved: keys
                    .into_iter()
                    .map(|key| (key, env::var_os(key)))
                    .collect(),
            }
        }
    }
    impl Drop for Env {
        fn drop(&mut self) {
            for (key, value) in &self.saved {
                match value {
                    Some(value) => env::set_var(key, value),
                    None => env::remove_var(key),
                }
            }
        }
    }

    struct Fixture {
        _env: Env,
        dir: PathBuf,
        log: PathBuf,
        focus: PathBuf,
        _listener: UnixListener,
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn fixture(pid: u32, active: &str) -> Fixture {
        let dir = env::temp_dir().join(format!(
            "dsh-cua-focus-{}-{}",
            std::process::id(),
            crate::world::nonce().unwrap()
        ));
        let bin = dir.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let socket = dir.join("umbriel-wayland-9.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let log = dir.join("calls");
        let focus = dir.join("focus.json");
        let windows = dir.join("windows.json");
        fs::write(&log, b"").unwrap();
        fs::write(&focus, active).unwrap();
        fs::write(
            &windows,
            format!(
                r#"[{{"id":"{WORK}","pid":{pid},"title":"Editor","w":843,"h":914,"x":857,"y":40,"visible":true,"xwayland":false}}]"#
            ),
        )
        .unwrap();
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$UMBRIEL_TEST_LOG\"\ncase \"$1\" in\nfocused-window) cat \"$UMBRIEL_TEST_FOCUS\" ;;\nwindows) cat \"$UMBRIEL_TEST_WINDOWS\" ;;\nmsg)\n  if [ \"$2\" = window-focus ]; then printf '%s\\n' '{{\"id\":\"{WORK}\",\"pid\":{pid},\"focused\":true}}' > \"$UMBRIEL_TEST_FOCUS\"; fi\n  printf '[]\\n' ;;\n*) exit 2 ;;\nesac\n"
        );
        let program = bin.join("umbriel");
        fs::write(&program, script).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let env = Env::new();
        let mut path = bin.into_os_string();
        path.push(":");
        path.push(env::var_os("PATH").unwrap_or_default());
        env::set_var("PATH", path);
        env::set_var("WAYLAND_DISPLAY", "wayland-9");
        env::set_var("XDG_RUNTIME_DIR", &dir);
        env::set_var("UMBRIEL_SOCKET", &socket);
        env::set_var("UMBRIEL_TEST_LOG", &log);
        env::set_var("UMBRIEL_TEST_FOCUS", &focus);
        env::set_var("UMBRIEL_TEST_WINDOWS", &windows);
        Fixture {
            _env: env,
            dir,
            log,
            focus,
            _listener: listener,
        }
    }

    fn visual_world(pid: u32, exe: &str) -> (Registry, String) {
        let (start_ticks, _) = visual::process(pid).unwrap();
        let mut worlds = Registry::default();
        let handle = worlds
            .current
            .select(
                Target::Visual {
                    pid,
                    start_ticks,
                    executable: exe.into(),
                    app: "test".into(),
                },
                "Editor".into(),
                "authorized",
            )
            .unwrap();
        (worlds, handle)
    }

    #[test]
    fn foreground_match_checks_pid_and_optional_window() {
        let focus = WindowFocus {
            id: WORK.into(),
            pid: 7,
        };
        assert!(matches(Some(&focus), 7, None));
        assert!(matches(Some(&focus), 7, Some(WORK)));
        assert!(!matches(Some(&focus), 7, Some("other")));
        assert!(!matches(Some(&focus), 8, None));
        assert!(!matches(None, 7, None));
    }

    #[test]
    fn activation_uses_umbriel_and_rejects_unfocused_system_input() {
        let _guard = crate::ui::ENV_LOCK.lock().unwrap();
        let pid = std::process::id();
        let exe = visual::process(pid).unwrap().1;
        let fixture = fixture(
            pid,
            &format!(r#"{{"id":"other","pid":{},"focused":true}}"#, pid + 1),
        );
        let (mut worlds, handle) = visual_world(pid, &exe);
        let authorization = worlds
            .current
            .resolve(&handle)
            .unwrap()
            .1
            .authorization
            .clone();
        let check = || Ok(());

        let mut current = None;
        let input = json!({"appHandle":handle,"text":"unfocused","useSystemInput":true});
        assert_eq!(
            crate::input::route(&mut worlds, None, &mut current, "typeText", &input, &check),
            Err(NOT_FOCUSED)
        );
        assert!(
            current.is_none(),
            "focus rejection must precede device open"
        );

        let result = activate(&mut worlds, &json!({"appHandle":handle}), &check);
        let diagnostics = || {
            (
                result.clone(),
                fs::read_to_string(&fixture.log).unwrap_or_default(),
                fs::read_to_string(&fixture.focus).unwrap_or_default(),
            )
        };
        let (result, calls, focus) = diagnostics();
        assert!(
            result.is_ok(),
            "result={result:?} calls={calls:?} focus={focus:?}"
        );
        let result = result.unwrap();
        let placement = Placement {
            id: WORK.into(),
            pid,
            title: "Editor".into(),
            app: "test".into(),
            x: 857,
            y: 40,
            width: 843,
            height: 914,
            visible: true,
            native: true,
        };
        let expected = visual::contract(
            WorldId::CurrentDesktop,
            &authorization,
            "Editor",
            &placement,
        )["windowId"]
            .clone();
        assert_eq!(
            result,
            json!({"dispatched":true,"foregroundChanged":true,"windowId":expected})
        );
        let calls = fs::read_to_string(&fixture.log).unwrap();
        assert!(calls
            .lines()
            .any(|line| line == format!("msg window-focus {WORK}")));
        assert!(require_foreground(pid, Some(WORK), &check).is_ok());
        assert_eq!(
            require_foreground(pid, Some("other"), &check),
            Err(NOT_FOCUSED)
        );

        fs::write(
            &fixture.focus,
            format!(r#"{{"id":"{WORK}","pid":{pid},"focused":true}}"#),
        )
        .unwrap();
        fs::write(&fixture.log, b"").unwrap();
        let result = activate(&mut worlds, &json!({"appHandle":handle}), &check).unwrap();
        assert_eq!(
            result,
            json!({"dispatched":false,"foregroundChanged":false,"windowId":expected})
        );
        assert!(!fs::read_to_string(&fixture.log)
            .unwrap()
            .lines()
            .any(|line| line.starts_with("msg ")));
    }
}
