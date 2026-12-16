//! Private Sway and buses. The driver's own environment is never changed.
use crate::{
    apps::Failure,
    capture::{self, Check, Placement, FAILED, UNSUPPORTED},
    visual::Source,
    world::{nonce, WorldId},
};
use serde_json::Value;
use std::{
    env, fs,
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

pub const DARK: &str = "#000000";
pub const LIGHT: &str = "#ffffff";

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VirtualScreen {
    pub width: u32,
    pub height: u32,
    pub background: Option<String>,
    pub theme: bool,
    pub gtk_theme: Option<String>,
}

impl VirtualScreen {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            background: None,
            theme: true,
            gtk_theme: None,
        }
    }

    pub fn validate(&self) -> Result<(), Failure> {
        if !(1..=16384).contains(&self.width)
            || !(1..=16384).contains(&self.height)
            || u64::from(self.width) * u64::from(self.height) > 40_000_000
        {
            return Err(("INVALID_ARGUMENT", "Invalid virtual screen size"));
        }
        // The color is embedded in sway.conf. Never interpolate unchecked text.
        if self.background.as_deref().is_some_and(|value| {
            value.len() != 7
                || !value.starts_with('#')
                || !value[1..].bytes().all(|b| b.is_ascii_hexdigit())
        }) {
            return Err(("INVALID_ARGUMENT", "Invalid virtual screen background"));
        }
        if self.gtk_theme.as_deref().is_some_and(|value| {
            value.is_empty()
                || value.encode_utf16().count() > 256
                || value.bytes().any(|b| b.is_ascii_control())
        }) {
            return Err(("INVALID_ARGUMENT", "Invalid GTK theme"));
        }
        Ok(())
    }
}

/// Host appearance preference as published by the settings portal. Failures
/// are normal on desktops without a portal and fall back to the dark backdrop.
pub fn color_scheme() -> Option<u32> {
    let address = env::var("DBUS_SESSION_BUS_ADDRESS").ok()?;
    let connection = crate::atspi::open(&address).ok()?;
    let reply = connection
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Settings"),
            "Read",
            &("org.freedesktop.appearance", "color-scheme"),
        )
        .ok()?;
    let value: zbus::zvariant::OwnedValue = reply.body().deserialize().ok()?;
    u32::try_from(value).ok()
}

fn preferred_background(chosen: Option<&str>, scheme: impl FnOnce() -> Option<u32>) -> String {
    if let Some(background) = chosen {
        return background.to_ascii_lowercase();
    }
    if scheme() == Some(2) {
        LIGHT.into()
    } else {
        DARK.into()
    }
}

fn theme_dirs() -> Vec<PathBuf> {
    let configured = env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut parts: Vec<PathBuf> = env::split_paths(&configured).collect();
    if let Some(extra) = env::var_os("DSH_CUA_ATSPI_DATA").filter(|value| !value.is_empty()) {
        let extra = PathBuf::from(extra);
        if !parts.contains(&extra) {
            parts.insert(0, extra);
        }
    }
    let mut dirs: Vec<PathBuf> = parts.into_iter().map(|part| part.join("themes")).collect();
    if let Some(home) = env::var_os("HOME").filter(|value| !value.is_empty()) {
        let home = PathBuf::from(home);
        dirs.push(home.join(".local/share/themes"));
        dirs.push(home.join(".themes"));
    }
    dirs
}

fn parse_gsettings_theme(bytes: &[u8]) -> Option<String> {
    let value = std::str::from_utf8(bytes).ok()?.trim().trim_matches('\'');
    (!value.is_empty()).then(|| value.to_owned())
}

fn gsettings_theme() -> Option<String> {
    let mut command = Command::new("gsettings");
    command.args(["get", "org.gnome.desktop.interface", "gtk-theme"]);
    let bytes =
        capture::output(&mut command, 64 * 1024, Duration::from_secs(2), &|| Ok(())).ok()?;
    parse_gsettings_theme(&bytes)
}

