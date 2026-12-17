//! Read-only wlroots output layout probe for best-effort system pointer input.
//! It never configures an output and does not identify application windows.
use crate::{apps::Failure, capture::Check};
use std::{collections::HashMap, env};
use wayland_client::{
    event_created_child,
    globals::{registry_queue_init, GlobalListContents},
    protocol::{
        wl_output::Transform,
        wl_registry::{Event as RegistryEvent, WlRegistry},
    },
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
};
use wayland_protocols_wlr::output_management::v1::client::{
    zwlr_output_head_v1::{self, ZwlrOutputHeadV1},
    zwlr_output_manager_v1::{self, ZwlrOutputManagerV1},
    zwlr_output_mode_v1::{self, ZwlrOutputModeV1},
};

const UNAVAILABLE: Failure = (
    "UNSUPPORTED_OPERATION",
    "Cannot read the current output layout for global pointer input",
);
pub type OutputRect = (i32, i32, u32, u32);

struct Head {
    enabled: bool,
    mode: Option<u32>,
    x: i32,
    y: i32,
    scale: f64,
    transform: Transform,
}

impl Default for Head {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: None,
            x: 0,
            y: 0,
            scale: 1.0,
            transform: Transform::Normal,
        }
    }
}

struct State {
    manager: Option<ZwlrOutputManagerV1>,
    heads: HashMap<u32, Head>,
    modes: HashMap<u32, (i32, i32)>,
    done: bool,
    finished: bool,
    invalid: bool,
}

fn transformed_size(width: i32, height: i32, transform: Transform) -> Option<(u32, u32)> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let (w, h) = match transform {
        Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270 => {
            (height, width)
        }
        _ => (width, height),
    };
    Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?))
}

fn rect(head: &Head, modes: &HashMap<u32, (i32, i32)>) -> Option<OutputRect> {
    if !head.enabled {
        return None;
    }
    let (width, height) = transformed_size(
        modes.get(&head.mode?)?.0,
        modes.get(&head.mode?)?.1,
        head.transform,
    )?;
    if !head.scale.is_finite() || head.scale <= 0.0 {
        return None;
    }
    let logical_w = (f64::from(width) / head.scale).round().max(1.0) as u32;
    let logical_h = (f64::from(height) / head.scale).round().max(1.0) as u32;
    Some((head.x, head.y, logical_w, logical_h))
}

pub fn output_bounds(check: Check<'_>) -> Result<Option<Vec<OutputRect>>, Failure> {
    check()?;
    if env::var_os("WAYLAND_DISPLAY").is_none() && env::var_os("WAYLAND_SOCKET").is_none() {
        return Ok(None);
    }
    let connection = Connection::connect_to_env().map_err(|_| UNAVAILABLE)?;
    let (globals, mut queue) =
        registry_queue_init::<State>(&connection).map_err(|_| UNAVAILABLE)?;
    let managers: Vec<_> = globals
        .contents()
        .clone_list()
        .into_iter()
        .filter(|global| global.interface == ZwlrOutputManagerV1::interface().name)
        .collect();
    if managers.is_empty() {
        return Ok(None);
    }
    let qh = queue.handle();
    let manager: ZwlrOutputManagerV1 = globals
        .bind(&qh, 1..=managers[0].version.min(4), ())
        .map_err(|_| UNAVAILABLE)?;
    let mut state = State {
        manager: Some(manager),
        heads: HashMap::new(),
        modes: HashMap::new(),
        done: false,
        finished: false,
        invalid: false,
    };
    for _ in 0..4 {
        check()?;
        queue.roundtrip(&mut state).map_err(|_| UNAVAILABLE)?;
        check()?;
        if state.finished || state.invalid {
            return Err(UNAVAILABLE);
        }
        if state.done {
            break;
        }
    }
    if !state.done {
        return Err(UNAVAILABLE);
    }
    let rects = state
        .heads
        .values()
        .filter_map(|head| rect(head, &state.modes))
        .collect();
    Ok(Some(rects))
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: RegistryEvent,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrOutputManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrOutputManagerV1,
        event: zwlr_output_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_output_manager_v1::Event::Head { head } => {
                state.heads.entry(head.id().protocol_id()).or_default();
            }
            zwlr_output_manager_v1::Event::Done { .. } => state.done = true,
            zwlr_output_manager_v1::Event::Finished => {
                state.finished = true;
                state.manager = None;
            }
            _ => {}
        }
    }
    event_created_child!(State, ZwlrOutputManagerV1, [
        zwlr_output_manager_v1::EVT_HEAD_OPCODE => (ZwlrOutputHeadV1, ()),
    ]);
}

impl Dispatch<ZwlrOutputHeadV1, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &ZwlrOutputHeadV1,
        event: zwlr_output_head_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let id = proxy.id().protocol_id();
        let head = state.heads.entry(id).or_default();
        match event {
            zwlr_output_head_v1::Event::Enabled { enabled } => head.enabled = enabled != 0,
            zwlr_output_head_v1::Event::Mode { mode } => {
                state.modes.entry(mode.id().protocol_id()).or_default();
            }
            zwlr_output_head_v1::Event::CurrentMode { mode } => {
                head.mode = Some(mode.id().protocol_id());
            }
            zwlr_output_head_v1::Event::Position { x, y } => {
                head.x = x;
                head.y = y;
            }
            zwlr_output_head_v1::Event::Transform { transform } => match transform {
                WEnum::Value(value) => head.transform = value,
                WEnum::Unknown(_) => state.invalid = true,
            },
            zwlr_output_head_v1::Event::Scale { scale } => head.scale = scale,
            zwlr_output_head_v1::Event::Finished => {
                state.heads.remove(&id);
            }
            _ => {}
        }
    }
    event_created_child!(State, ZwlrOutputHeadV1, [
        zwlr_output_head_v1::EVT_MODE_OPCODE => (ZwlrOutputModeV1, ()),
    ]);
}

impl Dispatch<ZwlrOutputModeV1, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &ZwlrOutputModeV1,
        event: zwlr_output_mode_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_output_mode_v1::Event::Size { width, height } = event {
            state
                .modes
                .insert(proxy.id().protocol_id(), (width, height));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transforms_then_applies_scale_and_keeps_origin() {
        let modes = HashMap::from([(1, (2000, 1000))]);
        let mut head = Head {
            enabled: true,
            mode: Some(1),
            x: 100,
            y: 20,
            scale: 1.25,
            transform: Transform::_90,
        };
        assert_eq!(rect(&head, &modes), Some((100, 20, 800, 1600)));
        head.enabled = false;
        assert_eq!(rect(&head, &modes), None);
        head.enabled = true;
        head.mode = None;
        assert_eq!(rect(&head, &modes), None);
    }

    #[test]
    #[ignore = "requires the live session to advertise wlroots output management"]
    fn live_session_exposes_output_layout() {
        let rows = output_bounds(&|| Ok(()))
            .expect("read-only output probe")
            .expect("manager");
        assert!(!rows.is_empty());
        assert!(rows
            .iter()
            .all(|(_, _, width, height)| *width > 0 && *height > 0));
    }
}
