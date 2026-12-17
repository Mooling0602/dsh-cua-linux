//! Best-effort post-operation annotation wiring for the request dispatcher.
use super::{
    client::{Annotations, Preview},
    preview::Bounds,
};
use crate::{
    capture::{self, Check},
    input::PointerHint,
    launch::Registry,
    session::Session,
    tree,
    visual::{self, Source},
    world::{Target, WorldId},
};
use serde_json::Value;

pub struct Ui {
    indicator: bool,
    pub annotations: Annotations,
    pub preview: Preview,
}

impl Ui {
    pub fn new(indicator: bool, preview: bool) -> Self {
        Self {
            indicator,
            annotations: Annotations::new(indicator),
            preview: Preview::new(preview),
        }
    }

    /// Start mirroring a virtual session once one exists. No host Wayland,
    /// disabled previews and spawn failures are all silent no-ops.
    pub fn offer_preview(&mut self, session: Option<&Session>) {
        if let Some(session) = session {
            if let (Some(display), Some(runtime)) = (session.display(), session.runtime().to_str())
            {
                self.preview
                    .start(display, runtime, session.width, session.height);
            }
        }
    }

    pub fn pointer(&mut self, hint: &PointerHint) {
        if !self.indicator {
            return;
        }
        match hint.world {
            WorldId::CurrentDesktop => self.annotations.pointer(hint.x, hint.y, hint.action),
            WorldId::VirtualScreen => self.preview.click(hint.x as u32, hint.y as u32),
        }
    }

    /// Query the now-current window and push an indicator/preview event.
    /// Every failure is ignored; this never repeats or changes the operation.
    pub fn annotate(
        &mut self,
        worlds: &mut Registry,
        session: Option<&Session>,
        params: &Value,
        check: Check<'_>,
    ) {
        let _ = self.annotate_inner(worlds, session, params, check);
    }

    fn annotate_inner(
        &mut self,
        worlds: &mut Registry,
        session: Option<&Session>,
        params: &Value,
        check: Check<'_>,
    ) -> Option<()> {
        let handle = params.get("appHandle")?.as_str()?;
        let (world, target, name, authorization, epoch) = {
            let owner = worlds.owner(handle)?;
            let world = owner.id();
            let (_, app) = owner.resolve(handle)?;
            (
                world,
                app.target.clone(),
                app.name.clone(),
                app.authorization.clone(),
                app.epoch,
            )
        };
        let pid = match &target {
            Target::Atspi { pid, .. } | Target::Visual { pid, .. } => *pid,
            Target::Pending { .. } | Target::DesktopVisual { .. } => return None,
        };
        check().ok()?;
        let rows: Vec<Value> = match &target {
            Target::Atspi { peer, .. } => {
                let bus = match world {
                    WorldId::CurrentDesktop => worlds.current.bus(),
                    WorldId::VirtualScreen => worlds.virtual_screen.bus(),
                }?;
                tree::window_rows(bus, peer, &name, check).ok()?
            }
            Target::Visual { .. } => {
                let raw = match world {
                    WorldId::CurrentDesktop => capture::windows(check).ok()?,
                    WorldId::VirtualScreen => session?.windows(check).ok()?,
                };
                raw.into_iter()
                    .filter(|row| row.pid == pid)
                    .map(|row| visual::contract(world, &authorization, &name, epoch, &row))
                    .collect()
            }
            Target::Pending { .. } | Target::DesktopVisual { .. } => return None,
        };
        let row = choose(&rows, params, &name)?;
        let rect = rect(row)?;
        if world == WorldId::CurrentDesktop {
            if !self.annotations.available() {
                return None;
            }
            self.annotations.window(
                i64::from(pid),
                row["title"].as_str().unwrap_or_default(),
                (rect.width, rect.height),
            );
            return Some(());
        }
        self.offer_preview(session);
        if rect.width == 0 || rect.height == 0 {
            return Some(());
        }
        if !self.preview.running() {
            return Some(());
        }
        let session = session?;
        let title = row["title"].as_str().unwrap_or_default();
        let placements = match session.windows(check) {
            Ok(rows) => rows,
            Err(_) => {
                self.preview.screen();
                return Some(());
            }
        };
        let mut matching = placements.into_iter().filter(|placement| {
            placement.pid == pid
                && placement.width == rect.width
                && placement.height == rect.height
                && placement.title == title
        });
        let Some(placement) = matching.next().filter(|_| matching.next().is_none()) else {
            self.preview.screen();
            return Some(());
        };
        self.preview.focus(
            &name,
            &Bounds {
                x: i64::from(placement.x),
                y: i64::from(placement.y),
                width: i64::from(rect.width),
                height: i64::from(rect.height),
            },
        );
        Some(())
    }

    pub fn close(&mut self) {
        self.annotations.close();
        self.preview.close();
    }
}

#[derive(Clone, Copy)]
struct Rect {
    width: u32,
    height: u32,
}

fn rect(row: &Value) -> Option<Rect> {
    let bounds = row.get("bounds")?.as_object()?;
    let _ = (bounds.get("x")?.as_i64()?, bounds.get("y")?.as_i64()?);
    Some(Rect {
        width: u32::try_from(bounds.get("width")?.as_u64()?).ok()?,
        height: u32::try_from(bounds.get("height")?.as_u64()?).ok()?,
    })
}

fn choose<'a>(rows: &'a [Value], params: &Value, name: &str) -> Option<&'a Value> {
    if let Some(wanted) = params.get("windowId").and_then(Value::as_str) {
        if let Some(row) = rows.iter().find(|row| row["windowId"] == wanted) {
            return Some(row);
        }
    }
    rows.iter()
        .filter(|row| {
            row["appName"].as_str() == Some(name)
                && row["isOnScreen"] == Value::Bool(true)
                && rect(row).is_some_and(|rect| rect.width > 0 && rect.height > 0)
        })
        .max_by_key(|row| rect(row).map_or(0u64, |r| u64::from(r.width) * u64::from(r.height)))
}
