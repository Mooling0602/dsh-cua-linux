//! Window-backed apps. A PID by itself is not an identity.
use crate::{
    apps::Failure,
    atspi::{Bus, Running, ROOT},
    capture::{self, Check, Frame, Placement},
    world::{digest, nonce, running_id, Application, Target, WorldId},
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path};

const REVOKED: Failure = (
    "APP_ACCESS_REVOKED",
    "Process changed; select the application again",
);
const MISSING: Failure = ("WINDOW_NOT_FOUND", "Select one application window");

pub fn process(pid: u32) -> Option<(u64, String)> {
    let read = || {
        fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()?
            .rsplit_once(')')?
            .1
            .split_whitespace()
            .nth(19)?
            .parse::<u64>()
            .ok()
    };
    let start = read()?;
    let exe = fs::read_link(format!("/proc/{pid}/exe"))
        .ok()?
        .into_os_string()
        .into_string()
        .ok()?;
    (read()? == start).then_some((start, exe))
}

pub fn verify(target: &Target) -> Result<u32, Failure> {
    let Target::Visual {
        pid,
        start_ticks,
        executable,
        ..
    } = target
    else {
        return Err(REVOKED);
    };
    if process(*pid) != Some((*start_ticks, executable.clone())) {
        return Err(REVOKED);
    }
    Ok(*pid)
}

fn empty_tree(bus: &Bus, peer: &str, check: Check<'_>) -> bool {
    let Ok(frames) = bus.children(peer, ROOT) else {
        return false;
    };
    for (sender, path) in frames {
        if sender != peer {
            continue;
        }
        if check().is_err() {
            return false;
        }
        let Ok(children) = bus.children(peer, &path) else {
            return false;
        };
        if children
            .iter()
            .any(|(s, p)| s == peer && p.as_str() != "/org/a11y/atspi/null")
        {
            return false;
        }
    }
    true
}

pub fn merge(
    running: &mut Vec<Running>,
    world: WorldId,
    bus: Option<&Bus>,
    rows: &[Placement],
    check: Check<'_>,
) -> Result<(), Failure> {
    let mut groups: BTreeMap<u32, Vec<&Placement>> = BTreeMap::new();
    for w in rows {
        groups.entry(w.pid).or_default().push(w);
    }
    for (pid, group) in groups {
        check()?;
        let Some(main) = group
            .iter()
            .max_by_key(|w| u64::from(w.width) * u64::from(w.height))
        else {
            continue;
        };
        let Some((start, exe)) = process(pid) else {
            continue;
        };
        let mut known = running
            .iter()
            .enumerate()
            .filter(|(_, r)| r.world == world && r.pid == pid);
        if let Some((idx, existing)) = known.next() {
            let Target::Atspi { peer, .. } = &existing.target else {
                continue;
            };
            if known.next().is_some()
                || existing.exe != exe
                || !bus.is_some_and(|bus| empty_tree(bus, peer, check))
            {
                continue;
            }
            running.remove(idx);
        }
        let meta = crate::artwork::metadata(&main.app, Path::new(&exe));
        let name = [&meta.name, &main.title, &main.app]
            .into_iter()
            .find(|s| !s.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| pid.to_string());
        let id = running_id(world, pid, start, &exe);
        let target = Target::Visual {
            pid,
            start_ticks: start,
            executable: exe.clone(),
            app: main.app.clone(),
        };
        running.push(Running {
            world,
            id,
            name,
            pid,
            exe,
            target,
        });
    }
    Ok(())
}

pub fn contract(
    world: WorldId,
    authorization: &str,
    name: &str,
    epoch: u64,
    row: &Placement,
) -> Value {
    let epoch = epoch.to_string();
    let id = digest(&[
        "linux-visual-window",
        world.key(),
        authorization,
        &row.id,
        &epoch,
    ]);
    json!({"windowId":id,"title":row.title,"appName":name,"bounds":row.bounds(),"isOnScreen":row.visible,"onCurrentSpace":null})
}

