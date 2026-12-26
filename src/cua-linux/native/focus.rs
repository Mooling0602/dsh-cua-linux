//! Foreground activation and verification through an authoritative desktop
//! backend. Accessibility supplies application windows and element identity;
//! its per-toolkit ACTIVE state is not treated as compositor focus.
use crate::{
    apps::{self, Failure},
    atspi::Bus,
    desktop::{self, Backend, Window},
    launch::Registry,
    tree,
    world::{Target, WorldId},
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

const ACCESS: Failure = ("APP_ACCESS_REQUIRED", "Select the application first");
const LOST: Failure = ("APP_ACCESS_REVOKED", "Select the application again");
const MISSING: Failure = ("WINDOW_NOT_FOUND", "Select one application window");
const FOCUS_UNAVAILABLE: Failure = (
    "UNSUPPORTED_OPERATION",
    "Cannot identify one authoritative foreground window",
);
const ACTIVATION_FAILED: Failure = (
    "FOREGROUND_FAILED",
    "Cannot identify a unique desktop window for the selected accessible window",
);
const FOCUS_FAILED: Failure = (
    "FOREGROUND_FAILED",
    "The foreground window did not become the selected window",
);
pub const NOT_FOCUSED: Failure = (
    "WINDOW_NOT_FOCUSED",
    "Target window is not in the foreground; bring it to the foreground before sending input",
);

struct TargetWindow {
    pid: u32,
    rows: Vec<Value>,
    app_ids: HashSet<String>,
}

impl TargetWindow {
    fn read(
        bus: &Bus,
        peer: &str,
        display_name: &str,
        pid: u32,
        executable: &str,
        check: crate::capture::Check<'_>,
    ) -> Result<Self, Failure> {
        if bus.identity(peer) != Some((pid, executable.to_string())) {
            return Err(LOST);
        }
        let root_name = bus
            .name(peer, crate::atspi::ROOT)
            .map_err(|_| FOCUS_UNAVAILABLE)?;
        let rows = tree::window_rows(bus, peer, display_name, check)?;
        let app_ids = apps::window_app_ids(executable, pid, &root_name);
        Ok(Self { pid, rows, app_ids })
    }

    fn owns(&self, window: &Window) -> bool {
        match window.pid {
            Some(pid) => pid == self.pid,
            None => window
                .app_id
                .as_deref()
                .map(apps::identity_key)
                .is_some_and(|app_id| self.app_ids.contains(&app_id)),
        }
    }

    fn row(&self, id: &str) -> Result<&Value, Failure> {
        let mut rows = self.rows.iter().filter(|row| row["windowId"] == id);
        let row = rows.next().ok_or(MISSING)?;
        if rows.next().is_some() {
            return Err(FOCUS_UNAVAILABLE);
        }
        if row["isOnScreen"] != true {
            return Err((
                "WINDOW_CHANGED",
                "Refresh the selected window; it is no longer on screen",
            ));
        }
        Ok(row)
    }

    fn visible_rows(&self) -> impl Iterator<Item = &Value> {
        self.rows.iter().filter(|row| row["isOnScreen"] == true)
    }
}

fn active(windows: &[Window]) -> Result<Option<&Window>, Failure> {
    let mut active = windows.iter().filter(|window| window.active);
    let first = active.next();
    if active.next().is_some() {
        return Err(FOCUS_UNAVAILABLE);
    }
    Ok(first.filter(|window| !window.minimized))
}

fn title(row: &Value) -> &str {
    row["title"].as_str().unwrap_or_default()
}

fn dimension(row: &Value, name: &str) -> Option<u32> {
    row["bounds"][name]
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
}

fn wlroots_confirms(
    target: &TargetWindow,
    windows: &[Window],
    focused: &Window,
    wanted: Option<&Value>,
) -> Result<bool, Failure> {
    if !target.owns(focused) || focused.title.is_empty() {
        return Ok(false);
    }
    let same_title = windows
        .iter()
        .filter(|window| window.title == focused.title)
        .count();
    if same_title != 1 {
        return Err(FOCUS_UNAVAILABLE);
    }
    let mut rows = target
        .visible_rows()
        .filter(|row| title(row) == focused.title);
    let row = rows.next();
    if rows.next().is_some() {
        return Err(FOCUS_UNAVAILABLE);
    }
    let Some(row) = row else {
        return Ok(false);
    };
    Ok(wanted.is_none_or(|wanted| row["windowId"] == wanted["windowId"]))
}

fn x11_confirms(
    target: &TargetWindow,
    focused: &Window,
    wanted: Option<&Value>,
) -> Result<bool, Failure> {
    if focused.pid != Some(target.pid) {
        return Ok(false);
    }
    let Some(wanted) = wanted else {
        return Ok(true);
    };
    let width = dimension(wanted, "width");
    let height = dimension(wanted, "height");
    let matches = |row: &&Value| {
        title(row) == focused.title
            && dimension(row, "width") == width
            && dimension(row, "height") == height
    };
    let mut rows = target.rows.iter().filter(matches);
    let Some(row) = rows.next() else {
        return Ok(false);
    };
    if rows.next().is_some() {
        return Err(FOCUS_UNAVAILABLE);
    }
    Ok(focused.width == width && focused.height == height && row["windowId"] == wanted["windowId"])
}

fn confirms(
    target: &TargetWindow,
    windows: &[Window],
    focused: &Window,
    wanted: Option<&Value>,
) -> Result<bool, Failure> {
    if focused.pid.is_some() {
        x11_confirms(target, focused, wanted)
    } else {
        wlroots_confirms(target, windows, focused, wanted)
    }
}

/// Reject an operation before opening an input device unless the selected
/// application window is the single active window reported by the desktop.
pub fn require_foreground(
    bus: Option<&Bus>,
    peer: &str,
    display_name: &str,
    pid: u32,
    executable: &str,
    window: Option<&str>,
    check: crate::capture::Check<'_>,
) -> Result<(), Failure> {
    let bus = bus.ok_or(LOST)?;
    let target = TargetWindow::read(bus, peer, display_name, pid, executable, check)?;
    let wanted = window.map(|id| target.row(id)).transpose()?;
    let mut backend = desktop::open(check)?;
    let windows = backend.windows(check)?;
    let Some(focused) = active(&windows)? else {
        return Err(NOT_FOCUSED);
    };
    if confirms(&target, &windows, focused, wanted)? {
        Ok(())
    } else {
        Err(NOT_FOCUSED)
    }
}

fn area(row: &Value) -> Option<u64> {
    let width = u64::from(dimension(row, "width")?);
    let height = u64::from(dimension(row, "height")?);
    (width > 0 && height > 0).then_some(width.saturating_mul(height))
}

fn activation_window<'a>(
    target: &TargetWindow,
    windows: &'a [Window],
    row: &Value,
) -> Result<&'a Window, Failure> {
    if windows.iter().any(|window| window.pid.is_some()) {
        let eligible: Vec<_> = windows
            .iter()
            .filter(|window| window.pid == Some(target.pid) && !window.minimized)
            .collect();
        let exact: Vec<_> = eligible
            .iter()
            .copied()
            .filter(|window| {
                window.title == title(row)
                    && window.width == dimension(row, "width")
                    && window.height == dimension(row, "height")
            })
            .collect();
        if exact.len() == 1 {
            return Ok(exact[0]);
        }
        return match eligible.as_slice() {
            [only] => Ok(*only),
            _ => Err(ACTIVATION_FAILED),
        };
    }
    let mut matching = windows
        .iter()
        .filter(|window| !window.minimized && window.title == title(row));
    let candidate = matching.next().ok_or(ACTIVATION_FAILED)?;
    if wlroots_confirms(target, windows, candidate, Some(row)) == Ok(true) {
        Ok(candidate)
    } else {
        Err(ACTIVATION_FAILED)
    }
}

