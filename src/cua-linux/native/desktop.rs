//! Internal desktop backend boundary for authoritative window focus.
//!
//! A backend owns knowledge of which window is active and can request focus
//! changes. Accessibility remains the source of application elements, not the
//! authority for compositor focus. Implementations stay in this crate until
//! their security contracts and cross-desktop behavior are demonstrated.
use crate::{apps::Failure, capture::Check};
use std::time::Duration;

pub mod outputs;
pub mod wlroots;

pub const UNAVAILABLE: Failure = (
    "UNSUPPORTED_OPERATION",
    "No desktop backend can observe and control window focus in this session",
);

/// One top-level window as observed by the desktop authority. `id` is opaque
/// to callers and only stable for the lifetime of the backend instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub id: String,
    pub title: String,
    pub app_id: Option<String>,
    pub pid: Option<u32>,
    pub active: bool,
    pub minimized: bool,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

pub trait Backend {
    /// Return the current window set without inventing missing fields.
    fn windows(&mut self, check: Check<'_>) -> Result<Vec<Window>, Failure>;
    /// Send an activation request for an observed window. Confirmation is a
    /// separate observation by the caller.
    fn activate(&mut self, window: &Window, check: Check<'_>) -> Result<(), Failure>;
    /// Wait briefly for backend events while remaining cancellable.
    fn wait(&mut self, timeout: Duration, check: Check<'_>) -> Result<(), Failure>;
}

/// Select one authority for this operation. A complete X11 session uses EWMH;
/// otherwise an advertised wlroots management protocol may supply the backend.
pub fn open(check: Check<'_>) -> Result<Box<dyn Backend>, Failure> {
    check()?;
    if crate::x11::available() {
        return Ok(Box::new(crate::x11::focus_backend(check)?));
    }
    if let Some(backend) = wlroots::Wlroots::connect(check)? {
        return Ok(Box::new(backend));
    }
    Err(UNAVAILABLE)
}

pub fn available(check: Check<'_>) -> bool {
    open(check).is_ok()
}

/// Union of enabled outputs in compositor coordinates, used only to normalize
/// global uinput pointer coordinates. It is not a window position or identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Layout {
    pub fn from_outputs(rects: &[(i32, i32, u32, u32)]) -> Option<Self> {
        let mut min_x = i64::MAX;
        let mut min_y = i64::MAX;
        let mut max_x = i64::MIN;
        let mut max_y = i64::MIN;
        for &(x, y, width, height) in rects {
            if width == 0 || height == 0 {
                continue;
            }
            let left = i64::from(x);
            let top = i64::from(y);
            let right = left.checked_add(i64::from(width))?;
            let bottom = top.checked_add(i64::from(height))?;
            min_x = min_x.min(left);
            min_y = min_y.min(top);
            max_x = max_x.max(right);
            max_y = max_y.max(bottom);
        }
        if min_x >= max_x || min_y >= max_y {
            return None;
        }
        Some(Self {
            x: i32::try_from(min_x).ok()?,
            y: i32::try_from(min_y).ok()?,
            width: u32::try_from(max_x - min_x).ok()?,
            height: u32::try_from(max_y - min_y).ok()?,
        })
    }

    pub fn fraction(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        if self.width == 0 || self.height == 0 || !x.is_finite() || !y.is_finite() {
            return None;
        }
        let fx = (x - f64::from(self.x)) / f64::from(self.width);
        let fy = (y - f64::from(self.y)) / f64::from(self.height);
        ((0.0..1.0).contains(&fx) && (0.0..1.0).contains(&fy)).then_some((fx, fy))
    }
}

/// Fresh layout lookup for one pointer operation. Complete X11 uses its root
/// geometry; a Wayland session needs an advertised wlroots output manager.
pub fn logical_bounds(check: Check<'_>) -> Result<Option<Layout>, Failure> {
    check()?;
    if crate::x11::available() {
        let (width, height) = crate::x11::screen_size(check)?;
        return Ok((width > 0 && height > 0).then_some(Layout {
            x: 0,
            y: 0,
            width,
            height,
        }));
    }
    let Some(rects) = outputs::output_bounds(check)? else {
        return Ok(None);
    };
    check()?;
    Ok(Layout::from_outputs(&rects))
}

#[cfg(test)]
mod tests {
    use super::Layout;

    #[test]
    fn layout_unions_outputs_and_normalizes_global_coordinates() {
        let layout =
            Layout::from_outputs(&[(-100, 0, 100, 50), (0, 20, 300, 400), (1, 1, 0, 9)]).unwrap();
        assert_eq!(
            layout,
            Layout {
                x: -100,
                y: 0,
                width: 400,
                height: 420
            }
        );
        assert_eq!(layout.fraction(-100.0, 0.0), Some((0.0, 0.0)));
        assert_eq!(layout.fraction(0.0, 210.0), Some((0.25, 0.5)));
        assert_eq!(layout.fraction(300.0, 420.0), None);
        assert_eq!(layout.fraction(f64::NAN, 1.0), None);
        assert_eq!(Layout::from_outputs(&[]), None);
    }
}
