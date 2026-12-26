//! Validate entire input requests before opening a device or moving a pointer.
use crate::apps::Failure;
pub const INVALID: Failure = ("INVALID_ARGUMENT", "Unsupported key or text");
use serde_json::Value;

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Action<'a> {
    Text(&'a str),
    Key {
        code: u32,
        mask: u32,
        down: Option<bool>,
    },
    Button(u32, bool),
    Move,
    MoveBy {
        dx: i32,
        dy: i32,
    },
    Click {
        button: u32,
        count: u64,
        hold_ms: u64,
    },
}

/// The only two pointer coordinate systems that may reach a device.
#[derive(Debug, PartialEq)]
pub enum Pointer {
    /// Current Desktop position as a fraction of the union of enabled outputs.
    Fraction(f64, f64),
}

/// A device is only opened after the request has been fully validated.
pub trait InputDevice {
    fn press_key(&mut self, code: u32, down: bool, mask: u32) -> Result<(), Failure>;
    fn tap_key(
        &mut self,
        code: u32,
        mask: u32,
        check: crate::capture::Check<'_>,
    ) -> Result<(), Failure>;
    fn write_text(&mut self, text: &str, check: crate::capture::Check<'_>) -> Result<(), Failure>;
    fn press_button(&mut self, code: u32, down: bool) -> Result<(), Failure>;
    fn ensure_unpressed(&self, code: u32) -> Result<(), Failure>;
    fn move_pointer(&mut self, position: Pointer) -> Result<(), Failure>;
    fn move_pointer_by(&mut self, dx: i32, dy: i32) -> Result<(), Failure>;
}

impl InputDevice for crate::uinput::Device {
    fn press_key(&mut self, code: u32, down: bool, mask: u32) -> Result<(), Failure> {
        crate::uinput::Device::key(self, code, down, mask)
    }
    fn tap_key(
        &mut self,
        code: u32,
        mask: u32,
        check: crate::capture::Check<'_>,
    ) -> Result<(), Failure> {
        crate::uinput::Device::press(self, code, mask, check)
    }
    fn write_text(&mut self, text: &str, check: crate::capture::Check<'_>) -> Result<(), Failure> {
        crate::uinput::Device::type_text(self, text, check)
    }
    fn press_button(&mut self, code: u32, down: bool) -> Result<(), Failure> {
        crate::uinput::Device::button(self, code, down)
    }
    fn ensure_unpressed(&self, code: u32) -> Result<(), Failure> {
        crate::uinput::Device::ensure_free(self, code)
    }
    fn move_pointer(&mut self, position: Pointer) -> Result<(), Failure> {
        match position {
            Pointer::Fraction(fx, fy) => crate::uinput::Device::motion(self, fx, fy),
        }
    }
    fn move_pointer_by(&mut self, dx: i32, dy: i32) -> Result<(), Failure> {
        crate::uinput::Device::motion_by(self, dx, dy)
    }
}

fn execute(
    device: &mut dyn InputDevice,
    action: Action,
    pointer: Option<Pointer>,
    check: crate::capture::Check<'_>,
) -> Result<Value, Failure> {
    use serde_json::json;
    match action {
        Action::Text(text) => {
            device.write_text(text, check)?;
            Ok(json!({"dispatched": true}))
        }
        Action::Key {
            code,
            mask,
            down: Some(down),
        } => {
            device.press_key(code, down, mask)?;
            Ok(json!({"dispatched": true}))
        }
        Action::Key {
            code,
            mask,
            down: None,
        } => {
            device.tap_key(code, mask, check)?;
            Ok(json!({"dispatched": true}))
        }
        Action::Button(code, down) => {
            device.press_button(code, down)?;
            Ok(json!({"dispatched": true}))
        }
        Action::MoveBy { dx, dy } => {
            check()?;
            device.move_pointer_by(dx, dy)?;
            Ok(json!({
                "dispatched": true,
                "hoverRoute": "system-pointer",
                "systemPointerMoved": dx != 0 || dy != 0
            }))
        }
        Action::Move | Action::Click { .. } => {
            let position = pointer.ok_or(crate::capture::REQUIRED)?;
            if let Action::Click { button, .. } = action {
                device.ensure_unpressed(button)?;
            }
            device.move_pointer(position)?;
            let Action::Click {
                button,
                count,
                hold_ms,
            } = action
            else {
                return Ok(
                    json!({"dispatched": true, "hoverRoute": "system-pointer", "systemPointerMoved": true}),
                );
            };
            for _ in 0..count {
                check()?;
                let held = device
                    .press_button(button, true)
                    .and_then(|_| wait(hold_ms, check));
                held.and(device.press_button(button, false))?;
                wait(50, check)?;
            }
            Ok(json!({"dispatched": true}))
        }
    }
}

pub fn us_key(name: &str) -> Result<(u32, u32), Failure> {
    if name.len() == 1 {
        for (base, plain, shifted) in [
            (2, "1234567890-=", "!@#$%^&*()_+"),
            (16, "qwertyuiop[]", "QWERTYUIOP{}"),
            (30, "asdfghjkl;'`", "ASDFGHJKL:\"~"),
            (43, "\\zxcvbnm,./", "|ZXCVBNM<>?"),
        ] {
            for (row, mask) in [(plain, 0), (shifted, 1)] {
                if let Some(i) = row.find(name) {
                    return Ok((base + i as u32, mask));
                }
            }
        }
    }
    let code = match name.to_ascii_lowercase().as_str() {
        "enter" | "return" | "\n" | "\r" => 28,
        "esc" | "escape" => 1,
        "tab" | "\t" => 15,
        "backspace" => 14,
        "space" | " " => 57,
        "delete" => 111,
        "insert" => 110,
        "home" => 102,
        "end" => 107,
        "pageup" => 104,
        "pagedown" => 109,
        "up" | "arrowup" => 103,
        "down" | "arrowdown" => 108,
        "left" | "arrowleft" => 105,
        "right" | "arrowright" => 106,
        "capslock" => 58,
        "shift" => 42,
        "ctrl" | "control" => 29,
        "alt" => 56,
        "meta" | "super" => 125,
        "f10" => 68,
        "f11" => 87,
        "f12" => 88,
        f if matches!(f.as_bytes(), [b'f', b'1'..=b'9']) => 58 + u32::from(f.as_bytes()[1] - b'0'),
        _ => return Err(INVALID),
    };
    Ok((code, 0))
}

pub fn parse<'a>(method: &str, p: &'a Value) -> Result<Action<'a>, Failure> {
    let direction = || match p["direction"].as_str() {
        Some("up") => Ok(false),
        Some("down") => Ok(true),
        _ => Err(INVALID),
    };
    let button = || match p.get("mouseButton").map(Value::as_str) {
        None if method == "click" => Ok(272),
        Some(Some("left")) => Ok(272),
        Some(Some("right")) => Ok(273),
        Some(Some("middle")) => Ok(274),
        _ => Err(("INVALID_ARGUMENT", "Invalid mouse button")),
    };
    Ok(match method {
        "typeText" => Action::Text(
            p["text"]
                .as_str()
                .filter(|s| {
                    !s.chars()
                        .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
                })
                .ok_or(INVALID)?,
        ),
        "pressKey" | "sendKeyEvent" => {
            let (code, mut mask) = us_key(p["key"].as_str().ok_or(INVALID)?)?;
            if let Some(mods) = p.get("modifiers") {
                for m in mods.as_array().ok_or(INVALID)? {
                    mask |= match m.as_str().ok_or(INVALID)?.to_ascii_lowercase().as_str() {
                        "shift" => 1,
                        "ctrl" | "control" => 4,
                        "alt" => 8,
                        "meta" | "super" => 64,
                        _ => return Err(INVALID),
                    };
                }
            }
            Action::Key {
                code,
                mask,
                down: if method == "pressKey" {
                    None
                } else {
                    Some(direction()?)
                },
            }
        }
        "toggleMouse" => Action::Button(button()?, direction()?),
        "mouseMove" => match p.get("moveBy") {
            None => Action::Move,
            Some(Value::Bool(true)) => {
                const BAD: Failure = (
                    "INVALID_ARGUMENT",
                    "moveBy requires signed 32-bit [dx, dy] for one window",
                );
                if [
                    "appHandle",
                    "windowId",
                    "x",
                    "y",
                    "moveBy",
                    "useSystemInput",
                ]
                .iter()
                .any(|key| p.get(*key).is_none())
                    || p.as_object().is_some_and(|p| {
                        p.keys().any(|key| {
                            ![
                                "appHandle",
                                "windowId",
                                "x",
                                "y",
                                "moveBy",
                                "useSystemInput",
                            ]
                            .contains(&key.as_str())
                        })
                    })
                    || !p["windowId"]
                        .as_str()
                        .is_some_and(|window| !window.is_empty())
                {
                    return Err(BAD);
                }
                let signed = |key: &str| -> Result<i32, Failure> {
                    p[key]
                        .as_i64()
                        .and_then(|value| i32::try_from(value).ok())
                        .ok_or(BAD)
                };
                Action::MoveBy {
                    dx: signed("x")?,
                    dy: signed("y")?,
                }
            }
            Some(_) => return Err(("INVALID_ARGUMENT", "moveBy must be true")),
        },
        "click" => {
            let number =
                |k: &str, default| p.get(k).map_or(Ok(default), |v| v.as_u64().ok_or(INVALID));
            let count = number("clickCount", 1)?;
            let hold_ms = number("holdMs", 0)?;
            if !(1..=2).contains(&count) || hold_ms > 5000 {
                return Err(("INVALID_ARGUMENT", "Invalid click count or duration"));
            }
            Action::Click {
                button: button()?,
                count,
                hold_ms: hold_ms.max(20),
            }
        }
        _ => return Err(("UNSUPPORTED_OPERATION", "Unsupported input method")),
    })
}

