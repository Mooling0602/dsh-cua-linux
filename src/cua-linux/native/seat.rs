//! Private Wayland devices. Never resolve an implicit display from the environment.
use crate::{
    apps::Failure,
    capture::{output, Check},
};
use std::{
    fs::File,
    io::{Seek, Write},
    os::{
        fd::{AsFd, FromRawFd},
        unix::net::UnixStream,
    },
    path::Path,
    time::{Duration, Instant},
};
use wayland_client::{
    delegate_noop,
    globals::{registry_queue_init, GlobalListContents},
    protocol::{wl_pointer, wl_registry, wl_seat},
    Connection, Dispatch, QueueHandle,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as KeyboardManager,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 as Keyboard,
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1 as PointerManager,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1 as Pointer,
};

pub const INPUT: Failure = ("INPUT_FAILED", "Private input device unavailable");
pub const INVALID: Failure = ("INVALID_ARGUMENT", "Unsupported key or text");
struct State;
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(State:ignore wl_seat::WlSeat);
delegate_noop!(State:ignore KeyboardManager);
delegate_noop!(State:ignore Keyboard);
delegate_noop!(State:ignore PointerManager);
delegate_noop!(State:ignore Pointer);

// A client may still be resolving shortcuts when it receives the restored US
// layout. Never borrow Backspace (14), modifiers or other control keys for text.
const TEXT_KEYS: [u32; 36] = [
    2, 3, 4, 5, 6, 7, 8, 9, 10, 11, // 1..0
    16, 17, 18, 19, 20, 21, 22, 23, 24, 25, // Q..P
    30, 31, 32, 33, 34, 35, 36, 37, 38, // A..L
    44, 45, 46, 47, 48, 49, 50, // Z..M
];

fn text_map(chars: &[char]) -> Result<Vec<u8>, Failure> {
    if chars.is_empty() || chars.len() > TEXT_KEYS.len() {
        return Err(INVALID);
    }
    let mut codes = String::new();
    let mut symbols = String::new();
    for (i, c) in chars.iter().enumerate() {
        let sym = match c {
            '\n' | '\r' => "Return".into(),
            '\t' => "Tab".into(),
            c if c.is_control() => return Err(INVALID),
            c => format!("U{:04X}", *c as u32),
        };
        codes.push_str(&format!("<K{i}> = {};\n", TEXT_KEYS[i] + 8));
        symbols.push_str(&format!("key <K{i}> {{ [ {sym} ] }};\n"));
    }
    Ok(format!(
        r#"xkb_keymap {{
xkb_keycodes "text" {{ minimum = 8; maximum = 255; {codes} }};
xkb_types "text" {{}};
xkb_compatibility "text" {{}};
xkb_symbols "text" {{ {symbols} }};
}};
"#
    )
    .into_bytes())
}

