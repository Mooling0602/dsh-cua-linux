//! XDG Desktop Portal ScreenCast clients.
//!
//! Accessibility window screenshots use a window-only session per request.
//! Best-effort Current Desktop visual access keeps one monitor-only session
//! for the driver connection, so the user chooses an output once. Portal
//! selection proves neither window ownership nor application identity.
use crate::{
    apps::Failure,
    capture::{self, Check, CHANGED, FAILED},
    world::nonce,
};
use std::{
    collections::HashMap,
    env, fs,
    fs::File,
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    os::{fd::AsRawFd, unix::process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
    time::{Duration, Instant},
};
use zbus::{
    blocking::{Connection, MessageIterator},
    message::{Flags, Type},
    zvariant::{OwnedFd, OwnedObjectPath, OwnedValue, Value},
    MatchRule, Message,
};
const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const CAST: &str = "org.freedesktop.portal.ScreenCast";
const REQUEST: &str = "org.freedesktop.portal.Request";
const MONITOR: u32 = 1;
const WINDOW: u32 = 2;
const UNAVAILABLE: Failure = (
    "UNSUPPORTED_OPERATION",
    "Current Desktop capture requires a desktop portal with the requested sharing source",
);
const CANCELLED: Failure = (
    "SCREENSHOT_CANCELLED",
    "Window sharing cancelled; do not retry without permission",
);
const DENIED: Failure = (
    "PERMISSION_DENIED",
    "Portal denied window sharing; do not retry without permission",
);
const TIMED_OUT: Failure = ("SCREENSHOT_TIMEOUT", "Desktop portal timed out");
const INVALID_STREAM: Failure = (
    "SCREENSHOT_FAILED",
    "Portal did not return a single valid window stream",
);
const STREAM_SIZE: Failure = (
    "WINDOW_CHANGED",
    "Portal stream dimensions do not match the selected window's proportions",
);
const TOKEN_FILE: &str = "screencast-restore-token";
const TOKEN_LOCK_FILE: &str = "screencast-restore-token.lock";
const TOKEN_LIMIT: u64 = 4096;
const PERSIST_MODE_FOREVER: u32 = 2;
const STORAGE_FAILED: Failure = (
    "SCREENSHOT_FAILED",
    "Screen capture authorization storage is unavailable",
);
type Props = HashMap<String, OwnedValue>;
type Streams = Vec<(u32, Props)>;

fn state_dir() -> Option<PathBuf> {
    let base = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .map(|path| path.join(".local/state"))
        })?;
    Some(base.join("dsh-cua-linux"))
}

fn valid_token(token: &str) -> bool {
    !token.is_empty() && token.len() as u64 <= TOKEN_LIMIT && !token.chars().any(char::is_control)
}

fn load_restore_token_from(dir: &Path) -> Option<String> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(dir.join(TOKEN_FILE))
        .ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > TOKEN_LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(TOKEN_LIMIT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > TOKEN_LIMIT {
        return None;
    }
    let token = std::str::from_utf8(&bytes).ok()?.trim();
    valid_token(token).then(|| token.to_owned())
}

fn prepare_token_dir(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let metadata = fs::symlink_metadata(dir)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "portal token directory is not a private directory",
        ));
    }
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
}

// Portal restore tokens are single-use. Hold this lock from before loading a
// token until its replacement has been saved, including across the picker.
fn lock_tokens(dir: &Path, check: Check<'_>) -> Result<File, Failure> {
    prepare_token_dir(dir).map_err(|_| STORAGE_FAILED)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(dir.join(TOKEN_LOCK_FILE))
        .map_err(|_| STORAGE_FAILED)?;
    if !file.metadata().map_err(|_| STORAGE_FAILED)?.is_file() {
        return Err(STORAGE_FAILED);
    }
    loop {
        check()?;
        // SAFETY: flock only operates on this live file descriptor.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(file);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::WouldBlock && error.kind() != io::ErrorKind::Interrupted {
            return Err(STORAGE_FAILED);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn save_restore_token_to(dir: &Path, token: &str) -> io::Result<()> {
    if !valid_token(token) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid portal restore token",
        ));
    }
    prepare_token_dir(dir)?;
    let temporary = dir.join(format!(".restore-token-{}", nonce()?));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&temporary)?;
    let written = (|| -> io::Result<()> {
        file.write_all(token.as_bytes())?;
        file.sync_all()
    })();
    drop(file);
    if let Err(error) = written {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    if let Err(error) = fs::rename(&temporary, dir.join(TOKEN_FILE)) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(())
}

