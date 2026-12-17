//! Private UI daemon regressions. These only use headless Sway and fake
//! grim fixtures; they never connect to the user's desktop.
use dsh_cua_linux_driver::{
    capture,
    input::PointerHint,
    session::{Session, VirtualScreen},
    ui::{client::Annotations, events::Ui},
    world::WorldId,
};
use image::{ImageFormat, Rgba, RgbaImage};
use serde_json::{json, Value};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs,
    io::Write,
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::Path,
    process::{Child, Command, Stdio},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

// Some tests exercise clients that read process environment variables.
static ENV_SERIAL: Mutex<()> = Mutex::new(());

struct EnvGuard {
    saved: Vec<(&'static str, Option<OsString>)>,
}

impl EnvGuard {
    fn new(keys: &[&'static str]) -> Self {
        Self {
            saved: keys.iter().map(|key| (*key, env::var_os(key))).collect(),
        }
    }
    fn set(&self, key: &str, value: Option<&OsStr>) {
        match value {
            Some(value) => env::set_var(key, value),
            None => env::remove_var(key),
        }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (key, value) in &self.saved {
            match value {
                Some(value) => env::set_var(key, value),
                None => env::remove_var(key),
            }
        }
    }
}

fn script(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn checked() -> Result<(), (&'static str, &'static str)> {
    Ok(())
}

fn screenshot(session: &Session) -> RgbaImage {
    let png = capture::output(
        session.command("grim").arg("-"),
        8 * 1024 * 1024,
        Duration::from_secs(3),
        &checked,
    )
    .unwrap();
    image::load_from_memory_with_format(&png, ImageFormat::Png)
        .unwrap()
        .to_rgba8()
}

fn wait_for<F>(child: &mut Child, what: &str, mut ready: F)
where
    F: FnMut() -> bool,
{
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        if let Ok(Some(status)) = child.try_wait() {
            panic!("{what}: daemon exited early: {status}");
        }
        if ready() {
            return;
        }
        thread::sleep(Duration::from_millis(40));
    }
    panic!("{what}: timed out");
}

fn wait_exit(child: &mut Child, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if child.try_wait().unwrap().is_some() {
            return;
        }
        thread::sleep(Duration::from_millis(30));
    }
    panic!("{what}: daemon did not exit");
}

struct Guard(Child);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn ui_command(session: &Session) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dsh-cua-ui"));
    command
        .env("XDG_RUNTIME_DIR", session.runtime())
        .env("WAYLAND_DISPLAY", session.display().unwrap())
        .env_remove("WAYLAND_SOCKET")
        .env_remove("SWAYSOCK")
        .env_remove("DISPLAY")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit());
    command
}

fn connect_when_ready(child: &mut Child, path: &Path) -> UnixStream {
    let mut connection = None;
    wait_for(child, "control socket", || {
        if let Ok(stream) = UnixStream::connect(path) {
            connection = Some(stream);
            true
        } else {
            false
        }
    });
    connection.unwrap()
}

fn send(connection: &mut UnixStream, event: Value) {
    let mut bytes = serde_json::to_vec(&event).unwrap();
    bytes.push(b'\n');
    connection.write_all(&bytes).unwrap();
}

fn blue(pixel: &Rgba<u8>) -> bool {
    pixel[2] > 150 && pixel[0] < 100
}

fn is_black(pixel: &Rgba<u8>) -> bool {
    pixel[0] < 12 && pixel[1] < 12 && pixel[2] < 15
}

#[test]
#[ignore = "requires private headless Sway, grim and shell fixtures"]
fn indicator_border_pointer_and_clear_on_private_sway() {
    let _serial = ENV_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let host = Session::start(&VirtualScreen::new(320, 240), &checked).unwrap();
    let runtime = host.runtime().to_owned();
    let socket = runtime.join("indicator.sock");
    let mut command = ui_command(&host);
    command.arg("indicator").arg(&socket);
    let mut guard = Guard(command.spawn().unwrap());
    let mut connection = connect_when_ready(&mut guard.0, &socket);
    send(
        &mut connection,
        json!({"kind":"window","pid":4242,"title":"fixture",
               "width":100,"height":60,"hint":[20,30,100,60]}),
    );
    wait_for(&mut guard.0, "hint border", || {
        let image = screenshot(&host);
        blue(image.get_pixel(70, 31)) && is_black(image.get_pixel(70, 60))
    });
    send(
        &mut connection,
        json!({"kind":"pointer","x":100,"y":100,"action":"click"}),
    );
    wait_for(&mut guard.0, "pointer dot", || {
        let image = screenshot(&host);
        (96..=104).any(|x| (96..=104).any(|y| blue(image.get_pixel(x, y))))
    });
    send(&mut connection, json!({"kind":"clear"}));
    wait_for(&mut guard.0, "clear", || {
        let image = screenshot(&host);
        is_black(image.get_pixel(70, 31))
            && (96..=104).all(|x| (96..=104).all(|y| is_black(image.get_pixel(x, y))))
    });
    drop(connection);
    wait_exit(&mut guard.0, "indicator disconnect");
    assert!(!socket.exists(), "indicator left its control socket behind");
    // Keep the session alive until all assertions have observed it.
    assert!(host.width == 320);
}

