//! Click-through wlr layer-shell surfaces for annotations and the preview.
//!
//! This is intentionally independent from the input seat: UI surfaces never
//! receive keyboard input, and a failure here must never fail a main request.
use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    io,
    os::{
        fd::{AsFd, AsRawFd, FromRawFd},
        unix::net::UnixStream,
    },
    path::Path,
    time::Duration,
};
use wayland_client::{
    delegate_noop,
    globals::{registry_queue_init, GlobalListContents},
    protocol::{
        wl_buffer, wl_compositor, wl_pointer, wl_region, wl_registry, wl_seat, wl_shm, wl_shm_pool,
        wl_surface,
    },
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{self, Layer},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity},
};

#[derive(Debug)]
pub enum Error {
    Unsupported,
    Io,
    Wayland,
    Size,
}
impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{self:?}")
    }
}
impl std::error::Error for Error {}
impl From<io::Error> for Error {
    fn from(_: io::Error) -> Self {
        Self::Io
    }
}
type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq)]
pub enum PointerEvent {
    Enter(u32, f64, f64),
    Leave(u32),
    Motion(f64, f64),
    Button(u32, bool),
}

struct Mapping {
    ptr: *mut u8,
    len: usize,
}
impl Mapping {
    fn new(fd: i32, len: usize) -> io::Result<Self> {
        // SAFETY: fd is a fresh memfd sized to len; mapping stays private to
        // this object and is unmapped exactly once in Drop.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            ptr: ptr.cast(),
            len,
        })
    }
}
impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: ptr/len are the mapping created in new().
        unsafe {
            libc::munmap(self.ptr.cast(), self.len);
        }
    }
}

struct Surface {
    surface: wl_surface::WlSurface,
    layer: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    region: wl_region::WlRegion,
    pool: Option<wl_shm_pool::WlShmPool>,
    buffers: Vec<wl_buffer::WlBuffer>,
    mapping: Option<Mapping>,
    file: Option<File>,
    width: u32,
    height: u32,
    scale: u32,
    x: i32,
    y: i32,
    index: usize,
    configured: bool,
    pending_serial: Option<u32>,
    closed: bool,
    visible: bool,
}

pub struct State {
    compositor: wl_compositor::WlCompositor,
    shm: wl_shm::WlShm,
    shell: zwlr_layer_shell_v1::ZwlrLayerShellV1,
    qh: QueueHandle<State>,
    surfaces: HashMap<u32, Surface>,
    focus: Option<u32>,
    next_id: u32,
    pub events: VecDeque<PointerEvent>,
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
delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ignore wl_region::WlRegion);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(surface) = state.surfaces.get_mut(id) else {
            return;
        };
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
                ..
            } => {
                // A burst of state changes can queue several configure events.
                // Ack only the newest one after the whole batch is dispatched:
                // wlroots rejects an ack for a superseded serial.
                surface.pending_serial = Some(serial);
                let _ = (width, height);
                surface.configured = true;
            }
            zwlr_layer_surface_v1::Event::Closed => {
                surface.closed = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_pointer::Event as E;
        match event {
            E::Enter {
                surface,
                surface_x,
                surface_y,
                ..
            } => {
                let id = state
                    .surfaces
                    .iter()
                    .find(|(_, s)| s.surface.id() == surface.id())
                    .map(|(id, _)| *id);
                state.focus = id;
                if let Some(id) = id {
                    state
                        .events
                        .push_back(PointerEvent::Enter(id, surface_x, surface_y));
                }
            }
            E::Leave { surface, .. } => {
                if let Some(id) = state
                    .surfaces
                    .iter()
                    .find(|(_, s)| s.surface.id() == surface.id())
                    .map(|(id, _)| *id)
                {
                    if state.focus == Some(id) {
                        state.focus = None;
                    }
                    state.events.push_back(PointerEvent::Leave(id));
                }
            }
            E::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                state
                    .events
                    .push_back(PointerEvent::Motion(surface_x, surface_y));
            }
            E::Button {
                button,
                state: pressed,
                ..
            } => {
                state.events.push_back(PointerEvent::Button(
                    button,
                    pressed == wayland_client::WEnum::Value(wl_pointer::ButtonState::Pressed),
                ));
            }
            _ => {}
        }
    }
}

impl State {
    fn surface(&mut self, id: u32) -> Result<&mut Surface> {
        self.surfaces.get_mut(&id).ok_or(Error::Wayland)
    }

