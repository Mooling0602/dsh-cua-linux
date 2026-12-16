//! Only `launchApp` may cross the pending -> running boundary.
use crate::{
    apps::{self, Failure},
    atspi::{self, Bus, Running},
    capture::{Check, Frame},
    session::{Session, VirtualScreen},
    tree::Snapshot,
    visual::{self, Source},
    world::{Target, WorldId, Worlds},
};
use serde_json::Value;
use std::{
    collections::HashSet,
    path::Path,
    time::{Duration, Instant},
};
pub type Registry = Worlds<Bus, Snapshot, Frame>;
const ACCESS: Failure = ("APP_ACCESS_REQUIRED", "Select the application first");
const MISSING: Failure = (
    "APP_NOT_FOUND",
    "Cannot verify the approved application launch",
);
const AMBIGUOUS: Failure = (
    "AMBIGUOUS_APP",
    "Multiple applications appeared in the launch group",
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

pub fn launch(
    worlds: &mut Registry,
    screen: &mut Option<Session>,
    options: &VirtualScreen,
    params: &Value,
    check: Check<'_>,
) -> Result<Value, Failure> {
    let handle = params["appHandle"].as_str().ok_or(ACCESS)?;
    let owner = worlds.owner(handle).ok_or(ACCESS)?;
    let (_, app) = owner.resolve(handle).ok_or(ACCESS)?;
    let Target::Pending { argv, .. } = &app.target else {
        return Err(("UNSUPPORTED_OPERATION", "Application already running"));
    };
    let interaction = app.interaction;
    let argv = argv.clone();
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
            if start.elapsed() >= Duration::from_secs(25) {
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
}