fn rgba(width: u32, height: u32, color: [u8; 4]) -> RgbaImage {
    RgbaImage::from_pixel(width, height, Rgba(color))
}

fn sway(host: &Session, command: &str) {
    let out = host
        .command("swaymsg")
        .args(["-r", command])
        .output()
        .unwrap();
    assert!(out.status.success(), "{command}: {out:?}");
    let replies: Vec<Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        !replies.is_empty() && replies.iter().all(|v| v["success"] == true),
        "{command}: {replies:?}"
    );
}

#[test]
#[ignore = "requires private headless Sway and fake grim fixtures"]
fn preview_paints_captures_focuses_and_closes_on_private_sway() {
    let _serial = ENV_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let host = Session::start(&VirtualScreen::new(480, 360), &checked).unwrap();
    sway(&host, "output HEADLESS-1 scale 1.5");
    let runtime = host.runtime().to_owned();
    let fakebin = runtime.join("fakebin");
    fs::create_dir(&fakebin).unwrap();
    fs::set_permissions(&fakebin, fs::Permissions::from_mode(0o700)).unwrap();
    let screen_png = runtime.join("screen.png");
    let window_png = runtime.join("window.png");
    let mut screen = rgba(480, 270, [255, 0, 0, 255]);
    // These physical-pixel stripes would disappear in a scale-1 intermediate.
    for y in 0..270 {
        for x in (100..200).step_by(2) {
            screen.put_pixel(x, y, Rgba([0, 0, 255, 255]));
        }
    }
    screen.save(&screen_png).unwrap();
    rgba(200, 100, [0, 255, 0, 255]).save(&window_png).unwrap();
    let env_log = runtime.join("grim-env.log");
    let region_log = runtime.join("grim-regions.log");
    let grim = fakebin.join("grim");
    script(
        &grim,
        &format!(
            "#!/bin/sh\n\
             printf '%s\\n%s\\n%s\\n' \"$WAYLAND_DISPLAY\" \"$XDG_RUNTIME_DIR\" \"${{SWAYSOCK:-unset}}\" >> '{}'\n\
             printf '%s\\n' \"$2\" >> '{}'\n\
             case \"$2\" in\n\
             '0,0 480x270') cat '{}' ;;\n\
             *) cat '{}' ;;\n\
             esac\n",
            env_log.display(),
            region_log.display(),
            screen_png.display(),
            window_png.display()
        ),
    );
    let control = runtime.join("preview.sock");
    let virtual_runtime = runtime.join("virtual-fixture");
    fs::create_dir(&virtual_runtime).unwrap();
    let mut command = ui_command(&host);
    let path = env::var_os("PATH").unwrap_or_default();
    let mut paths = vec![fakebin.clone()];
    paths.extend(env::split_paths(&path));
    command
        .arg("preview")
        .arg("wayland-9")
        .arg(&virtual_runtime)
        .arg("480")
        .arg("270")
        .arg(&control)
        .env("PATH", env::join_paths(paths).unwrap());
    let mut guard = Guard(command.spawn().unwrap());
    let mut connection = connect_when_ready(&mut guard.0, &control);
    wait_for(&mut guard.0, "red virtual screen", || {
        let image = screenshot(&host);
        let content = image.get_pixel(240, 180);
        content[0] > 220 && content[1] < 30
    });
    // No host rule or floating command. Check placement before manipulating it.
    let tree = host
        .command("swaymsg")
        .args(["-r", "-t", "get_tree"])
        .output()
        .unwrap();
    let tree: Value = serde_json::from_slice(&tree.stdout).unwrap();
    assert!(
        tree["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|output| output["nodes"].as_array().into_iter().flatten())
            .flat_map(|ws| ws["floating_nodes"].as_array().into_iter().flatten())
            .any(|node| node["app_id"] == "dsh-cua-preview"),
        "preview did not float"
    );
    sway(
        &host,
        "[app_id=\"^dsh-cua-preview$\"] border none, resize set 320 240, move position 0 0",
    );
    wait_for(&mut guard.0, "native pixels after resize", || {
        let image = screenshot(&host);
        (110..190).all(|x| image.get_pixel(x, 180)[if x % 2 == 0 { 2 } else { 0 }] > 220)
    });
    let image = screenshot(&host);
    assert_eq!(image.dimensions(), (480, 360));
    assert!(
        (110..190).all(|x| image.get_pixel(x, 180)[if x % 2 == 0 { 2 } else { 0 }] > 220),
        "lost native pixels at scale 1.5"
    );
    let text = fs::read_to_string(&region_log).unwrap();
    assert!(text.lines().any(|line| line == "0,0 480x270"), "{text}");
    let seen = fs::read_to_string(&env_log).unwrap();
    let lines: Vec<&str> = seen.lines().collect();
    assert_eq!(
        &lines[..3],
        &["wayland-9", virtual_runtime.to_str().unwrap(), "unset"]
    );

    send(
        &mut connection,
        json!({"kind":"focus","name":"KWrite","x":10,"y":20,"width":200,"height":100}),
    );
    wait_for(&mut guard.0, "focused green window", || {
        let image = screenshot(&host);
        let content = image.get_pixel(240, 180);
        content[1] > 220 && content[0] < 30 && content[2] < 30
    });
    wait_for(&mut guard.0, "targeted grim region", || {
        fs::read_to_string(&region_log)
            .is_ok_and(|text| text.lines().any(|line| line == "10,20 200x100"))
    });

    // Crop origin (10,20), quarter-width, half-height; 1.5x host scale.
    send(&mut connection, json!({"kind":"click","x":60,"y":70}));
    wait_for(&mut guard.0, "preview dot and expanding ring", || {
        let image = screenshot(&host);
        blue(image.get_pixel(120, 180))
            && (140..175).any(|x| image.get_pixel(x, 180)[2] > 40)
            && image.get_pixel(240, 180)[1] > 220
    });
    wait_for(&mut guard.0, "preview dot expired", || {
        screenshot(&host).get_pixel(120, 180)[1] > 220
    });
    send(&mut connection, json!({"kind":"click","x":10,"y":20}));
    wait_for(&mut guard.0, "marker clipped at content edge", || {
        let image = screenshot(&host);
        blue(image.get_pixel(2, 62)) && image.get_pixel(2, 56)[2] < 100
    });

    send(&mut connection, json!({"kind":"screen"}));
    wait_for(&mut guard.0, "screen again", || {
        let image = screenshot(&host);
        let content = image.get_pixel(240, 180);
        content[0] > 220 && content[1] < 30
    });
    // A normal toplevel can still be resized and left on another workspace.
    sway(
        &host,
        "[app_id=\"^dsh-cua-preview$\"] resize set 180 130, move position 0 0",
    );
    wait_for(&mut guard.0, "viewport resize", || {
        let image = screenshot(&host);
        image.get_pixel(135, 100)[0] > 220 && is_black(image.get_pixel(400, 180))
    });
    sway(&host, "workspace 2");
    wait_for(&mut guard.0, "preview stays on original workspace", || {
        is_black(screenshot(&host).get_pixel(135, 100))
    });
    sway(&host, "workspace 1");
    wait_for(&mut guard.0, "preview returns", || {
        screenshot(&host).get_pixel(135, 100)[0] > 220
    });
    // SAFETY: the pid belongs to our direct child and has not been reaped.
    unsafe {
        libc::kill(guard.0.id() as i32, libc::SIGTERM);
    }
    wait_exit(&mut guard.0, "preview SIGTERM");
    assert!(!control.exists(), "preview left its control socket behind");
    assert_eq!(host.width, 480);
}

#[test]
#[ignore = "requires two private headless Sway sessions and grim"]
fn preview_close_is_respected_until_the_session_ends() {
    let _serial = ENV_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let host = Session::start(&VirtualScreen::new(320, 240), &checked).unwrap();
    let source = Session::start(&VirtualScreen::new(320, 240), &checked).unwrap();
    sway(&source, "output HEADLESS-1 bg #ff0000 solid_color");
    let env = EnvGuard::new(&["XDG_RUNTIME_DIR", "WAYLAND_DISPLAY", "DSH_CUA_UI_BIN"]);
    env.set("XDG_RUNTIME_DIR", Some(host.runtime().as_os_str()));
    env.set("WAYLAND_DISPLAY", Some(host.socket.as_os_str()));
    env.set(
        "DSH_CUA_UI_BIN",
        Some(OsStr::new(env!("CARGO_BIN_EXE_dsh-cua-ui"))),
    );
    let mut ui = Ui::new(true, true);
    let hint = PointerHint {
        world: WorldId::VirtualScreen,
        x: 160.,
        y: 120.,
        action: "click",
    };
    ui.offer_preview(Some(&source));
    wait_for_screen(&host, "native preview", |img| {
        img.get_pixel(160, 120)[0] > 220
    });
    ui.pointer(&hint);
    wait_for_screen(&host, "preview-only marker", |img| {
        (100..140).any(|y| blue(img.get_pixel(160, y)))
    });
    assert!(screenshot(&source).get_pixel(160, 120)[0] > 220);
    assert!(
        indicator_child().is_none(),
        "virtual click started desktop indicator"
    );
    sway(&host, "[app_id=\"^dsh-cua-preview$\"] kill");
    wait_for_screen(&host, "closed preview", |img| {
        !ui.preview.running() && is_black(img.get_pixel(160, 120))
    });
    ui.offer_preview(Some(&source));
    ui.pointer(&hint);
    assert!(!ui.preview.running(), "reopened despite user dismissal");
    ui.preview.close();
    ui.offer_preview(Some(&source));
    wait_for_screen(&host, "next session preview", |img| {
        img.get_pixel(160, 120)[0] > 220
    });
    ui.close();
}

fn indicator_child() -> Option<u32> {
    let parent = std::process::id();
    fs::read_dir("/proc").ok()?.flatten().find_map(|entry| {
        let child = entry.file_name().to_str()?.parse::<u32>().ok()?;
        let stat = fs::read_to_string(format!("/proc/{child}/stat")).ok()?;
        let (_, fields) = stat.rsplit_once(") ")?;
        let ppid = fields.split_whitespace().nth(1)?.parse::<u32>().ok()?;
        if ppid != parent {
            return None;
        }
        let cmdline = fs::read(format!("/proc/{child}/cmdline")).ok()?;
        let mut parts = cmdline.split(|byte| *byte == 0);
        parts.next();
        (parts.next() == Some(b"indicator".as_slice())).then_some(child)
    })
}

fn wait_for_screen(session: &Session, what: &str, mut ready: impl FnMut(&RgbaImage) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        if ready(&screenshot(session)) {
            return;
        }
        thread::sleep(Duration::from_millis(40));
    }
    panic!("{what}: timed out");
}

