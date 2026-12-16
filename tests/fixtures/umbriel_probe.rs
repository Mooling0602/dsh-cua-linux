//! Deterministic Wayland client for the isolated Umbriel IPC prototype.
//! It renders a known pattern, records received pointer buttons, and paints a
//! magenta marker at the pointer position reported by the compositor.
use std::{
    env,
    fs::{File, OpenOptions},
    io::Write,
    os::fd::{AsFd, AsRawFd, FromRawFd},
    ptr::NonNull,
};
use wayland_client::{
    delegate_noop,
    globals::{registry_queue_init, GlobalListContents},
    protocol::{
        wl_buffer, wl_compositor, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
    },
    Connection, Dispatch, QueueHandle, WEnum,
};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

const INITIAL_WIDTH: i32 = 360;
const INITIAL_HEIGHT: i32 = 240;
const BACKGROUND: u32 = 0xFF20_2020;
const MARKER: u32 = 0xFFFF_00FF;
const MARKER_SIZE: i32 = 16;

struct MappedBuffer {
    ptr: *mut u32,
    len: usize,
    _buffer: wl_buffer::WlBuffer,
}

impl Drop for MappedBuffer {
    fn drop(&mut self) {
        // SAFETY: this is the exact mapping created in `redraw`.
        unsafe {
            libc::munmap(self.ptr.cast(), self.len);
        }
    }
}

struct State {
    surface: wl_surface::WlSurface,
    shm: wl_shm::WlShm,
    _xdg_surface: xdg_surface::XdgSurface,
    pending_size: Option<(i32, i32)>,
    width: i32,
    height: i32,
    configured: bool,
    _pointer: Option<wl_pointer::WlPointer>,
    pointer_at: Option<(f64, f64)>,
    last_click: Option<(f64, f64)>,
    buffers: Vec<MappedBuffer>,
    log: String,
}

impl State {
    fn redraw(&mut self, qh: &QueueHandle<Self>) {
        let (width, height) = (self.width, self.height);
        assert!(width > 0 && height > 0);
        let stride = width * 4;
        let len = (stride * height) as usize;
        // SAFETY: the name is a static NUL-terminated string and the arguments are plain flags.
        let raw_fd =
            unsafe { libc::memfd_create(c"umbriel-probe-surface".as_ptr(), libc::MFD_CLOEXEC) };
        assert!(
            raw_fd >= 0,
            "memfd_create failed: {}",
            std::io::Error::last_os_error()
        );
        // SAFETY: raw_fd was just returned by memfd_create.
        let file = unsafe { File::from_raw_fd(raw_fd) };
        file.set_len(len as u64).expect("size probe buffer");
        // SAFETY: the mapping is exactly len bytes and stays owned by `MappedBuffer`.
        let mapped = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        assert_ne!(
            mapped,
            libc::MAP_FAILED,
            "mmap probe buffer: {}",
            std::io::Error::last_os_error()
        );
        let pixels = NonNull::new(mapped.cast::<u32>()).expect("mmap returned non-null");
        for y in 0..height {
            for x in 0..width {
                let color = if x < 32 && y < 32 {
                    0xFFFF_0000
                } else if x >= width - 32 && y < 32 {
                    0xFF00_FF00
                } else if x < 32 && y >= height - 32 {
                    0xFF00_00FF
                } else if x >= width - 32 && y >= height - 32 {
                    0xFFFF_FFFF
                } else {
                    BACKGROUND
                };
                // SAFETY: (x,y) lies inside the mapped width*height pixels.
                unsafe {
                    pixels.as_ptr().add((y * width + x) as usize).write(color);
                }
            }
        }
        if let Some((click_x, click_y)) = self.last_click {
            let cx = click_x.floor() as i32;
            let cy = click_y.floor() as i32;
            for y in (cy - MARKER_SIZE / 2).max(0)..(cy + MARKER_SIZE / 2).min(height) {
                for x in (cx - MARKER_SIZE / 2).max(0)..(cx + MARKER_SIZE / 2).min(width) {
                    // SAFETY: clipped coordinates lie inside the mapping.
                    unsafe {
                        pixels.as_ptr().add((y * width + x) as usize).write(MARKER);
                    }
                }
            }
        }
        let pool = self.shm.create_pool(file.as_fd(), len as i32, qh, ());
        let buffer = pool.create_buffer(0, width, height, stride, wl_shm::Format::Argb8888, qh, ());
        pool.destroy();
        drop(file);
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface.damage_buffer(0, 0, width, height);
        self.surface.commit();
        self.buffers.push(MappedBuffer {
            ptr: pixels.as_ptr(),
            len,
            _buffer: buffer,
        });
        // Keep only a short history; capture reads a snapshot and never shares this mapping.
        while self.buffers.len() > 4 {
            self.buffers.remove(0);
        }
    }

