//! Best-effort post-operation annotation wiring for the request dispatcher.
use super::client::Annotations;
use crate::{capture::Check, input::PointerHint, launch::Registry, tree, world::Target};
use serde_json::Value;

pub struct Ui {
    indicator: bool,
    pub annotations: Annotations,
}

impl Ui {
    pub fn new(indicator: bool) -> Self {
        Self {
            indicator,
            annotations: Annotations::new(indicator),
        }
    }

    pub fn pointer(&mut self, hint: &PointerHint) {
        if self.indicator {
            self.annotations.pointer(hint.x, hint.y, hint.action);
        }
    }

    /// Indicator failure never changes or repeats the underlying operation.
    pub fn annotate(&mut self, worlds: &mut Registry, params: &Value, check: Check<'_>) {
        let _ = self.annotate_inner(worlds, params, check);
    }

    fn annotate_inner(
        &mut self,
        worlds: &mut Registry,
        params: &Value,
        check: Check<'_>,
    ) -> Option<()> {
        let handle = params.get("appHandle")?.as_str()?;
        let owner = worlds.owner(handle)?;
        let (bus, app) = owner.resolve(handle)?;
        let Target::Atspi { peer, pid, .. } = &app.target else {
            return None;
        };
        check().ok()?;
        let rows = tree::window_rows(bus?, peer, &app.name, check).ok()?;
        let row = choose(&rows, params, &app.name)?;
        let rect = rect(row)?;
        if !self.annotations.available() {
            return None;
        }
        self.annotations.window(
            i64::from(*pid),
            row["title"].as_str().unwrap_or_default(),
            (rect.width, rect.height),
        );
        Some(())
    }

    pub fn close(&mut self) {
        self.annotations.close();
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