/// Coordinates belong only to the indicated output, never to both desktops.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointerHint {
    pub world: crate::world::WorldId,
    pub x: f64,
    pub y: f64,
    pub action: &'static str,
}

pub fn route(
    worlds: &mut crate::launch::Registry,
    current: &mut Option<crate::uinput::Device>,
    method: &str,
    p: &Value,
    check: crate::capture::Check<'_>,
) -> Result<Value, Failure> {
    route_traced(worlds, current, method, p, check).0
}

/// Like `route`, also returning the optional indicator hint after a
/// successful dispatch. The hint never influences whether the input ran.
pub fn route_traced(
    worlds: &mut crate::launch::Registry,
    current: &mut Option<crate::uinput::Device>,
    method: &str,
    p: &Value,
    check: crate::capture::Check<'_>,
) -> (Result<Value, Failure>, Option<PointerHint>) {
    let mut hint = None;
    let result = route_internal(worlds, current, method, p, check, &mut hint);
    (result, hint)
}

fn route_internal(
    worlds: &mut crate::launch::Registry,
    current: &mut Option<crate::uinput::Device>,
    method: &str,
    p: &Value,
    check: crate::capture::Check<'_>,
    hint: &mut Option<PointerHint>,
) -> Result<Value, Failure> {
    use crate::{capture, world::Target};
    const ACCESS: Failure = ("APP_ACCESS_REQUIRED", "Select the application first");
    let h = p["appHandle"].as_str().ok_or(ACCESS)?;
    let owner = worlds.owner(h).ok_or(ACCESS)?;
    let (bus, app) = owner.resolve(h).ok_or(ACCESS)?;
    if matches!(app.target, Target::Pending { .. }) {
        return Err(ACCESS);
    }
    if p["useSystemInput"].as_bool() != Some(true) {
        return Err((
            "UNSUPPORTED_OPERATION",
            "System input is not enabled for this session",
        ));
    }
    let action = parse(method, p)?;
    if matches!(action, Action::Text(text) if !crate::uinput::printable_ascii(text)) {
        return Err(INVALID);
    }
    if matches!(action, Action::MoveBy { .. }) && matches!(app.target, Target::DesktopVisual { .. })
    {
        let window = p["windowId"].as_str().ok_or((
            "INVALID_ARGUMENT",
            "moveBy requires one selected display window",
        ))?;
        if window != crate::current_visual::window_id(&app.authorization, app.epoch) {
            return Err((
                "WINDOW_NOT_FOUND",
                "Select the current display window for relative motion",
            ));
        }
    }
    // Relative motion neither needs nor consumes a screenshot frame.
    let frame = if matches!(action, Action::MoveBy { .. }) {
        None
    } else {
        app.frame.take()
    };
    let pointer_needed = matches!(action, Action::Move | Action::Click { .. });
    if pointer_needed && frame.is_none() {
        return Err(capture::REQUIRED);
    }
    if matches!(app.target, Target::DesktopVisual { .. }) {
        route_desktop_visual(frame, action, pointer_needed, p, current, hint, check)
    } else {
        route_current(
            bus,
            app,
            frame,
            action,
            pointer_needed,
            p,
            current,
            hint,
            check,
        )
    }
}

