//! Optional on-screen indication and preview, isolated in their own process.
pub mod client;
pub mod events;
pub mod indicator;
pub mod naming;
pub mod paint;
pub mod preview;

use std::{env, path::PathBuf};

#[cfg(test)]
pub(crate) static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Socket of the compositor inherited by this process (the user's desktop,
/// not the private virtual-screen session).
pub fn host_socket() -> Option<PathBuf> {
    let display = env::var_os("WAYLAND_DISPLAY")?;
    if display.is_empty() {
        return None;
    }
    let display = PathBuf::from(display);
    if display.is_absolute() {
        return Some(display);
    }
    let runtime = env::var_os("XDG_RUNTIME_DIR")?;
    if runtime.is_empty() {
        return None;
    }
    Some(PathBuf::from(runtime).join(display))
}
