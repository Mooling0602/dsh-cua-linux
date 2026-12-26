//! Test-only one-shot pointer for the explicitly provided private compositor socket.
use dsh_cua_linux_driver::{
    apps::Failure,
    capture::{output, Check},
};
use std::{
    collections::BTreeSet,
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

const INPUT: Failure = ("INPUT_FAILED", "Private fixture input unavailable");
const INVALID: Failure = ("INVALID_ARGUMENT", "Invalid fixture input");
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

pub struct Seat {
    buttons: BTreeSet<u32>,
    queue: wayland_client::EventQueue<State>,
    keyboard: Keyboard,
    pointer: Pointer,
    started: Instant,
}
impl Seat {
    pub fn connect(socket: &Path, check: Check<'_>) -> Result<Self, Failure> {
        if !socket.is_absolute() {
            return Err(INPUT);
        }
        let binary = std::env::var_os("DSH_CUA_XKBCLI").unwrap_or_else(|| "xkbcli".into());
        let standard = output(
            std::process::Command::new(binary).args(["compile-keymap", "--layout", "us"]),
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
        // SAFETY: the constant name is NUL-terminated; File owns the new descriptor.
        let fd = unsafe { libc::memfd_create(c"cua-fixture-keymap".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            return Err(INPUT);
        }
        // SAFETY: fd is a fresh checked descriptor owned exactly once.
        let mut file = unsafe { File::from_raw_fd(fd) };
        file.write_all(&standard)
            .and_then(|_| file.write_all(&[0]))
            .and_then(|_| file.rewind())
            .map_err(|_| INPUT)?;
        keyboard.keymap(1, file.as_fd(), (standard.len() + 1) as u32);
        let mut result = Self {
            buttons: BTreeSet::new(),
            queue,
            keyboard,
            pointer,
            started: Instant::now(),
        };
        result.sync()?;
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
    pub fn motion(&mut self, x: u32, y: u32, width: u32, height: u32) -> Result<(), Failure> {
        if x >= width || y >= height {
            return Err(INVALID);
        }
        self.pointer
            .motion_absolute(self.time(), x, y, width, height);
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
}
impl Drop for Seat {
    fn drop(&mut self) {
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
