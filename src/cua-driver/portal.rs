//! One window-only ScreenCast session per request. Portal selection does not
//! attest the window owner and never yields a pointer authorization.
use crate::{
    apps::Failure,
    capture::{self, Check, CHANGED, FAILED},
    world::nonce,
};
use std::{
    collections::HashMap,
    env,
    os::{fd::AsRawFd, unix::process::CommandExt},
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
const WINDOW: u32 = 2;
const UNAVAILABLE: Failure = (
    "UNSUPPORTED_OPERATION",
    "Current Desktop capture requires a desktop portal with window sharing",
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
type Props = HashMap<String, OwnedValue>;
type Streams = Vec<(u32, Props)>;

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

pub fn available() -> bool {
    crate::apps::executable("gst-launch-1.0").is_some() && Portal::new().is_ok()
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
    fn new() -> Result<Self, Failure> {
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
        if u32::try_from(sources).map_err(|_| FAILED)? & WINDOW == 0 {
            return Err(UNAVAILABLE);
        }
        let owner = reply.header().sender().ok_or(FAILED)?.to_string();
        let sender = bus
            .unique_name()
            .ok_or(FAILED)?
            .as_str()
            .trim_start_matches(':')
            .replace('.', "_");
        Ok(Self { bus, owner, sender })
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
                options.insert("types", Value::from(WINDOW));
                options.insert("multiple", Value::from(false));
                self.bus.call_method(
                    dest,
                    PATH,
                    Some(CAST),
                    method,
                    &(session.ok_or(FAILED)?, options),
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

pub fn capture(size: (i32, i32), limit: usize, check: Check<'_>) -> Result<Vec<u8>, Failure> {
    if size.0 <= 0 || size.1 <= 0 {
        return Err(CHANGED);
    }
    let start = Instant::now();
    let guard = || {
        check()?;
        if start.elapsed() >= Duration::from_secs(120) {
            Err(("SCREENSHOT_TIMEOUT", "Window selection timed out"))
        } else {
            Ok(())
        }
    };
    guard()?;
    let gst = crate::apps::executable("gst-launch-1.0").ok_or((
        "UNSUPPORTED_OPERATION",
        "Current Desktop capture requires GStreamer",
    ))?;
    let portal = Portal::new()?;
    let mut created = portal.request("CreateSession", None, &guard)?;
    let handle =
        String::try_from(created.remove("session_handle").ok_or(FAILED)?).map_err(|_| FAILED)?;
    if !handle.starts_with(&format!("{PATH}/session/{}/", portal.sender)) {
        return Err(FAILED);
    }
    let session = OwnedObjectPath::try_from(handle).map_err(|_| FAILED)?;
    portal.request("SelectSources", Some(&session), &guard)?;
    let mut started = portal.request("Start", Some(&session), &guard)?;
    let streams = Streams::try_from(started.remove("streams").ok_or(INVALID_STREAM)?)
        .map_err(|_| INVALID_STREAM)?;
    let node = stream(streams, size)?;
    guard()?;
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
    capture::output(&mut pipeline, limit, Duration::from_secs(60), &guard)
}

#[cfg(test)]
mod tests {
    use super::*;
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
}