    fn record_click(&self, x: f64, y: f64, button: u32) {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log)
            .expect("open probe event log");
        writeln!(
            file,
            "{}",
            serde_json::json!({
                "pid": std::process::id(),
                "kind": "button",
                "surface_x": x,
                "surface_y": y,
                "button": button,
                "width": self.width,
                "height": self.height,
            })
        )
        .expect("write probe event log");
    }
}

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
delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore wl_seat::WlSeat);

impl Dispatch<wl_pointer::WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                surface_x,
                surface_y,
                ..
            }
            | wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                state.pointer_at = Some((surface_x, surface_y));
            }
            wl_pointer::Event::Button {
                button,
                state: WEnum::Value(wl_pointer::ButtonState::Pressed),
                ..
            } => {
                if let Some((x, y)) = state.pointer_at {
                    state.record_click(x, y, button);
                    state.last_click = Some((x, y));
                    state.redraw(qh);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for State {
    fn event(
        _: &mut Self,
        wm_base: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm_base.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for State {
    fn event(
        state: &mut Self,
        xdg_surface: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial, .. } = event {
            xdg_surface.ack_configure(serial);
            if let Some((width, height)) = state.pending_size.take() {
                state.width = width;
                state.height = height;
            }
            state.configured = true;
            state.last_click = None;
            state.redraw(qh);
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for State {
    fn event(
        state: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } if width > 0 && height > 0 => {
                state.pending_size = Some((width, height));
            }
            xdg_toplevel::Event::Close => std::process::exit(0),
            _ => {}
        }
    }
}

/// Run the probe until its process is terminated. Only the explicit probe
/// environment is accepted; the caller supplies the private socket.
pub fn run_probe() -> Result<(), Box<dyn std::error::Error>> {
    let title = env::var("DSH_UMBRIEL_PROBE_TITLE")?;
    let app_id = env::var("DSH_UMBRIEL_PROBE_APP_ID")?;
    let log = env::var("DSH_UMBRIEL_PROBE_LOG")?;
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
    let qh = queue.handle();
    let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 4..=6, ())?;
    let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ())?;
    let wm_base: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=6, ())?;
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=9, ())?;
    let surface = compositor.create_surface(&qh, ());
    let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
    let toplevel = xdg_surface.get_toplevel(&qh, ());
    toplevel.set_title(title);
    toplevel.set_app_id(app_id.clone());
    surface.commit();
    let pointer = seat.get_pointer(&qh, ());
    let mut state = State {
        surface,
        shm,
        _xdg_surface: xdg_surface,
        pending_size: None,
        width: INITIAL_WIDTH,
        height: INITIAL_HEIGHT,
        configured: false,
        _pointer: Some(pointer),
        pointer_at: None,
        last_click: None,
        buffers: vec![],
        log,
    };
    queue.roundtrip(&mut state)?;
    while !state.configured {
        queue.blocking_dispatch(&mut state)?;
    }
    loop {
        queue.blocking_dispatch(&mut state)?;
    }
}