    fn resize(&mut self, id: u32, width: u32, height: u32) -> Result<()> {
        if width == 0 || height == 0 || width > 8192 || height > 8192 {
            return Err(Error::Size);
        }
        let surface = self.surface(id)?;
        if surface.width == width && surface.height == height && !surface.buffers.is_empty() {
            return Ok(());
        }
        for buffer in surface.buffers.drain(..) {
            buffer.destroy();
        }
        if let Some(pool) = surface.pool.take() {
            pool.destroy();
        }
        surface.mapping.take();
        surface.file.take();
        let stride = width.checked_mul(4).ok_or(Error::Size)?;
        let size = stride.checked_mul(height).ok_or(Error::Size)? as usize;
        let total = size.checked_mul(2).ok_or(Error::Size)?;
        // SAFETY: the name is a static NUL-terminated string; the returned
        // descriptor is checked and then owned once by File.
        let raw = unsafe { libc::memfd_create(c"dsh-cua-overlay".as_ptr(), libc::MFD_CLOEXEC) };
        if raw < 0 {
            return Err(Error::Io);
        }
        // SAFETY: raw was just created and is non-negative.
        let file = unsafe { File::from_raw_fd(raw) };
        file.set_len(total as u64)?;
        let mapping = Mapping::new(file.as_fd().as_raw_fd(), total)?;
        let pool = self
            .shm
            .create_pool(file.as_fd(), total as i32, &self.qh, ());
        let first = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            stride as i32,
            wl_shm::Format::Argb8888,
            &self.qh,
            (),
        );
        let second = pool.create_buffer(
            size as i32,
            width as i32,
            height as i32,
            stride as i32,
            wl_shm::Format::Argb8888,
            &self.qh,
            (),
        );
        let surface = self.surface(id)?;
        surface.width = width;
        surface.height = height;
        surface.pool = Some(pool);
        surface.buffers = vec![first, second];
        surface.mapping = Some(mapping);
        surface.file = Some(file);
        surface.index = 0;
        surface.layer.set_size(
            width.div_ceil(surface.scale),
            height.div_ceil(surface.scale),
        );
        surface.layer.set_margin(surface.y, 0, 0, surface.x);
        Ok(())
    }
}

pub struct Overlay {
    connection: Connection,
    queue: EventQueue<State>,
    pub state: State,
}

impl Overlay {
    pub fn connect(socket: &Path) -> Result<Self> {
        if !socket.is_absolute() {
            return Err(Error::Unsupported);
        }
        let stream = UnixStream::connect(socket).map_err(|_| Error::Unsupported)?;
        let connection = Connection::from_socket(stream).map_err(|_| Error::Wayland)?;
        let (globals, queue) =
            registry_queue_init::<State>(&connection).map_err(|_| Error::Wayland)?;
        let qh = queue.handle();
        let compositor: wl_compositor::WlCompositor = globals
            .bind(&qh, 1..=4, ())
            .map_err(|_| Error::Unsupported)?;
        let shm: wl_shm::WlShm = globals
            .bind(&qh, 1..=1, ())
            .map_err(|_| Error::Unsupported)?;
        let shell: zwlr_layer_shell_v1::ZwlrLayerShellV1 = globals
            .bind(&qh, 1..=4, ())
            .map_err(|_| Error::Unsupported)?;
        let mut state = State {
            compositor,
            shm,
            shell,
            qh,
            surfaces: HashMap::new(),
            focus: None,
            next_id: 1,
            events: VecDeque::new(),
        };
        if let Ok(seat) = globals.bind::<wl_seat::WlSeat, _, _>(&state.qh, 1..=7, ()) {
            let _pointer = seat.get_pointer(&state.qh, ());
        }
        let _ = &mut state;
        Ok(Self {
            connection,
            queue,
            state,
        })
    }

