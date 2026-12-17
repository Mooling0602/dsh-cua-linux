//! Registry access is bound to a single explicitly addressed connection.
use crate::{
    apps::Failure,
    world::{running_id, Target, World, WorldId},
};
use std::{fs, time::Duration};
use zbus::{
    blocking::{connection::Builder, Connection},
    zvariant::{OwnedObjectPath, OwnedValue},
};
pub const ROOT: &str = "/org/a11y/atspi/accessible/root";
pub const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const REGISTRY: &str = "org.a11y.atspi.Registry";
const DBUS: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";
pub type Ref = (String, OwnedObjectPath);
#[derive(Clone)]
pub struct Bus {
    pub(crate) connection: Connection,
    pub id: String,
}

pub(crate) fn open(address: &str) -> zbus::Result<Connection> {
    if !address.starts_with("unix:") || address.contains(';') {
        return Err(zbus::Error::Failure("Expected one local bus".into()));
    }
    Builder::address(address)?
        .method_timeout(Duration::from_millis(800))
        .build()
}

impl Bus {
    pub fn current() -> zbus::Result<Self> {
        if let Some(address) = std::env::var_os("AT_SPI_BUS_ADDRESS") {
            let address = address
                .into_string()
                .map_err(|_| zbus::Error::Failure("Invalid accessibility bus address".into()))?;
            if !address.is_empty() {
                return Self::connect(&address);
            }
        }
        let session = std::env::var("DBUS_SESSION_BUS_ADDRESS")
            .map_err(|_| zbus::Error::Failure("No session bus".into()))?;
        let address: String = open(&session)?
            .call_method(
                Some("org.a11y.Bus"),
                "/org/a11y/bus",
                Some("org.a11y.Bus"),
                "GetAddress",
                &(),
            )?
            .body()
            .deserialize()?;
        Self::connect(&address)
    }
    pub fn connect(address: &str) -> zbus::Result<Self> {
        let connection = open(address)?;
        let id: String = connection
            .call_method(Some(DBUS), DBUS_PATH, Some(DBUS), "GetId", &())?
            .body()
            .deserialize()?;
        if id.is_empty() {
            return Err(zbus::Error::Failure("Missing bus identity".into()));
        }
        Ok(Self { connection, id })
    }
    pub fn children(&self, peer: &str, path: &str) -> zbus::Result<Vec<Ref>> {
        self.connection
            .call_method(Some(peer), path, Some(ACCESSIBLE), "GetChildren", &())?
            .body()
            .deserialize()
    }
    pub fn property(
        &self,
        peer: &str,
        path: &str,
        interface: &str,
        key: &str,
    ) -> zbus::Result<OwnedValue> {
        self.connection
            .call_method(
                Some(peer),
                path,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(interface, key),
            )?
            .body()
            .deserialize()
    }
    pub fn name(&self, peer: &str, path: &str) -> zbus::Result<String> {
        Ok(String::try_from(
            self.property(peer, path, ACCESSIBLE, "Name")?,
        )?)
    }
    pub fn state(&self, peer: &str, path: &str) -> zbus::Result<Vec<u32>> {
        self.connection
            .call_method(Some(peer), path, Some(ACCESSIBLE), "GetState", &())?
            .body()
            .deserialize()
    }
    pub fn identity(&self, peer: &str) -> Option<(u32, String)> {
        if !peer.starts_with(':') {
            return None;
        }
        let pid: u32 = self
            .connection
            .call_method(
                Some(DBUS),
                DBUS_PATH,
                Some(DBUS),
                "GetConnectionUnixProcessID",
                &peer,
            )
            .ok()?
            .body()
            .deserialize()
            .ok()?;
        let exe = fs::read_link(format!("/proc/{pid}/exe"))
            .ok()?
            .into_os_string()
            .into_string()
            .ok()?;
        Some((pid, exe))
    }
    pub fn roots(&self) -> zbus::Result<Vec<Ref>> {
        self.children(REGISTRY, ROOT)
    }
}

#[derive(Clone)]
pub struct Running {
    pub world: WorldId,
    pub id: String,
    pub name: String,
    pub pid: u32,
    pub exe: String,
    pub target: Target,
}
impl Running {
    pub fn display(&self) -> String {
        self.name.clone()
    }
    pub fn selected(&self, selector: &str) -> bool {
        selector == self.id
            || selector == self.name
            || selector == self.pid.to_string()
            || selector == self.display()
    }
}

