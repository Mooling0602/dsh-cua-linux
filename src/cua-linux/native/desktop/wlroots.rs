//! wlroots foreign-toplevel client used by desktops that advertise the
//! protocol family. The adapter speaks Wayland directly, not a compositor CLI.
use super::{Backend, Window, UNAVAILABLE};
use crate::{apps::Failure, capture::Check};
use std::{collections::HashMap, env, os::fd::AsRawFd, time::Duration};
use wayland_client::{
    delegate_noop, event_created_child,
    globals::{registry_queue_init, GlobalListContents},
    protocol::{
        wl_registry::{Event as RegistryEvent, WlRegistry},
        wl_seat::WlSeat,
    },
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
};

const MINIMIZED: u32 = 1;
const ACTIVATED: u32 = 2;
const MAX_MANAGER_VERSION: u32 = 3;

struct State {
    manager: Option<ZwlrForeignToplevelManagerV1>,
    seat: Option<WlSeat>,
    finished: bool,
    invalid: bool,
    handles: HashMap<u32, Toplevel>,
}

impl State {
    fn new() -> Self {
        Self {
            manager: None,
            seat: None,
            finished: false,
            invalid: false,
            handles: HashMap::new(),
        }
    }
}

struct Toplevel {
    handle: ZwlrForeignToplevelHandleV1,
    title: String,
    app_id: String,
    minimized: bool,
    activated: bool,
    ready: bool,
}

impl Toplevel {
    fn new(handle: ZwlrForeignToplevelHandleV1) -> Self {
        Self {
            handle,
            title: String::new(),
            app_id: String::new(),
            minimized: false,
            activated: false,
            ready: false,
        }
    }
}

fn states(bytes: &[u8]) -> Result<(bool, bool), ()> {
    let (chunks, remainder) = bytes.as_chunks::<4>();
    if !remainder.is_empty() {
        return Err(());
    }
    let mut minimized = false;
    let mut activated = false;
    for bytes in chunks {
        match u32::from_ne_bytes(*bytes) {
            MINIMIZED => minimized = true,
            ACTIVATED => activated = true,
            _ => {}
        }
    }
    Ok((minimized, activated))
}

pub struct Wlroots {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
}

impl Wlroots {
    /// Connect to the session's advertised protocol when present. A missing
    /// global is not an error: another desktop backend may be applicable.
    pub fn connect(check: Check<'_>) -> Result<Option<Self>, Failure> {
        check()?;
        if env::var_os("WAYLAND_DISPLAY").is_none() && env::var_os("WAYLAND_SOCKET").is_none() {
            return Ok(None);
        }
        let connection = Connection::connect_to_env().map_err(|_| UNAVAILABLE)?;
        let (global_list, mut queue) =
            registry_queue_init::<State>(&connection).map_err(|_| UNAVAILABLE)?;
        let globals = global_list.contents().clone_list();
        let managers: Vec<_> = globals
            .iter()
            .filter(|global| global.interface == ZwlrForeignToplevelManagerV1::interface().name)
            .collect();
        let seats: Vec<_> = globals
            .iter()
            .filter(|global| global.interface == WlSeat::interface().name)
            .collect();
        if managers.len() != 1 || seats.len() != 1 {
            return Ok(None);
        }
        let qh = queue.handle();
        let manager: ZwlrForeignToplevelManagerV1 = global_list
            .bind(&qh, 1..=managers[0].version.min(MAX_MANAGER_VERSION), ())
            .map_err(|_| UNAVAILABLE)?;
        let seat: WlSeat = global_list.bind(&qh, 1..=1, ()).map_err(|_| UNAVAILABLE)?;
        let mut state = State::new();
        state.manager = Some(manager);
        state.seat = Some(seat);
        queue.roundtrip(&mut state).map_err(|_| UNAVAILABLE)?;
        check()?;
        if state.finished || state.invalid {
            return Ok(None);
        }
        Ok(Some(Self {
            connection,
            queue,
            state,
        }))
    }

