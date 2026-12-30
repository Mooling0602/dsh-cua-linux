//! Best-effort Current Desktop visual access.
//!
//! A title or application ID is only a locator for a fresh compositor lookup.
//! Observation is a whole output selected by the user through ScreenCast; it
//! does not attest a window, process, foreground state, or click target.
use crate::{
    apps::Failure,
    atspi::Bus,
    capture::{self, Check, Frame, Placement},
    desktop::{self, Window},
    portal::{forget_saved_restore_token, OutputInfo, OutputSession},
    tree::Snapshot,
    world::{digest, nonce, Application, Target, WorldId, Worlds},
};
use serde_json::{json, Value};

const MISSING: Failure = (
    "WINDOW_NOT_FOUND",
    "Use the display window ID returned by listWindows for this application",
);

pub type Registry = Worlds<Bus, Snapshot, Frame>;

/// One fresh locator for a window currently reported by the desktop backend.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub id: String,
    pub name: String,
    pub app_id: String,
    pub title: String,
}

impl Candidate {
    pub fn selected(&self, selector: &str) -> bool {
        selector == self.id
            || selector == self.name
            || (!self.app_id.is_empty() && selector == self.app_id)
            || (!self.title.is_empty() && selector == self.title)
    }

    pub fn target(&self) -> Target {
        Target::DesktopVisual {
            app_id: self.app_id.clone(),
            title: self.title.clone(),
        }
    }
}

/// Derive locators from a fresh backend window snapshot. This intentionally
/// carries no PID, start ticks, geometry, workspace, or persistent window ID.
pub fn candidates_from(windows: &[Window]) -> Vec<Candidate> {
    let mut rows = Vec::new();
    for window in windows {
        let app_id = window.app_id.clone().unwrap_or_default();
        let title = window.title.clone();
        if app_id.trim().is_empty() && title.trim().is_empty() {
            continue;
        }
        let name = if title.trim().is_empty() {
            app_id.clone()
        } else {
            title.clone()
        };
        let id = digest(&["linux-current-visual-locator-v1", &app_id, &title]);
        rows.push(Candidate {
            id,
            name,
            app_id,
            title,
        });
    }
    rows.sort_by(|a, b| (&a.app_id, &a.title).cmp(&(&b.app_id, &b.title)));
    rows.dedup_by(|a, b| a.app_id == b.app_id && a.title == b.title);
    rows
}

pub fn candidates(check: Check<'_>) -> Result<Vec<Candidate>, Failure> {
    let mut backend = desktop::open(check)?;
    let windows = backend.windows(check)?;
    check()?;
    Ok(candidates_from(&windows))
}

/// Handle-scoped observation ID for the whole-output display surface.
/// It is not derived from a native window and is not stable across grants.
pub fn window_id(authorization: &str, epoch: u64) -> String {
    digest(&[
        "linux-current-output-window-v1",
        authorization,
        &epoch.to_string(),
    ])
}

#[derive(Default)]
pub struct Display {
    session: Option<OutputSession>,
    persist: bool,
}

impl Display {
    pub fn new(persist: bool) -> Self {
        if !persist {
            Self::forget_token();
        }
        Self {
            session: None,
            persist,
        }
    }

    /// An already selected output stays open. Only future opens use this policy.
    pub fn set_persistence(&mut self, persist: bool) {
        if self.persist != persist {
            self.persist = persist;
            if !persist {
                Self::forget_token();
            }
        }
    }

    fn forget_token() {
        if forget_saved_restore_token().is_err() {
            eprintln!("Could not remove saved screen capture authorization");
        }
    }
}

fn bounds(display: &Display) -> Value {
    display
        .session
        .as_ref()
        .map(|session| session.info().bounds())
        .unwrap_or_else(|| json!({"x":0,"y":0,"width":0,"height":0}))
}

fn window_row(app: &Application<Snapshot, Frame>, display: &Display) -> Value {
    json!({
        "windowId": window_id(&app.authorization, app.epoch),
        "title": "Selected display",
        "appName": app.name,
        "bounds": bounds(display),
        "isOnScreen": true,
        "onCurrentSpace": Value::Null,
    })
}

fn output_placement(id: &str, name: &str, info: &OutputInfo) -> Placement {
    Placement {
        id: id.to_owned(),
        pid: 0,
        title: "Selected display".into(),
        app: name.to_owned(),
        x: info.position.0,
        y: info.position.1,
        width: u32::try_from(info.size.0).unwrap_or(0),
        height: u32::try_from(info.size.1).unwrap_or(0),
        visible: true,
        native: true,
    }
}

pub fn route(
    worlds: &mut Registry,
    display: &mut Display,
    method: &str,
    p: &Value,
    limit: usize,
    check: Check<'_>,
) -> Option<Result<Value, Failure>> {
    let handle = p["appHandle"].as_str()?;
    let owner = worlds.owner(handle)?;
    if owner.id() != WorldId::CurrentDesktop {
        return None;
    }
    let (_, app) = owner.resolve(handle)?;
    if !matches!(app.target, Target::DesktopVisual { .. }) {
        return None;
    }
    Some(operation(display, app, method, p, limit, check))
}