pub trait Source {
    fn world(&self) -> WorldId;
    fn windows(&self, check: Check<'_>) -> Result<Vec<Placement>, Failure>;
    fn capture(&self, row: &Placement, limit: usize, check: Check<'_>) -> Result<Vec<u8>, Failure>;
}
pub fn route<S>(
    worlds: &mut crate::world::Worlds<Bus, S, Frame>,
    session: Option<&crate::session::Session>,
    method: &str,
    p: &Value,
    limit: usize,
    check: Check<'_>,
) -> Option<Result<Value, Failure>> {
    let handle = p["appHandle"].as_str()?;
    let owner = worlds.owner(handle)?;
    let world = owner.id();
    let (_, app) = owner.resolve(handle)?;
    if !matches!(app.target, Target::Visual { .. }) {
        return None;
    }
    let source: &dyn Source = match world {
        WorldId::CurrentDesktop => {
            return Some(Err((
                "UNSUPPORTED_OPERATION",
                "Window-only access requires a compositor-dependent surface provider",
            )));
        }
        WorldId::VirtualScreen => match session {
            Some(s) => s,
            None => return Some(Err(REVOKED)),
        },
    };
    let result = operation(source, app, method, p, limit, check);
    if result == Err(REVOKED) {
        owner.revoke(handle);
    }
    Some(result)
}

fn operation<S>(
    source: &dyn Source,
    app: &mut Application<S, Frame>,
    method: &str,
    p: &Value,
    limit: usize,
    check: Check<'_>,
) -> Result<Value, Failure> {
    if method == "screenshot" {
        app.frame = None;
    }
    if method == "getState" {
        app.snapshot = None;
    }
    let world = source.world();
    let pid = verify(&app.target)?;
    let windows = || -> Result<Vec<(Value, Placement)>, Failure> {
        let rows = source.windows(check)?;
        verify(&app.target)?;
        Ok(rows
            .into_iter()
            .filter(|r| r.pid == pid)
            .map(|r| {
                (
                    contract(world, &app.authorization, &app.name, app.epoch, &r),
                    r,
                )
            })
            .collect())
    };
    let rows = windows()?;
    let values = || rows.iter().map(|(v, _)| v).collect::<Vec<_>>();
    let mut selected = rows
        .iter()
        .filter(|(w, _)| p["windowId"].is_null() || w["windowId"] == p["windowId"]);
    match method {
        "listWindows" => Ok(json!(values())),
        "getState" => {
            if !p["windowId"].is_null() && selected.next().is_none() {
                return Err(MISSING);
            }
            let tree = format!(
                "window {} — no accessibility tree; use getScreenshot and coordinate clicks",
                json!(app.name)
            );
            Ok(
                json!({"appHandle":p["appHandle"],"windowId":p["windowId"],"snapshotId":nonce().map_err(|_|REVOKED)?,"tree":tree,"windows":values(),"truncated":false}),
            )
        }
        "screenshot" => {
            let (row, placement) = selected.next().ok_or(MISSING)?;
            if selected.next().is_some() {
                return Err(MISSING);
            }
            placement.verify()?;
            let bytes = source.capture(placement, limit, check)?;
            let result = capture::screenshot(&bytes, row)?;
            let after = windows()?;
            let mut matching = after.iter().filter(|(_, w)| w.id == placement.id);
            if matching.next().map(|(_, w)| w) != Some(placement) || matching.next().is_some() {
                return Err(capture::CHANGED);
            }
            check()?;
            app.frame = Some(Frame {
                world,
                window: row["windowId"].as_str().ok_or(MISSING)?.to_owned(),
                placement: placement.clone(),
                bounds: row["bounds"].clone(),
            });
            Ok(result)
        }
        _ => Err((
            "UNSUPPORTED_OPERATION",
            "No accessibility tree; use a verified screenshot",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, io::Cursor};
    struct Fake(Cell<bool>);
    impl Source for Fake {
        fn world(&self) -> WorldId {
            WorldId::VirtualScreen
        }
        fn windows(&self, _: Check<'_>) -> Result<Vec<Placement>, Failure> {
            Ok(vec![Placement {
                id: "native".into(),
                pid: std::process::id(),
                app: "test".into(),
                title: "A".into(),
                x: self.0.get() as i32,
                y: 0,
                width: 20,
                height: 20,
                native: true,
                visible: true,
            }])
        }
        fn capture(&self, _: &Placement, _: usize, _: Check<'_>) -> Result<Vec<u8>, Failure> {
            self.0.set(!self.0.get());
            let mut data = Cursor::new(vec![]);
            image::RgbaImage::new(20, 20)
                .write_to(&mut data, image::ImageFormat::Png)
                .unwrap();
            Ok(data.into_inner())
        }
    }
    #[test]
    fn moved_during_capture_clears_old_proof() {
        let fake = Fake(Cell::new(false));
        let check = || Ok(());
        let rows = fake.windows(&check).unwrap();
        let mut running = vec![];
        merge(&mut running, WorldId::VirtualScreen, None, &rows, &check).unwrap();
        merge(&mut running, WorldId::CurrentDesktop, None, &rows, &check).unwrap();
        assert_eq!(running.len(), 2);
        assert_ne!(running[0].id, running[1].id);
        let r = running.remove(0);
        let mut w = crate::world::World::<(), (), Frame>::new(r.world);
        let h = w.select(r.target, r.name, &r.id).unwrap();
        let (_, app) = w.resolve(&h).unwrap();
        app.frame = Some(Frame {
            world: r.world,
            window: "old".into(),
            placement: rows[0].clone(),
            bounds: rows[0].bounds(),
        });
        assert_eq!(
            operation(&fake, app, "screenshot", &json!({}), 65536, &check),
            Err(capture::CHANGED)
        );
        assert!(app.frame.is_none());
        if let Target::Visual { start_ticks, .. } = &mut app.target {
            *start_ticks += 1;
        }
        assert_eq!(verify(&app.target), Err(REVOKED));
    }
    #[test]
    fn window_ids_change_with_the_observation_epoch() {
        let row = Placement {
            id: "native".into(),
            pid: 7,
            title: "Editor".into(),
            app: "editor".into(),
            x: 1,
            y: 2,
            width: 300,
            height: 200,
            visible: true,
            native: true,
        };
        let first = contract(WorldId::VirtualScreen, "grant", "Editor", 0, &row);
        let second = contract(WorldId::VirtualScreen, "grant", "Editor", 1, &row);
        assert_eq!(first["title"], second["title"]);
        assert_eq!(first["bounds"], second["bounds"]);
        assert_ne!(first["windowId"], second["windowId"]);
        assert_eq!(
            first,
            contract(WorldId::VirtualScreen, "grant", "Editor", 0, &row)
        );
    }
}
