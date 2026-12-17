use crate::{
    apps::Failure,
    atspi::{Bus, ACCESSIBLE, ROOT},
    visual::Source,
    world::{digest, nonce, Target, Worlds},
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
const ACTION: &str = "org.a11y.atspi.Action";
const EDIT: &str = "org.a11y.atspi.EditableText";
const TEXT: &str = "org.a11y.atspi.Text";
const STALE: Failure = (
    "STALE_SNAPSHOT",
    "Read the selected accessibility tree again",
);
const AX: Failure = (
    "ACCESSIBILITY_ERROR",
    "Check AT-SPI availability and refresh the application",
);
const ACCESS: Failure = ("APP_ACCESS_REQUIRED", "Select the application first");
const LOST: Failure = ("APP_ACCESS_REVOKED", "Select the application again");
type Check<'a> = &'a dyn Fn() -> Result<(), Failure>;
struct Node {
    chain: Vec<String>,
    role: String,
    name: String,
}
pub struct Snapshot {
    id: String,
    window: Value,
    nodes: HashMap<String, Node>,
}
struct Client<'a> {
    bus: &'a Bus,
    peer: &'a str,
    epoch: u64,
    check: Check<'a>,
}
pub struct Window {
    pub path: String,
    pub row: Value,
}

fn unique(names: &[String]) -> Vec<String> {
    let mut reserved: HashSet<_> = names.iter().cloned().collect();
    let mut seen = HashSet::new();
    names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            if !name.trim().is_empty() && seen.insert(name) {
                return name.clone();
            }
            let mut alias = format!("action{i}");
            while !reserved.insert(alias.clone()) {
                alias.insert(0, '_');
            }
            alias
        })
        .collect()
}

