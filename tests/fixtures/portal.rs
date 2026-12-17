//! A short-lived ScreenCast service on the fixture's non-activating bus.
use super::{EnvGuard, PrivateDesktop};
use dsh_cua_linux_driver::portal;
use std::{
    collections::HashMap,
    env, fs,
    os::unix::fs::PermissionsExt,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use zbus::{
    blocking::{connection::Builder, MessageIterator},
    message::Type,
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

type Props = HashMap<String, OwnedValue>;
const PATH: &str = "/org/freedesktop/portal/desktop";
const REQUEST: &str = "org.freedesktop.portal.Request";

pub(super) fn exercise(desktop: &PrivateDesktop) {
    assert_eq!(
        env::var("DBUS_SESSION_BUS_ADDRESS").unwrap(),
        desktop.session_address
    );
    let _path = EnvGuard::new(&["PATH"]);
    // Satisfy executable discovery only. No real stream or media reader.
    let stub = desktop.runtime.join("gst-launch-1.0");
    fs::write(&stub, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(stub, fs::Permissions::from_mode(0o700)).unwrap();
    env::set_var("PATH", &desktop.runtime);
    assert!(!portal::available());

    let bus = Builder::address(desktop.session_address.as_str())
        .unwrap()
        .build()
        .unwrap();
    bus.request_name("org.freedesktop.portal.Desktop").unwrap();
    let mut calls = MessageIterator::from(&bus);
    let (closed, observed) = mpsc::channel();
    let worker = thread::spawn(move || {
        let mut monitor_only = true;
        let mut attempts = 0;
        let mut pending = None;
        let mut opened_scaled_stream = false;
        for call in &mut calls {
            let call = call.unwrap();
            let header = call.header();
            if header.message_type() != Type::MethodCall {
                continue;
            }
            let method = header.member().unwrap().as_str();
            if method == "Get" {
                let (_, property): (String, String) = call.body().deserialize().unwrap();
                assert_eq!(property, "AvailableSourceTypes");
                let types = if monitor_only { 1u32 } else { 2u32 };
                bus.reply(&header, &Value::from(types)).unwrap();
                monitor_only = false;
                continue;
            }
            if method == "Close" {
                assert_eq!(header.interface().unwrap().as_str(), REQUEST);
                assert_eq!(Some(header.path().unwrap().as_str()), pending.as_deref());
                assert!(opened_scaled_stream);
                closed.send(attempts).unwrap();
                return;
            }
            if method == "OpenPipeWireRemote" {
                // The fractional stream passed validation. Stop before any media I/O.
                assert_eq!(attempts, 4);
                assert!(!opened_scaled_stream);
                opened_scaled_stream = true;
                bus.reply_error(
                    &header,
                    "org.freedesktop.portal.Error.NotAllowed",
                    &"denied",
                )
                .unwrap();
                continue;
            }
            let sender = header.sender().unwrap().as_str();
            let id = sender.trim_start_matches(':').replace('.', "_");
            let mut data = Props::new();
            let mut code = 0u32;
            let options: Props = match method {
                "CreateSession" => {
                    let opts: Props = call.body().deserialize().unwrap();
                    let token = <&str>::try_from(&opts["session_handle_token"]).unwrap();
                    let session = format!("{PATH}/session/{id}/{token}");
                    data.insert(
                        "session_handle".into(),
                        Value::from(session).try_into().unwrap(),
                    );
                    opts
                }
                "SelectSources" => {
                    let (_, opts): (OwnedObjectPath, Props) = call.body().deserialize().unwrap();
                    assert_eq!(u32::try_from(&opts["types"]).unwrap(), 2);
                    assert!(!bool::try_from(&opts["multiple"]).unwrap());
                    assert!(
                        !opts.contains_key("restore_token") && !opts.contains_key("persist_mode")
                    );
                    opts
                }
                "Start" => {
                    attempts += 1;
                    if attempts == 3 {
                        bus.reply_error(
                            &header,
                            "org.freedesktop.portal.Error.NotAllowed",
                            &"denied",
                        )
                        .unwrap();
                        continue;
                    }
                    if attempts == 4 {
                        let props = HashMap::from([
                            ("source_type", Value::from(2u32)),
                            ("size", Value::from((1265i32, 1371i32))),
                        ]);
                        let streams = Value::from(vec![(7u32, props)]);
                        data.insert("streams".into(), streams.try_into().unwrap());
                    } else {
                        code = attempts;
                    }
                    let (_, _, opts): (OwnedObjectPath, String, Props) =
                        call.body().deserialize().unwrap();
                    opts
                }
                _ => panic!("unexpected portal call {method}"),
            };
            let token = <&str>::try_from(&options["handle_token"]).unwrap();
            let path = format!("{PATH}/request/{id}/{token}");
            bus.reply(&header, &ObjectPath::try_from(path.as_str()).unwrap())
                .unwrap();
            if code == 5 {
                pending = Some(path); // Simulate an unanswered picker.
            } else {
                bus.emit_signal(
                    Some(sender),
                    path.as_str(),
                    REQUEST,
                    "Response",
                    &(code, data),
                )
                .unwrap();
            }
        }
    });
    let capture_error = || {
        let deadline = Instant::now() + Duration::from_secs(1);
        portal::capture((843, 914), 4096, &|| {
            (Instant::now() < deadline)
                .then_some(())
                .ok_or(("NATIVE_TIMEOUT", "fixture deadline"))
        })
        .unwrap_err()
        .0
    };
    assert_eq!(
        capture_error(),
        "UNSUPPORTED_OPERATION",
        "monitor-only portal"
    );
    assert!(portal::available());
    assert_eq!(capture_error(), "SCREENSHOT_CANCELLED");
    assert_eq!(capture_error(), "SCREENSHOT_FAILED");
    assert_eq!(capture_error(), "PERMISSION_DENIED");
    assert_eq!(capture_error(), "PERMISSION_DENIED", "fractional stream");
    assert_eq!(capture_error(), "NATIVE_TIMEOUT");
    assert_eq!(observed.recv_timeout(Duration::from_secs(2)).unwrap(), 5);
    worker.join().unwrap();
}