    pub fn pump(&mut self, timeout: Duration) {
        let _ = self.queue.flush();
        let _ = self.queue.dispatch_pending(&mut self.state);
        self.settle_acks();
        if let Some(guard) = self.queue.prepare_read() {
            let mut descriptor = libc::pollfd {
                fd: self.connection.as_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let millis = timeout.as_millis().min(i32::MAX as u128) as i32;
            // SAFETY: descriptor is a valid pollfd for the connection socket.
            let ready = unsafe { libc::poll(&mut descriptor, 1, millis) };
            if ready > 0 {
                let _ = guard.read();
            }
        }
        let _ = self.queue.dispatch_pending(&mut self.state);
        self.settle_acks();
        let _ = self.queue.flush();
    }

    pub fn sync(&mut self) -> Result<()> {
        let result = self
            .queue
            .roundtrip(&mut self.state)
            .map(|_| ())
            .map_err(|_| Error::Wayland);
        self.ack_pending();
        let _ = self.queue.flush();
        result
    }

    fn ack_pending(&mut self) {
        for surface in self.state.surfaces.values_mut() {
            if let Some(serial) = surface.pending_serial.take() {
                surface.layer.ack_configure(serial);
            }
        }
    }

    /// A burst of commits can make the server send several configures before
    /// it sees our ack. Drain through a sync so the serial we acknowledge is
    /// guaranteed to be the newest one the server has sent.
    fn settle_acks(&mut self) {
        if self
            .state
            .surfaces
            .values()
            .any(|surface| surface.pending_serial.is_some())
        {
            let _ = self.queue.roundtrip(&mut self.state);
        }
        self.ack_pending();
    }

    pub fn close(&mut self) {
        self.state.events.clear();
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        self.ack_pending();
        for (_, surface) in self.state.surfaces.drain() {
            for buffer in surface.buffers {
                buffer.destroy();
            }
            if let Some(pool) = surface.pool {
                pool.destroy();
            }
            surface.layer.destroy();
            surface.region.destroy();
            surface.surface.destroy();
        }
        let _ = self.queue.flush();
    }
}

impl Overlay {
    /// Create a top-left anchored overlay surface. A negative width means a
    /// click-through surface with an empty input region.
    pub fn add_surface(
        &mut self,
        width: u32,
        height: u32,
        x: i32,
        y: i32,
        interactive: bool,
    ) -> Result<u32> {
        self.add_layer_surface(width, height, x, y, interactive, Layer::Overlay, 1)
    }

    /// Like `add_surface`, with an explicit layer and integer buffer scale.
    /// `width` and `height` are logical surface dimensions.
    #[allow(clippy::too_many_arguments)]
    pub fn add_layer_surface(
        &mut self,
        width: u32,
        height: u32,
        x: i32,
        y: i32,
        interactive: bool,
        layer_kind: Layer,
        scale: u32,
    ) -> Result<u32> {
        if scale == 0 || scale > 8 {
            return Err(Error::Size);
        }
        let id = self.state.next_id;
        self.state.next_id += 1;
        let qh = self.state.qh.clone();
        let surface = self.state.compositor.create_surface(&qh, ());
        let layer = self.state.shell.get_layer_surface(
            &surface,
            None,
            layer_kind,
            if interactive {
                "dsh-cua-preview".into()
            } else {
                "dsh-cua-indicator".into()
            },
            &qh,
            id,
        );
        layer.set_anchor(Anchor::Top | Anchor::Left);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_size(width.max(1), height.max(1));
        surface.set_buffer_scale(scale as i32);
        layer.set_margin(y, 0, 0, x);
        let region = self.state.compositor.create_region(&qh, ());
        if interactive {
            region.add(0, 0, width as i32, height as i32);
        }
        surface.set_input_region(Some(&region));
        self.state.surfaces.insert(
            id,
            Surface {
                surface: surface.clone(),
                layer,
                region,
                pool: None,
                buffers: Vec::new(),
                mapping: None,
                file: None,
                width: width.max(1),
                height: height.max(1),
                scale,
                x,
                y,
                index: 0,
                configured: false,
                pending_serial: None,
                closed: false,
                visible: false,
            },
        );
        surface.commit();
        self.wait_configured(id)?;
        Ok(id)
    }

    fn wait_configured(&mut self, id: u32) -> Result<()> {
        for _ in 0..20 {
            let surface = self.state.surfaces.get(&id).ok_or(Error::Wayland)?;
            if surface.closed {
                return Err(Error::Wayland);
            }
            if surface.configured {
                self.ack_pending();
                return Ok(());
            }
            self.queue
                .roundtrip(&mut self.state)
                .map_err(|_| Error::Wayland)?;
            self.ack_pending();
        }
        Err(Error::Wayland)
    }