#[test]
#[ignore = "requires private headless Sway, grim and the rust UI binary"]
fn annotations_client_recovers_after_an_indicator_crash() {
    let _serial = ENV_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let host = Session::start(&VirtualScreen::new(320, 240), &checked).unwrap();
    let runtime = host.runtime().to_owned();
    let display = host.display().unwrap().to_owned();
    let env = EnvGuard::new(&["XDG_RUNTIME_DIR", "WAYLAND_DISPLAY", "DSH_CUA_UI_BIN"]);
    env.set("XDG_RUNTIME_DIR", Some(runtime.as_os_str()));
    env.set("WAYLAND_DISPLAY", Some(OsStr::new(&display)));
    env.set(
        "DSH_CUA_UI_BIN",
        Some(OsStr::new(env!("CARGO_BIN_EXE_dsh-cua-ui"))),
    );

    let mut client = Annotations::new(true);
    assert!(client.available());
    client.pointer(100.0, 100.0, "click");
    wait_for_screen(&host, "first indicator pointer", |image| {
        (96..=104).any(|x| (96..=104).any(|y| blue(image.get_pixel(x, y))))
    });
    let first = indicator_child().expect("annotations client did not start the daemon");
    let socket = runtime.join(format!("dsh-cua-indicator-{}.sock", std::process::id()));
    assert!(socket.exists());

    // Kill only the private UI child, leaving its stale socket on disk. The
    // next best-effort annotation must reap it, remove the socket, respawn,
    // and deliver the new pointer without affecting the caller.
    // SAFETY: the pid is our direct, unreaped child process.
    unsafe {
        libc::kill(first as i32, libc::SIGKILL);
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let state = fs::read_to_string(format!("/proc/{first}/stat")).ok();
        let zombie = state.is_some_and(|stat| {
            stat.rsplit_once(") ")
                .is_some_and(|(_, rest)| rest.starts_with('Z'))
        });
        if zombie || Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    client.pointer(210.0, 150.0, "click");
    wait_for_screen(&host, "recovered indicator pointer", |image| {
        let dot = (206..=214).any(|x| (146..=154).any(|y| blue(image.get_pixel(x, y))));
        let stale = (96..=104).all(|x| (96..=104).all(|y| is_black(image.get_pixel(x, y))));
        dot && stale
    });
    let second = indicator_child().expect("indicator was not respawned");
    assert_ne!(second, first);
    assert!(
        client.available(),
        "a single crash consumed the retry budget"
    );
    client.close();
    assert!(!socket.exists(), "closed indicator left its control socket");
    assert!(host.width == 320);
}