fn forget_restore_token_in(dir: &Path) -> io::Result<()> {
    let path = dir.join(TOKEN_FILE);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {
            fs::remove_file(path)
        }
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "portal token path is not a regular file",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Forget the local Portal restore token without following links or touching Portal grants.
pub fn forget_saved_restore_token() -> io::Result<()> {
    match state_dir() {
        Some(dir) if dir.exists() => {
            let start = Instant::now();
            let check = || {
                if start.elapsed() >= Duration::from_secs(2) {
                    Err(TIMED_OUT)
                } else {
                    Ok(())
                }
            };
            let _lock = lock_tokens(&dir, &check)
                .map_err(|_| io::Error::other("portal token storage is busy or unavailable"))?;
            forget_restore_token_in(&dir)
        }
        None => Ok(()),
        Some(_) => Ok(()),
    }
}

fn portal_error(error: zbus::Error) -> Failure {
    match error {
        zbus::Error::MethodError(name, ..) => match name.as_str() {
            "org.freedesktop.portal.Error.Cancelled" => CANCELLED,
            "org.freedesktop.portal.Error.NotAllowed"
            | "org.freedesktop.DBus.Error.AccessDenied" => DENIED,
            "org.freedesktop.DBus.Error.NoReply" | "org.freedesktop.DBus.Error.Timeout" => {
                TIMED_OUT
            }
            "org.freedesktop.DBus.Error.ServiceUnknown"
            | "org.freedesktop.DBus.Error.NameHasNoOwner"
            | "org.freedesktop.DBus.Error.UnknownInterface"
            | "org.freedesktop.DBus.Error.UnknownProperty"
            | "org.freedesktop.DBus.Error.UnknownMethod"
            | "org.freedesktop.portal.Error.NotFound" => UNAVAILABLE,
            _ => FAILED,
        },
        zbus::Error::InputOutput(e) if e.kind() == std::io::ErrorKind::TimedOut => TIMED_OUT,
        _ => FAILED,
    }
}

/// Supported capture routes, not grants. Both bits come from one Portal reply.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CaptureSources {
    pub monitor: bool,
    pub window: bool,
}

impl CaptureSources {
    fn probe(gstreamer: bool, read_mask: impl FnOnce() -> Result<u32, Failure>) -> Self {
        if !gstreamer {
            return Self::default();
        }
        let mask = read_mask().unwrap_or_default();
        Self {
            monitor: mask & MONITOR != 0,
            window: mask & WINDOW != 0,
        }
    }

    pub fn any(self) -> bool {
        self.monitor || self.window
    }
}

pub fn capture_sources() -> CaptureSources {
    CaptureSources::probe(crate::apps::executable("gst-launch-1.0").is_some(), || {
        Portal::connect().map(|(_, mask)| mask)
    })
}

pub fn available() -> bool {
    capture_sources().any()
}

fn stream(mut streams: Streams, size: (i32, i32)) -> Result<u32, Failure> {
    if streams.len() != 1 {
        return Err(INVALID_STREAM);
    }
    let (node, mut props) = streams.pop().ok_or(INVALID_STREAM)?;
    if node == 0
        || node == u32::MAX
        || props
            .remove("source_type")
            .and_then(|v| u32::try_from(v).ok())
            != Some(WINDOW)
    {
        return Err(INVALID_STREAM);
    }
    // Portal compositor units can differ from AT-SPI points and PNG pixels.
    // Check each independently against the selected window, not one another.
    if let Some(value) = props.remove("size") {
        let (w, h) = <(i32, i32)>::try_from(value).map_err(|_| STREAM_SIZE)?;
        if w <= 0
            || h <= 0
            || !capture::matches_scaled_size((size.0 as u32, size.1 as u32), (w as u32, h as u32))
        {
            return Err(STREAM_SIZE);
        }
    }
    Ok(node)
}