fn row_for_active<'a>(
    target: &'a TargetWindow,
    windows: &[Window],
    focused: &Window,
) -> Option<&'a Value> {
    target
        .visible_rows()
        .find(|row| confirms(target, windows, focused, Some(row)) == Ok(true))
}

fn action(dispatched: bool, changed: bool, window: Option<&Value>) -> Value {
    let mut result = json!({"dispatched": dispatched, "foregroundChanged": changed});
    if let Some(window) = window {
        result["windowId"] = window["windowId"].clone();
    }
    result
}

fn wait_for(
    backend: &mut dyn Backend,
    id: &str,
    check: crate::capture::Check<'_>,
) -> Result<(), Failure> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        check()?;
        let windows = backend.windows(check)?;
        if active(&windows)?.is_some_and(|window| window.id == id) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(FOCUS_FAILED);
        }
        backend.wait(Duration::from_millis(20), check)?;
    }
}

fn choose_locator<'a>(
    windows: &'a [Window],
    app_id: &str,
    title: &str,
) -> Result<&'a Window, Failure> {
    let candidates: Vec<&Window> = if app_id.is_empty() {
        windows
            .iter()
            .filter(|window| {
                !window.minimized
                    && title == window.title
                    && window.app_id.as_deref().unwrap_or_default().is_empty()
            })
            .collect()
    } else {
        let exact: Vec<&Window> = windows
            .iter()
            .filter(|window| {
                !window.minimized
                    && window.app_id.as_deref() == Some(app_id)
                    && window.title == title
            })
            .collect();
        if !exact.is_empty() {
            exact
        } else {
            // Window titles are mutable; the application ID remains a locator hint.
            windows
                .iter()
                .filter(|window| !window.minimized && window.app_id.as_deref() == Some(app_id))
                .collect()
        }
    };
    match candidates.as_slice() {
        [] => Err((
            "WINDOW_NOT_FOUND",
            "No current window matches this title or application ID hint",
        )),
        [only] => Ok(*only),
        many => {
            let active: Vec<&Window> = many
                .iter()
                .copied()
                .filter(|window| window.active)
                .collect();
            match active.as_slice() {
                [only] => Ok(*only),
                _ => Err((
                    "AMBIGUOUS_APP",
                    "Multiple current windows match this title or application ID hint",
                )),
            }
        }
    }
}

