//! ScreenCast sources, rotation and opt-out on a private bus with no desktop.
use dsh_cua_linux_driver::{
    current_visual::{route, Display, Registry},
    portal::{capture_sources, CaptureSources, OutputSession},
    world::Target,
};
use serde_json::json;
use std::{
    collections::HashMap,
    env, fs,
    io::{BufRead, BufReader},
    os::unix::fs::PermissionsExt,
    process::{Child, Command, Stdio},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};
use zbus::{
    blocking::{connection::Builder, MessageIterator},
    message::Type,
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

type Props = HashMap<String, OwnedValue>;
const PATH: &str = "/org/freedesktop/portal/desktop";
const REQUEST: &str = "org.freedesktop.portal.Request";

struct Fixture {
    bus: Child,
    root: std::path::PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.bus.kill();
        let _ = self.bus.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
#[ignore = "requires dbus-daemon; starts an isolated bus only"]
fn probes_sources_rotates_tokens_and_honors_opt_out_before_first_capture() {
    let root = env::temp_dir().join(format!(
        "dsh-portal-persistence-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let mut bus = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut address = String::new();
    BufReader::new(bus.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    let fixture = Fixture { bus, root };
    let address = address.trim().to_owned();
    assert!(address.starts_with("unix:"));
    let stub = fixture.root.join("gst-launch-1.0");
    fs::write(&stub, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(stub, fs::Permissions::from_mode(0o700)).unwrap();
    // This integration test has its own process; no real bus or state is used.
    env::set_var("DBUS_SESSION_BUS_ADDRESS", &address);
    env::set_var("XDG_STATE_HOME", &fixture.root);
    env::set_var("PATH", &fixture.root);

    let service = Builder::address(address.as_str()).unwrap().build().unwrap();
    service
        .request_name("org.freedesktop.portal.Desktop")
        .unwrap();
    let mut calls = MessageIterator::from(&service);
    let worker = thread::spawn(move || {
        let mut masks = [0u32, 1, 2, 3].into_iter();
        let mut starts = 0usize;
        for call in &mut calls {
            let call = call.unwrap();
            let header = call.header();
            if header.message_type() != Type::MethodCall {
                continue;
            }
            let method = header.member().unwrap().as_str();
            if method == "Get" {
                let mask = masks.next().unwrap_or(1);
                service.reply(&header, &Value::from(mask)).unwrap();
                continue;
            }
            let sender = header.sender().unwrap().as_str();
            let id = sender.trim_start_matches(':').replace('.', "_");
            let mut data = Props::new();
            let options: Props = match method {
                "CreateSession" => {
                    let options: Props = call.body().deserialize().unwrap();
                    let token = <&str>::try_from(&options["session_handle_token"]).unwrap();
                    let session = format!("{PATH}/session/{id}/{token}");
                    data.insert(
                        "session_handle".into(),
                        Value::from(session).try_into().unwrap(),
                    );
                    options
                }
                "SelectSources" => {
                    let (_, options): (OwnedObjectPath, Props) = call.body().deserialize().unwrap();
                    if starts == 3 {
                        assert!(!options.contains_key("persist_mode"));
                    } else {
                        assert_eq!(u32::try_from(&options["persist_mode"]).unwrap(), 2);
                    }
                    assert_eq!(u32::try_from(&options["types"]).unwrap(), 1);
                    let token = options
                        .get("restore_token")
                        .map(|v| <&str>::try_from(v).unwrap());
                    assert_eq!(
                        token,
                        [None, Some("test-first"), Some("test-second"), None][starts]
                    );
                    options
                }
                "Start" => {
                    let (_, _, options): (OwnedObjectPath, String, Props) =
                        call.body().deserialize().unwrap();
                    let token = ["test-first", "test-second", "test-third", "ignored"][starts];
                    data.insert(
                        "restore_token".into(),
                        Value::from(token).try_into().unwrap(),
                    );
                    if matches!(starts, 1 | 2) {
                        let properties = HashMap::from([
                            ("source_type", Value::from(1u32)),
                            ("position", Value::from((0i32, 0i32))),
                            ("size", Value::from((1280i32, 720i32))),
                        ]);
                        data.insert(
                            "streams".into(),
                            Value::from(vec![(7u32, properties)]).try_into().unwrap(),
                        );
                    }
                    starts += 1;
                    options
                }
                _ => panic!("unexpected portal method"),
            };
            let token = <&str>::try_from(&options["handle_token"]).unwrap();
            let path = format!("{PATH}/request/{id}/{token}");
            service
                .reply(&header, &ObjectPath::try_from(path.as_str()).unwrap())
                .unwrap();
            service
                .emit_signal(
                    Some(sender),
                    path.as_str(),
                    REQUEST,
                    "Response",
                    &(0u32, data),
                )
                .unwrap();
            if starts == 4 {
                return;
            }
        }
        panic!("private portal disconnected before completing the test");
    });
    for (monitor, window) in [(false, false), (true, false), (false, true), (true, true)] {
        assert_eq!(capture_sources(), CaptureSources { monitor, window });
    }
    let check = || Ok(());
    assert!(OutputSession::open(true, &check).is_err());
    drop(OutputSession::open(true, &check).unwrap());
    drop(OutputSession::open(true, &check).unwrap());
    // A connection created while saving was enabled has not yet opened a stream.
    // Turn saving off before its first screenshot. Omit streams in the mock Start
    // response to stop before PipeWire and verify even an unsolicited token is ignored.
    let marker = fixture.root.join("dsh-cua-linux/screencast-restore-token");
    let mut display = Display::new(true);
    assert!(marker.exists());
    display.set_persistence(false);
    assert!(!marker.exists());
    let mut worlds = Registry::default();
    let handle = worlds
        .current
        .select(
            Target::DesktopVisual {
                app_id: "editor".into(),
                title: "Draft".into(),
            },
            "Draft".into(),
            "fixture",
        )
        .unwrap();
    let mut params = json!({"appHandle":handle});
    let windows = route(
        &mut worlds,
        &mut display,
        "listWindows",
        &params,
        4096,
        &check,
    )
    .unwrap()
    .unwrap();
    params["windowId"] = windows[0]["windowId"].clone();
    let error = route(
        &mut worlds,
        &mut display,
        "screenshot",
        &params,
        4096,
        &check,
    )
    .unwrap()
    .unwrap_err();
    assert_eq!(error.0, "SCREENSHOT_FAILED");
    assert!(!marker.exists());
    worker.join().unwrap();
}