fn operation(
    display: &mut Display,
    app: &mut Application<Snapshot, Frame>,
    method: &str,
    p: &Value,
    limit: usize,
    check: Check<'_>,
) -> Result<Value, Failure> {
    let id = window_id(&app.authorization, app.epoch);
    match method {
        "listWindows" => Ok(json!([window_row(app, display)])),
        "getState" => {
            if !p["windowId"].is_null() && p["windowId"].as_str() != Some(id.as_str()) {
                return Err(MISSING);
            }
            app.snapshot = None;
            let snapshot = nonce().map_err(|_| capture::FAILED)?;
            Ok(json!({
                "appHandle": p["appHandle"],
                "windowId": p["windowId"],
                "snapshotId": snapshot,
                "tree": format!(
                    "Current Desktop display observation for {} — title/app ID is only a locator; no accessibility tree or verified window ownership. Capture and inspect a fresh screenshot.",
                    app.name
                ),
                "windows": [window_row(app, display)],
                "truncated": false,
            }))
        }
        "screenshot" => {
            if p["windowId"].as_str() != Some(id.as_str()) {
                return Err(MISSING);
            }
            app.frame = None;
            let mut session = display.session.take();
            let outcome = (|| -> Result<(Value, OutputInfo), Failure> {
                if session.is_none() {
                    session = Some(OutputSession::open(display.persist, check)?);
                }
                let active = session.as_ref().ok_or(capture::FAILED)?;
                let bytes = active.capture(limit, check)?;
                let info = active.info().clone();
                let result = capture::output_screenshot(&bytes, &id, &info.bounds())?;
                Ok((result, info))
            })();
            match outcome {
                Ok((result, info)) => {
                    display.session = session;
                    app.frame = Some(Frame {
                        world: WorldId::CurrentDesktop,
                        window: id.clone(),
                        placement: output_placement(&id, &app.name, &info),
                        bounds: info.bounds(),
                    });
                    Ok(result)
                }
                Err(error) => {
                    // A failed frame may belong to a stale/revoked stream.
                    // Drop it; a later explicit capture asks again.
                    display.session = None;
                    Err(error)
                }
            }
        }
        _ => Err((
            "UNSUPPORTED_OPERATION",
            "Current Desktop visual access has no accessibility tree; use display screenshots and permitted input",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: Option<&str>, title: &str) -> Window {
        Window {
            id: "wlr:1".into(),
            title: title.into(),
            app_id: id.map(str::to_owned),
            pid: None,
            active: false,
            minimized: false,
            width: None,
            height: None,
        }
    }

    #[test]
    fn locators_use_app_id_then_title_without_process_identity() {
        let rows = candidates_from(&[
            window(Some("editor"), "Draft"),
            window(Some("editor"), "Preview"),
            window(None, "Notes"),
            window(None, "Notes"),
            window(Some(""), "   "),
        ]);
        assert_eq!(rows.len(), 3);
        let draft = rows.iter().find(|row| row.title == "Draft").unwrap();
        let preview = rows.iter().find(|row| row.title == "Preview").unwrap();
        let notes = rows.iter().find(|row| row.title == "Notes").unwrap();
        assert_eq!(draft.app_id, "editor");
        assert_eq!(draft.name, "Draft");
        assert!(draft.selected(&draft.id));
        assert!(draft.selected("editor"));
        assert!(draft.selected("Draft"));
        assert_eq!(preview.app_id, "editor");
        assert_ne!(draft.id, preview.id);
        assert_eq!(notes.app_id, "");
        assert_eq!(notes.name, "Notes");
        assert_eq!(
            draft.target(),
            Target::DesktopVisual {
                app_id: "editor".into(),
                title: "Draft".into()
            }
        );
    }

    #[test]
    fn display_window_ids_are_grant_and_epoch_scoped() {
        let first = window_id("grant-a", 0);
        assert_eq!(first, window_id("grant-a", 0));
        assert_ne!(first, window_id("grant-b", 0));
        assert_ne!(first, window_id("grant-a", 1));
    }

    #[test]
    fn display_routes_expose_one_unverified_output_window_without_prompting() {
        let mut worlds = Registry::default();
        let handle = worlds
            .current
            .select(
                Target::DesktopVisual {
                    app_id: "editor".into(),
                    title: "Draft".into(),
                },
                "Draft".into(),
                "locator",
            )
            .unwrap();
        let mut display = Display::default();
        let no_portal = || panic!("listing windows or state must not open Portal");
        let rows = route(
            &mut worlds,
            &mut display,
            "listWindows",
            &json!({"appHandle":handle}),
            4096,
            &no_portal,
        )
        .unwrap()
        .unwrap();
        let window_id = rows[0]["windowId"].as_str().unwrap().to_owned();
        assert_eq!(rows[0]["title"], "Selected display");
        assert_eq!(rows[0]["bounds"], json!({"x":0,"y":0,"width":0,"height":0}));
        let state = route(
            &mut worlds,
            &mut display,
            "getState",
            &json!({"appHandle":handle,"windowId":window_id}),
            4096,
            &no_portal,
        )
        .unwrap()
        .unwrap();
        assert_eq!(state["windows"][0]["windowId"], window_id);
        assert_eq!(state["truncated"], false);
        assert_eq!(
            route(
                &mut worlds,
                &mut display,
                "getState",
                &json!({"appHandle":handle,"windowId":"foreign"}),
                4096,
                &no_portal
            )
            .unwrap(),
            Err(MISSING)
        );
        assert_eq!(
            route(
                &mut worlds,
                &mut display,
                "screenshot",
                &json!({"appHandle":handle,"windowId":"foreign"}),
                4096,
                &no_portal
            )
            .unwrap(),
            Err(MISSING)
        );
        assert_eq!(
            route(
                &mut worlds,
                &mut display,
                "invoke",
                &json!({"appHandle":handle}),
                4096,
                &no_portal
            )
            .unwrap()
            .unwrap_err()
            .0,
            "UNSUPPORTED_OPERATION"
        );
    }
}