impl Client<'_> {
    fn children(&self, path: &str) -> zbus::Result<Vec<String>> {
        Ok(self
            .bus
            .children(self.peer, path)?
            .into_iter()
            .filter(|(peer, _)| peer == self.peer)
            .map(|(_, p)| p.to_string())
            .collect())
    }
    fn role(&self, path: &str) -> zbus::Result<String> {
        self.bus
            .connection
            .call_method(Some(self.peer), path, Some(ACCESSIBLE), "GetRoleName", &())?
            .body()
            .deserialize()
    }
    fn interfaces(&self, path: &str) -> zbus::Result<Vec<String>> {
        self.bus
            .connection
            .call_method(
                Some(self.peer),
                path,
                Some(ACCESSIBLE),
                "GetInterfaces",
                &(),
            )?
            .body()
            .deserialize()
    }
    fn actions(&self, path: &str, interfaces: &[String]) -> zbus::Result<Vec<String>> {
        if !interfaces.iter().any(|s| s == ACTION) {
            return Ok(vec![]);
        }
        let raw: Vec<(String, String, String)> = self
            .bus
            .connection
            .call_method(Some(self.peer), path, Some(ACTION), "GetActions", &())?
            .body()
            .deserialize()?;
        let mut names = Vec::new();
        for (index, (mut name, _, _)) in raw.into_iter().enumerate() {
            if name.trim().is_empty() {
                if (self.check)().is_err() {
                    return Err(zbus::Error::Failure("Interrupted".into()));
                }
                match self.bus.connection.call_method(
                    Some(self.peer),
                    path,
                    Some(ACTION),
                    "GetName",
                    &(index as i32),
                ) {
                    Ok(m) => name = m.body().deserialize()?,
                    Err(zbus::Error::MethodError(n, _, _))
                        if matches!(
                            n.as_str(),
                            "org.freedesktop.DBus.Error.UnknownMethod"
                                | "org.freedesktop.DBus.Error.NotSupported"
                        ) => {}
                    Err(e) => return Err(e),
                }
            }
            names.push(name);
        }
        Ok(names)
    }
    fn window(&self, path: &str, name: &str) -> zbus::Result<Value> {
        let title = self.bus.name(self.peer, path)?;
        let state: Vec<u32> = self
            .bus
            .connection
            .call_method(Some(self.peer), path, Some(ACCESSIBLE), "GetState", &())?
            .body()
            .deserialize()?;
        let (x, y, w, h): (i32, i32, i32, i32) = self
            .bus
            .connection
            .call_method(
                Some(self.peer),
                path,
                Some("org.a11y.atspi.Component"),
                "GetExtents",
                &0u32,
            )
            .and_then(|m| m.body().deserialize())
            .unwrap_or_default();
        let epoch = self.epoch.to_string();
        let id = digest(&[&self.bus.id, self.peer, path, &epoch]);
        Ok(
            json!({"windowId":id,"title":title,"appName":name,"bounds":{"x":x,"y":y,"width":w.max(0),"height":h.max(0)},"isOnScreen":state.first().is_some_and(|v|v&(1<<25)!=0),"onCurrentSpace":null}),
        )
    }
    fn windows(&self, name: &str) -> Result<Vec<Window>, Failure> {
        let mut windows = vec![];
        for path in self.children(ROOT).map_err(|_| AX)? {
            (self.check)()?;
            if let Ok(row) = self.window(&path, name) {
                windows.push(Window { path, row });
            }
        }
        Ok(windows)
    }
    fn describe(&self, path: &str, details: bool) -> zbus::Result<(String, String, String)> {
        let role = self.role(path)?;
        let name = self.bus.name(self.peer, path)?;
        let interfaces = self.interfaces(path)?;
        let mut description = format!("{role} {}", json!(name));
        if interfaces.iter().any(|s| s == EDIT) {
            description.push_str(" editable");
        }
        if interfaces.iter().any(|s| s == TEXT) && !role.to_lowercase().contains("password") {
            let text: String = self
                .bus
                .connection
                .call_method(
                    Some(self.peer),
                    path,
                    Some(TEXT),
                    "GetText",
                    &(0i32, 4096i32),
                )?
                .body()
                .deserialize()?;
            if !text.is_empty() && text != name {
                description.push_str(&format!(" text={}", json!(text)));
            }
        }
        if details {
            description.push_str(&format!(
                " actions={}",
                json!(unique(&self.actions(path, &interfaces)?))
            ));
        }
        Ok((role, name, description))
    }
    fn observe(&self, p: &Value, windows: &[Window]) -> Result<(Snapshot, Value), Failure> {
        let start = if p["windowId"].is_null() {
            ROOT
        } else {
            &windows
                .iter()
                .find(|w| w.row["windowId"] == p["windowId"])
                .ok_or(("WINDOW_NOT_FOUND", "Refresh the window list"))?
                .path
        };
        let limit = p["maxElements"].as_u64().unwrap_or(2000).min(10000) as usize;
        let depth = p["maxDepth"].as_u64().unwrap_or(25).min(100) as usize;
        let mut nodes = HashMap::new();
        let mut lines = vec![];
        let mut visited = HashSet::new();
        let (mut truncated, mut unreadable) = (false, false);
        let mut pending = vec![(start.to_string(), Vec::<String>::new())];
        while let Some((path, mut chain)) = pending.pop() {
            (self.check)()?;
            if visited.len() >= limit {
                truncated = true;
                break;
            }
            if !visited.insert(path.clone()) {
                continue;
            }
            let Ok((role, name, description)) = self.describe(&path, p["details"] == true) else {
                unreadable = true;
                continue;
            };
            let id = format!("e{}", nodes.len() + 1);
            let level = chain.len();
            lines.push(format!("{}[{id}] {description}", "  ".repeat(level)));
            chain.push(path.clone());
            let skip = role == "menu" && p["includeMenus"] != true;
            nodes.insert(
                id,
                Node {
                    chain: chain.clone(),
                    role,
                    name,
                },
            );
            if skip {
                continue;
            }
            let Ok(children) = self.children(&path) else {
                unreadable = true;
                continue;
            };
            if level >= depth {
                truncated |= !children.is_empty();
                continue;
            }
            let remaining = limit - visited.len();
            truncated |= children.len() > remaining;
            for child in children.into_iter().take(remaining).rev() {
                pending.push((child, chain.clone()));
            }
            if pending.len() > remaining {
                truncated = true;
                pending.drain(..pending.len() - remaining);
            }
        }
        let snapshot = Snapshot {
            id: nonce().map_err(|_| AX)?,
            window: p["windowId"].clone(),
            nodes,
        };
        let result = json!({"appHandle":p["appHandle"],"windowId":snapshot.window,"snapshotId":snapshot.id,"tree":lines.join("\n"),"windows":windows.iter().map(|w|&w.row).collect::<Vec<_>>(),"truncated":truncated,"hasUnreadableElements":unreadable});
        Ok((snapshot, result))
    }
    fn validated<'s>(
        &self,
        p: &Value,
        snapshot: &'s Snapshot,
    ) -> Result<(&'s Node, &'s str), Failure> {
        if p["snapshotId"] != snapshot.id || p["windowId"] != snapshot.window {
            return Err(STALE);
        }
        let node = snapshot
            .nodes
            .get(p["elementId"].as_str().ok_or(STALE)?)
            .ok_or(STALE)?;
        let mut path = ROOT;
        for child in &node.chain {
            (self.check)()?;
            if child != ROOT && !self.children(path).map_err(|_| STALE)?.contains(child) {
                return Err(STALE);
            }
            path = child;
        }
        if self.role(path).map_err(|_| STALE)? != node.role
            || self.bus.name(self.peer, path).map_err(|_| STALE)? != node.name
        {
            return Err(STALE);
        }
        (self.check)()?;
        Ok((node, path))
    }
    fn act(&self, method: &str, p: &Value, snapshot: &Snapshot) -> Result<Value, Failure> {
        let (node, path) = self.validated(p, snapshot)?;
        let interfaces = self.interfaces(path).map_err(|_| AX)?;
        let response = if method == "setValue" {
            let text = p["value"]
                .as_str()
                .filter(|_| interfaces.iter().any(|s| s == EDIT))
                .ok_or(("NOT_EDITABLE", "Expected editable text and a string"))?;
            (self.check)()?;
            self.bus.connection.call_method(
                Some(self.peer),
                path,
                Some(EDIT),
                "SetTextContents",
                &text,
            )
        } else {
            let raw = self.actions(path, &interfaces).map_err(|_| AX)?;
            let names = unique(&raw);
            if method == "listActions" {
                return Ok(json!(names));
            }
            let index = if method == "performAction" {
                names
                    .iter()
                    .position(|a| p["action"] == *a && p.get("argument").is_none())
                    .ok_or((
                        "INVALID_ACTION",
                        "Use an exact listed action without arguments",
                    ))?
            } else if let Some(index) = names.iter().position(|a| {
                matches!(
                    a.to_ascii_lowercase().as_str(),
                    "click" | "press" | "activate" | "toggle" | "open"
                )
            }) {
                index
            } else if matches!(node.role.as_str(), "button" | "push button")
                && raw.len() == 1
                && raw[0].trim().is_empty()
            {
                0
            } else {
                return Ok(json!({"dispatched":false}));
            };
            (self.check)()?;
            self.bus.connection.call_method(
                Some(self.peer),
                path,
                Some(ACTION),
                "DoAction",
                &(index as i32),
            )
        };
        let dispatched: bool = response
            .and_then(|m| m.body().deserialize())
            .map_err(|_| AX)?;
        Ok(json!({"dispatched":dispatched}))
    }
}

