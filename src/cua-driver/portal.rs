//! One window-only ScreenCast session per request. Portal selection is not a
//! verified compositor identity and never yields a pointer authorization.
use crate::{
    apps::Failure,
    capture::{self, Check, CHANGED, FAILED, UNSUPPORTED},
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
    message::Type,
    zvariant::{OwnedFd, OwnedObjectPath, OwnedValue, Value},
    MatchRule,
};
const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const CAST: &str = "org.freedesktop.portal.ScreenCast";
const REQUEST: &str = "org.freedesktop.portal.Request";
const WINDOW: u32 = 2;
type Props = HashMap<String, OwnedValue>;
type Streams = Vec<(u32, Props)>;

pub fn selected() -> bool {
    env::var("DSH_CUA_CAPTURE").as_deref() == Ok("portal")
}
fn connect() -> Result<Connection, Failure> {
    let address = env::var("DBUS_SESSION_BUS_ADDRESS").map_err(|_| UNSUPPORTED)?;
    crate::atspi::open(&address).map_err(|_| UNSUPPORTED)
}
pub fn available() -> bool {
    if crate::apps::executable("gst-launch-1.0").is_none() {
        return false;
    }
    let Ok(conn) = connect() else { return false };
    let source: zbus::Result<OwnedValue> = conn
        .call_method(
            Some(SERVICE),
            PATH,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(CAST, "AvailableSourceTypes"),
        )
        .and_then(|reply| reply.body().deserialize());
    source
        .ok()
        .and_then(|v| u32::try_from(v).ok())
        .is_some_and(|v| v & WINDOW != 0)
}

fn stream(mut streams: Streams, size: (i32, i32)) -> Result<u32, Failure> {
    if streams.len() != 1 {
        return Err(FAILED);
    }
    let (node, mut props) = streams.pop().ok_or(FAILED)?;
    if node == 0
        || node == u32::MAX
        || props
            .remove("source_type")
            .and_then(|v| u32::try_from(v).ok())
            != Some(WINDOW)
    {
        return Err(FAILED);
    }
    if let Some(value) = props.remove("size") {
        if <(i32, i32)>::try_from(value).ok() != Some(size) {
            return Err(CHANGED);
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
        let _ = self.bus.clone().close();
    }
}
impl Portal {
    fn new() -> Result<Self, Failure> {
        let bus = connect()?;
        // Activate the service and pin its unique sender before matching signals.
        bus.call_method(
            Some(SERVICE),
            PATH,
            Some("org.freedesktop.DBus.Peer"),
            "Ping",
            &(),
        )
        .map_err(|_| FAILED)?;
        let owner = bus
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "GetNameOwner",
                &SERVICE,
            )
            .and_then(|m| m.body().deserialize())
            .map_err(|_| FAILED)?;
        let sender = bus
            .unique_name()
            .ok_or(FAILED)?
            .as_str()
            .trim_start_matches(':')
            .replace('.', "_");
        Ok(Self { bus, owner, sender })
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
        .map_err(|_| FAILED)?;
        let actual: OwnedObjectPath = message.body().deserialize().map_err(|_| FAILED)?;
        if actual.as_str() != path {
            return Err(FAILED);
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(responses.next());
        });
        loop {
            check()?;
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
                1 => Err((
                    "SCREENSHOT_CANCELLED",
                    "Window sharing cancelled; do not retry without permission",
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
    let gst = crate::apps::executable("gst-launch-1.0").ok_or(UNSUPPORTED)?;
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
    let streams =
        Streams::try_from(started.remove("streams").ok_or(FAILED)?).map_err(|_| FAILED)?;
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
        .map_err(|_| FAILED)?;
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
        assert_eq!(stream(vec![(7, props(1))], size), Err(FAILED));
        assert_eq!(
            stream(vec![(7, props(2)), (8, props(2))], size),
            Err(FAILED)
        );
        assert_eq!(stream(vec![(7, props(2))], (321, 200)), Err(CHANGED));
        assert_eq!(stream(vec![(0, props(2))], size), Err(FAILED));
    }
}