    pub fn paint(&mut self, id: u32, width: u32, height: u32, bgra: &[u8]) -> Result<()> {
        if bgra.len() != width as usize * height as usize * 4 {
            return Err(Error::Size);
        }
        if self.state.surfaces.get(&id).is_some_and(|s| s.closed) {
            return Err(Error::Wayland);
        }
        self.state.resize(id, width, height)?;
        let surface = self.state.surface(id)?;
        let size = width as usize * height as usize * 4;
        let offset = surface.index * size;
        let mapping = surface.mapping.as_mut().ok_or(Error::Wayland)?;
        // SAFETY: offset+size is inside the mapping created for two buffers.
        unsafe {
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), mapping.ptr.add(offset), size);
        }
        surface
            .surface
            .attach(Some(&surface.buffers[surface.index]), 0, 0);
        surface.surface.damage(0, 0, width as i32, height as i32);
        surface.surface.commit();
        surface.index ^= 1;
        surface.visible = true;
        Ok(())
    }

    pub fn clear(&mut self, id: u32) -> Result<()> {
        let (width, height, visible) = {
            let surface = self.state.surface(id)?;
            (surface.width, surface.height, surface.visible)
        };
        if !visible {
            return Ok(());
        }
        // Keep the layer surface mapped with an empty frame. A NULL attach
        // unmaps it, which destroys the server's pending configure serials;
        // an ack already in flight for an older configure would then raise a
        // protocol error on wlroots.
        let bytes = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(Error::Size)?;
        let transparent = vec![0u8; bytes];
        self.paint(id, width, height, &transparent)?;
        self.state.surface(id)?.visible = false;
        Ok(())
    }

    pub fn geometry(&mut self, id: u32, x: i32, y: i32, width: u32, height: u32) -> Result<()> {
        self.state.resize(id, width, height)?;
        let surface = self.state.surface(id)?;
        surface.x = x;
        surface.y = y;
        surface.layer.set_margin(y, 0, 0, x);
        surface.surface.commit();
        Ok(())
    }

    pub fn move_to(&mut self, id: u32, x: i32, y: i32) -> Result<()> {
        let surface = self.state.surface(id)?;
        if (surface.x, surface.y) == (x, y) {
            return Ok(());
        }
        surface.x = x;
        surface.y = y;
        surface.layer.set_margin(y, 0, 0, x);
        surface.surface.commit();
        Ok(())
    }

    /// Restrict pointer input to one rectangle; zero dimensions are click-through.
    pub fn input_rect(&mut self, id: u32, x: i32, y: i32, width: i32, height: i32) -> Result<()> {
        let qh = self.state.qh.clone();
        let region = self.state.compositor.create_region(&qh, ());
        if width > 0 && height > 0 {
            region.add(x, y, width, height);
        }
        let surface = self.state.surface(id)?;
        surface.surface.set_input_region(Some(&region));
        let previous = std::mem::replace(&mut surface.region, region);
        surface.surface.commit();
        previous.destroy();
        Ok(())
    }

    pub fn is_closed(&self, id: u32) -> bool {
        self.state
            .surfaces
            .get(&id)
            .is_none_or(|surface| surface.closed)
    }
}

/// Convert straight-alpha RGBA pixels to little-endian premultiplied ARGB8888.
pub fn premultiplied_bgra(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    for &[red, green, blue, opacity] in rgba.as_chunks::<4>().0 {
        let alpha = u16::from(opacity);
        let scale = |channel: u8| ((u16::from(channel) * alpha + 127) / 255) as u8;
        out.extend_from_slice(&[scale(blue), scale(green), scale(red), opacity]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transparent_pixels_do_not_leak_colour() {
        assert_eq!(
            premultiplied_bgra(&[255, 128, 30, 0, 255, 128, 30, 255]),
            [0, 0, 0, 0, 30, 128, 255, 255]
        );
    }
    #[test]
    #[ignore = "requires the private headless Sway session"]
    fn paints_and_moves_on_headless_sway() {
        let screen = crate::session::VirtualScreen::new(320, 240);
        let session = crate::session::Session::start(&screen, &|| Ok(())).unwrap();
        let mut overlay = Overlay::connect(&session.socket).unwrap();
        let id = overlay.add_surface(100, 60, 10, 20, false).unwrap();
        let red = [255u8, 0, 0, 255].repeat(100 * 60);
        overlay
            .paint(id, 100, 60, &premultiplied_bgra(&red))
            .unwrap();
        overlay.sync().unwrap();
        let shot = || {
            let png = crate::capture::output(
                session.command("grim").arg("-"),
                1 << 22,
                Duration::from_secs(3),
                &|| Ok(()),
            )
            .unwrap();
            image::load_from_memory_with_format(&png, image::ImageFormat::Png)
                .unwrap()
                .to_rgba8()
        };
        let image = shot();
        assert_eq!(image.get_pixel(50, 40).0[..3], [255, 0, 0]);
        assert_eq!(image.get_pixel(5, 5).0[..3], [0, 0, 0]);
        overlay.move_to(id, 100, 100).unwrap();
        overlay.pump(Duration::from_millis(80));
        let image = shot();
        assert_eq!(image.get_pixel(150, 120).0[..3], [255, 0, 0]);
        assert_eq!(image.get_pixel(50, 40).0[..3], [0, 0, 0]);
        overlay.clear(id).unwrap();
        overlay.sync().unwrap();
        assert_eq!(shot().get_pixel(150, 120).0[..3], [0, 0, 0]);
    }
}