pub(crate) fn center(
    bus: &Bus,
    peer: &str,
    epoch: u64,
    snapshot: Option<&Snapshot>,
    p: &Value,
    check: Check<'_>,
) -> Result<(f64, f64), Failure> {
    let client = Client {
        bus,
        peer,
        epoch,
        check,
    };
    let (node, path) = client.validated(p, snapshot.ok_or(STALE)?)?;
    let root = node.chain.first().ok_or(STALE)?;
    let epoch = epoch.to_string();
    if root == ROOT || p["windowId"] != digest(&[&bus.id, peer, root, &epoch]) {
        return Err(STALE);
    }
    let (x, y, w, h): (i32, i32, i32, i32) = bus
        .connection
        .call_method(
            Some(peer),
            path,
            Some("org.a11y.atspi.Component"),
            "GetExtents",
            &1u32,
        )
        .and_then(|m| m.body().deserialize())
        .map_err(|_| crate::capture::CHANGED)?;
    check()?;
    if w <= 0 || h <= 0 {
        return Err(crate::capture::CHANGED);
    }
    Ok((
        f64::from(x) + f64::from(w) / 2.,
        f64::from(y) + f64::from(h) / 2.,
    ))
}

pub(crate) fn window_rows(
    bus: &Bus,
    peer: &str,
    name: &str,
    check: Check<'_>,
) -> Result<Vec<Value>, Failure> {
    Ok(Client {
        bus,
        peer,
        epoch: 0,
        check,
    }
    .windows(name)?
    .into_iter()
    .map(|w| w.row)
    .collect())
}

pub(crate) fn input_window(
    bus: &Bus,
    peer: &str,
    epoch: u64,
    name: &str,
    focused: &crate::capture::Placement,
    check: Check<'_>,
) -> Result<Value, Failure> {
    let windows = Client {
        bus,
        peer,
        epoch,
        check,
    }
    .windows(name)?;
    let mut candidates = windows.into_iter().filter(|w| {
        w.row["isOnScreen"] == true
            && w.row["title"] == focused.title
            && w.row["bounds"]["width"] == focused.width
            && w.row["bounds"]["height"] == focused.height
    });
    candidates
        .next()
        .filter(|_| candidates.next().is_none())
        .map(|w| w.row)
        .ok_or(crate::capture::CHANGED)
}