struct Portal {
    bus: Connection,
    owner: String,
    sender: String,
}
impl Drop for Portal {
    fn drop(&mut self) {
        // Disconnecting this request's private client closes all its portal sessions.
        let _ = self.bus.clone().close();
    }
}
impl Portal {
    fn new(required: u32) -> Result<Self, Failure> {
        let (portal, mask) = Self::connect()?;
        if mask & required == 0 {
            return Err(UNAVAILABLE);
        }
        Ok(portal)
    }

    fn connect() -> Result<(Self, u32), Failure> {
        let address = env::var("DBUS_SESSION_BUS_ADDRESS").map_err(|_| UNAVAILABLE)?;
        let bus = crate::atspi::open(&address).map_err(|_| UNAVAILABLE)?;
        // Probe without opening a picker. Pin the responder, not a replacement owner.
        let reply = bus
            .call_method(
                Some(SERVICE),
                PATH,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(CAST, "AvailableSourceTypes"),
            )
            .map_err(portal_error)?;
        let sources: OwnedValue = reply.body().deserialize().map_err(|_| FAILED)?;
        let mask = u32::try_from(sources).map_err(|_| FAILED)?;
        let owner = reply.header().sender().ok_or(FAILED)?.to_string();
        let sender = bus
            .unique_name()
            .ok_or(FAILED)?
            .as_str()
            .trim_start_matches(':')
            .replace('.', "_");
        Ok((Self { bus, owner, sender }, mask))
    }

    // Abort an outstanding picker without waiting for another round trip after
    // cancellation or deadline expiry. Disconnect remains the cleanup fallback.
    fn abort_request(&self, path: &str) -> zbus::Result<()> {
        let close = Message::method_call(path, "Close")?
            .destination(self.owner.as_str())?
            .interface(REQUEST)?
            .with_flags(Flags::NoReplyExpected)?
            .build(&())?;
        self.bus.send(&close)
    }

    fn request(
        &self,
        method: &str,
        session: Option<&OwnedObjectPath>,
        source_type: u32,
        persist: bool,
        restore_token: Option<&str>,
        check: Check<'_>,
    ) -> Result<Props, Failure> {
        check()?;
        let token = format!("cua{}", nonce().map_err(|_| FAILED)?);
        let path = format!("{PATH}/request/{}/{token}", self.sender);
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(self.owner.as_str())
            .map_err(|_| FAILED)?
            .interface(REQUEST)
            .map_err(|_| FAILED)?
            .member("Response")
            .map_err(|_| FAILED)?
            .path(path.as_str())
            .map_err(|_| FAILED)?
            .build()
            .to_owned();
        let mut responses =
            MessageIterator::for_match_rule(rule, &self.bus, Some(2)).map_err(|_| FAILED)?;
        let mut options = HashMap::from([("handle_token", Value::from(token.as_str()))]);
        let dest = Some(self.owner.as_str());
        check()?;
        let message = match method {
            "CreateSession" => {
                options.insert(
                    "session_handle_token",
                    Value::from(format!("cua{}", nonce().map_err(|_| FAILED)?)),
                );
                self.bus
                    .call_method(dest, PATH, Some(CAST), method, &options)
            }
            "SelectSources" => {
                options.insert("types", Value::from(source_type));
                options.insert("multiple", Value::from(false));
                let mut selected = options;
                if persist {
                    selected.insert("persist_mode", Value::from(PERSIST_MODE_FOREVER));
                    if let Some(token) = restore_token.filter(|token| valid_token(token)) {
                        selected.insert("restore_token", Value::from(token));
                    }
                }
                self.bus.call_method(
                    dest,
                    PATH,
                    Some(CAST),
                    method,
                    &(session.ok_or(FAILED)?, selected),
                )
            }
            "Start" => self.bus.call_method(
                dest,
                PATH,
                Some(CAST),
                method,
                &(session.ok_or(FAILED)?, "", options),
            ),
            _ => return Err(FAILED),
        }
        .map_err(portal_error)?;
        let actual: OwnedObjectPath = message.body().deserialize().map_err(|_| FAILED)?;
        if actual.as_str() != path {
            return Err(FAILED);
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(responses.next());
        });
        loop {
            if let Err(error) = check() {
                let _ = self.abort_request(&path);
                return Err(error);
            }
            let msg = match rx.recv_timeout(Duration::from_millis(10)) {
                Ok(Some(Ok(msg))) => msg,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                _ => return Err(FAILED),
            };
            if msg.header().sender().map(|s| s.as_str()) != dest {
                return Err(FAILED);
            }
            let (code, data): (u32, Props) = msg.body().deserialize().map_err(|_| FAILED)?;
            return match code {
                0 => Ok(data),
                1 => Err(CANCELLED),
                // Response 2 is unspecified, not proof of a user denial.
                2 => Err((
                    "SCREENSHOT_FAILED",
                    "Portal ended window sharing without a selection",
                )),
                _ => Err(FAILED),
            };
        }
    }
}