fn pick_theme(name: String, scheme: Option<u32>, dirs: &[PathBuf]) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    if scheme == Some(1) {
        let dark = format!("{name}-dark");
        if dirs.iter().any(|dir| dir.join(&dark).is_dir()) {
            return Some(dark);
        }
    }
    Some(name)
}

fn explicit_theme(primary: Option<String>, fallback: Option<String>) -> Option<String> {
    primary
        .filter(|value| !value.is_empty())
        .or_else(|| fallback.filter(|value| !value.is_empty()))
}

fn host_gtk_theme(options: &VirtualScreen) -> Option<String> {
    if !options.theme {
        return None;
    }
    if let Some(chosen) = explicit_theme(options.gtk_theme.clone(), env::var("GTK_THEME").ok()) {
        return Some(chosen);
    }
    let name = gsettings_theme()?;
    pick_theme(name, color_scheme(), &theme_dirs())
}

struct Group {
    child: Child,
    application: bool,
}
impl Group {
    fn signal(&self, sig: i32) {
        // SAFETY: process_group(0) made this child the leader. The leader is
        // deliberately not reaped until shutdown so the PGID cannot be reused.
        unsafe {
            libc::kill(-(self.child.id() as i32), sig);
        }
    }
    fn alive(&self) -> bool {
        // SAFETY: waitid writes to a properly aligned siginfo_t, WNOWAIT
        // preserves ownership of the leader for subsequent group shutdown.
        unsafe {
            let mut info = std::mem::zeroed::<libc::siginfo_t>();
            let status = libc::waitid(
                libc::P_PID,
                self.child.id(),
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            );
            status != 0 || info.si_pid() == 0
        }
    }
}

