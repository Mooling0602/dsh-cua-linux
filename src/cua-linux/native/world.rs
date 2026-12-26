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
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Interaction {
    Atspi,
    Visual,
}

impl Interaction {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "at-spi" => Some(Self::Atspi),
            "visual" => Some(Self::Visual),
            _ => None,
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Atspi => "at-spi",
            Self::Visual => "visual",
        }
    }
}

impl WorldId {
    pub fn key(self) -> &'static str {
        match self {
            Self::CurrentDesktop => "real",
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
    /// Best-effort Current Desktop visual hint. `app_id` and `title` are only
    /// locators for a fresh window lookup; they are never process or focus proof.
    DesktopVisual {
        app_id: String,
        title: String,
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

/// Stable selector for one running process in one explicitly addressed environment.
pub fn running_id(world: WorldId, pid: u32, start_ticks: u64, executable: &str) -> String {
    let pid = pid.to_string();
    let start = start_ticks.to_string();
    digest(&["linux-running-v1", world.key(), &pid, &start, executable])
}

pub struct Application<S, F> {
    pub name: String,
    pub authorization: String,
    pub target: Target,
    pub interaction: Interaction,
    /// Monotonic observation generation, incremented when the interaction changes in place.
    pub epoch: u64,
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
        let interaction = match target {
            Target::DesktopVisual { .. } => Interaction::Visual,
            Target::Atspi { .. } | Target::Pending { .. } => Interaction::Atspi,
        };
        self.select_as(target, name, verified_id, interaction)
    }
    pub fn select_as(
        &mut self,
        target: Target,
        name: String,
        verified_id: &str,
        interaction: Interaction,
    ) -> io::Result<String> {
        let authorization = digest(&["linux-cua", self.id.key(), verified_id]);
        let handle = format!("{}:{}:{}", self.id.key(), self.generation, nonce()?);
        self.apps.insert(
            handle.clone(),
            Application {
                name,
                authorization,
                target,
                interaction,
                epoch: 0,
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
}
impl<B, S, F> Default for Worlds<B, S, F> {
    fn default() -> Self {
        Self {
            current: World::new(WorldId::CurrentDesktop),
        }
    }
}
impl<B, S, F> Worlds<B, S, F> {
    pub fn owner(&mut self, handle: &str) -> Option<&mut World<B, S, F>> {
        self.current
            .apps
            .contains_key(handle)
            .then_some(&mut self.current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_loss_revokes_handles_and_observations() {
        let mut worlds = Worlds::<(), String, String>::default();
        worlds.current.connect(());
        let handle = worlds
            .current
            .select(
                Target::Atspi {
                    peer: ":1.3".into(),
                    path: "/root".into(),
                    pid: 123,
                    executable: "/bin/editor".into(),
                },
                "Editor".into(),
                "fixture",
            )
            .unwrap();
        let (_, app) = worlds.current.resolve(&handle).unwrap();
        app.frame = Some("frame".into());
        app.snapshot = Some("snapshot".into());
        worlds.current.invalidate();
        assert!(worlds.owner(&handle).is_none());
        assert_eq!(worlds.current.generation(), 1);
    }
}
