//! An ordinary xdg-shell window. The compositor scales the original image in a
//! synchronized child surface; resizing changes only viewport destinations.
use crate::ui::{
    indicator::{pointer_rgba, ripple_radius, POINTER_SIZE},
    paint::{line, load_font, text, Canvas},
};
use std::{
    fs::File,
    io::{self, Write},
    os::{
        fd::{AsFd, AsRawFd, FromRawFd},
        unix::net::UnixStream,
    },
    path::Path,
    time::{Duration, Instant},
};
use wayland_client::{
    delegate_noop,
    globals::{registry_queue_init, GlobalListContents},
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_pointer, wl_region, wl_registry, wl_seat, wl_shm,
        wl_shm_pool, wl_subcompositor, wl_subsurface, wl_surface,
    },
    Connection, Dispatch, EventQueue, QueueHandle, WEnum,
};
use wayland_protocols::{
    wp::viewporter::client::{wp_viewport, wp_viewporter},
    xdg::{
        decoration::zv1::client::{
            zxdg_decoration_manager_v1 as decorations, zxdg_toplevel_decoration_v1 as decoration,
        },
        shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base},
    },
};

type Size = (i32, i32);
const BAR: i32 = 32;
const MIN: Size = (160, 90);

fn fit((w, h): Size, (sw, sh): Size) -> Size {
    let factor = (w as f64 / sw as f64).min(h as f64 / sh as f64);
    (
        (sw as f64 * factor).round().max(1.) as i32,
        (sh as f64 * factor).round().max(1.) as i32,
    )
}