/// Best-effort shared-desktop input for a visual locator. The operating
/// session's input permission is checked by the caller. No focus or target
/// containment is claimed; pointer coordinates are based on the selected
/// output's latest frame and mapped over the current global output layout.
fn route_desktop_visual(
    frame: Option<crate::capture::Frame>,
    action: Action,
    pointer_needed: bool,
    p: &Value,
    current: &mut Option<crate::uinput::Device>,
    hint: &mut Option<PointerHint>,
    check: crate::capture::Check<'_>,
) -> Result<Value, Failure> {
    use crate::capture::{Frame, REQUIRED};
    let (pointer, feedback) = if pointer_needed {
        let frame: &Frame = frame.as_ref().ok_or(REQUIRED)?;
        let layout = crate::desktop::logical_bounds(check)?.ok_or((
            "UNSUPPORTED_OPERATION",
            "Cannot determine current desktop bounds for global pointer input",
        ))?;
        let (pointer, feedback) = desktop_visual_pointer(frame, action, p, layout)?;
        (Some(pointer), Some(feedback))
    } else {
        (None, None)
    };
    check()?;
    if current.is_none() {
        *current = Some(crate::uinput::Device::open(check)?);
    }
    let device = current.as_mut().ok_or((
        "UNSUPPORTED_OPERATION",
        "Current Desktop input device unavailable",
    ))?;
    let result = execute(device, action, pointer, check);
    if result.is_ok() {
        if let Some(feedback) = feedback {
            *hint = Some(feedback);
        }
    }
    result
}

