//! Standards-based X11 integration. EWMH is used only when the whole session
//! is X11, never to infer focus for native Wayland windows through XWayland.
use crate::{
    apps::Failure,
    capture::{Check, Placement},
    desktop::{Backend, Window as DesktopWindow},
};
use serde_json::{json, Value};
use std::env;
use x11rb::{
    connection::Connection,
    errors::ReplyError,
    protocol::xproto::{
        Atom, AtomEnum, ClientMessageEvent, ConnectionExt, EventMask, MapState, Window,
    },
    rust_connection::RustConnection,
};

const UNAVAILABLE: Failure = (
    "UNSUPPORTED_OPERATION",
    "X11 window integration is unavailable in this session",
);
const FAILED: Failure = (
    "WINDOW_PROVIDER_FAILED",
    "Cannot read window geometry from the X11 server",
);
const ACTIVATE_FAILED: Failure = (
    "FOREGROUND_FAILED",
    "Could not ask the X11 window manager to activate the selected window",
);

struct Atoms {
    client_list: Atom,
    pid: Atom,
    name: Atom,
    state: Atom,
    hidden: Atom,
    window_type: Atom,
    desktop: Atom,
    dock: Atom,
    active: Atom,
}

fn session_is_x11(session: Option<&str>, wayland: bool, display: bool) -> bool {
    display && !wayland && matches!(session, None | Some("x11"))
}

/// XWayland windows are visible through X11, but their focus and activation
/// belong to the Wayland compositor. Only a complete X11 session is eligible.
pub fn available() -> bool {
    let session = env::var("XDG_SESSION_TYPE").ok();
    let wayland = env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty());
    let display = env::var_os("DISPLAY").is_some_and(|value| !value.is_empty());
    session_is_x11(session.as_deref(), wayland, display)
}

fn connect() -> Result<(RustConnection, usize), Failure> {
    if !available() {
        return Err(UNAVAILABLE);
    }
    RustConnection::connect(None).map_err(|_| UNAVAILABLE)
}

fn intern(conn: &RustConnection, name: &str) -> Result<Atom, ReplyError> {
    Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom)
}

fn atoms(conn: &RustConnection) -> Result<Atoms, ReplyError> {
    Ok(Atoms {
        client_list: intern(conn, "_NET_CLIENT_LIST")?,
        pid: intern(conn, "_NET_WM_PID")?,
        name: intern(conn, "_NET_WM_NAME")?,
        state: intern(conn, "_NET_WM_STATE")?,
        hidden: intern(conn, "_NET_WM_STATE_HIDDEN")?,
        window_type: intern(conn, "_NET_WM_WINDOW_TYPE")?,
        desktop: intern(conn, "_NET_WM_WINDOW_TYPE_DESKTOP")?,
        dock: intern(conn, "_NET_WM_WINDOW_TYPE_DOCK")?,
        active: intern(conn, "_NET_ACTIVE_WINDOW")?,
    })
}

fn read_property(
    conn: &RustConnection,
    window: Window,
    key: Atom,
) -> Result<Option<Vec<u8>>, ReplyError> {
    let reply = conn
        .get_property(false, window, key, AtomEnum::ANY, 0, 1024)?
        .reply()?;
    if reply.type_ == u32::from(AtomEnum::NONE) {
        return Ok(None);
    }
    Ok(Some(reply.value))
}

fn u32_property(
    conn: &RustConnection,
    window: Window,
    key: Atom,
) -> Result<Option<u32>, ReplyError> {
    let reply = conn
        .get_property(false, window, key, AtomEnum::ANY, 0, 1)?
        .reply()?;
    if reply.type_ == u32::from(AtomEnum::NONE) {
        return Ok(None);
    }
    Ok(reply.value32().and_then(|mut values| values.next()))
}

fn atom_property(
    conn: &RustConnection,
    window: Window,
    key: Atom,
) -> Result<Vec<Atom>, ReplyError> {
    let reply = conn
        .get_property(false, window, key, AtomEnum::ANY, 0, 1024)?
        .reply()?;
    if reply.type_ == u32::from(AtomEnum::NONE) {
        return Ok(vec![]);
    }
    Ok(reply
        .value32()
        .map(|values| values.collect())
        .unwrap_or_default())
}

fn text_property(
    conn: &RustConnection,
    window: Window,
    key: Atom,
) -> Result<Option<String>, ReplyError> {
    let Some(value) = read_property(conn, window, key)? else {
        return Ok(None);
    };
    Ok(Some(String::from_utf8_lossy(&value).into_owned()))
}