/// Ask the compositor to activate the fresh window matching a location hint.
/// No survival, ownership, or focus confirmation is implied.
fn activate_locator(
    app_id: &str,
    title: &str,
    check: crate::capture::Check<'_>,
) -> Result<Value, Failure> {
    let mut backend = desktop::open(check)?;
    let windows = backend.windows(check)?;
    let chosen = choose_locator(&windows, app_id, title)?;
    backend.activate(chosen, check)?;
    check()?;
    Ok(json!({"dispatched": true, "foregroundChanged": Value::Null}))
}

fn optional_window(params: &Value) -> Result<Option<&str>, Failure> {
    match params.get("windowId") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) if !id.is_empty() => Ok(Some(id)),
        Some(_) => Err(("INVALID_ARGUMENT", "Invalid windowId")),
    }
}

fn activation_row<'a>(
    target: &'a TargetWindow,
    window: Option<&str>,
) -> Result<&'a Value, Failure> {
    if let Some(id) = window {
        return target.row(id);
    }
    target
        .visible_rows()
        .filter_map(|row| area(row).map(|area| (row, area)))
        .max_by_key(|(_, area)| *area)
        .map(|(row, _)| row)
        .ok_or(MISSING)
}

fn visual_window_matches(
    authorization: &str,
    epoch: u64,
    window: Option<&str>,
) -> Result<(), Failure> {
    if window.is_some_and(|id| id != crate::current_visual::window_id(authorization, epoch)) {
        return Err(("WINDOW_NOT_FOUND", "Select the current display window"));
    }
    Ok(())
}