fn desktop_visual_pointer(
    frame: &crate::capture::Frame,
    action: Action<'_>,
    p: &Value,
    layout: crate::desktop::Layout,
) -> Result<(Pointer, PointerHint), Failure> {
    let (x, y) = frame.point(
        p,
        crate::world::WorldId::CurrentDesktop,
        &frame.placement,
        &frame.bounds,
    )?;
    let (fx, fy) = layout.fraction(x, y).ok_or((
        "WINDOW_CHANGED",
        "Pointer coordinate is outside the current output layout",
    ))?;
    Ok((
        Pointer::Fraction(fx, fy),
        PointerHint {
            world: crate::world::WorldId::CurrentDesktop,
            x,
            y,
            action: match action {
                Action::Click { .. } => "click",
                _ => "move",
            },
        },
    ))
}

#[allow(clippy::too_many_arguments)]
fn route_current(
    bus: Option<&crate::atspi::Bus>,
    app: &mut crate::world::Application<crate::tree::Snapshot, crate::capture::Frame>,
    _frame: Option<crate::capture::Frame>,
    action: Action,
    pointer_needed: bool,
    p: &Value,
    current: &mut Option<crate::uinput::Device>,
    _hint: &mut Option<PointerHint>,
    check: crate::capture::Check<'_>,
) -> Result<Value, Failure> {
    use crate::world::Target;
    const ACCESS: Failure = ("APP_ACCESS_REQUIRED", "Select the application first");
    // A foreground keyboard target does not establish where the pointer is.
    if pointer_needed || matches!(action, Action::Button(..)) {
        return Err(crate::capture::REQUIRED);
    }
    let (pid, peer, executable) = match &app.target {
        Target::Atspi {
            peer,
            pid,
            executable,
            ..
        } => (*pid, peer, executable),
        Target::Pending { .. } | Target::DesktopVisual { .. } => return Err(ACCESS),
    };
    let wanted = (!p["windowId"].is_null())
        .then(|| p["windowId"].as_str().ok_or(crate::capture::CHANGED))
        .transpose()?;
    let device = foreground_device(
        current,
        || crate::focus::require_foreground(bus, peer, &app.name, pid, executable, wanted, check),
        || crate::uinput::Device::open(check),
    )?;
    check()?;
    execute(device, action, None, check)
}