fn read(conn: &RustConnection, root: Window, atoms: &Atoms) -> Result<Vec<Placement>, Failure> {
    let clients = atom_property(conn, root, atoms.client_list).map_err(|_| FAILED)?;
    let mut rows = Vec::new();
    for window in clients {
        let pid = u32_property(conn, window, atoms.pid).map_err(|_| FAILED)?;
        if let Some(pid) = pid.filter(|pid| *pid > 0) {
            let geometry = conn.get_geometry(window).map_err(|_| FAILED)?;
            let translated = conn
                .translate_coordinates(window, root, 0, 0)
                .map_err(|_| FAILED)?;
            let (geometry, translated) = (geometry.reply(), translated.reply());
            let (Ok(geometry), Ok(translated)) = (geometry, translated) else {
                continue;
            };
            if geometry.width == 0 || geometry.height == 0 {
                continue;
            }
            let types = atom_property(conn, window, atoms.window_type).map_err(|_| FAILED)?;
            if types
                .iter()
                .any(|kind| *kind == atoms.desktop || *kind == atoms.dock)
            {
                continue;
            }
            let states = atom_property(conn, window, atoms.state).map_err(|_| FAILED)?;
            let hidden = states.contains(&atoms.hidden);
            let attributes = conn.get_window_attributes(window).map_err(|_| FAILED)?;
            let mapped = attributes
                .reply()
                .is_ok_and(|attributes| attributes.map_state == MapState::VIEWABLE);
            let title = text_property(conn, window, atoms.name)
                .map_err(|_| FAILED)?
                .or_else(|| {
                    text_property(conn, window, AtomEnum::WM_NAME.into())
                        .ok()
                        .flatten()
                })
                .unwrap_or_default();
            rows.push(Placement {
                id: format!("x11:{window:08x}"),
                pid,
                title,
                app: String::new(),
                x: i32::from(translated.dst_x),
                y: i32::from(translated.dst_y),
                width: u32::from(geometry.width),
                height: u32::from(geometry.height),
                visible: mapped && !hidden,
                native: true,
            });
        }
    }
    Ok(rows)
}

pub fn windows(check: Check<'_>) -> Result<Vec<Placement>, Failure> {
    check()?;
    let (conn, screen) = connect()?;
    let atoms = atoms(&conn).map_err(|_| FAILED)?;
    check()?;
    let root = conn.setup().roots[screen].root;
    read(&conn, root, &atoms)
}

/// Root window dimensions of the complete X11 screen. This is layout data for
/// global pointer normalization, not window attribution.
pub fn screen_size(check: Check<'_>) -> Result<(u32, u32), Failure> {
    check()?;
    let (conn, screen) = connect()?;
    let root = conn.setup().roots[screen].root;
    let geometry = conn
        .get_geometry(root)
        .map_err(|_| FAILED)?
        .reply()
        .map_err(|_| FAILED)?;
    check()?;
    Ok((u32::from(geometry.width), u32::from(geometry.height)))
}

pub struct FocusBackend {
    conn: RustConnection,
    root: Window,
    atoms: Atoms,
}

pub fn focus_backend(check: Check<'_>) -> Result<FocusBackend, Failure> {
    check()?;
    let (conn, screen) = connect()?;
    let atoms = atoms(&conn).map_err(|_| FAILED)?;
    let root = conn.setup().roots[screen].root;
    Ok(FocusBackend { conn, root, atoms })
}

impl Backend for FocusBackend {
    fn windows(&mut self, check: Check<'_>) -> Result<Vec<DesktopWindow>, Failure> {
        check()?;
        let rows = read(&self.conn, self.root, &self.atoms)?;
        let active = u32_property(&self.conn, self.root, self.atoms.active)
            .map_err(|_| FAILED)?
            .map(|window| format!("x11:{window:08x}"));
        Ok(rows
            .into_iter()
            .map(|row| DesktopWindow {
                active: active.as_deref() == Some(row.id.as_str()),
                minimized: !row.visible,
                id: row.id,
                title: row.title,
                app_id: None,
                pid: Some(row.pid),
                width: Some(row.width),
                height: Some(row.height),
            })
            .collect())
    }

    fn activate(&mut self, window: &DesktopWindow, check: Check<'_>) -> Result<(), Failure> {
        check()?;
        let id = u32::from_str_radix(window.id.trim_start_matches("x11:"), 16)
            .map_err(|_| ACTIVATE_FAILED)?;
        let event = ClientMessageEvent::new(32, id, self.atoms.active, [2, 0, 0, 0, 0]);
        self.conn
            .send_event(
                false,
                self.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                event,
            )
            .map_err(|_| ACTIVATE_FAILED)?;
        self.conn.flush().map_err(|_| ACTIVATE_FAILED)
    }

    fn wait(&mut self, timeout: std::time::Duration, check: Check<'_>) -> Result<(), Failure> {
        check()?;
        std::thread::sleep(timeout);
        check()
    }
}

pub fn indicator_rows() -> Vec<Value> {
    if !available() {
        return vec![];
    }
    windows(&|| Ok(()))
        .unwrap_or_default()
        .into_iter()
        .map(|row| {
            json!({
                "pid":row.pid,
                "title":row.title,
                "visible":row.visible,
                "minimized":false,
                "x":row.x,
                "y":row.y,
                "w":row.width,
                "h":row.height
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::session_is_x11;

    #[test]
    fn x11_integration_never_claims_wayland_or_xwayland_sessions() {
        assert!(session_is_x11(Some("x11"), false, true));
        assert!(session_is_x11(None, false, true));
        assert!(!session_is_x11(Some("wayland"), false, true));
        assert!(!session_is_x11(Some("x11"), true, true));
        assert!(!session_is_x11(Some("x11"), false, false));
    }
}