pub struct Seat {
    keys: std::collections::BTreeMap<u32, u32>,
    buttons: std::collections::BTreeSet<u32>,
    queue: wayland_client::EventQueue<State>,
    keyboard: Keyboard,
    pointer: Pointer,
    standard: Vec<u8>,
    started: Instant,
}
impl Seat {
    pub fn connect(socket: &Path, check: Check<'_>) -> Result<Self, Failure> {
        if !socket.is_absolute() {
            return Err(INPUT);
        }
        let standard = output(
            CommandLine::keymap().args(["compile-keymap", "--layout", "us"]),
            2 << 20,
            Duration::from_secs(5),
            check,
        )
        .map_err(|_| INPUT)?;
        if !standard.starts_with(b"xkb_keymap") {
            return Err(INPUT);
        }
        let stream = UnixStream::connect(socket).map_err(|_| INPUT)?;
        let conn = Connection::from_socket(stream).map_err(|_| INPUT)?;
        let (globals, queue) = registry_queue_init::<State>(&conn).map_err(|_| INPUT)?;
        let qh = queue.handle();
        let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ()).map_err(|_| INPUT)?;
        let km: KeyboardManager = globals.bind(&qh, 1..=1, ()).map_err(|_| INPUT)?;
        let pm: PointerManager = globals.bind(&qh, 1..=2, ()).map_err(|_| INPUT)?;
        let keyboard = km.create_virtual_keyboard(&seat, &qh, ());
        let pointer = pm.create_virtual_pointer(Some(&seat), &qh, ());
        let mut result = Self {
            keys: Default::default(),
            buttons: Default::default(),
            queue,
            keyboard,
            pointer,
            standard,
            started: Instant::now(),
        };
        result.map(None)?;
        Ok(result)
    }
    fn time(&self) -> u32 {
        self.started.elapsed().as_millis() as u32
    }
    fn sync(&mut self) -> Result<(), Failure> {
        self.queue
            .roundtrip(&mut State)
            .map(|_| ())
            .map_err(|_| INPUT)
    }
    fn map(&mut self, custom: Option<&[u8]>) -> Result<(), Failure> {
        let data = custom.unwrap_or(&self.standard);
        // SAFETY: the name is a static NUL-terminated string. On success the new
        // descriptor is owned exactly once by File and closed after marshalling.
        let fd = unsafe { libc::memfd_create(c"cua-keymap".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            return Err(INPUT);
        }
        // SAFETY: fd was freshly created and checked above.
        let mut file = unsafe { File::from_raw_fd(fd) };
        file.write_all(data)
            .and_then(|_| file.write_all(&[0]))
            .and_then(|_| file.rewind())
            .map_err(|_| INPUT)?;
        self.keyboard
            .keymap(1, file.as_fd(), (data.len() + 1) as u32);
        self.sync()
    }
    pub fn motion(&mut self, x: u32, y: u32, w: u32, h: u32) -> Result<(), Failure> {
        if x >= w || y >= h {
            return Err(INVALID);
        }
        self.pointer.motion_absolute(self.time(), x, y, w, h);
        self.pointer.frame();
        self.sync()
    }
    pub fn button(&mut self, code: u32, down: bool) -> Result<(), Failure> {
        if self.buttons.contains(&code) == down {
            return Err(INVALID);
        }
        let state = if down {
            self.buttons.insert(code);
            wl_pointer::ButtonState::Pressed
        } else {
            self.buttons.remove(&code);
            wl_pointer::ButtonState::Released
        };
        self.pointer.button(self.time(), code, state);
        self.pointer.frame();
        self.sync()
    }
    pub fn ensure_free(&self, code: u32) -> Result<(), Failure> {
        if self.keys.contains_key(&code) || self.buttons.contains(&code) {
            Err(INVALID)
        } else {
            Ok(())
        }
    }
    fn modifiers(&self) {
        self.keyboard
            .modifiers(self.keys.values().fold(0, |a, b| a | b), 0, 0, 0);
    }
    pub fn key(&mut self, evdev: u32, down: bool, mask: u32) -> Result<(), Failure> {
        if self.keys.contains_key(&evdev) == down {
            return Err(INVALID);
        }
        if down {
            let own = match evdev {
                42 => 1,
                29 => 4,
                56 => 8,
                125 => 64,
                _ => 0,
            };
            self.keys.insert(evdev, mask | own);
            self.modifiers();
        }
        self.keyboard.key(self.time(), evdev, u32::from(down));
        if !down {
            self.keys.remove(&evdev);
            self.modifiers();
        }
        self.sync()
    }
    pub fn type_text(&mut self, text: &str, check: Check<'_>) -> Result<(), Failure> {
        if !self.keys.is_empty() {
            return Err(INVALID);
        }
        let chars: Vec<_> = text.chars().collect();
        if chars
            .iter()
            .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
        {
            return Err(INVALID);
        }
        for chunk in chars.chunks(TEXT_KEYS.len()) {
            check()?;
            self.map(Some(&text_map(chunk)?))?;
            let result = (|| {
                for &code in &TEXT_KEYS[..chunk.len()] {
                    check()?;
                    self.keyboard.key(self.time(), code, 1);
                    self.keyboard.key(self.time(), code, 0);
                    self.sync()?;
                }
                // A Wayland roundtrip fences the compositor, not the app's event
                // loop. Give queued keys time to drain before changing layouts.
                crate::input::wait(10, check)
            })();
            let restore = self.map(None);
            result.and(restore)?;
        }
        Ok(())
    }
}
impl Drop for Seat {
    fn drop(&mut self) {
        for &code in self.keys.keys() {
            self.keyboard.key(self.time(), code, 0);
        }
        self.keyboard.modifiers(0, 0, 0, 0);
        for &code in &self.buttons {
            self.pointer
                .button(self.time(), code, wl_pointer::ButtonState::Released);
        }
        self.pointer.frame();
        self.keyboard.destroy();
        self.pointer.destroy();
        let _ = self.queue.flush();
    }
}
struct CommandLine;
impl CommandLine {
    fn keymap() -> std::process::Command {
        std::process::Command::new(
            std::env::var_os("DSH_CUA_XKBCLI").unwrap_or_else(|| "xkbcli".into()),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_and_controls() {
        let map = String::from_utf8(text_map(&['你', '🦀', '\t', '\n', '"']).unwrap()).unwrap();
        for item in ["U4F60", "U1F980", "Tab", "Return", "U0022"] {
            assert!(map.contains(item));
        }
        assert_eq!(text_map(&['\0']), Err(INVALID));
        assert_eq!(text_map(&['a'; TEXT_KEYS.len() + 1]), Err(INVALID));
    }

    #[test]
    fn text_slots_match_printable_us_keys_even_after_layout_restore() {
        let chars: Vec<_> = "abcdefghijklmnopqrstuvwxyz0123456789".chars().collect();
        let map = String::from_utf8(text_map(&chars).unwrap()).unwrap();
        let mut seen = std::collections::BTreeSet::new();
        for (i, &code) in TEXT_KEYS.iter().enumerate() {
            assert!(matches!(code, 2..=11 | 16..=25 | 30..=38 | 44..=50));
            assert!(seen.insert(code));
            assert!(map.contains(&format!("<K{i}> = {};", code + 8)));
            assert!(map.contains(&format!("key <K{i}> {{ [ U{:04X} ] }};", chars[i] as u32)));
        }
    }
}
