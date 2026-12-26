//! Only `launchApp` may cross the pending -> running boundary.
use crate::{
    apps::{self, Failure},
    atspi::{self, Bus, Running},
    capture::{Check, Frame},
    desktop::{self, Window},
    tree::Snapshot,
    visual,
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

pub fn launch(worlds: &mut Registry, params: &Value, check: Check<'_>) -> Result<Value, Failure> {
    let handle = params["appHandle"].as_str().ok_or(ACCESS)?;
    let owner = worlds.owner(handle).ok_or(ACCESS)?;
    let (_, app) = owner.resolve(handle).ok_or(ACCESS)?;
    let Target::Pending { entry, argv } = &app.target else {
        return Err(("UNSUPPORTED_OPERATION", "Application already running"));
    };
    let interaction = app.interaction;
    let entry = entry.clone();
    let argv = argv.clone();
    let result = launch_current(worlds, handle, &entry, &argv, interaction, check);
    if result.is_err() {
        worlds.current.revoke(handle);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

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
                &serde_json::json!({"appHandle":handle}),
                &|| Ok(())
            )
            .unwrap_err()
            .0,
            "APP_LAUNCH_FAILED"
        );
        assert!(worlds.owner(&handle).is_none());
    }
}
