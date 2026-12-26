//! Current Desktop synthetic keyboard and pointer devices.
use crate::{
    apps::Failure,
    capture::Check,
    input::{us_key, INVALID},
};
use evdev::{
    uinput::VirtualDevice, AbsInfo, AbsoluteAxisCode, AttributeSet, BusType, InputEvent, InputId,
    KeyCode, RelativeAxisCode, UinputAbsSetup,
};
use std::{collections::BTreeMap, io, os::unix::fs::OpenOptionsExt, path::Path};

const DEVICE: Failure = (
    "UNSUPPORTED_OPERATION",
    "Current Desktop input device unavailable",
);
const MODS: [(u32, u16); 4] = [(1, 42), (4, 29), (8, 56), (64, 125)];
const MAX: i32 = 65535;

pub trait Sink {
    fn emit(&mut self, events: &[InputEvent]) -> io::Result<()>;
}

fn can_open(path: &Path) -> bool {
    std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .is_ok()
}

/// Whether this process may create kernel devices for the Current Desktop.
/// This only probes access; it never emits input or keeps a device open.
pub fn available() -> bool {
    can_open(Path::new("/dev/uinput"))
}

/// The kernel uinput layout is a fixed US layout; only printable ASCII and
/// whitespace controls can be typed without changing keyboard state.
pub fn printable_ascii(text: &str) -> bool {
    text.bytes()
        .all(|c| matches!(c, 32..=126 | b'\t' | b'\n' | b'\r'))
}
impl Sink for VirtualDevice {
    fn emit(&mut self, events: &[InputEvent]) -> io::Result<()> {
        VirtualDevice::emit(self, events)
    }
}

pub struct Device<D: Sink = VirtualDevice> {
    keyboard: D,
    pointer: D,
    relative: D,
    // Store modifiers by physical key: releasing one chord must not release another's Ctrl.
    keys: BTreeMap<u16, u32>,
    buttons: std::collections::BTreeSet<u16>,
}

impl Device {
    pub fn open(check: Check<'_>) -> Result<Self, Failure> {
        let device = Self::create().map_err(|_| DEVICE)?;
        // Desktop input stacks discover a new uinput device asynchronously.
        // Events emitted in the discovery window can be dropped before the
        // compositor adds the device to its seat.
        crate::input::wait(250, check)?;
        Ok(device)
    }
    fn create() -> io::Result<Self> {
        let builder = |name: &'static str| -> io::Result<_> {
            Ok(VirtualDevice::builder()?.name(name).input_id(InputId::new(
                BusType::BUS_VIRTUAL,
                1,
                1,
                1,
            )))
        };
        let mut buttons = AttributeSet::new();
        for code in 272..=274 {
            buttons.insert(KeyCode(code));
        }
        let mut ptr = builder("dsh-cua-absolute-pointer")?.with_keys(&buttons)?;
        for axis in [AbsoluteAxisCode::ABS_X, AbsoluteAxisCode::ABS_Y] {
            ptr = ptr
                .with_absolute_axis(&UinputAbsSetup::new(axis, AbsInfo::new(0, 0, MAX, 0, 0, 0)))?;
        }
        let pointer = ptr.build()?;
        let relative = builder("dsh-cua-relative-pointer")?
            .with_relative_axes(&AttributeSet::from_iter([
                RelativeAxisCode::REL_X,
                RelativeAxisCode::REL_Y,
            ]))?
            .build()?;
        let mut keys = AttributeSet::new();
        for code in (1..=68).chain([
            87, 88, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 125,
        ]) {
            keys.insert(KeyCode(code));
        }
        let keyboard = builder("dsh-cua-keyboard")?.with_keys(&keys)?.build()?;
        Ok(Self::new(keyboard, pointer, relative))
    }
}

fn event(code: u16, down: bool) -> InputEvent {
    InputEvent::new(1, code, i32::from(down))
}