/// Logical rectangle of the monitor stream returned by `Start`.
///
/// Portal reports compositor coordinates and displayed size, not screenshot
/// pixels. The Host maps a delivered PNG into these bounds before coordinates
/// reach this driver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputInfo {
    pub position: (i32, i32),
    pub size: (i32, i32),
}

impl OutputInfo {
    pub fn bounds(&self) -> serde_json::Value {
        serde_json::json!({
            "x": self.position.0,
            "y": self.position.1,
            "width": self.size.0,
            "height": self.size.1,
        })
    }
}

fn read_frame(
    portal: &Portal,
    session: &OwnedObjectPath,
    node: u32,
    limit: usize,
    check: Check<'_>,
) -> Result<Vec<u8>, Failure> {
    let gst = crate::apps::executable("gst-launch-1.0").ok_or((
        "UNSUPPORTED_OPERATION",
        "Current Desktop capture requires GStreamer",
    ))?;
    let options: HashMap<&str, Value> = HashMap::new();
    let remote: OwnedFd = portal
        .bus
        .call_method(
            Some(portal.owner.as_str()),
            PATH,
            Some(CAST),
            "OpenPipeWireRemote",
            &(session, options),
        )
        .and_then(|m| m.body().deserialize())
        .map_err(portal_error)?;
    let fd = remote.as_raw_fd();
    if fd < 3 {
        return Err(FAILED);
    }
    let mut pipeline = Command::new(gst);
    pipeline.args([
        "-q",
        "pipewiresrc",
        &format!("fd={fd}"),
        &format!("path={node}"),
        "num-buffers=1",
        "!",
        "videoconvert",
        "!",
        "video/x-raw,format=RGB",
        "!",
        "pngenc",
        "snapshot=true",
        "!",
        "fdsink",
        "fd=1",
        "sync=false",
    ]);
    // SAFETY: only async-signal-safe fcntl in the forked child. The owned
    // restricted remote stays live through spawn and no parent flags change.
    unsafe {
        pipeline.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
    capture::output(&mut pipeline, limit, Duration::from_secs(60), check)
}

fn selection_guard(start: Instant) -> impl Fn() -> Result<(), Failure> {
    move || {
        if start.elapsed() >= Duration::from_secs(120) {
            Err(("SCREENSHOT_TIMEOUT", "Screen sharing selection timed out"))
        } else {
            Ok(())
        }
    }
}

fn session_handle(portal: &Portal, created: &mut Props) -> Result<OwnedObjectPath, Failure> {
    let handle =
        String::try_from(created.remove("session_handle").ok_or(FAILED)?).map_err(|_| FAILED)?;
    if !handle.starts_with(&format!("{PATH}/session/{}/", portal.sender)) {
        return Err(FAILED);
    }
    OwnedObjectPath::try_from(handle).map_err(|_| FAILED)
}

pub fn capture(size: (i32, i32), limit: usize, check: Check<'_>) -> Result<Vec<u8>, Failure> {
    if size.0 <= 0 || size.1 <= 0 {
        return Err(CHANGED);
    }
    let start = Instant::now();
    let timed = selection_guard(start);
    let guard = || check().and_then(|_| timed());
    guard()?;
    if crate::apps::executable("gst-launch-1.0").is_none() {
        return Err((
            "UNSUPPORTED_OPERATION",
            "Current Desktop capture requires GStreamer",
        ));
    }
    let portal = Portal::new(WINDOW)?;
    let mut created = portal.request("CreateSession", None, WINDOW, false, None, &guard)?;
    let session = session_handle(&portal, &mut created)?;
    portal.request("SelectSources", Some(&session), WINDOW, false, None, &guard)?;
    let mut started = portal.request("Start", Some(&session), WINDOW, false, None, &guard)?;
    let streams = Streams::try_from(started.remove("streams").ok_or(INVALID_STREAM)?)
        .map_err(|_| INVALID_STREAM)?;
    let node = stream(streams, size)?;
    guard()?;
    read_frame(&portal, &session, node, limit, &guard)
}

/// One user-selected monitor stream retained for this driver connection.
///
/// Without opt-in persistence no restore token is loaded or written. Each
/// capture opens a fresh PipeWire remote for the same Portal node, reads one
/// frame, and exits.
pub struct OutputSession {
    portal: Portal,
    session: OwnedObjectPath,
    node: u32,
    info: OutputInfo,
}

impl OutputSession {
    pub fn open(persist: bool, check: Check<'_>) -> Result<Self, Failure> {
        let start = Instant::now();
        let timed = selection_guard(start);
        let guard = || check().and_then(|_| timed());
        guard()?;
        if crate::apps::executable("gst-launch-1.0").is_none() {
            return Err((
                "UNSUPPORTED_OPERATION",
                "Current Desktop capture requires GStreamer",
            ));
        }
        let dir = if persist {
            Some(state_dir().ok_or(STORAGE_FAILED)?)
        } else {
            None
        };
        let _lock = dir
            .as_deref()
            .map(|dir| lock_tokens(dir, &guard))
            .transpose()?;
        let saved = dir.as_deref().and_then(load_restore_token_from);
        let mut started_ok = false;
        let result = (|| -> Result<Self, Failure> {
            let portal = Portal::new(MONITOR)?;
            let mut created =
                portal.request("CreateSession", None, MONITOR, false, None, &guard)?;
            let session = session_handle(&portal, &mut created)?;
            portal.request(
                "SelectSources",
                Some(&session),
                MONITOR,
                persist,
                saved.as_deref(),
                &guard,
            )?;
            let mut started =
                portal.request("Start", Some(&session), MONITOR, false, None, &guard)?;
            started_ok = true;
            let returned = if persist {
                started
                    .remove("restore_token")
                    .and_then(|value| String::try_from(value).ok())
            } else {
                None
            };
            // A successful Start consumes the previous token even if stream
            // validation or a later frame capture fails. Save its replacement
            // before doing either, while still holding the cross-process lock.
            if let Some(dir) = &dir {
                match returned {
                    Some(token) if save_restore_token_to(dir, &token).is_ok() => {}
                    Some(_) => {
                        eprintln!("Could not save screen capture authorization");
                        let _ = forget_restore_token_in(dir);
                    }
                    None => {
                        let _ = forget_restore_token_in(dir);
                    }
                }
            }
            let streams = Streams::try_from(started.remove("streams").ok_or(INVALID_STREAM)?)
                .map_err(|_| INVALID_STREAM)?;
            let (node, info) = output_stream(streams)?;
            guard()?;
            Ok(Self {
                portal,
                session,
                node,
                info,
            })
        })();
        if persist && saved.is_some() && !started_ok {
            if let Err((code, _)) = &result {
                if matches!(*code, "SCREENSHOT_CANCELLED" | "PERMISSION_DENIED") {
                    if let Some(dir) = &dir {
                        let _ = forget_restore_token_in(dir);
                    }
                }
            }
        }
        result
    }

    pub fn info(&self) -> &OutputInfo {
        &self.info
    }

    pub fn capture(&self, limit: usize, check: Check<'_>) -> Result<Vec<u8>, Failure> {
        check()?;
        read_frame(&self.portal, &self.session, self.node, limit, check)
    }
}

fn output_stream(streams: Streams) -> Result<(u32, OutputInfo), Failure> {
    if streams.len() != 1 {
        return Err(INVALID_STREAM);
    }
    let (node, mut props) = streams.into_iter().next().ok_or(INVALID_STREAM)?;
    if node == 0 || node == u32::MAX {
        return Err(INVALID_STREAM);
    }
    if props
        .remove("source_type")
        .and_then(|value| u32::try_from(value).ok())
        != Some(MONITOR)
    {
        return Err(INVALID_STREAM);
    }
    let position = <(i32, i32)>::try_from(props.remove("position").ok_or(INVALID_STREAM)?)
        .map_err(|_| INVALID_STREAM)?;
    let size = <(i32, i32)>::try_from(props.remove("size").ok_or(INVALID_STREAM)?)
        .map_err(|_| INVALID_STREAM)?;
    if size.0 <= 0
        || size.1 <= 0
        || position.0.checked_add(size.0).is_none()
        || position.1.checked_add(size.1).is_none()
    {
        return Err(INVALID_STREAM);
    }
    Ok((node, OutputInfo { position, size }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn capture_sources_require_gstreamer_and_the_matching_portal_bit() {
        for (mask, monitor, window) in [
            (0, false, false),
            (1, true, false),
            (2, false, true),
            (3, true, true),
            (4, false, false), // Virtual sources do not enable either route.
            (5, true, false),
        ] {
            let sources = CaptureSources::probe(true, || Ok(mask));
            assert_eq!(sources, CaptureSources { monitor, window }, "mask {mask}");
            assert_eq!(sources.any(), monitor || window);
        }
        let none = CaptureSources::default();
        assert_eq!(CaptureSources::probe(true, || Err(UNAVAILABLE)), none);
        assert_eq!(CaptureSources::probe(false, || unreachable!()), none);
    }

    fn temporary_dir() -> PathBuf {
        std::env::temp_dir().join(format!("dsh-cua-portal-test-{}", nonce().unwrap()))
    }

    #[test]
    fn restore_token_roundtrip_is_private_and_forgettable() {
        let root = temporary_dir();
        let dir = root.join("dsh-cua-linux");
        save_restore_token_to(&dir, "opaque_restore-token.v1").unwrap();
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let path = dir.join(TOKEN_FILE);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            load_restore_token_from(&dir).as_deref(),
            Some("opaque_restore-token.v1")
        );
        save_restore_token_to(&dir, "replacement").unwrap();
        assert_eq!(
            load_restore_token_from(&dir).as_deref(),
            Some("replacement")
        );
        forget_restore_token_in(&dir).unwrap();
        assert_eq!(load_restore_token_from(&dir), None);
        forget_restore_token_in(&dir).unwrap();
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            0,
            "temporary token files must be cleaned up"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn restore_token_rejects_invalid_content_and_links() {
        let root = temporary_dir();
        let dir = root.join("dsh-cua-linux");
        for invalid in [
            "",
            "line\nbreak",
            "null\0token",
            &"x".repeat(TOKEN_LIMIT as usize + 1),
        ] {
            assert!(save_restore_token_to(&dir, invalid).is_err());
        }
        assert_eq!(load_restore_token_from(&dir), None);
        fs::create_dir_all(&dir).unwrap();
        let external = root.join("external");
        fs::write(&external, "do-not-read").unwrap();
        symlink(&external, dir.join(TOKEN_FILE)).unwrap();
        assert_eq!(load_restore_token_from(&dir), None);
        assert!(forget_restore_token_in(&dir).is_err());
        assert_eq!(fs::read_to_string(&external).unwrap(), "do-not-read");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn restore_token_reader_trims_newlines_only_outside_the_token() {
        let root = temporary_dir();
        let dir = root.join("dsh-cua-linux");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(TOKEN_FILE), "  saved-token\n").unwrap();
        assert_eq!(
            load_restore_token_from(&dir).as_deref(),
            Some("saved-token")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn restore_token_lock_serializes_read_and_rotation() {
        let root = temporary_dir();
        let dir = root.join("dsh-cua-linux");
        save_restore_token_to(&dir, "first").unwrap();
        let first_lock = lock_tokens(&dir, &|| Ok(())).unwrap();
        let (started_tx, started_rx) = mpsc::channel();
        let (finished_tx, finished_rx) = mpsc::channel();
        let second_dir = dir.clone();
        let worker = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            let _lock = lock_tokens(&second_dir, &|| Ok(())).unwrap();
            let value = load_restore_token_from(&second_dir);
            finished_tx.send(value).unwrap();
        });
        started_rx.recv().unwrap();
        assert!(finished_rx
            .recv_timeout(Duration::from_millis(100))
            .is_err());
        save_restore_token_to(&dir, "second").unwrap();
        drop(first_lock);
        assert_eq!(
            finished_rx
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .as_deref(),
            Some("second")
        );
        worker.join().unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn restore_token_lock_obeys_cancellation() {
        let root = temporary_dir();
        let dir = root.join("dsh-cua-linux");
        let lock = lock_tokens(&dir, &|| Ok(())).unwrap();
        let start = Instant::now();
        let result = lock_tokens(&dir, &|| {
            if start.elapsed() >= Duration::from_millis(30) {
                Err(TIMED_OUT)
            } else {
                Ok(())
            }
        });
        assert!(matches!(result, Err(TIMED_OUT)));
        drop(lock);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_one_window_stream() {
        let props = |kind: u32| {
            Props::from([
                ("source_type".into(), OwnedValue::from(kind)),
                (
                    "size".into(),
                    OwnedValue::try_from(Value::from((320i32, 200i32))).unwrap(),
                ),
            ])
        };
        let size = (320, 200);
        assert_eq!(stream(vec![(7, props(2))], size), Ok(7));
        assert_eq!(stream(vec![(7, props(1))], size), Err(INVALID_STREAM));
        assert_eq!(
            stream(vec![(7, props(2)), (8, props(2))], size),
            Err(INVALID_STREAM)
        );
        assert_eq!(stream(vec![(7, props(2))], (321, 200)), Err(STREAM_SIZE));
        assert_eq!(stream(vec![(0, props(2))], size), Err(INVALID_STREAM));
    }

    #[test]
    fn fractional_window_stream_checks_optional_size() {
        let logical = (843, 914);
        let mut props = Props::from([("source_type".into(), OwnedValue::from(WINDOW))]);
        assert_eq!(stream(vec![(7, props.clone())], logical), Ok(7));
        let sized = |size: (i32, i32)| OwnedValue::try_from(Value::from(size)).unwrap();
        props.insert("size".into(), sized((1265, 1371)));
        assert_eq!(stream(vec![(7, props.clone())], logical), Ok(7));
        for invalid in [
            sized((1266, 1371)),
            sized((0, 0)),
            sized((-843, -914)),
            OwnedValue::from(1u32),
        ] {
            props.insert("size".into(), invalid);
            assert_eq!(stream(vec![(7, props.clone())], logical), Err(STREAM_SIZE));
        }
    }

    #[test]
    fn monitor_stream_requires_one_positive_rectangular_source() {
        let props = |kind: u32| {
            Props::from([
                ("source_type".into(), OwnedValue::from(kind)),
                (
                    "position".into(),
                    OwnedValue::try_from(Value::from((1920i32, 20i32))).unwrap(),
                ),
                (
                    "size".into(),
                    OwnedValue::try_from(Value::from((1280i32, 720i32))).unwrap(),
                ),
            ])
        };
        let (node, info) = output_stream(vec![(9, props(MONITOR))]).unwrap();
        assert_eq!(node, 9);
        assert_eq!(
            info,
            OutputInfo {
                position: (1920, 20),
                size: (1280, 720)
            }
        );
        assert_eq!(
            info.bounds(),
            serde_json::json!({"x":1920,"y":20,"width":1280,"height":720})
        );
        assert_eq!(output_stream(vec![]).unwrap_err(), INVALID_STREAM);
        assert_eq!(
            output_stream(vec![(9, props(WINDOW))]).unwrap_err(),
            INVALID_STREAM
        );
        assert_eq!(
            output_stream(vec![(9, props(MONITOR)), (10, props(MONITOR))]).unwrap_err(),
            INVALID_STREAM
        );
        assert_eq!(
            output_stream(vec![(0, props(MONITOR))]).unwrap_err(),
            INVALID_STREAM
        );
        let mut missing = props(MONITOR);
        missing.remove("position");
        assert_eq!(
            output_stream(vec![(9, missing)]).unwrap_err(),
            INVALID_STREAM
        );
        let mut invalid = Props::from([("source_type".into(), OwnedValue::from(MONITOR))]);
        invalid.insert(
            "position".into(),
            OwnedValue::try_from(Value::from((i32::MAX, 0i32))).unwrap(),
        );
        invalid.insert(
            "size".into(),
            OwnedValue::try_from(Value::from((1i32, 1i32))).unwrap(),
        );
        assert_eq!(
            output_stream(vec![(9, invalid)]).unwrap_err(),
            INVALID_STREAM
        );
    }
}