/// Keep the full pre/post comparison: the picker may move or obscure the window.
/// Return only the failing stage, never a window title or other AT-SPI contents.
fn verify_portal_window(before: &Value, after: Result<Value, Failure>) -> Result<(), Failure> {
    match after {
        Err(("WINDOW_CHANGED", _)) => Err((
            "WINDOW_CHANGED",
            "AT-SPI window is no longer visible or unique after Portal capture",
        )),
        Err(("WINDOW_NOT_FOUND", _)) => Err((
            "WINDOW_NOT_FOUND",
            "AT-SPI could not locate the selected window after Portal capture",
        )),
        Err(error) => Err(error),
        Ok(row) if row["bounds"] != before["bounds"] => Err((
            "WINDOW_CHANGED",
            "AT-SPI window bounds changed during Portal capture",
        )),
        Ok(row) if row != *before => Err((
            "WINDOW_CHANGED",
            "AT-SPI window details changed during Portal capture",
        )),
        Ok(_) => Ok(()),
    }
}

pub fn screenshot(
    worlds: &mut Worlds<Bus, Snapshot, crate::capture::Frame>,
    session: Option<&crate::session::Session>,
    p: &Value,
    limit: usize,
    check: Check<'_>,
) -> Result<Value, Failure> {
    use crate::{capture, world::WorldId};
    let handle = p["appHandle"].as_str().ok_or(ACCESS)?;
    let world = worlds.owner(handle).ok_or(ACCESS)?;
    let id = world.id();
    let (bus, app) = world.resolve(handle).ok_or(ACCESS)?;
    app.frame = None;
    let Target::Atspi {
        peer,
        pid,
        executable,
        ..
    } = &app.target
    else {
        return Err(ACCESS);
    };
    let bus = bus.ok_or(LOST)?;
    let client = Client {
        bus,
        peer,
        epoch: app.epoch,
        check,
    };
    let locate = || {
        check()?;
        if bus.identity(peer) != Some((*pid, executable.clone())) {
            return Err(LOST);
        }
        let windows = client.windows(&app.name)?;
        let mut selected = windows
            .iter()
            .filter(|w| p["windowId"].is_null() || p["windowId"] == w.row["windowId"]);
        let item = selected
            .next()
            .filter(|_| selected.next().is_none())
            .ok_or(("WINDOW_NOT_FOUND", "Select one application window"))?;
        if item.row["isOnScreen"] != true
            || windows.iter().any(|w| {
                w.path != item.path
                    && w.row["title"] == item.row["title"]
                    && w.row["bounds"]["width"] == item.row["bounds"]["width"]
                    && w.row["bounds"]["height"] == item.row["bounds"]["height"]
            })
        {
            return Err(capture::CHANGED);
        }
        Ok(item.row.clone())
    };
    let row = locate()?;
    if id == WorldId::CurrentDesktop {
        let dimension = |k: &str| {
            row["bounds"][k]
                .as_i64()
                .and_then(|n| i32::try_from(n).ok())
                .ok_or(capture::CHANGED)
        };
        let bytes =
            crate::portal::capture((dimension("width")?, dimension("height")?), limit, check)?;
        let result = capture::screenshot(&bytes, &row)?;
        verify_portal_window(&row, locate())?;
        return Ok(result);
    }
    let session = session.ok_or(LOST)?;
    let placement = capture::resolve(&session.windows(check)?, *pid, &row)?;
    let bytes = crate::visual::Source::capture(session, &placement, limit, check)?;
    let mut captured = row.clone();
    captured["bounds"] = placement.bounds();
    let result = capture::screenshot(&bytes, &captured)?;
    let again = locate()?;
    let after = capture::resolve(&session.windows(check)?, *pid, &again)?;
    if row != again || after != placement {
        return Err(capture::CHANGED);
    }
    check()?;
    app.frame = Some(capture::Frame {
        world: id,
        window: row["windowId"].as_str().ok_or(capture::CHANGED)?.into(),
        placement,
        bounds: row["bounds"].clone(),
    });
    Ok(result)
}

