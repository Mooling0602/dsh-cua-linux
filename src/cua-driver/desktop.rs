//! Internal desktop backend boundary for authoritative window focus.
//!
//! A backend owns knowledge of which window is active and can request focus
//! changes. Accessibility remains the source of application elements, not the
//! authority for compositor focus. Implementations stay in this crate until
//! their security contracts and cross-desktop behavior are demonstrated.
use crate::{apps::Failure, capture::Check};
use std::time::Duration;

pub mod wlroots;

pub const UNAVAILABLE: Failure = (
    "UNSUPPORTED_OPERATION",
    "No desktop backend can observe and control window focus in this session",
);

/// One top-level window as observed by the desktop authority. `id` is opaque
/// to callers and only stable for the lifetime of the backend instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub id: String,
    pub title: String,
    pub app_id: Option<String>,
    pub pid: Option<u32>,
    pub active: bool,
    pub minimized: bool,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

pub trait Backend {
    /// Return the current window set without inventing missing fields.
    fn windows(&mut self, check: Check<'_>) -> Result<Vec<Window>, Failure>;
    /// Send an activation request for an observed window. Confirmation is a
    /// separate observation by the caller.
    fn activate(&mut self, window: &Window, check: Check<'_>) -> Result<(), Failure>;
    /// Wait briefly for backend events while remaining cancellable.
    fn wait(&mut self, timeout: Duration, check: Check<'_>) -> Result<(), Failure>;
}

/// Select one authority for this operation. A complete X11 session uses EWMH;
/// otherwise an advertised wlroots management protocol may supply the backend.
pub fn open(check: Check<'_>) -> Result<Box<dyn Backend>, Failure> {
    check()?;
    if crate::x11::available() {
        return Ok(Box::new(crate::x11::focus_backend(check)?));
    }
    if let Some(backend) = wlroots::Wlroots::connect(check)? {
        return Ok(Box::new(backend));
    }
    Err(UNAVAILABLE)
}

pub fn available(check: Check<'_>) -> bool {
    open(check).is_ok()
}
