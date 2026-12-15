//! A connection generation owns its application state, including frames and snapshots.
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorldId {
    CurrentDesktop,
    VirtualScreen,
}

impl WorldId {
    pub fn key(self) -> &'static str {
        match self {
            Self::CurrentDesktop => "real",
            Self::VirtualScreen => "virtual",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Pending {
        entry: String,
        argv: Vec<String>,
    },
    Atspi {
        peer: String,
        path: String,
        pid: u32,
        executable: String,
    },
    Visual {
        pid: u32,
        start_ticks: u64,
        executable: String,
        app: String,
    },
}

pub fn nonce() -> io::Result<String> {
    let mut bytes = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

pub fn digest(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for p in parts {
        hash.update((p.len() as u64).to_be_bytes());
        hash.update(p.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

pub struct Application<S, F> {
    pub name: String,
    pub authorization: String,
    pub target: Target,
    pub snapshot: Option<S>,
    pub frame: Option<F>,
    generation: u64,
}

pub struct World<B, S, F> {
    id: WorldId,
    generation: u64,
    bus: Option<B>,
    apps: HashMap<String, Application<S, F>>,
}

impl<B, S, F> World<B, S, F> {
    pub fn new(id: WorldId) -> Self {
        Self {
            id,
            generation: 0,
            bus: None,
            apps: HashMap::new(),
        }
    }
    pub fn id(&self) -> WorldId {
        self.id
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn bus(&self) -> Option<&B> {
        self.bus.as_ref()
    }
    pub fn connect(&mut self, bus: B) {
        if self.bus.is_some() {
            self.invalidate();
        }
        self.bus = Some(bus);
    }
    pub fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.apps.clear();
        self.bus = None;
    }
    pub fn select(
        &mut self,
        target: Target,
        name: String,
        verified_id: &str,
    ) -> io::Result<String> {
        if matches!(target, Target::Pending { .. }) && self.id != WorldId::VirtualScreen {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "launch requires Virtual Screen",
            ));
        }
        let authorization = digest(&["linux-cua", self.id.key(), verified_id]);
        let handle = format!("{}:{}:{}", self.id.key(), self.generation, nonce()?);
        self.apps.insert(
            handle.clone(),
            Application {
                name,
                authorization,
                target,
                snapshot: None,
                frame: None,
                generation: self.generation,
            },
        );
        Ok(handle)
    }
    pub fn resolve(&mut self, handle: &str) -> Option<(Option<&B>, &mut Application<S, F>)> {
        let app = self.apps.get_mut(handle)?;
        (app.generation == self.generation).then_some((self.bus.as_ref(), app))
    }
    pub fn revoke(&mut self, handle: &str) {
        self.apps.remove(handle);
    }
}

pub struct Worlds<B, S, F> {
    pub current: World<B, S, F>,
    pub virtual_screen: World<B, S, F>,
}
impl<B, S, F> Default for Worlds<B, S, F> {
    fn default() -> Self {
        Self {
            current: World::new(WorldId::CurrentDesktop),
            virtual_screen: World::new(WorldId::VirtualScreen),
        }
    }
}
impl<B, S, F> Worlds<B, S, F> {
    pub fn owner(&mut self, handle: &str) -> Option<&mut World<B, S, F>> {
        [&mut self.current, &mut self.virtual_screen]
            .into_iter()
            .find(|w| w.apps.contains_key(handle))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;
    type Bus = Rc<HashMap<&'static str, &'static str>>;
    #[test]
    fn same_peer_has_disjoint_connections_and_grants() {
        let mut worlds = Worlds::<Bus, String, String>::default();
        let current = Rc::new(HashMap::from([(":1.3", "current")]));
        let private = Rc::new(HashMap::from([(":1.3", "private")]));
        worlds.current.connect(current.clone());
        worlds.virtual_screen.connect(private.clone());
        let target = Target::Atspi {
            peer: ":1.3".into(),
            path: "/root".into(),
            pid: 123,
            executable: "/bin/editor".into(),
        };
        let a = worlds
            .current
            .select(target.clone(), "Editor".into(), "same")
            .unwrap();
        let b = worlds
            .virtual_screen
            .select(target, "Editor".into(), "same")
            .unwrap();
        assert!(worlds.virtual_screen.resolve(&a).is_none());
        let mut grants = vec![];
        for (handle, expected) in [(&b, "private"), (&a, "current")] {
            let (bus, app) = worlds.owner(handle).unwrap().resolve(handle).unwrap();
            let Target::Atspi { peer, .. } = &app.target else {
                panic!()
            };
            assert_eq!(bus.unwrap()[peer.as_str()], expected);
            assert_eq!(app.authorization.len(), 64);
            assert!(app.authorization.bytes().all(|b| b.is_ascii_hexdigit()));
            grants.push(app.authorization.clone());
            app.frame = Some(expected.into());
            app.snapshot = Some(expected.into());
        }
        assert_ne!(grants[0], grants[1]);
        worlds.virtual_screen.invalidate();
        assert_eq!(Rc::strong_count(&private), 1);
        assert_eq!(Rc::strong_count(&current), 2);
        worlds.virtual_screen.connect(private);
        assert_eq!(worlds.virtual_screen.generation(), 1);
        assert!(worlds.owner(&b).is_none());
        let (_, app) = worlds.current.resolve(&a).unwrap();
        assert_eq!(app.frame.as_deref(), Some("current"));
        assert_eq!(app.snapshot.as_deref(), Some("current"));
    }
}