    fn pump(&mut self, timeout: Duration, check: Check<'_>) -> Result<(), Failure> {
        check()?;
        self.queue
            .dispatch_pending(&mut self.state)
            .map_err(|_| UNAVAILABLE)?;
        self.connection.flush().map_err(|_| UNAVAILABLE)?;
        let Some(guard) = self.connection.prepare_read() else {
            return Ok(());
        };
        let mut descriptor = libc::pollfd {
            fd: guard.connection_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // A zero timeout is a non-blocking readiness check: poll still lets
        // us read toplevel events that arrived since the last roundtrip.
        let milliseconds = timeout.as_millis().min(i32::MAX as u128) as libc::c_int;
        // SAFETY: `descriptor` is one initialized pollfd for the duration of the call.
        let ready = unsafe { libc::poll(&mut descriptor, 1, milliseconds) };
        if ready < 0 {
            drop(guard);
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                return check();
            }
            return Err(UNAVAILABLE);
        }
        if ready == 0 {
            drop(guard);
            return check();
        }
        if descriptor.revents & (libc::POLLIN | libc::POLLHUP) == 0 {
            drop(guard);
            return Err(UNAVAILABLE);
        }
        guard.read().map_err(|_| UNAVAILABLE)?;
        self.queue
            .dispatch_pending(&mut self.state)
            .map_err(|_| UNAVAILABLE)?;
        check()
    }
}

impl Backend for Wlroots {
    fn windows(&mut self, check: Check<'_>) -> Result<Vec<Window>, Failure> {
        self.pump(Duration::ZERO, check)?;
        if self.state.finished || self.state.invalid || self.state.manager.is_none() {
            return Err(UNAVAILABLE);
        }
        Ok(self
            .state
            .handles
            .iter()
            .filter(|(_, window)| window.ready)
            .map(|(id, window)| Window {
                id: format!("wlr:{id:08x}"),
                title: window.title.clone(),
                app_id: Some(window.app_id.clone()),
                pid: None,
                active: window.activated,
                minimized: window.minimized,
                width: None,
                height: None,
            })
            .collect())
    }

    fn activate(&mut self, window: &Window, check: Check<'_>) -> Result<(), Failure> {
        check()?;
        let id = u32::from_str_radix(window.id.trim_start_matches("wlr:"), 16)
            .map_err(|_| UNAVAILABLE)?;
        let target = self.state.handles.get(&id).ok_or(UNAVAILABLE)?;
        if !target.ready {
            return Err(UNAVAILABLE);
        }
        let seat = self.state.seat.as_ref().ok_or(UNAVAILABLE)?;
        target.handle.activate(seat);
        self.connection.flush().map_err(|_| UNAVAILABLE)?;
        Ok(())
    }

    fn wait(&mut self, timeout: Duration, check: Check<'_>) -> Result<(), Failure> {
        self.pump(timeout, check)
    }
}

delegate_noop!(State: ignore WlSeat);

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

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, zwlr_foreign_toplevel_manager_v1::Event::Finished) {
            state.finished = true;
            state.manager = None;
        }
    }
    event_created_child!(State, ZwlrForeignToplevelManagerV1, [
        zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let id = proxy.id().protocol_id();
        if matches!(event, zwlr_foreign_toplevel_handle_v1::Event::Closed) {
            state.handles.remove(&id);
            return;
        }
        let entry = state
            .handles
            .entry(id)
            .or_insert_with(|| Toplevel::new(proxy.clone()));
        match event {
            zwlr_foreign_toplevel_handle_v1::Event::Title { title } => {
                entry.title = title;
                entry.ready = false;
            }
            zwlr_foreign_toplevel_handle_v1::Event::AppId { app_id } => {
                entry.app_id = app_id;
                entry.ready = false;
            }
            zwlr_foreign_toplevel_handle_v1::Event::State { state: raw } => {
                let Ok((minimized, activated)) = states(&raw) else {
                    state.invalid = true;
                    return;
                };
                entry.minimized = minimized;
                entry.activated = activated;
                entry.ready = false;
            }
            zwlr_foreign_toplevel_handle_v1::Event::Done => entry.ready = true,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_protocol_state_array_as_native_u32_values() {
        let mut bytes = Vec::new();
        for value in [2u32, 0, 1, 99] {
            bytes.extend_from_slice(&value.to_ne_bytes());
        }
        assert_eq!(states(&bytes), Ok((true, true)));
        assert_eq!(states(&[]), Ok((false, false)));
        assert_eq!(states(&[2, 0, 0]), Err(()));
    }
}