impl<D: Sink> Device<D> {
    fn new(keyboard: D, pointer: D, relative: D) -> Self {
        Self {
            keyboard,
            pointer,
            relative,
            keys: Default::default(),
            buttons: Default::default(),
        }
    }
    fn active(&self) -> u32 {
        self.keys.iter().fold(0, |mask, (code, mods)| {
            mask | mods
                | MODS
                    .iter()
                    .find(|(_, c)| c == code)
                    .map_or(0, |(bit, _)| *bit)
        })
    }
    pub fn key(&mut self, code: u32, down: bool, mask: u32) -> Result<(), Failure> {
        let code = u16::try_from(code).map_err(|_| INVALID)?;
        if self.keys.contains_key(&code) == down {
            return Err(INVALID);
        }
        let before = self.active();
        if down {
            self.keys.insert(code, mask);
        } else {
            self.keys.remove(&code);
        }
        let after = self.active();
        let mut changes: Vec<_> = MODS
            .iter()
            .filter(|(bit, _)| (before ^ after) & bit != 0)
            .map(|(_, c)| event(*c, down))
            .collect();
        if !MODS.iter().any(|(_, c)| *c == code) {
            changes.push(event(code, down));
        }
        if !down {
            changes.reverse();
        }
        if !changes.is_empty() {
            self.keyboard.emit(&changes).map_err(|_| DEVICE)?;
        }
        Ok(())
    }
    pub fn press(&mut self, code: u32, mask: u32, check: Check<'_>) -> Result<(), Failure> {
        check()?;
        self.key(code, true, mask)?;
        let held = crate::input::wait(12, check);
        held.and(self.key(code, false, mask))
    }
    pub fn type_text(&mut self, text: &str, check: Check<'_>) -> Result<(), Failure> {
        if !self.keys.is_empty() || !printable_ascii(text) {
            return Err(INVALID);
        }
        for c in text.chars() {
            let (code, mask) = us_key(&c.to_string())?;
            self.press(code, mask, check)?;
            crate::input::wait(20, check)?;
        }
        Ok(())
    }
    pub fn button(&mut self, code: u32, down: bool) -> Result<(), Failure> {
        let code = u16::try_from(code).map_err(|_| INVALID)?;
        if !(272..=274).contains(&code) || self.buttons.contains(&code) == down {
            return Err(INVALID);
        }
        if down {
            self.buttons.insert(code);
        } else {
            self.buttons.remove(&code);
        }
        self.pointer.emit(&[event(code, down)]).map_err(|_| DEVICE)
    }
    pub fn ensure_free(&self, code: u32) -> Result<(), Failure> {
        let code = u16::try_from(code).map_err(|_| INVALID)?;
        if self.keys.contains_key(&code) || self.buttons.contains(&code) {
            Err(INVALID)
        } else {
            Ok(())
        }
    }
    pub fn motion(&mut self, x: f64, y: f64) -> Result<(), Failure> {
        if ![x, y].iter().all(|v| (0.0..1.0).contains(v)) {
            return Err(INVALID);
        }
        let axis = |code, v: f64| InputEvent::new(3, code, (v * f64::from(MAX)).round() as i32);
        self.pointer
            .emit(&[axis(0, x), axis(1, y)])
            .map_err(|_| DEVICE)
    }
    /// Send signed pointer displacement without requiring a prior pointer
    /// position. Zero axes are omitted; both zero is a successful no-op.
    pub fn motion_by(&mut self, dx: i32, dy: i32) -> Result<(), Failure> {
        let mut events = Vec::new();
        if dx != 0 {
            events.push(InputEvent::new(2, RelativeAxisCode::REL_X.0, dx));
        }
        if dy != 0 {
            events.push(InputEvent::new(2, RelativeAxisCode::REL_Y.0, dy));
        }
        if !events.is_empty() {
            self.relative.emit(&events).map_err(|_| DEVICE)?;
        }
        Ok(())
    }
}
impl<D: Sink> Drop for Device<D> {
    fn drop(&mut self) {
        while let Some(&key) = self.keys.keys().next() {
            let _ = self.key(key.into(), false, 0);
        }
        while let Some(&code) = self.buttons.first() {
            let _ = self.button(code.into(), false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Clone, Default)]
    struct Fake(std::rc::Rc<std::cell::RefCell<Vec<(u16, i32)>>>);
    impl Sink for Fake {
        fn emit(&mut self, events: &[InputEvent]) -> io::Result<()> {
            self.0
                .borrow_mut()
                .extend(events.iter().map(|e| (e.code(), e.value())));
            Ok(())
        }
    }
    #[test]
    fn held_chords_and_drop() {
        let f = Fake::default();
        let mut d = Device::new(f.clone(), f.clone(), Fake::default());
        d.key(30, true, 4).unwrap();
        d.key(31, true, 4).unwrap();
        d.key(30, false, 0).unwrap();
        d.button(272, true).unwrap();
        drop(d);
        assert_eq!(
            *f.0.borrow(),
            [
                (29, 1),
                (30, 1),
                (31, 1),
                (30, 0),
                (272, 1),
                (31, 0),
                (29, 0),
                (272, 0)
            ]
        );
    }
    #[test]
    fn validation_and_cancel() {
        let f = Fake::default();
        let mut d = Device::new(f.clone(), f.clone(), Fake::default());
        assert_eq!(d.type_text("ok你", &|| Ok(())), Err(INVALID));
        assert_eq!(d.motion(0., f64::NAN), Err(INVALID));
        assert!(f.0.borrow().is_empty());
        let first = std::cell::Cell::new(true);
        assert!(d
            .press(30, 1, &|| if first.replace(false) {
                Ok(())
            } else {
                Err(DEVICE)
            })
            .is_err());
        assert_eq!(*f.0.borrow(), [(42, 1), (30, 1), (30, 0), (42, 0)]);
    }
    #[test]
    fn probe_and_guards() {
        assert!(!can_open(Path::new("/nonexistent/dsh-cua-uinput")));
        assert!(!printable_ascii("ok你"));
        assert!(printable_ascii("ok !\n"));
        let f = Fake::default();
        let mut d = Device::new(f.clone(), f.clone(), Fake::default());
        d.key(30, true, 0).unwrap();
        assert_eq!(d.ensure_free(30), Err(INVALID));
        assert_eq!(d.ensure_free(31), Ok(()));
    }
    #[test]
    fn relative_motion_uses_only_signed_axes_and_skips_zero() {
        let relative = Fake::default();
        let mut d = Device::new(Fake::default(), Fake::default(), relative.clone());
        d.motion_by(-40, 7).unwrap();
        assert_eq!(*relative.0.borrow(), [(0, -40), (1, 7)]);
        relative.0.borrow_mut().clear();
        d.motion_by(0, i32::MIN).unwrap();
        assert_eq!(*relative.0.borrow(), [(1, i32::MIN)]);
        relative.0.borrow_mut().clear();
        d.motion_by(i32::MAX, 0).unwrap();
        assert_eq!(*relative.0.borrow(), [(0, i32::MAX)]);
        relative.0.borrow_mut().clear();
        d.motion_by(0, 0).unwrap();
        assert!(relative.0.borrow().is_empty());
    }
}
