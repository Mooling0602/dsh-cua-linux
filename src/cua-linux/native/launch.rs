//! Only `launchApp` may cross the pending -> running boundary.
use crate::{
    apps::{self, Failure},
    atspi::{self, Bus, Running},
    capture::{Check, Frame},
    desktop::{self, Window},
    session::{Session, VirtualScreen},
    tree::Snapshot,
    visual::{self, Source},
    world::{Interaction, Target, WorldId, Worlds},
};
use serde_json::Value;
use std::{
    collections::HashSet,
    os::unix::process::CommandExt,
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
pub type Registry = Worlds<Bus, Snapshot, Frame>;
pub const LAUNCH_DEADLINE: Duration = Duration::from_secs(25);
const ACCESS: Failure = ("APP_ACCESS_REQUIRED", "Select the application first");
const MISSING: Failure = (
    "APP_NOT_FOUND",
    "Cannot verify the approved application launch",
);
const AMBIGUOUS: Failure = (
    "AMBIGUOUS_APP",
    "Multiple applications appeared in the launch group",
);
const LAUNCH_FAILED: Failure = (
    "APP_LAUNCH_FAILED",
    "The approved application could not be started on the Current Desktop",
);
const LAUNCH_TIMEOUT: Failure = (
    "APP_LAUNCH_TIMEOUT",
    "The launched application did not expose the requested interaction in time; do not retry without asking",
);
const LAUNCH_UNSUPPORTED: Failure = (
    "UNSUPPORTED_OPERATION",
    "Current Desktop AT-SPI is unavailable; enable accessibility or choose the visual interaction with the user",
);

fn group(pid: u32) -> Option<u32> {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()?
        .rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(2)?
        .parse()
        .ok()
}

fn group_exists(leader: u32) -> bool {
    let Ok(pid) = i32::try_from(leader) else {
        return false;
    };
    if pid <= 1 {
        return false;
    }
    // SAFETY: signal 0 performs only a process-group existence check.
    let result = unsafe { libc::kill(-pid, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

fn signal_group(leader: u32, signal: i32) -> bool {
    let Ok(pid) = i32::try_from(leader) else {
        return false;
    };
    if pid <= 1 {
        return false;
    }
    // SAFETY: the child was started with setsid, so its new process group is
    // identified by its own PID and contains only descendants of this launch.
    unsafe { libc::kill(-pid, signal) == 0 }
}

fn terminate_group(leader: u32, child: &mut Child) {
    let _ = child.try_wait();
    signal_group(leader, libc::SIGTERM);
    let start = Instant::now();
    while group_exists(leader) && start.elapsed() < Duration::from_secs(1) {
        let _ = child.try_wait();
        std::thread::sleep(Duration::from_millis(20));
    }
    if group_exists(leader) {
        signal_group(leader, libc::SIGKILL);
    }
    let _ = child.wait();
}

fn spawn_current(program: &Path, args: &[String], check: Check<'_>) -> Result<Child, Failure> {
    check()?;
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: only async-signal-safe setsid runs in the forked child. A new
    // session detaches the application from the helper's stdio and group.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
    command.spawn().map_err(|_| LAUNCH_FAILED)
}

fn candidate(
    rows: Vec<Running>,
    previous: &HashSet<u32>,
    leader: u32,
    pgid: impl Fn(u32) -> Option<u32>,
) -> Result<Option<Running>, Failure> {
    let mut valid = rows.into_iter().filter(|r| {
        r.world == WorldId::VirtualScreen
            && !previous.contains(&r.pid)
            && pgid(r.pid) == Some(leader)
    });
    let first = valid.next();
    if valid.next().is_some() {
        return Err(AMBIGUOUS);
    }
    Ok(first)
}

fn running(
    worlds: &mut Registry,
    session: &Session,
    check: Check<'_>,
) -> Result<Vec<Running>, Failure> {
    let world = &mut worlds.virtual_screen;
    let mut rows = atspi::running(world, check)?;
    if world.bus().is_none() {
        return Err(MISSING);
    }
    visual::merge(
        &mut rows,
        world.id(),
        world.bus(),
        &session.windows(check)?,
        check,
    )?;
    Ok(rows)
}

fn launch_current(
    worlds: &mut Registry,
    handle: &str,
    entry: &str,
    argv: &[String],
    interaction: Interaction,
    check: Check<'_>,
) -> Result<Value, Failure> {
    let program = argv
        .first()
        .and_then(|arg| apps::executable(arg))
        .ok_or(LAUNCH_FAILED)?;
    {
        let owner = worlds.owner(handle).ok_or(ACCESS)?;
        if owner.id() != WorldId::CurrentDesktop {
            return Err(ACCESS);
        }
        let (_, app) = owner.resolve(handle).ok_or(ACCESS)?;
        if !matches!(app.target, Target::Pending { .. }) || app.interaction != interaction {
            return Err(ACCESS);
        }
    }
    let aliases = apps::launch_app_ids(entry, &argv[0]);
    let mut backend = match interaction {
        Interaction::Visual => Some(desktop::open(check)?),
        Interaction::Atspi => {
            if atspi::roots(&mut worlds.current).is_none() {
                return Err(LAUNCH_UNSUPPORTED);
            }
            None
        }
    };
    let previous_pids: HashSet<u32> = if interaction == Interaction::Atspi {
        atspi::running(&mut worlds.current, check)?
            .into_iter()
            .filter(|row| row.world == WorldId::CurrentDesktop)
            .map(|row| row.pid)
            .collect()
    } else {
        HashSet::new()
    };
    let previous_windows: HashSet<String> = match backend.as_mut() {
        Some(backend) => backend.windows(check)?.into_iter().map(|w| w.id).collect(),
        None => HashSet::new(),
    };
    check()?;
    let mut child = spawn_current(&program, &argv[1..], check)?;
    let leader = child.id();
    let start = Instant::now();
    let result =
        (|| -> Result<Value, Failure> {
            loop {
                check()?;
                match interaction {
                    Interaction::Atspi => {
                        let rows = atspi::running(&mut worlds.current, check)?;
                        let mut found: Option<Running> = None;
                        for row in rows.into_iter().filter(|row| {
                            row.world == WorldId::CurrentDesktop
                                && !previous_pids.contains(&row.pid)
                                && group(row.pid) == Some(leader)
                                && matches!(row.target, Target::Atspi { .. })
                        }) {
                            if visual::process(row.pid).is_none_or(|(_, exe)| exe != row.exe) {
                                continue;
                            }
                            if found
                                .as_ref()
                                .is_some_and(|known| known.pid == row.pid && known.exe == row.exe)
                            {
                                continue;
                            }
                            if found.is_some() {
                                return Err(AMBIGUOUS);
                            }
                            found = Some(row);
                        }
                        if let Some(row) = found {
                            let name = row.display();
                            let (_, app) = worlds.current.resolve(handle).ok_or(ACCESS)?;
                            app.target = row.target;
                            app.name = name.clone();
                            let authorization = app.authorization.clone();
                            return Ok(apps::selection(
                                handle,
                                &name,
                                true,
                                &authorization,
                                Path::new(&row.exe),
                            ));
                        }
                    }
                    Interaction::Visual => {
                        let backend = backend.as_mut().ok_or(ACCESS)?;
                        let windows = backend.windows(check)?;
                        let mut matching: Vec<Window> = windows
                            .into_iter()
                            .filter(|window| {
                                if previous_windows.contains(&window.id) {
                                    return false;
                                }
                                match window.pid {
                                    Some(pid) => group(pid) == Some(leader),
                                    None => {
                                        let app_id = window.app_id.as_deref().unwrap_or_default();
                                        !app_id.is_empty()
                                            && aliases.contains(&apps::identity_key(app_id))
                                    }
                                }
                            })
                            .collect();
                        if !matching.is_empty() {
                            matching.sort_by(|a, b| {
                                (a.minimized, a.title.is_empty(), &a.title, &a.app_id, &a.id).cmp(
                                    &(b.minimized, b.title.is_empty(), &b.title, &b.app_id, &b.id),
                                )
                            });
                            let candidates = crate::current_visual::candidates_from(
                                std::slice::from_ref(&matching[0]),
                            );
                            if let Some(candidate) = candidates.into_iter().next() {
                                let name = candidate.name.clone();
                                let app_id = candidate.app_id.clone();
                                let (_, app) = worlds.current.resolve(handle).ok_or(ACCESS)?;
                                app.target = candidate.target();
                                app.name = name.clone();
                                let authorization = app.authorization.clone();
                                return Ok(apps::selection_with_icon(
                                    handle,
                                    &name,
                                    true,
                                    &authorization,
                                    Path::new(""),
                                    Some(crate::artwork::visual_icon(&app_id)),
                                ));
                            }
                        }
                    }
                }
                if start.elapsed() >= LAUNCH_DEADLINE {
                    return Err(LAUNCH_TIMEOUT);
                }
                if matches!(child.try_wait(), Ok(Some(_))) && !group_exists(leader) {
                    return Err(LAUNCH_FAILED);
                }
                std::thread::sleep(Duration::from_millis(40));
            }
        })();
    match result {
        Ok(value) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(value)
        }
        Err(error) => {
            terminate_group(leader, &mut child);
            worlds.current.revoke(handle);
            Err(error)
        }
    }
}

pub fn launch(
    worlds: &mut Registry,
    screen: &mut Option<Session>,
    options: &VirtualScreen,
    params: &Value,
    check: Check<'_>,
) -> Result<Value, Failure> {
    let handle = params["appHandle"].as_str().ok_or(ACCESS)?;
    let owner = worlds.owner(handle).ok_or(ACCESS)?;
    let world_id = owner.id();
    let (_, app) = owner.resolve(handle).ok_or(ACCESS)?;
    let Target::Pending { entry, argv } = &app.target else {
        return Err(("UNSUPPORTED_OPERATION", "Application already running"));
    };
    let interaction = app.interaction;
    let entry = entry.clone();
    let argv = argv.clone();
    if world_id == WorldId::CurrentDesktop {
        let result = launch_current(worlds, handle, &entry, &argv, interaction, check);
        if result.is_err() {
            worlds.current.revoke(handle);
        }
        return result;
    }
    let mut launched = None;
    let result = (|| {
        check()?;
        if screen.is_none() {
            let next = Session::start(options, check)?;
            let bus = Bus::connect(&next.atspi_address).map_err(|_| MISSING)?;
            worlds.virtual_screen.connect(bus);
            *screen = Some(next);
        }
        let session = screen.as_mut().ok_or(MISSING)?;
        let previous = running(worlds, session, check)?
            .iter()
            .map(|r| r.pid)
            .collect();
        check()?;
        if worlds.virtual_screen.resolve(handle).is_none() {
            return Err(ACCESS);
        }
        let leader = session.launch(&argv).map_err(|_| MISSING)?;
        launched = Some(leader);
        let start = Instant::now();
        loop {
            check()?;
            if start.elapsed() >= LAUNCH_DEADLINE {
                return Err(MISSING);
            }
            let rows = running(worlds, session, check)?
                .into_iter()
                .filter(|row| match interaction {
                    crate::world::Interaction::Atspi => {
                        matches!(row.target, Target::Atspi { .. })
                    }
                    crate::world::Interaction::Visual => {
                        matches!(row.target, Target::Visual { .. })
                    }
                })
                .collect();
            if let Some(r) = candidate(rows, &previous, leader, group)? {
                if visual::process(r.pid).is_none_or(|(_, exe)| exe != r.exe) {
                    return Err(MISSING);
                }
                let name = r.display();
                let (_, app) = worlds.virtual_screen.resolve(handle).ok_or(ACCESS)?;
                let result =
                    apps::selection(handle, &name, true, &app.authorization, Path::new(&r.exe));
                check()?;
                app.target = r.target;
                app.name = name;
                return Ok(result);
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    })();
    if result.is_err() {
        if let (Some(session), Some(pid)) = (screen.as_ref(), launched) {
            session.cancel_launch(pid);
        }
        worlds.virtual_screen.revoke(handle);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(pid: u32) -> Running {
        Running {
            world: WorldId::VirtualScreen,
            pid,
            id: pid.to_string(),
            name: "Editor".into(),
            exe: "editor".into(),
            target: Target::Visual {
                pid,
                start_ticks: 1,
                executable: "editor".into(),
                app: "editor".into(),
            },
        }
    }
    #[test]
    #[ignore = "requires private Sway, grim, dbus-daemon, AT-SPI and zenity"]
    fn approved_private_window() {
        let mut worlds = Registry::default();
        let mut screen = None;
        let h = worlds
            .virtual_screen
            .select(
                Target::Pending {
                    entry: "fixture".into(),
                    argv: vec!["zenity".into(), "--entry".into(), "--title=Fixture".into()],
                },
                "Fixture".into(),
                "fixture",
            )
            .unwrap();
        let mut p = serde_json::json!({"appHandle":h,"maxDepth":5,"maxElements":100});
        let start = Instant::now();
        let check = || {
            if start.elapsed() > Duration::from_secs(10) {
                Err(MISSING)
            } else {
                Ok(())
            }
        };
        let options = VirtualScreen::new(960, 540);
        let result = launch(&mut worlds, &mut screen, &options, &p, &check).unwrap();
        assert_eq!(
            screen.as_ref().map(|s| (s.width, s.height)),
            Some((960, 540))
        );
        assert_eq!(result["appHandle"], h);
        assert_eq!(result["running"], true);
        assert!(worlds.current.bus().is_none());
        let state = loop {
            check().unwrap();
            let state = visual::route(
                &mut worlds,
                screen.as_ref(),
                "getState",
                &p,
                1 << 20,
                &check,
            )
            .unwrap_or_else(|| {
                crate::tree::operation(&mut worlds, screen.as_ref(), "getState", &p, &check)
            })
            .unwrap();
            if state["windows"][0]["isOnScreen"] == true
                && state["windows"][0]["bounds"]["width"]
                    .as_u64()
                    .unwrap_or_default()
                    > 0
            {
                break state;
            }
            std::thread::sleep(Duration::from_millis(30));
        };
        p["windowId"] = state["windows"][0]["windowId"].clone();
        let frame = visual::route(
            &mut worlds,
            screen.as_ref(),
            "screenshot",
            &p,
            1 << 22,
            &check,
        )
        .unwrap_or_else(|| {
            crate::tree::screenshot(&mut worlds, screen.as_ref(), &p, 1 << 22, &check)
        })
        .unwrap();
        assert_eq!(frame["windowId"], p["windowId"]);
        assert!(frame["pixelWidth"].as_u64().unwrap() > 0);
        p["x"] = serde_json::json!(10);
        p["y"] = serde_json::json!(10);
        let mut current = None;
        let mut input = |method, p: &Value| {
            crate::input::route(
                &mut worlds,
                screen.as_mut(),
                &mut current,
                method,
                p,
                &check,
            )
        };
        assert_eq!(input("mouseMove", &p).unwrap()["dispatched"], true);
        assert_eq!(input("click", &p), Err(crate::capture::REQUIRED));
        p["text"] = serde_json::json!("虚拟屏");
        assert_eq!(input("typeText", &p).unwrap()["dispatched"], true);
        p["windowId"] = serde_json::json!("wrong");
        assert_eq!(input("typeText", &p), Err(crate::capture::CHANGED));
    }
    #[test]
    fn reject_unrelated_and_ambiguous_launch() {
        let known = HashSet::from([1]);
        let pgid = |pid| if pid == 2 { Some(42) } else { Some(3) };
        assert!(candidate(vec![row(2), row(1)], &known, 3, pgid)
            .unwrap()
            .is_none());
        assert_eq!(
            candidate(vec![row(2), row(3)], &known, 3, pgid)
                .unwrap()
                .unwrap()
                .pid,
            3
        );
        assert!(matches!(
            candidate(vec![row(3), row(4)], &known, 3, pgid),
            Err(AMBIGUOUS)
        ));
    }
    #[test]
    fn cancelled_approval_consumes_pending_handle_without_starting() {
        let mut worlds = Registry::default();
        let mut screen = None;
        let h = worlds
            .virtual_screen
            .select(
                Target::Pending {
                    entry: "test".into(),
                    argv: vec!["false".into()],
                },
                "test".into(),
                "test",
            )
            .unwrap();
        let p = serde_json::json!({"appHandle":h});
        assert_eq!(
            launch(
                &mut worlds,
                &mut screen,
                &VirtualScreen::new(800, 600),
                &p,
                &|| Err(("NATIVE_CANCELLED", "cancel"))
            )
            .unwrap_err()
            .0,
            "NATIVE_CANCELLED"
        );
        assert!(screen.is_none());
        assert!(worlds.owner(&h).is_none());
    }

    #[test]
    fn current_pending_launch_configuration_is_environment_scoped() {
        let mut worlds = Registry::default();
        let current = worlds
            .current
            .select_as(
                Target::Pending {
                    entry: "fixture".into(),
                    argv: vec!["fixture".into()],
                },
                "Fixture".into(),
                "fixture",
                Interaction::Visual,
            )
            .unwrap();
        let virtual_handle = worlds
            .virtual_screen
            .select_as(
                Target::Pending {
                    entry: "fixture".into(),
                    argv: vec!["fixture".into()],
                },
                "Fixture".into(),
                "fixture",
                Interaction::Atspi,
            )
            .unwrap();
        let configured = apps::configure_launch(
            &mut worlds,
            &serde_json::json!({
                "appHandle": current,
                "mode": "current",
                "interaction": "at-spi"
            }),
        )
        .unwrap();
        assert_eq!(
            configured,
            serde_json::json!({"interaction":"at-spi","changed":true})
        );
        assert_eq!(
            apps::configure_launch(
                &mut worlds,
                &serde_json::json!({
                    "appHandle": current,
                    "mode": "virtual",
                    "interaction": "at-spi"
                }),
            )
            .unwrap_err()
            .0,
            "APP_MODE_MISMATCH"
        );
        assert_eq!(
            apps::configure_launch(
                &mut worlds,
                &serde_json::json!({
                    "appHandle": virtual_handle,
                    "mode": "current",
                    "interaction": "visual"
                }),
            )
            .unwrap_err()
            .0,
            "APP_MODE_MISMATCH"
        );
        let (_, app) = worlds.current.resolve(&current).unwrap();
        assert_eq!(app.interaction, Interaction::Atspi);
    }

    #[test]
    fn current_launch_spawns_in_a_private_process_group_and_reaps_it() {
        let check = || Ok(());
        let program = apps::executable("sleep").unwrap();
        let mut child = spawn_current(&program, &["30".into()], &check).unwrap();
        let leader = child.id();
        assert!(leader > 1);
        assert!(group_exists(leader));
        assert_eq!(group(leader), Some(leader));
        terminate_group(leader, &mut child);
        assert!(!group_exists(leader));
    }

    #[test]
    fn failed_current_launch_consumes_pending_handle() {
        let mut worlds = Registry::default();
        let mut screen = None;
        let handle = worlds
            .current
            .select_as(
                Target::Pending {
                    entry: "missing".into(),
                    argv: vec!["/definitely/missing/cua-fixture".into()],
                },
                "Missing".into(),
                "missing",
                Interaction::Atspi,
            )
            .unwrap();
        assert_eq!(
            launch(
                &mut worlds,
                &mut screen,
                &VirtualScreen::new(800, 600),
                &serde_json::json!({"appHandle": handle}),
                &|| Ok(())
            )
            .unwrap_err()
            .0,
            "APP_LAUNCH_FAILED"
        );
        assert!(worlds.owner(&handle).is_none());
        assert!(screen.is_none());
    }
}