pub struct Session {
    runtime: PathBuf,
    pub socket: PathBuf,
    ipc: PathBuf,
    pub atspi_address: String,
    bus: String,
    groups: Vec<Group>,
    pub width: u32,
    pub height: u32,
    empty: Option<Instant>,
    pub seat: Option<crate::seat::Seat>,
    gtk_theme: Option<String>,
}
impl Session {
    fn allocate(width: u32, height: u32) -> Result<Self, Failure> {
        // Fixed trusted parent and hex suffix also keep XML and D-Bus path syntax unambiguous.
        let runtime = PathBuf::from(format!("/tmp/dsh-cua-{}", nonce().map_err(|_| FAILED)?));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&runtime)
            .map_err(|_| FAILED)?;
        let bus = format!("unix:path={}/session", runtime.display());
        let atspi_address = format!("unix:path={}/accessibility", runtime.display());
        Ok(Self {
            runtime,
            socket: PathBuf::new(),
            ipc: PathBuf::new(),
            atspi_address,
            bus,
            groups: vec![],
            width,
            height,
            empty: None,
            seat: None,
            gtk_theme: None,
        })
    }
    pub fn command(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        for var in [
            "WAYLAND_SOCKET",
            "WAYLAND_DISPLAY",
            "DISPLAY",
            "SWAYSOCK",
            "I3SOCK",
            "XAUTHORITY",
            "XDG_ACTIVATION_TOKEN",
            "DESKTOP_STARTUP_ID",
            "DBUS_STARTER_ADDRESS",
            "DBUS_STARTER_BUS_TYPE",
            "LISTEN_FDS",
            "LISTEN_PID",
            "NOTIFY_SOCKET",
        ] {
            cmd.env_remove(var);
        }
        cmd.env("XDG_RUNTIME_DIR", &self.runtime)
            .env("DBUS_SESSION_BUS_ADDRESS", &self.bus)
            .env("AT_SPI_BUS_ADDRESS", &self.atspi_address)
            .env("XDG_SESSION_TYPE", "wayland")
            .env("XDG_CURRENT_DESKTOP", "sway")
            .env("XDG_SESSION_DESKTOP", "sway")
            .env("GTK_A11Y", "atspi")
            .env("NO_AT_BRIDGE", "0")
            .env("QT_LINUX_ACCESSIBILITY_ALWAYS_ON", "1");
        if let Some(data) = env::var_os("DSH_CUA_ATSPI_DATA") {
            let mut dirs = crate::apps::data_dirs();
            dirs.push(PathBuf::from(data));
            if let Ok(value) = env::join_paths(dirs) {
                cmd.env("XDG_DATA_DIRS", value);
            }
        }
        if self.socket.is_absolute() {
            cmd.env("WAYLAND_DISPLAY", &self.socket);
        }
        if self.ipc.is_absolute() {
            cmd.env("SWAYSOCK", &self.ipc);
        }
        if let Some(theme) = &self.gtk_theme {
            cmd.env("GTK_THEME", theme);
        }
        cmd
    }
    fn spawn(&mut self, cmd: &mut Command, application: bool) -> Result<u32, Failure> {
        let child = cmd
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| UNSUPPORTED)?;
        let pid = child.id();
        self.groups.push(Group { child, application });
        self.empty = None;
        Ok(pid)
    }
    fn wait_for(&self, check: Check<'_>, ready: impl Fn() -> bool) -> Result<(), Failure> {
        let start = Instant::now();
        loop {
            check()?;
            if self.groups.iter().any(|g| !g.application && !g.alive())
                || start.elapsed() > Duration::from_secs(10)
            {
                return Err(FAILED);
            }
            if ready() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn find(&self, prefix: &str) -> Option<PathBuf> {
        fs::read_dir(&self.runtime)
            .ok()?
            .flatten()
            .find(|p| {
                p.file_name().to_string_lossy().starts_with(prefix)
                    && p.file_type().is_ok_and(|t| t.is_socket())
            })
            .map(|p| p.path())
    }
    fn start_buses(&mut self, check: Check<'_>) -> Result<(), Failure> {
        let services = env::var_os("DSH_CUA_ATSPI_SERVICES")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/usr/share/dbus-1/accessibility-services"));
        if !services.is_absolute() {
            return Err(UNSUPPORTED);
        }
        let dir = services
            .to_string_lossy()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let conf = self.runtime.join("at-spi.conf");
        fs::write(&conf,format!(r#"<busconfig><type>accessibility</type><listen>{}</listen><auth>EXTERNAL</auth>
<servicedir>{dir}</servicedir><policy context="default"><allow user="*"/><allow send_destination="*"/>
<allow receive_sender="*"/><allow own="*"/></policy></busconfig>"#,self.atspi_address)).map_err(|_|FAILED)?;
        check()?;
        let mut session = self.command("dbus-daemon");
        session.args(["--nofork", "--session", &format!("--address={}", self.bus)]);
        self.spawn(&mut session, false)?;
        self.wait_for(check, || self.find("session").is_some())?;
        let mut ax = self.command("dbus-daemon");
        ax.args(["--nofork", &format!("--config-file={}", conf.display())]);
        self.spawn(&mut ax, false)?;
        self.wait_for(check, || self.find("accessibility").is_some())
    }
    pub fn start(options: &VirtualScreen, check: Check<'_>) -> Result<Self, Failure> {
        check()?;
        options.validate()?;
        let (width, height) = (options.width, options.height);
        let mut s = Self::allocate(width, height)?;
        s.gtk_theme = host_gtk_theme(options);
        s.start_buses(check)?;
        let background = preferred_background(options.background.as_deref(), color_scheme);
        let config = s.runtime.join("sway.conf");
        fs::write(&config,format!("default_border none\noutput HEADLESS-1 resolution {width}x{height}\noutput HEADLESS-1 bg {background} solid_color\n")).map_err(|_|FAILED)?;
        let mut cmd = s.command("sway");
        cmd.arg("-c")
            .arg(config)
            .env("WLR_BACKENDS", "headless")
            .env("WLR_HEADLESS_OUTPUTS", "1")
            .env("WLR_LIBINPUT_NO_DEVICES", "1")
            .env("WLR_RENDERER_ALLOW_SOFTWARE", "1")
            .env("LIBGL_ALWAYS_SOFTWARE", "1");
        check()?;
        s.spawn(&mut cmd, false)?;
        s.wait_for(check, || {
            s.find("wayland-").is_some() && s.find("sway-ipc.").is_some()
        })?;
        s.socket = s.find("wayland-").ok_or(FAILED)?;
        s.ipc = s.find("sway-ipc.").ok_or(FAILED)?;
        let outputs = s.query("get_outputs", check)?;
        if !outputs.as_array().is_some_and(|outputs| {
            outputs.len() == 1
                && outputs[0]["name"] == "HEADLESS-1"
                && outputs[0]["rect"]["width"] == width
                && outputs[0]["rect"]["height"] == height
        }) {
            return Err(FAILED);
        }
        // Keep capabilities present before the first toolkit connects. An
        // accessible application can still use AT-SPI if no seat is available.
        s.seat = crate::seat::Seat::connect(&s.socket, check).ok();
        check()?;
        Ok(s)
    }
    pub fn cancel_launch(&self, leader: u32) {
        if let Some(g) = self
            .groups
            .iter()
            .find(|g| g.application && g.child.id() == leader)
        {
            g.signal(libc::SIGKILL);
        }
    }
    /// Private runtime directory for the virtual compositor (not the host's).
    pub fn runtime(&self) -> &Path {
        &self.runtime
    }

    /// Wayland display name inside `runtime()`, suitable for grim's environment.
    pub fn display(&self) -> Option<&str> {
        self.socket.file_name()?.to_str()
    }
    pub fn launch(&mut self, argv: &[String]) -> Result<u32, Failure> {
        if !self.socket.is_absolute() || !self.ipc.is_absolute() {
            return Err(UNSUPPORTED);
        }
        let mut cmd = self.command(argv.first().ok_or(UNSUPPORTED)?);
        self.spawn(cmd.args(&argv[1..]), true)
    }
    pub(crate) fn focused(&self, check: Check<'_>) -> Result<Placement, Failure> {
        fn visit(node: &Value, out: &mut Vec<Placement>) -> Result<(), Failure> {
            if node["focused"] == true && node["pid"].is_u64() {
                walk(node, out)?;
                return Ok(());
            }
            for key in ["nodes", "floating_nodes"] {
                if let Some(children) = node[key].as_array() {
                    for child in children {
                        visit(child, out)?;
                    }
                }
            }
            Ok(())
        }
        let mut rows = vec![];
        visit(&self.query("get_tree", check)?, &mut rows)?;
        if rows.len() != 1 {
            return Err(crate::capture::CHANGED);
        }
        let row = rows.remove(0);
        row.verify()?;
        Ok(row)
    }
    fn query(&self, what: &str, check: Check<'_>) -> Result<Value, Failure> {
        if !self.ipc.is_absolute() {
            return Err(UNSUPPORTED);
        }
        let bytes = capture::output(
            self.command("swaymsg")
                .arg("-s")
                .arg(&self.ipc)
                .args(["-r", "-t", what]),
            8 << 20,
            Duration::from_secs(2),
            check,
        )?;
        serde_json::from_slice(&bytes).map_err(|_| FAILED)
    }
    pub fn finished(&mut self) -> bool {
        if self.groups.iter().any(|g| !g.application && !g.alive()) {
            return true;
        }
        if self.groups.iter().any(|g| g.application && g.alive()) {
            self.empty = None;
            return false;
        }
        if self.empty.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(2) {
            return false;
        }
        self.empty = None;
        self.windows(&|| Ok(())).is_ok_and(|rows| rows.is_empty())
    }
}

fn walk(node: &Value, rows: &mut Vec<Placement>) -> Result<(), Failure> {
    if !node.is_object() {
        return Err(FAILED);
    }
    for key in ["nodes", "floating_nodes"] {
        if let Some(list) = node.get(key) {
            for child in list.as_array().ok_or(FAILED)? {
                walk(child, rows)?;
            }
        }
    }
    if node["pid"].is_null() || node["pid"] == 0 {
        return Ok(());
    }
    let pid = u32::try_from(node["pid"].as_u64().ok_or(FAILED)?).map_err(|_| FAILED)?;
    let rect = &node["rect"];
    let client = &node["window_rect"];
    let use_client =
        client["width"].as_u64().unwrap_or(0) > 0 && client["height"].as_u64().unwrap_or(0) > 0;
    let size = if use_client { client } else { rect };
    let axis = |key: &str| -> Result<i32, Failure> {
        let offset = if use_client {
            client[key].as_i64().ok_or(FAILED)?
        } else {
            0
        };
        rect[key]
            .as_i64()
            .and_then(|v| v.checked_add(offset))
            .and_then(|v| i32::try_from(v).ok())
            .ok_or(FAILED)
    };
    rows.push(Placement {
        pid,
        id: node["id"].as_u64().ok_or(FAILED)?.to_string(),
        title: node["name"].as_str().unwrap_or_default().into(),
        app: node["app_id"]
            .as_str()
            .or_else(|| node["window_properties"]["class"].as_str())
            .unwrap_or_default()
            .into(),
        x: axis("x")?,
        y: axis("y")?,
        width: size["width"]
            .as_u64()
            .and_then(|n| n.try_into().ok())
            .ok_or(FAILED)?,
        height: size["height"]
            .as_u64()
            .and_then(|n| n.try_into().ok())
            .ok_or(FAILED)?,
        visible: node["visible"] == true,
        native: true,
    });
    Ok(())
}
impl Source for Session {
    fn world(&self) -> WorldId {
        WorldId::VirtualScreen
    }
    fn windows(&self, check: Check<'_>) -> Result<Vec<Placement>, Failure> {
        let tree = self.query("get_tree", check)?;
        if tree["type"] != "root" || !tree["nodes"].is_array() {
            return Err(FAILED);
        }
        let mut rows = vec![];
        walk(&tree, &mut rows)?;
        Ok(rows)
    }
    fn capture(&self, row: &Placement, limit: usize, check: Check<'_>) -> Result<Vec<u8>, Failure> {
        row.verify()?;
        if !self.socket.is_absolute()
            || row.x < 0
            || row.y < 0
            || (row.x as u32).saturating_add(row.width) > self.width
            || (row.y as u32).saturating_add(row.height) > self.height
        {
            return Err(capture::CHANGED);
        }
        let geometry = format!("{},{} {}x{}", row.x, row.y, row.width, row.height);
        capture::output(
            self.command("grim").args(["-g", &geometry, "-"]),
            limit,
            Duration::from_secs(10),
            check,
        )
    }
}

fn mounted(dir: &Path) -> bool {
    let prefix = format!("{}/", dir.display());
    fs::read_to_string("/proc/self/mountinfo").map_or(true, |mounts| {
        mounts
            .lines()
            .filter_map(|s| s.split_whitespace().nth(4))
            .any(|s| s.starts_with(&prefix) || Path::new(s) == dir)
    })
}
impl Drop for Session {
    fn drop(&mut self) {
        self.seat.take();
        for g in self.groups.iter().rev() {
            g.signal(libc::SIGTERM);
        }
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(450) && self.groups.iter().any(Group::alive) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let kill_deadline = Instant::now() + Duration::from_millis(350);
        for g in self.groups.iter_mut().rev() {
            g.signal(libc::SIGKILL);
            // Never block unbounded on a process stuck in the kernel. A child
            // that has not exited by the deadline is left to be reparented
            // when this driver exits; we still avoid recursing into a mount.
            while Instant::now() < kill_deadline {
                match g.child.try_wait() {
                    Ok(Some(_)) | Err(_) => break,
                    Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        }
        while mounted(&self.runtime) && start.elapsed() < Duration::from_millis(800) {
            std::thread::sleep(Duration::from_millis(25));
        }
        // Only recurse into the private directory we created, never into a FUSE mount.
        if self.runtime.parent() == Some(Path::new("/tmp"))
            && self
                .runtime
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("dsh-cua-"))
            && !mounted(&self.runtime)
        {
            let _ = fs::remove_dir_all(&self.runtime);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::ffi::OsStr;

    #[test]
    fn light_and_dark_preferences_pick_white_and_black() {
        assert_eq!(preferred_background(None, || Some(2)), LIGHT);
        assert_eq!(preferred_background(None, || Some(1)), DARK);
        assert_eq!(preferred_background(None, || None), DARK);
    }

    #[test]
    fn screen_overrides_are_checked_before_startup() {
        assert_eq!(
            preferred_background(Some("#123ABC"), || -> Option<u32> {
                panic!("a valid override must not query the portal")
            }),
            "#123abc"
        );
        for (width, height) in [(0, 720), (1, 16385), (8000, 5001)] {
            assert!(VirtualScreen::new(width, height).validate().is_err());
        }
        let mut options = VirtualScreen::new(8000, 5000);
        options.background = Some("#123ABC".into());
        options.validate().unwrap();
        options.background = Some("#123abc\n".into());
        assert!(options.validate().is_err());
        options.background = None;
        options.gtk_theme = Some("invalid\0theme".into());
        assert!(options.validate().is_err());
    }

    #[test]
    fn explicit_theme_wins_and_adoption_can_be_switched_off() {
        assert_eq!(
            explicit_theme(Some("Adwaita".into()), Some("Breeze".into())).as_deref(),
            Some("Adwaita")
        );
        assert_eq!(
            explicit_theme(None, Some("Breeze".into())).as_deref(),
            Some("Breeze")
        );
        assert_eq!(
            explicit_theme(Some(String::new()), Some("Breeze".into())).as_deref(),
            Some("Breeze")
        );
        assert_eq!(
            explicit_theme(Some(String::new()), Some(String::new())),
            None
        );
        let mut options = VirtualScreen::new(800, 600);
        options.gtk_theme = Some("Adwaita:dark".into());
        assert_eq!(host_gtk_theme(&options).as_deref(), Some("Adwaita:dark"));
        options.theme = false;
        assert_eq!(host_gtk_theme(&options), None);
    }

    #[test]
    fn dark_variant_is_chosen_only_when_the_theme_ships_one() {
        let root = env::temp_dir().join(format!("dsh-cua-theme-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("adw-gtk3-dark")).unwrap();
        let dirs = vec![root.clone()];
        assert_eq!(
            pick_theme("adw-gtk3".into(), Some(2), &dirs).as_deref(),
            Some("adw-gtk3")
        );
        assert_eq!(
            pick_theme("adw-gtk3".into(), Some(1), &dirs).as_deref(),
            Some("adw-gtk3-dark")
        );
        assert_eq!(
            pick_theme("Breeze".into(), Some(1), &dirs).as_deref(),
            Some("Breeze")
        );
        assert_eq!(pick_theme(String::new(), Some(1), &dirs), None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn gsettings_text_is_unquoted_and_invalid_output_is_ignored() {
        assert_eq!(
            parse_gsettings_theme(b"'adw-gtk3'\n").as_deref(),
            Some("adw-gtk3")
        );
        assert_eq!(parse_gsettings_theme(b"''\n"), None);
        assert_eq!(parse_gsettings_theme(b""), None);
        assert_eq!(parse_gsettings_theme(&[0xff]), None);
    }

    #[test]
    fn session_environment_carries_accessibility_and_theme() {
        let mut session = Session::allocate(1280, 720).unwrap();
        session.gtk_theme = Some("adw-gtk3".into());
        let command = session.command("true");
        let value = |key: &str| {
            command
                .get_envs()
                .find(|(name, _)| *name == OsStr::new(key))
                .and_then(|(_, value)| value)
                .and_then(|value| value.to_str())
        };
        assert_eq!(value("GTK_THEME"), Some("adw-gtk3"));
        assert_eq!(value("GTK_A11Y"), Some("atspi"));
        assert_eq!(value("XDG_CURRENT_DESKTOP"), Some("sway"));
        assert!(
            value("AT_SPI_BUS_ADDRESS").is_some_and(|address| address.ends_with("/accessibility"))
        );
        assert!(
            value("DBUS_SESSION_BUS_ADDRESS").is_some_and(|address| address.ends_with("/session"))
        );
        let path = session.runtime.clone();
        drop(session);
        assert!(!path.exists());
    }

    #[test]
    fn floating_client_geometry() {
        let tree = json!({"floating_nodes":[{"pid":42,"id":7,"rect":{"x":40,"y":10},"visible":true,"window_rect":{"x":1,"y":20,"width":300,"height":100}}]});
        let mut rows = vec![];
        walk(&tree, &mut rows).unwrap();
        assert_eq!(
            rows[0].bounds(),
            json!({"x":41,"y":30,"width":300,"height":100})
        );
        assert!(walk(&json!({"nodes":false}), &mut rows).is_err());
    }
    #[test]
    fn failed_query_never_means_finished() {
        let mut s = Session::allocate(800, 600).unwrap();
        s.empty = Some(Instant::now() - Duration::from_secs(3));
        assert!(!s.finished());
        assert!(s.launch(&["false".into()]).is_err());
        let path = s.runtime.clone();
        drop(s);
        assert!(!path.exists());
    }
    #[test]
    #[ignore = "requires headless Sway, grim, AT-SPI and dbus-daemon"]
    fn private_screen_smoke() {
        let mut s = Session::start(&VirtualScreen::new(800, 600), &|| Ok(())).unwrap();
        let seat = s.seat.as_mut().expect("private seat");
        seat.motion(51, 62, 800, 600).unwrap();
        seat.button(272, true).unwrap();
        assert!(seat.button(272, true).is_err());
        assert!(seat.ensure_free(272).is_err());
        seat.button(272, false).unwrap();
        seat.type_text("A虚拟屏🦀", &|| Ok(())).unwrap();
        seat.key(30, true, 1).unwrap();
        assert!(seat.type_text("x", &|| Ok(())).is_err());
        assert!(seat.key(30, true, 0).is_err());
        seat.key(29, true, 0).unwrap();
        seat.key(29, false, 0).unwrap();
        assert!(seat.ensure_free(30).is_err());
        seat.key(30, false, 1).unwrap();
        assert!(seat.key(30, false, 1).is_err());
        assert!(s.windows(&|| Ok(())).unwrap().is_empty());
        let bus = crate::atspi::Bus::connect(&s.atspi_address).unwrap();
        assert!(bus.roots().unwrap().is_empty());
        let png = capture::output(
            s.command("grim").arg("-"),
            1 << 20,
            Duration::from_secs(3),
            &|| Ok(()),
        )
        .unwrap();
        let frame =
            capture::screenshot(&png, &json!({"bounds":{"width":800,"height":600}})).unwrap();
        assert_eq!(frame["pixelWidth"], 800);
        let path = s.runtime.clone();
        drop(s);
        assert!(!path.exists());
    }
    #[test]
    #[ignore = "requires private dbus-daemon"]
    fn private_buses_are_reclaimed() {
        let mut s = Session::allocate(800, 600).unwrap();
        s.start_buses(&|| Ok(())).unwrap();
        let bus = crate::atspi::Bus::connect(&s.atspi_address).unwrap();
        let other = crate::atspi::Bus::connect(&s.bus).unwrap();
        assert_ne!(bus.id, other.id);
        let dir = s.runtime.clone();
        drop(s);
        assert!(!dir.exists());
    }
}