// An immutable memfd per new frame: no overwrite while the compositor still
// holds a buffer. The server keeps its fd, and release destroys the proxy.
pub(super) struct Frame {
    file: File,
    size: Size,
}
impl Frame {
    pub(super) fn new(size: Size, pixels: &[u8]) -> io::Result<Self> {
        let (w, h) = size;
        if w <= 0
            || h <= 0
            || i64::from(w) * i64::from(h) > 40_000_000
            || pixels.len() != w as usize * h as usize * 4
        {
            return Err(io::Error::other("invalid preview buffer"));
        }
        // SAFETY: the name is NUL-terminated; ownership transfers to File once.
        let fd = unsafe { libc::memfd_create(c"dsh-cua-preview".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: memfd_create returned a new, valid descriptor.
        let mut file = unsafe { File::from_raw_fd(fd) };
        file.write_all(pixels)?;
        Ok(Self { file, size })
    }

    fn attach(self, surface: &wl_surface::WlSurface, shm: &wl_shm::WlShm, qh: &QueueHandle<State>) {
        self.attach_as(surface, shm, qh, wl_shm::Format::Xrgb8888);
    }

    fn attach_as(
        self,
        surface: &wl_surface::WlSurface,
        shm: &wl_shm::WlShm,
        qh: &QueueHandle<State>,
        format: wl_shm::Format,
    ) {
        let (w, h) = self.size;
        let pool = shm.create_pool(self.file.as_fd(), w * h * 4, qh, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, format, qh, ());
        pool.destroy();
        surface.attach(Some(&buffer), 0, 0);
        surface.damage(0, 0, i32::MAX, i32::MAX);
    }
}

struct Child {
    surface: wl_surface::WlSurface,
    role: wl_subsurface::WlSubsurface,
    viewport: wp_viewport::WpViewport,
}
impl Child {
    fn place(&self, x: i32, y: i32, (w, h): Size) {
        self.role.set_position(x, y);
        self.viewport.set_destination(w, h);
        self.surface.commit();
    }
    fn clear(&self) {
        self.surface.attach(None, 0, 0);
        self.surface.commit();
    }
}

struct State {
    root: wl_surface::WlSurface,
    matte: wp_viewport::WpViewport,
    window: xdg_toplevel::XdgToplevel,
    shm: wl_shm::WlShm,
    content: Child,
    marker: Child,
    click: Option<(i32, i32, Instant)>,
    marker_radius: Option<i32>,
    header: Child,
    title: String,
    font: Option<fontdue::Font>,
    header_width: i32,
    size: Size,
    source: Option<Size>,
    pointer: Option<wl_pointer::WlPointer>,
    cursor: (f64, f64),
    configured: bool,
    server_border: bool,
    dirty: bool,
    waiting: bool,
    closed: bool,
}

pub(super) struct Window {
    state: State,
    queue: EventQueue<State>,
}
impl Window {
    pub(super) fn new(
        socket: &Path,
        title: &str,
        source: Size,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        if !socket.is_absolute() {
            return Err("invalid host socket".into());
        }
        let conn = Connection::from_socket(UnixStream::connect(socket)?)?;
        let (globals, queue) = registry_queue_init::<State>(&conn)?;
        let qh = &queue.handle();
        let compositor: wl_compositor::WlCompositor = globals.bind(qh, 1..=4, ())?;
        let sub: wl_subcompositor::WlSubcompositor = globals.bind(qh, 1..=1, ())?;
        let shm = globals.bind(qh, 1..=1, ())?;
        let views: wp_viewporter::WpViewporter = globals.bind(qh, 1..=1, ())?;
        let shell: xdg_wm_base::XdgWmBase = globals.bind(qh, 1..=4, ())?;
        let root = compositor.create_surface(qh, ());
        let matte = views.get_viewport(&root, qh, ());
        let xdg = shell.get_xdg_surface(&root, qh, ());
        let window = xdg.get_toplevel(qh, ());
        window.set_app_id("dsh-cua-preview".into());
        window.set_title(title.to_owned());
        // xdg-shell has no float request. Tilers may float a fixed-size
        // toplevel at map time. Release both constraints after its first frame.
        let (w, h) = fit((source.0.min(760), source.1.min(640)), source);
        let size = (w.max(MIN.0), h.max(MIN.1));
        window.set_min_size(size.0, size.1);
        window.set_max_size(size.0, size.1);
        if let Ok(manager) =
            globals.bind::<decorations::ZxdgDecorationManagerV1, _, _>(qh, 1..=1, ())
        {
            manager
                .get_toplevel_decoration(&window, qh, ())
                .set_mode(decoration::Mode::ServerSide);
        }
        let _seat = globals.bind::<wl_seat::WlSeat, _, _>(qh, 1..=5, ());
        let child = || {
            let surface = compositor.create_surface(qh, ());
            let role = sub.get_subsurface(&surface, &root, qh, ());
            let viewport = views.get_viewport(&surface, qh, ());
            let empty = compositor.create_region(qh, ());
            surface.set_input_region(Some(&empty));
            empty.destroy();
            Child {
                surface,
                role,
                viewport,
            }
        };
        let content = child();
        let header = child();
        let marker = child();
        root.commit(); // xdg-shell requires an initial commit without a buffer.
        Ok(Self {
            queue,
            state: State {
                root,
                matte,
                window,
                shm,
                content,
                marker,
                click: None,
                marker_radius: None,
                header,
                title: title.to_owned(),
                font: None,
                header_width: 0,
                size,
                source: None,
                pointer: None,
                cursor: (0., 0.),
                configured: false,
                server_border: false,
                dirty: false,
                waiting: false,
                closed: false,
            },
        })
    }

    pub(super) fn retarget(&mut self, title: String) {
        let s = &mut self.state;
        s.window.set_title(title.clone());
        s.title = title;
        s.header_width = 0;
        s.source = None;
        s.content.clear();
        s.click = None;
        s.marker.clear();
        s.dirty = true;
    }

    pub(super) fn click(&mut self, x: i32, y: i32) {
        self.state.click = Some((x, y, Instant::now()));
        self.state.dirty = true;
    }

    pub(super) fn ready(&self) -> bool {
        self.state.configured && !self.state.waiting
    }

    pub(super) fn present(&mut self, frame: Frame) {
        let s = &mut self.state;
        s.source = Some(frame.size);
        frame.attach(&s.content.surface, &s.shm, &self.queue.handle());
        s.root.frame(&self.queue.handle(), ());
        s.waiting = true;
        s.dirty = true;
    }

    pub(super) fn pump(&mut self) -> Result<bool, Box<dyn std::error::Error>> {
        let s = &mut self.state;
        let q = &mut self.queue;
        q.dispatch_pending(s)?;
        if s.closed {
            return Ok(false);
        }
        if let Some((_, _, start)) = s.click {
            let elapsed = start.elapsed();
            if elapsed >= Duration::from_millis(900) {
                s.click = None;
                s.marker.clear();
                s.dirty = true;
            } else {
                let radius = ripple_radius(elapsed);
                s.dirty |= radius != s.marker_radius;
                s.marker_radius = radius;
            }
        }
        if s.configured && s.dirty {
            s.layout(&q.handle())?;
            s.dirty = false;
        }
        q.flush()?;
        if let Some(guard) = q.prepare_read() {
            let mut fd = libc::pollfd {
                fd: guard.connection_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: guard owns a valid connection for the duration of poll.
            if unsafe { libc::poll(&mut fd, 1, 10) } > 0 {
                guard.read()?;
            }
        }
        Ok(true)
    }
}

impl State {
    fn layout(&mut self, qh: &QueueHandle<Self>) -> io::Result<()> {
        let (w, h) = self.size;
        self.matte.set_destination(w, h);
        let bar = if self.server_border || h <= BAR {
            0
        } else {
            BAR
        };
        if bar == 0 && self.header_width != 0 {
            self.header.clear();
            self.header_width = 0;
        } else if bar > 0 && self.header_width != w {
            // Small client-side decoration for compositors without server borders.
            // Keep it separate so frame updates never rerasterize the title.
            let width = w.min(4096) * 2;
            let mut canvas = Canvas::new(width as usize, (bar * 2) as usize);
            for p in canvas.pixels.as_chunks_mut::<4>().0 {
                p.copy_from_slice(&[30, 41, 59, 255]);
            }
            if self.font.is_none() {
                self.font = load_font();
            }
            if let Some(font) = &self.font {
                text(
                    &mut canvas,
                    font,
                    &self.title,
                    22.,
                    12.,
                    26.,
                    [225, 232, 242, 255],
                );
            }
            let x = width as f32 - 32.;
            for d in [-10., 10.] {
                line(
                    &mut canvas,
                    x - 10.,
                    32. - d,
                    x + 10.,
                    32. + d,
                    3.,
                    [255; 4],
                );
            }
            Frame::new(
                (width, bar * 2),
                &crate::overlay::premultiplied_bgra(&canvas.pixels),
            )?
            .attach(&self.header.surface, &self.shm, qh);
            self.header.place(0, 0, (w, bar));
            self.header_width = w;
        }
        if let Some(source) = self.source {
            let (cw, ch) = fit((w, h - bar), source);
            let (left, top) = ((w - cw) / 2, bar + (h - bar - ch) / 2);
            self.content.place(left, top, (cw, ch));
            if let Some((x, y, _)) = self.click {
                // The marker is a click-through child of the host preview only.
                // Clip it to the fitted content, including at the very edges.
                let side = POINTER_SIZE as i32;
                let axis = |p: i32, src: i32, dst: i32| {
                    let pos = (i64::from(p) * i64::from(dst) / i64::from(src)) as i32 - side / 2;
                    let start = pos.max(0);
                    (start, start - pos, dst.min(pos + side) - start)
                };
                let (dx, sx, mw) = axis(x, source.0, cw);
                let (dy, sy, mh) = axis(y, source.1, ch);
                let pixels =
                    crate::overlay::premultiplied_bgra(&pointer_rgba(self.marker_radius, 255));
                if let Ok(frame) = Frame::new((side, side), &pixels) {
                    frame.attach_as(
                        &self.marker.surface,
                        &self.shm,
                        qh,
                        wl_shm::Format::Argb8888,
                    );
                    self.marker
                        .viewport
                        .set_source(sx.into(), sy.into(), mw.into(), mh.into());
                    self.marker.place(left + dx, top + dy, (mw, mh));
                }
            }
        }
        self.root.commit();
        Ok(())
    }
}

delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_subcompositor::WlSubcompositor);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_subsurface::WlSubsurface);
delegate_noop!(State: ignore wl_region::WlRegion);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wp_viewporter::WpViewporter);
delegate_noop!(State: ignore wp_viewport::WpViewport);
delegate_noop!(State: ignore decorations::ZxdgDecorationManagerV1);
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
impl Dispatch<wl_buffer::WlBuffer, ()> for State {
    fn event(
        _: &mut Self,
        buffer: &wl_buffer::WlBuffer,
        _: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        buffer.destroy();
    }
}
struct Mapped;
impl Dispatch<wl_callback::WlCallback, Mapped> for State {
    fn event(
        s: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        _: &Mapped,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        s.window.set_min_size(MIN.0, MIN.1);
        s.window.set_max_size(0, 0);
        s.root.commit();
    }
}
impl Dispatch<wl_callback::WlCallback, ()> for State {
    fn event(
        s: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        s.waiting = false;
    }
}
impl Dispatch<xdg_wm_base::XdgWmBase, ()> for State {
    fn event(
        _: &mut Self,
        shell: &xdg_wm_base::XdgWmBase,
        e: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = e {
            shell.pong(serial);
        }
    }
}
impl Dispatch<xdg_toplevel::XdgToplevel, ()> for State {
    fn event(
        s: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        e: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            xdg_toplevel::Event::ConfigureBounds { width, height }
                if !s.configured && width > 0 && height > 0 =>
            {
                let (w, h) = fit((width.min(s.size.0), height.min(s.size.1)), s.size);
                s.size = (w.max(MIN.0), h.max(MIN.1));
                s.window.set_min_size(s.size.0, s.size.1);
                s.window.set_max_size(s.size.0, s.size.1);
            }
            xdg_toplevel::Event::Configure { width, height, .. } => {
                if width > 0 {
                    s.size.0 = width;
                }
                if height > 0 {
                    s.size.1 = height;
                }
            }
            xdg_toplevel::Event::Close => s.closed = true,
            _ => {}
        }
    }
}
impl Dispatch<decoration::ZxdgToplevelDecorationV1, ()> for State {
    fn event(
        s: &mut Self,
        _: &decoration::ZxdgToplevelDecorationV1,
        e: decoration::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let decoration::Event::Configure { mode } = e {
            s.server_border = mode == WEnum::Value(decoration::Mode::ServerSide);
        }
    }
}
impl Dispatch<xdg_surface::XdgSurface, ()> for State {
    fn event(
        s: &mut Self,
        surface: &xdg_surface::XdgSurface,
        e: xdg_surface::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = e {
            surface.ack_configure(serial);
            if !s.configured {
                let Ok(matte) = Frame::new((1, 1), &[30, 20, 15, 255]) else {
                    s.closed = true;
                    return;
                };
                matte.attach(&s.root, &s.shm, qh);
                s.root.frame(qh, Mapped);
                s.configured = true;
            }
            s.dirty = true;
        }
    }
}
impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        s: &mut Self,
        seat: &wl_seat::WlSeat,
        e: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = e
        {
            if caps.contains(wl_seat::Capability::Pointer) && s.pointer.is_none() {
                s.pointer = Some(seat.get_pointer(qh, seat.clone()));
            } else if !caps.contains(wl_seat::Capability::Pointer) {
                if let Some(pointer) = s.pointer.take() {
                    use wayland_client::Proxy;
                    if pointer.version() >= 3 {
                        pointer.release();
                    }
                }
            }
        }
    }
}
impl Dispatch<wl_pointer::WlPointer, wl_seat::WlSeat> for State {
    fn event(
        s: &mut Self,
        _: &wl_pointer::WlPointer,
        e: wl_pointer::Event,
        seat: &wl_seat::WlSeat,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_pointer::Event::*;
        match e {
            Enter {
                surface_x,
                surface_y,
                ..
            }
            | Motion {
                surface_x,
                surface_y,
                ..
            } => s.cursor = (surface_x, surface_y),
            Button {
                serial,
                button: 0x110,
                state: WEnum::Value(wl_pointer::ButtonState::Pressed),
                ..
            } if !s.server_border => {
                let (x, y) = s.cursor;
                let (w, h) = s.size;
                if x >= (w - 24) as f64 && y >= (h - 24) as f64 {
                    s.window
                        .resize(seat, serial, xdg_toplevel::ResizeEdge::BottomRight);
                } else if y < BAR as f64 {
                    if x >= (w - BAR) as f64 {
                        s.closed = true;
                    } else {
                        s.window._move(seat, serial);
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_aspect_in_tiled_and_floating_windows() {
        assert_eq!(fit((800, 600), (1280, 720)), (800, 450));
        assert_eq!(fit((800, 600), (200, 800)), (150, 600));
        assert_eq!(fit((1, 1), (200, 800)), (1, 1));
        assert_eq!(fit((843, 914), (1265, 1371)), (843, 914));
    }
}