pub fn roots<S, F>(world: &mut World<Bus, S, F>) -> Option<Vec<Ref>> {
    for _ in 0..2 {
        if world.bus().is_none() {
            if world.id() != WorldId::CurrentDesktop {
                return None;
            }
            world.connect(Bus::current().ok()?);
        }
        if let Ok(items) = world.bus()?.roots() {
            return Some(items);
        }
        world.invalidate();
    }
    None
}

pub fn running<S, F>(
    world: &mut World<Bus, S, F>,
    check: &dyn Fn() -> Result<(), Failure>,
) -> Result<Vec<Running>, Failure> {
    let mut rows = Vec::new();
    check()?;
    let Some(items) = roots(world) else {
        return Ok(rows);
    };
    let bus = world
        .bus()
        .ok_or(("ACCESSIBILITY_ERROR", "Disconnected registry"))?;
    for (peer, path) in items {
        check()?;
        if path.as_str() != ROOT || !peer.starts_with(':') {
            continue;
        }
        let Some((pid, exe)) = bus.identity(&peer) else {
            continue;
        };
        let Ok(mut name) = bus.name(&peer, ROOT) else {
            continue;
        };
        if name.is_empty() {
            name = exe.rsplit('/').next().unwrap_or_default().to_string();
        }
        let Some((start_ticks, _)) = crate::visual::process(pid) else {
            continue;
        };
        let id = running_id(world.id(), pid, start_ticks, &exe);
        let target = Target::Atspi {
            peer,
            path: ROOT.to_owned(),
            pid,
            executable: exe.clone(),
        };
        rows.push(Running {
            world: world.id(),
            id,
            name,
            pid,
            exe,
            target,
        });
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        process::{Child, Command, Stdio},
    };
    struct Daemon(Child);
    impl Drop for Daemon {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    struct Root(String);
    #[zbus::interface(name = "org.a11y.atspi.Accessible")]
    impl Root {
        #[zbus(property)]
        fn name(&self) -> &str {
            &self.0
        }
        fn get_children(&self, #[zbus(connection)] conn: &zbus::Connection) -> Vec<Ref> {
            vec![
                (
                    conn.unique_name().unwrap().to_string(),
                    ROOT.try_into().unwrap(),
                ),
                (
                    conn.unique_name().unwrap().to_string(),
                    "/frame".try_into().unwrap(),
                ),
                ("not.unique".into(), ROOT.try_into().unwrap()),
            ]
        }
    }
    struct Frame(bool);
    #[zbus::interface(name = "org.a11y.atspi.Accessible")]
    impl Frame {
        #[zbus(property)]
        fn name(&self) -> &str {
            "Entry"
        }
        fn get_state(&self) -> Vec<u32> {
            let showing = 1 << 25;
            if self.0 {
                vec![showing | (1 << 1)]
            } else {
                vec![showing]
            }
        }
        fn get_role_name(&self) -> &str {
            "password text"
        }
        fn get_interfaces(&self) -> Vec<&str> {
            vec![
                "org.a11y.atspi.Text",
                "org.a11y.atspi.Action",
                "org.a11y.atspi.EditableText",
            ]
        }
        fn get_children(&self) -> Vec<Ref> {
            vec![(":1.707".into(), "/foreign".try_into().unwrap())]
        }
    }
    struct Component;
    #[zbus::interface(name = "org.a11y.atspi.Component")]
    impl Component {
        fn get_extents(&self, coord: u32) -> (i32, i32, i32, i32) {
            if coord == 1 {
                (3, 10, 15, 30)
            } else {
                (100, 200, 320, 240)
            }
        }
    }
    struct Actions;
    #[zbus::interface(name = "org.a11y.atspi.Action")]
    impl Actions {
        fn get_actions(&self) -> Vec<(&str, &str, &str)> {
            vec![
                ("window.close", "", ""),
                ("press", "", ""),
                ("press", "", ""),
            ]
        }
        fn do_action(&self, index: i32) -> bool {
            index == 1
        }
    }
    struct Editable;
    #[zbus::interface(name = "org.a11y.atspi.EditableText")]
    impl Editable {
        fn set_text_contents(&self, value: &str) -> bool {
            value == "虚拟屏"
        }
    }
    fn fixture(name: &str, active: bool) -> (Daemon, Connection, Bus) {
        let mut daemon = Daemon(
            Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--print-address=1"])
                .env_remove("XDG_RUNTIME_DIR")
                .env_remove("DBUS_SESSION_BUS_ADDRESS")
                .env_remove("DISPLAY")
                .env_remove("WAYLAND_DISPLAY")
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut address = String::new();
        BufReader::new(daemon.0.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let address = address.trim();
        let server = Builder::address(address)
            .unwrap()
            .serve_at(ROOT, Root(name.into()))
            .unwrap()
            .serve_at("/frame", Frame(active))
            .unwrap()
            .serve_at("/frame", Component)
            .unwrap()
            .serve_at("/frame", Actions)
            .unwrap()
            .serve_at("/frame", Editable)
            .unwrap()
            .name(REGISTRY)
            .unwrap()
            .build()
            .unwrap();
        (daemon, server, Bus::connect(address).unwrap())
    }
    #[test]
    #[ignore = "requires private dbus-daemon"]
    fn tree_and_actions() {
        use crate::tree::{operation, Snapshot};
        use serde_json::json;
        let (_daemon, _service, bus) = fixture("Test", false);
        let mut worlds = crate::world::Worlds::<Bus, Snapshot, ()>::default();
        worlds.current.connect(bus);
        let row = running(&mut worlds.current, &|| Ok(()))
            .unwrap()
            .pop()
            .unwrap();
        let handle = worlds
            .current
            .select(row.target, row.name, &row.id)
            .unwrap();
        let mut call =
            |method, p: &serde_json::Value| operation(&mut worlds, None, method, p, &|| Ok(()));
        let mut p = json!({"appHandle":handle,"details":true});
        let windows = call("listWindows", &p).unwrap();
        assert_eq!(windows.as_array().unwrap().len(), 1);
        p["windowId"] = windows[0]["windowId"].clone();
        let state = call("getState", &p).unwrap();
        assert_eq!(
            state["hasUnreadableElements"], false,
            "password text and foreign peers must never be queried"
        );
        assert!(state["tree"].as_str().unwrap().contains("editable"));
        p["snapshotId"] = state["snapshotId"].clone();
        p["elementId"] = json!("e1");
        assert_eq!(
            call("listActions", &p).unwrap(),
            json!(["window.close", "press", "action2"])
        );
        assert_eq!(call("invoke", &p).unwrap()["dispatched"], true);
        p["action"] = json!("action2");
        assert_eq!(call("performAction", &p).unwrap()["dispatched"], false);
        p["value"] = json!("虚拟屏");
        assert_eq!(call("setValue", &p).unwrap()["dispatched"], true);
        let (bus, app) = worlds.current.resolve(&handle).unwrap();
        let crate::world::Target::Atspi { peer, .. } = &app.target else {
            panic!()
        };
        let center = |params| {
            crate::tree::center(
                bus.unwrap(),
                peer,
                app.epoch,
                app.snapshot.as_ref(),
                params,
                &|| Ok(()),
            )
        };
        assert_eq!(center(&p), Ok((10.5, 25.)));
        let mut wrong = p.clone();
        wrong["windowId"] = json!("wrong");
        assert_eq!(center(&wrong).unwrap_err().0, "STALE_SNAPSHOT");
        let mut call =
            |method, p: &serde_json::Value| operation(&mut worlds, None, method, p, &|| Ok(()));
        assert_eq!(call("invoke", &wrong).unwrap_err().0, "STALE_SNAPSHOT");
        assert_eq!(call("getState", &wrong).unwrap_err().0, "WINDOW_NOT_FOUND");
        assert_eq!(call("invoke", &p).unwrap_err().0, "STALE_SNAPSHOT");
    }
    #[test]
    #[ignore = "requires private dbus-daemon"]
    fn independent_registries() {
        let (_a, server_a, a) = fixture("First", false);
        let (_b, server_b, b) = fixture("Second", false);
        assert_eq!(server_a.unique_name(), server_b.unique_name());
        let mut worlds = crate::world::Worlds::<Bus, (), ()>::default();
        worlds.current.connect(a);
        worlds.virtual_screen.connect(b);
        let list = running(&mut worlds.current, &|| Ok(())).unwrap();
        let other = running(&mut worlds.virtual_screen, &|| Ok(())).unwrap();
        assert_eq!((list.len(), other.len()), (1, 1));
        assert_eq!(list[0].name, "First");
        assert_eq!(other[0].name, "Second");
        assert_eq!(list[0].pid, std::process::id());
        assert_ne!(list[0].id, other[0].id);
        drop(_b);
        assert!(roots(&mut worlds.virtual_screen).is_none());
        assert!(worlds.virtual_screen.bus().is_none());
        assert_eq!(
            running(&mut worlds.current, &|| Ok(())).unwrap()[0].id,
            list[0].id
        );
    }
    #[test]
    #[ignore = "requires private dbus-daemon"]
    fn frame_state_is_exposed_by_atspi() {
        let (_daemon, service, bus) = fixture("Active", true);
        let states = bus
            .state(service.unique_name().unwrap().as_str(), "/frame")
            .unwrap();
        assert!(states.first().is_some_and(|bits| bits & (1 << 1) != 0));
    }

    #[test]
    #[ignore = "requires private dbus-daemon"]
    fn current_interactions_stay_separate_even_with_the_same_name() {
        use crate::world::{Interaction, Target};
        let (_daemon, _service, bus) = fixture("Editor", false);
        let mut worlds = crate::world::Worlds::<Bus, String, String>::default();
        worlds.current.connect(bus);
        let row = running(&mut worlds.current, &|| Ok(()))
            .unwrap()
            .pop()
            .unwrap();
        let locator = Target::DesktopVisual {
            app_id: "Editor".into(),
            title: row.name.clone(),
        };
        for (target, current, other) in [
            (row.target, Interaction::Atspi, Interaction::Visual),
            (locator, Interaction::Visual, Interaction::Atspi),
        ] {
            let handle = worlds
                .current
                .select_as(target.clone(), row.name.clone(), current.key(), current)
                .unwrap();
            let (_, app) = worlds.current.resolve(&handle).unwrap();
            app.epoch = 3;
            app.frame = Some("frame".into());
            let mut switch = |to: Interaction| {
                crate::apps::set_interaction(
                    &mut worlds,
                    None,
                    &serde_json::json!({"appHandle":handle,"interaction":to.key()}),
                    &|| Ok(()),
                )
            };
            assert_eq!(switch(other).unwrap_err().0, "INTERACTION_UNAVAILABLE");
            assert_eq!(switch(current).unwrap()["changed"], false);
            let (_, app) = worlds.current.resolve(&handle).unwrap();
            assert_eq!(app.target, target);
            assert_eq!(app.interaction, current);
            assert_eq!(app.epoch, 3);
            assert_eq!(app.frame.as_deref(), Some("frame"));
        }
    }

    #[test]
    #[ignore = "requires private dbus-daemon"]
    fn interaction_switch_rebinds_the_same_process_to_its_atspi_object() {
        use crate::world::{Interaction, Target};
        let (_daemon, _service, bus) = fixture("Switch", false);
        let mut worlds = crate::world::Worlds::<Bus, String, String>::default();
        worlds.virtual_screen.connect(bus);
        let row = running(&mut worlds.virtual_screen, &|| Ok(()))
            .unwrap()
            .pop()
            .unwrap();
        let (start, exe) = crate::visual::process(row.pid).unwrap();
        let handle = worlds
            .virtual_screen
            .select_as(
                Target::Visual {
                    pid: row.pid,
                    start_ticks: start,
                    executable: exe,
                    app: "fixture".into(),
                },
                row.name.clone(),
                "grant",
                Interaction::Visual,
            )
            .unwrap();
        worlds.virtual_screen.resolve(&handle).unwrap().1.epoch = 4;
        let (_, observed) = worlds.virtual_screen.resolve(&handle).unwrap();
        observed.snapshot = Some("old-snapshot".into());
        observed.frame = Some("old-frame".into());
        let params = serde_json::json!({"appHandle":handle,"interaction":"at-spi"});
        let result = crate::apps::set_interaction(&mut worlds, None, &params, &|| Ok(()));
        assert_eq!(result.unwrap()["changed"], true);
        {
            let (_, app) = worlds.virtual_screen.resolve(&handle).unwrap();
            assert_eq!(app.interaction, Interaction::Atspi);
            assert!(matches!(app.target, Target::Atspi { .. }));
            assert_eq!(app.epoch, 5);
            assert!(app.snapshot.is_none() && app.frame.is_none());
        }
        let repeated = crate::apps::set_interaction(&mut worlds, None, &params, &|| Ok(()));
        assert_eq!(repeated.unwrap()["changed"], false);
        assert_eq!(worlds.virtual_screen.resolve(&handle).unwrap().1.epoch, 5);
        let failed = crate::apps::set_interaction(
            &mut worlds,
            None,
            &serde_json::json!({"appHandle":handle,"interaction":"visual"}),
            &|| Ok(()),
        );
        assert_eq!(failed.unwrap_err().0, "INTERACTION_UNAVAILABLE");
        let (_, app) = worlds.virtual_screen.resolve(&handle).unwrap();
        assert!(matches!(app.target, Target::Atspi { .. }));
        assert_eq!(app.interaction, Interaction::Atspi);
    }
}