fn foreground_device<D>(
    current: &mut Option<D>,
    mut verify: impl FnMut() -> Result<(), Failure>,
    open: impl FnOnce() -> Result<D, Failure>,
) -> Result<&mut D, Failure> {
    verify()?;
    if let Some(device) = current {
        return Ok(device);
    }
    // Device discovery waits for the compositor. The user may have switched
    // windows meanwhile; drop the new device without dispatching in that case.
    let device = open()?;
    verify()?;
    Ok(current.insert(device))
}

pub(crate) fn wait(ms: u64, check: crate::capture::Check<'_>) -> Result<(), Failure> {
    use std::time::{Duration, Instant};
    let end = Instant::now() + Duration::from_millis(ms);
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        check()?;
        std::thread::sleep(left.min(Duration::from_millis(10)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    #[derive(Debug, PartialEq)]
    enum Ev {
        Key(u32, bool, u32),
        Tap(u32, u32),
        Button(u32, bool),
        Move(Pointer),
        MoveBy(i32, i32),
        Text(String),
    }
    #[derive(Default)]
    struct Fake {
        events: Vec<Ev>,
        held: BTreeSet<u32>,
    }
    impl InputDevice for Fake {
        fn press_key(&mut self, code: u32, down: bool, mask: u32) -> Result<(), Failure> {
            self.events.push(Ev::Key(code, down, mask));
            Ok(())
        }
        fn tap_key(
            &mut self,
            code: u32,
            mask: u32,
            _check: crate::capture::Check<'_>,
        ) -> Result<(), Failure> {
            self.events.push(Ev::Tap(code, mask));
            Ok(())
        }
        fn write_text(
            &mut self,
            text: &str,
            _check: crate::capture::Check<'_>,
        ) -> Result<(), Failure> {
            self.events.push(Ev::Text(text.to_owned()));
            Ok(())
        }
        fn press_button(&mut self, code: u32, down: bool) -> Result<(), Failure> {
            if self.held.contains(&code) == down {
                return Err(INVALID);
            }
            if down {
                self.held.insert(code);
            } else {
                self.held.remove(&code);
            }
            self.events.push(Ev::Button(code, down));
            Ok(())
        }
        fn ensure_unpressed(&self, code: u32) -> Result<(), Failure> {
            if self.held.contains(&code) {
                Err(INVALID)
            } else {
                Ok(())
            }
        }
        fn move_pointer(&mut self, position: Pointer) -> Result<(), Failure> {
            self.events.push(Ev::Move(position));
            Ok(())
        }
        fn move_pointer_by(&mut self, dx: i32, dy: i32) -> Result<(), Failure> {
            self.events.push(Ev::MoveBy(dx, dy));
            Ok(())
        }
    }
    #[test]
    fn one_shot_pointer_and_cancel_release() {
        use Ev::*;
        let mut d = Fake::default();
        let pos = || Pointer::Fraction(0.1, 0.2);
        let click = Action::Click {
            button: 272,
            count: 2,
            hold_ms: 20,
        };
        assert_eq!(
            execute(&mut d, click, None, &|| Ok(())),
            Err(crate::capture::REQUIRED)
        );
        assert!(d.events.is_empty());
        assert_eq!(
            execute(&mut d, click, Some(pos()), &|| Ok(())).unwrap()["dispatched"],
            true
        );
        assert_eq!(
            d.events,
            [
                Move(pos()),
                Button(272, true),
                Button(272, false),
                Button(272, true),
                Button(272, false)
            ]
        );
        d.events.clear();
        assert_eq!(
            execute(&mut d, click, None, &|| Ok(())),
            Err(crate::capture::REQUIRED)
        );
        assert!(d.events.is_empty());
        d.press_button(272, true).unwrap();
        d.events.clear();
        assert_eq!(
            execute(&mut d, click, Some(pos()), &|| Ok(())),
            Err(INVALID)
        );
        assert!(d.events.is_empty());
        d.press_button(272, false).unwrap();
        d.events.clear();
        let calls = std::cell::Cell::new(0);
        let check = || {
            if calls.replace(calls.get() + 1) > 0 {
                Err(("TIMEOUT", "Cancelled"))
            } else {
                Ok(())
            }
        };
        let result = execute(
            &mut d,
            Action::Click {
                button: 273,
                count: 1,
                hold_ms: 50,
            },
            Some(pos()),
            &check,
        );
        assert_eq!(result, Err(("TIMEOUT", "Cancelled")));
        assert_eq!(
            d.events,
            [Move(pos()), Button(273, true), Button(273, false)]
        );
        assert!(d.held.is_empty());
        d.events.clear();
        execute(&mut d, Action::Text("示例文字"), None, &|| Ok(())).unwrap();
        assert_eq!(d.events, [Text("示例文字".into())]);
    }
    #[test]
    fn current_rejects_non_ascii_and_missing_bus_without_opening_device() {
        use crate::{launch::Registry, world::Target};
        let mut worlds = Registry::default();
        let h = worlds
            .current
            .select(
                Target::Atspi {
                    peer: ":1.1".into(),
                    pid: 42,
                    executable: "test".into(),
                    path: crate::atspi::ROOT.into(),
                },
                "Test".into(),
                "fixture",
            )
            .unwrap();
        let mut current: Option<crate::uinput::Device> = None;
        let check = || panic!("must reject before backend access");
        let p = json!({"appHandle":h,"text":"示例文字","useSystemInput":true});
        assert_eq!(
            route(&mut worlds, &mut current, "typeText", &p, &check),
            Err(INVALID)
        );
        let p = json!({"appHandle":h,"text":"ok","useSystemInput":true});
        assert_eq!(
            route(&mut worlds, &mut current, "typeText", &p, &check)
                .unwrap_err()
                .0,
            "APP_ACCESS_REVOKED"
        );
        assert!(current.is_none());
    }
    #[test]
    fn foreground_must_survive_device_discovery() {
        let mut current = None;
        let mut checks = [Ok(()), Err(crate::focus::NOT_FOCUSED)].into_iter();
        assert_eq!(
            foreground_device(&mut current, || checks.next().unwrap(), || Ok(())),
            Err(crate::focus::NOT_FOCUSED)
        );
        assert!(current.is_none());
        assert_eq!(
            foreground_device(
                &mut current,
                || Err(crate::focus::NOT_FOCUSED),
                || panic!("opened before approval")
            ),
            Err(crate::focus::NOT_FOCUSED)
        );
    }
    #[test]
    fn current_requires_boolean_and_frame_before_device() {
        use crate::{launch::Registry, world::Target};
        let mut worlds = Registry::default();
        let h = worlds
            .current
            .select(
                Target::Atspi {
                    peer: ":1.1".into(),
                    pid: 42,
                    executable: "test".into(),
                    path: crate::atspi::ROOT.into(),
                },
                "Test".into(),
                "fixture",
            )
            .unwrap();
        let button =
            json!({"appHandle":h,"mouseButton":"left","direction":"down","useSystemInput":true});
        assert_eq!(
            route(&mut worlds, &mut None, "toggleMouse", &button, &|| panic!(
                "unexpected backend access"
            )),
            Err(crate::capture::REQUIRED)
        );
        for flag in [
            json!(false),
            json!(1),
            json!("true"),
            Value::Null,
            json!(true),
        ] {
            let p = json!({"appHandle":h,"x":1,"y":2,"useSystemInput":flag});
            let mut current = None;
            let err = route(&mut worlds, &mut current, "click", &p, &|| {
                panic!("unexpected backend access")
            })
            .unwrap_err();
            assert_eq!(
                err.0,
                if flag == true {
                    "SCREENSHOT_REQUIRED"
                } else {
                    "UNSUPPORTED_OPERATION"
                }
            );
        }
    }
    use super::*;
    use serde_json::json;
    #[test]
    fn layout() {
        let keys = (32u8..=126)
            .map(|c| us_key(&(c as char).to_string()).unwrap())
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(keys.len(), 95);
        assert_eq!(us_key("?"), Ok((53, 1)));
        assert_eq!(
            parse(
                "pressKey",
                &json!({"key":"A","modifiers":["ctrl","shift","Control"]})
            ),
            Ok(Action::Key {
                code: 30,
                mask: 5,
                down: None
            })
        );
    }
    #[test]
    fn reject_malformed_before_dispatch() {
        for p in [
            json!({"clickCount":0}),
            json!({"holdMs":5001}),
            json!({"mouseButton":null}),
            json!({"clickCount":1.5}),
        ] {
            assert!(parse("click", &p).is_err());
        }
        assert!(parse("sendKeyEvent", &json!({"key":"a"})).is_err());
        assert!(parse("pressKey", &json!({"key":"a","modifiers":["bogus"]})).is_err());
        assert!(parse("typeText", &json!({"text":"ok\0"})).is_err());
    }

    #[test]
    fn move_by_requires_exact_int32_delta_for_one_window_without_extra_options() {
        let valid = json!({
            "appHandle": "app",
            "windowId": "win",
            "x": -2147483648,
            "y": 2147483647,
            "moveBy": true,
            "useSystemInput": true
        });
        assert_eq!(
            parse("mouseMove", &valid),
            Ok(Action::MoveBy {
                dx: i32::MIN,
                dy: i32::MAX
            })
        );
        assert_eq!(
            parse("mouseMove", &json!({"x": 1, "y": 2})),
            Ok(Action::Move)
        );
        for bad in [
            json!({"appHandle":"app","windowId":"win","x":1,"y":2,"moveBy":false}),
            json!({"appHandle":"app","windowId":"win","x":1,"y":2,"moveBy":"true"}),
            json!({"appHandle":"app","windowId":"win","x":1,"y":2,"moveBy":1}),
            json!({"appHandle":"app","windowId":"","x":1,"y":2,"moveBy":true}),
            json!({"appHandle":"app","x":1,"y":2,"moveBy":true}),
            json!({"appHandle":"app","windowId":"win","y":2,"moveBy":true}),
            json!({"appHandle":"app","windowId":"win","x":2,"moveBy":true}),
            json!({"appHandle":"app","windowId":"win","x":-2147483649_i64,"y":0,"moveBy":true}),
            json!({"appHandle":"app","windowId":"win","x":0,"y":2147483648_i64,"moveBy":true}),
            json!({"appHandle":"app","windowId":"win","x":1.5,"y":2,"moveBy":true}),
            json!({"appHandle":"app","windowId":"win","x":"1","y":2,"moveBy":true}),
            json!({"appHandle":"app","windowId":"win","x":1,"y":2,"moveBy":true,"normalized":false}),
            json!({"appHandle":"app","windowId":"win","x":1,"y":2,"moveBy":true,"relative":false}),
            json!({"appHandle":"app","windowId":"win","x":1,"y":2,"moveBy":true,"elementId":"e"}),
            json!({"appHandle":"app","windowId":"win","x":1,"y":2,"moveBy":true,"snapshotId":"s"}),
        ] {
            assert!(parse("mouseMove", &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn move_by_reports_signed_motion_without_a_pointer_position() {
        use Ev::*;
        let mut d = Fake::default();
        assert_eq!(
            execute(&mut d, Action::MoveBy { dx: -8, dy: 3 }, None, &|| Ok(())),
            Ok(json!({
                "dispatched": true,
                "hoverRoute": "system-pointer",
                "systemPointerMoved": true
            }))
        );
        assert_eq!(d.events, [MoveBy(-8, 3)]);
        d.events.clear();
        assert_eq!(
            execute(&mut d, Action::MoveBy { dx: 0, dy: 0 }, None, &|| Ok(())),
            Ok(json!({
                "dispatched": true,
                "hoverRoute": "system-pointer",
                "systemPointerMoved": false
            }))
        );
        assert_eq!(d.events, [MoveBy(0, 0)]);
        d.events.clear();
        assert_eq!(
            execute(&mut d, Action::MoveBy { dx: 5, dy: 2 }, None, &|| Err((
                "TIMEOUT",
                "Cancelled"
            ))),
            Err(("TIMEOUT", "Cancelled"))
        );
        assert!(d.events.is_empty());
    }

    #[test]
    fn current_visual_input_requires_explicit_gate_and_fresh_frame_before_device() {
        use crate::{launch::Registry, world::Target};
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
        let mut current: Option<crate::uinput::Device> = None;
        let no_backend = || panic!("device or backend cannot be touched before validation");
        for flag in [
            None,
            Some(json!(false)),
            Some(json!(1)),
            Some(json!("true")),
        ] {
            let mut p = json!({"appHandle":handle,"key":"a"});
            if let Some(value) = flag {
                p["useSystemInput"] = value;
            }
            assert_eq!(
                route(&mut worlds, &mut current, "pressKey", &p, &no_backend)
                    .unwrap_err()
                    .0,
                "UNSUPPORTED_OPERATION"
            );
        }
        for method in ["click", "mouseMove"] {
            let p = json!({"appHandle":handle,"x":10,"y":20,"useSystemInput":true,"windowId":"display"});
            assert_eq!(
                route(&mut worlds, &mut current, method, &p, &no_backend),
                Err(crate::capture::REQUIRED)
            );
        }
        let p = json!({"appHandle":handle,"text":"文字","useSystemInput":true});
        assert_eq!(
            route(&mut worlds, &mut current, "typeText", &p, &no_backend),
            Err(INVALID)
        );
        assert!(current.is_none());
    }

    #[test]
    fn visual_move_by_requires_the_current_display_window_without_a_frame() {
        use crate::{launch::Registry, world::Target};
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
        let mut current: Option<crate::uinput::Device> = None;
        let no_backend = || panic!("frame or device cannot be touched before window validation");
        for p in [
            json!({"appHandle":handle,"x":1,"y":2,"moveBy":true,"useSystemInput":true}),
            json!({"appHandle":handle,"windowId":"foreign","x":1,"y":2,"moveBy":true,"useSystemInput":true}),
        ] {
            let error = route(&mut worlds, &mut current, "mouseMove", &p, &no_backend).unwrap_err();
            assert!(
                matches!(error.0, "INVALID_ARGUMENT" | "WINDOW_NOT_FOUND"),
                "{error:?}"
            );
        }
        let p = json!({"appHandle":handle,"windowId":"foreign","x":1,"y":2,"moveBy":true});
        assert_eq!(
            route(&mut worlds, &mut current, "mouseMove", &p, &no_backend)
                .unwrap_err()
                .0,
            "UNSUPPORTED_OPERATION"
        );
        assert!(current.is_none());
    }

    #[test]
    fn desktop_visual_feedback_uses_frame_coordinates_and_click_action() {
        use crate::{
            capture::{Frame, Placement},
            desktop::Layout,
            world::WorldId,
        };
        let placement = Placement {
            id: "display".into(),
            pid: 0,
            title: "Selected display".into(),
            app: "Editor".into(),
            x: -100,
            y: 20,
            width: 400,
            height: 300,
            visible: true,
            native: true,
        };
        let frame = Frame {
            world: WorldId::CurrentDesktop,
            window: "display".into(),
            bounds: placement.bounds(),
            placement,
        };
        let layout = Layout {
            x: -100,
            y: 20,
            width: 400,
            height: 300,
        };
        let p = json!({"windowId":"display","x":200.0,"y":150.0});
        let (pointer, hint) = desktop_visual_pointer(
            &frame,
            Action::Click {
                button: 272,
                count: 1,
                hold_ms: 20,
            },
            &p,
            layout,
        )
        .unwrap();
        assert_eq!(pointer, Pointer::Fraction(0.5, 0.5));
        assert_eq!(
            hint,
            PointerHint {
                world: crate::world::WorldId::CurrentDesktop,
                x: 100.0,
                y: 170.0,
                action: "click",
            }
        );
        let (_, move_hint) = desktop_visual_pointer(&frame, Action::Move, &p, layout).unwrap();
        assert_eq!(move_hint.action, "move");
        assert_eq!(
            desktop_visual_pointer(
                &frame,
                Action::Move,
                &p,
                Layout {
                    x: 0,
                    y: 0,
                    width: 100,
                    height: 100,
                }
            )
            .unwrap_err()
            .0,
            "WINDOW_CHANGED"
        );
    }
}