/// Bring an application's window to the foreground on the Current Desktop.
/// Only a desktop backend that owns focus may authorize this operation, and
/// success requires that backend to observe the selected window active.
pub fn activate(
    worlds: &mut Registry,
    params: &Value,
    check: crate::capture::Check<'_>,
) -> Result<Value, Failure> {
    let handle = params["appHandle"].as_str().ok_or(ACCESS)?;
    let world = worlds.owner(handle).ok_or(ACCESS)?;
    if world.id() != WorldId::CurrentDesktop {
        return Err((
            "UNSUPPORTED_OPERATION",
            "Activation is available only on the Current Desktop",
        ));
    }
    let bus = world.bus().cloned();
    let (_, app) = world.resolve(handle).ok_or(ACCESS)?;
    let display_name = app.name.clone();
    let authorization = app.authorization.clone();
    let epoch = app.epoch;
    let target = app.target.clone();
    let requested = optional_window(params)?;
    if let Target::DesktopVisual { app_id, title } = &target {
        visual_window_matches(&authorization, epoch, requested)?;
        return activate_locator(app_id, title, check);
    }
    let Target::Atspi {
        peer,
        pid,
        executable,
        ..
    } = target
    else {
        return Err(match target {
            Target::Pending { .. } => ACCESS,
            Target::DesktopVisual { .. } => unreachable!(),
            Target::Atspi { .. } => unreachable!(),
        });
    };
    let bus = bus.ok_or(LOST)?;
    let target = TargetWindow::read(&bus, &peer, &display_name, pid, &executable, check)?;
    let row = activation_row(&target, requested)?;
    let mut backend = desktop::open(check)?;
    let windows = backend.windows(check)?;
    if let Some(focused) = active(&windows)? {
        if confirms(&target, &windows, focused, requested.map(|_| row))? {
            let reported = if requested.is_some() {
                Some(row)
            } else {
                row_for_active(&target, &windows, focused)
            };
            return Ok(action(false, false, reported));
        }
    }
    let chosen = activation_window(&target, &windows, row)?.clone();
    backend.activate(&chosen, check)?;
    wait_for(backend.as_mut(), &chosen.id, check)?;
    Ok(action(true, true, Some(row)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target_with_rows(rows: Vec<Value>) -> TargetWindow {
        TargetWindow {
            pid: 7,
            rows,
            app_ids: HashSet::from(["editor".to_string()]),
        }
    }

    fn row(id: &str, label: &str, width: u64, height: u64) -> Value {
        json!({
            "windowId": id,
            "title": label,
            "isOnScreen": true,
            "bounds": {"x": 0, "y": 0, "width": width, "height": height}
        })
    }

    fn wl(app: &str, label: &str, active: bool) -> Window {
        Window {
            id: "wlr:1".into(),
            title: label.into(),
            app_id: Some(app.into()),
            pid: None,
            active,
            minimized: false,
            width: None,
            height: None,
        }
    }

    fn x11(pid: u32, label: &str, width: u32, height: u32, active: bool) -> Window {
        Window {
            id: "x11:1".into(),
            title: label.into(),
            app_id: None,
            pid: Some(pid),
            active,
            minimized: false,
            width: Some(width),
            height: Some(height),
        }
    }

    #[test]
    fn exactly_one_active_window_is_authoritative() {
        let wl = wl("editor", "Draft", true);
        assert_eq!(active(std::slice::from_ref(&wl)), Ok(Some(&wl)));
        let mut second = wl.clone();
        second.id = "wlr:2".into();
        assert_eq!(active(&[wl.clone(), second]), Err(FOCUS_UNAVAILABLE));
        assert_eq!(active(&[]), Ok(None));
        let mut hidden = wl;
        hidden.minimized = true;
        assert_eq!(active(&[hidden]), Ok(None));
    }

    #[test]
    fn wlroots_requires_matching_app_id_unique_title_and_selected_row() {
        let row_a = row("a", "Draft", 800, 600);
        let row_b = row("b", "Preview", 800, 600);
        let target = target_with_rows(vec![row_a.clone(), row_b.clone()]);
        let focused = wl("editor", "Draft", true);
        let windows = vec![focused.clone()];
        assert_eq!(
            wlroots_confirms(&target, &windows, &focused, None),
            Ok(true)
        );
        assert_eq!(
            wlroots_confirms(&target, &windows, &focused, Some(&row_a)),
            Ok(true)
        );
        assert_eq!(
            wlroots_confirms(&target, &windows, &focused, Some(&row_b)),
            Ok(false)
        );
        let wrong = wl("other", "Draft", true);
        assert_eq!(
            wlroots_confirms(&target, std::slice::from_ref(&wrong), &wrong, None),
            Ok(false)
        );
        let mut duplicate = focused.clone();
        duplicate.id = "wlr:2".into();
        assert_eq!(
            wlroots_confirms(
                &target,
                &[focused.clone(), duplicate.clone()],
                &focused,
                None
            ),
            Err(FOCUS_UNAVAILABLE)
        );
        let missing = row("a", "Stale", 800, 600);
        assert_eq!(
            wlroots_confirms(&target_with_rows(vec![missing]), &windows, &focused, None),
            Ok(false)
        );
    }

    #[test]
    fn x11_checks_pid_and_exact_row_geometry_when_window_selected() {
        let row_a = row("a", "Draft", 800, 600);
        let row_b = row("b", "Draft", 801, 600);
        let target = target_with_rows(vec![row_a.clone(), row_b.clone()]);
        let focused = x11(7, "Draft", 800, 600, true);
        assert_eq!(x11_confirms(&target, &focused, None), Ok(true));
        assert_eq!(x11_confirms(&target, &focused, Some(&row_a)), Ok(true));
        assert_eq!(x11_confirms(&target, &focused, Some(&row_b)), Ok(false));
        let other_pid = x11(8, "Draft", 800, 600, true);
        assert_eq!(x11_confirms(&target, &other_pid, None), Ok(false));
        let duplicate_target = target_with_rows(vec![row_a.clone(), row_a.clone()]);
        assert_eq!(
            x11_confirms(&duplicate_target, &focused, Some(&row_a)),
            Err(FOCUS_UNAVAILABLE)
        );
    }

    #[test]
    fn activation_never_guesses_between_ambiguous_wlroots_windows() {
        let first = row("a", "Draft", 800, 600);
        let target = target_with_rows(vec![first.clone()]);
        let focused = wl("editor", "Draft", false);
        assert_eq!(
            activation_window(&target, std::slice::from_ref(&focused), &first),
            Ok(&focused)
        );
        let mut duplicate = focused.clone();
        duplicate.id = "wlr:2".into();
        assert_eq!(
            activation_window(&target, &[focused.clone(), duplicate], &first),
            Err(ACTIVATION_FAILED)
        );
        let other_app = wl("other", "Draft", false);
        assert_eq!(
            activation_window(&target, &[focused.clone(), other_app], &first),
            Err(ACTIVATION_FAILED)
        );
        let ambiguous = target_with_rows(vec![first.clone(), row("b", "Draft", 600, 400)]);
        assert_eq!(
            activation_window(&ambiguous, std::slice::from_ref(&focused), &first),
            Err(ACTIVATION_FAILED)
        );
        let stale_row = row("a", "Other", 800, 600);
        assert_eq!(
            activation_window(&target, &[focused], &stale_row),
            Err(ACTIVATION_FAILED)
        );
    }

    #[test]
    fn x11_activation_uses_exact_window_or_a_single_process_candidate() {
        let selected = row("a", "Draft", 800, 600);
        let target = target_with_rows(vec![selected.clone()]);
        let only = x11(7, "Renamed", 800, 600, false);
        assert_eq!(
            activation_window(&target, std::slice::from_ref(&only), &selected),
            Ok(&only)
        );
        let exact = x11(7, "Draft", 800, 600, false);
        let other = x11(7, "Preview", 400, 300, false);
        assert_eq!(
            activation_window(&target, &[other.clone(), exact.clone()], &selected),
            Ok(&exact)
        );
        assert_eq!(
            activation_window(&target, &[only, other], &selected),
            Err(ACTIVATION_FAILED)
        );
    }

    #[test]
    fn visual_hint_lookup_uses_title_then_app_id_without_verifying_focus() {
        let mut renamed = wl("editor", "Renamed", false);
        renamed.id = "wlr:a".into();
        assert_eq!(
            choose_locator(&[renamed.clone()], "editor", "Old Title"),
            Ok(&renamed)
        );
        let mut second = renamed.clone();
        second.id = "wlr:b".into();
        assert_eq!(
            choose_locator(&[renamed.clone(), second.clone()], "editor", "Old Title"),
            Err((
                "AMBIGUOUS_APP",
                "Multiple current windows match this title or application ID hint"
            ))
        );
        second.active = true;
        assert_eq!(
            choose_locator(&[renamed.clone(), second.clone()], "editor", "Old Title"),
            Ok(&second)
        );
        assert_eq!(
            choose_locator(&[renamed], "editor", "").map(|window| window.id.as_str()),
            Ok("wlr:a")
        );
        let mut x = x11(7, "Notes", 800, 600, false);
        x.app_id = None;
        assert_eq!(choose_locator(&[x.clone()], "", "Notes"), Ok(&x));
        assert_eq!(
            choose_locator(&[x], "", "Other").unwrap_err().0,
            "WINDOW_NOT_FOUND"
        );
    }

    #[test]
    fn requested_window_selects_only_that_visible_row() {
        let small = row("a", "Draft", 400, 300);
        let large = row("b", "Preview", 800, 600);
        let mut hidden = row("c", "Hidden", 1600, 1200);
        hidden["isOnScreen"] = json!(false);
        let target = target_with_rows(vec![small.clone(), large.clone(), hidden]);
        assert_eq!(activation_row(&target, None), Ok(&large));
        assert_eq!(activation_row(&target, Some("a")), Ok(&small));
        assert_eq!(
            activation_row(&target, Some("missing")).unwrap_err().0,
            "WINDOW_NOT_FOUND"
        );
        assert_eq!(
            activation_row(&target, Some("c")).unwrap_err().0,
            "WINDOW_CHANGED"
        );
        assert_eq!(optional_window(&json!({})), Ok(None));
        assert_eq!(optional_window(&json!({"windowId":null})), Ok(None));
        assert_eq!(optional_window(&json!({"windowId":"a"})), Ok(Some("a")));
        assert!(optional_window(&json!({"windowId":""})).is_err());
        assert!(optional_window(&json!({"windowId":3})).is_err());
    }

    #[test]
    fn visual_activation_binds_requested_id_to_the_current_grant_epoch() {
        let id = crate::current_visual::window_id("grant-a", 2);
        assert_eq!(visual_window_matches("grant-a", 2, None), Ok(()));
        assert_eq!(visual_window_matches("grant-a", 2, Some(&id)), Ok(()));
        for (auth, epoch, window) in [
            ("grant-b", 2, id.as_str()),
            ("grant-a", 3, id.as_str()),
            ("grant-a", 2, "foreign"),
        ] {
            assert_eq!(
                visual_window_matches(auth, epoch, Some(window))
                    .unwrap_err()
                    .0,
                "WINDOW_NOT_FOUND"
            );
        }
    }
}