pub fn operation<F>(
    worlds: &mut Worlds<Bus, Snapshot, F>,
    session: Option<&crate::session::Session>,
    method: &str,
    p: &Value,
    check: Check<'_>,
) -> Result<Value, Failure> {
    let handle = p["appHandle"].as_str().ok_or(ACCESS)?;
    let world = worlds.owner(handle).ok_or(ACCESS)?;
    let world_id = world.id();
    let (bus, app) = world.resolve(handle).ok_or(ACCESS)?;
    if method == "getState" {
        app.snapshot = None;
    }
    let Target::Atspi {
        peer,
        pid,
        executable,
        ..
    } = &app.target
    else {
        return Err(ACCESS);
    };
    let bus = bus.ok_or(LOST)?;
    if bus.identity(peer) != Some((*pid, executable.clone())) {
        world.revoke(handle);
        return Err(LOST);
    }
    let client = Client {
        bus,
        peer,
        epoch: app.epoch,
        check,
    };
    let mut result = match method {
        "listWindows" => Ok(Value::Array(
            client
                .windows(&app.name)?
                .into_iter()
                .map(|w| w.row)
                .collect(),
        )),
        "getState" => {
            let (snapshot, result) = client.observe(p, &client.windows(&app.name)?)?;
            check()?;
            app.snapshot = Some(snapshot);
            Ok(result)
        }
        "invoke" | "listActions" | "performAction" | "setValue" | "click" => {
            client.act(method, p, app.snapshot.as_ref().ok_or(STALE)?)
        }
        _ => Err((
            "UNSUPPORTED_OPERATION",
            "Unsupported accessibility operation",
        )),
    }?;
    if matches!(method, "listWindows" | "getState") {
        use crate::{capture, world::WorldId};
        let placements = match world_id {
            WorldId::CurrentDesktop => capture::windows(check).ok(),
            WorldId::VirtualScreen => {
                session.and_then(|session| crate::visual::Source::windows(session, check).ok())
            }
        };
        if let Some(placements) = placements {
            align_bounds(&mut result, *pid, &placements);
        }
    }
    Ok(result)
}

/// AT-SPI reports window-local origins under Wayland. When the native surface
/// is unambiguous, expose its real global layout while keeping the raw extents
/// for frame validation. Ambiguous or unavailable placements stay untouched.
fn align_bounds(result: &mut Value, pid: u32, placements: &[crate::capture::Placement]) {
    let rows = match result {
        Value::Array(rows) => rows.as_mut_slice(),
        Value::Object(object) => match object.get_mut("windows") {
            Some(Value::Array(rows)) => rows.as_mut_slice(),
            _ => return,
        },
        _ => return,
    };
    for row in rows {
        if let Some(placement) = crate::capture::placement_for(placements, pid, row) {
            row["bounds"] = placement.bounds();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn portal_rechecks_the_entire_window_after_capture() {
        use super::verify_portal_window;
        use serde_json::json;
        let row = json!({"windowId":"w","title":"Private","bounds":{"x":857,"y":40,"width":843,"height":914}});
        assert_eq!(verify_portal_window(&row, Ok(row.clone())), Ok(()));
        let mut moved = row.clone();
        moved["bounds"]["x"] = json!(1708);
        let mut renamed = row.clone();
        renamed["title"] = json!("Changed");
        for after in [Ok(moved), Ok(renamed), Err(crate::capture::CHANGED)] {
            let (code, message) = verify_portal_window(&row, after).unwrap_err();
            assert_eq!(code, "WINDOW_CHANGED");
            assert!(message.contains("AT-SPI") && !message.contains("Private"));
        }
        assert_eq!(
            verify_portal_window(&row, Err(super::LOST)),
            Err(super::LOST)
        );
    }

    #[test]
    fn names_reserve_later_aliases() {
        assert_eq!(
            super::unique(
                &["", "press", "press", "action0", "action2", "_action2"].map(String::from)
            ),
            [
                "_action0",
                "press",
                "__action2",
                "action0",
                "action2",
                "_action2"
            ]
        );
    }
    #[test]
    fn exposes_global_layout_only_for_an_unambiguous_placement() {
        use crate::capture::Placement;
        use serde_json::json;
        let placement = |id: &str, x: i32| Placement {
            id: id.into(),
            pid: 7,
            title: "Editor".into(),
            app: "kde".into(),
            x,
            y: 40,
            width: 843,
            height: 914,
            visible: true,
            native: true,
        };
        let row = json!({
            "windowId": "w", "title": "Editor", "appName": "KWrite",
            "bounds": {"x": 0, "y": 0, "width": 843, "height": 914}
        });
        let mut list = json!([row.clone()]);
        super::align_bounds(&mut list, 7, &[placement("native", 857)]);
        assert_eq!(
            list[0]["bounds"],
            json!({"x": 857, "y": 40, "width": 843, "height": 914})
        );

        let mut state = json!({"windows": [row.clone()]});
        super::align_bounds(
            &mut state,
            7,
            &[placement("first", 857), placement("second", 900)],
        );
        assert_eq!(state["windows"][0]["bounds"], row["bounds"]);
    }
}
