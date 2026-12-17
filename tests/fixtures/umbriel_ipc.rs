//! Test-only prototype of an Umbriel private-IPC adapter predicate.
//!
//! This is deliberately outside the driver and accepts only an explicit socket
//! path and user-provided grants. Umbriel IPC supplies process and layout
//! metadata; ext-foreign-toplevel-list and ext-image-copy-capture supply the
//! image. The two identifiers are matched only for this experiment.
use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader, Write},
    os::{
        fd::{AsFd, AsRawFd, FromRawFd},
        unix::net::UnixStream,
    },
    path::Path,
    time::{Duration, Instant},
};
use wayland_client::{
    backend::ObjectId,
    delegate_noop,
    globals::{registry_queue_init, GlobalListContents},
    protocol::{wl_buffer, wl_output, wl_registry, wl_shm, wl_shm_pool},
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
};
use wayland_protocols::ext::{
    foreign_toplevel_list::v1::client::{
        ext_foreign_toplevel_handle_v1::{Event as HandleEvent, ExtForeignToplevelHandleV1},
        ext_foreign_toplevel_list_v1::{Event as ListEvent, ExtForeignToplevelListV1},
    },
    image_capture_source::v1::client::{
        ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
        ext_image_capture_source_v1::ExtImageCaptureSourceV1,
    },
    image_copy_capture::v1::client::{
        ext_image_copy_capture_frame_v1::{
            Event as FrameEvent, ExtImageCopyCaptureFrameV1, FailureReason,
        },
        ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options},
        ext_image_copy_capture_session_v1::{Event as SessionEvent, ExtImageCopyCaptureSessionV1},
    },
};

/// One entry returned by Umbriel's private `{"cmd":"windows"}` request.
#[derive(Clone, Debug, PartialEq)]
pub struct IpcWindow {
    pub pid: Option<u32>,
    pub identifier: String,
    pub title: String,
    pub app_id: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub active: bool,
    pub focused: bool,
}

/// Send one request over an explicitly selected private IPC socket.
fn ipc_request(
    ipc: &Path,
    request: &serde_json::Value,
    timeout: Duration,
) -> Result<serde_json::Value, String> {
    if !ipc.is_absolute() {
        return Err("IPC socket must be an explicit absolute path".into());
    }
    let mut stream = UnixStream::connect(ipc).map_err(|e| format!("IPC connect: {e}"))?;
    stream
        .set_read_timeout(Some(timeout))
        .and_then(|_| stream.set_write_timeout(Some(timeout)))
        .map_err(|e| format!("IPC timeout: {e}"))?;
    let mut line = request.to_string();
    line.push('\n');
    stream
        .write_all(line.as_bytes())
        .and_then(|_| stream.flush())
        .map_err(|e| format!("IPC write: {e}"))?;
    let mut line = String::new();
    BufReader::new(stream)
        .read_line(&mut line)
        .map_err(|e| format!("IPC read: {e}"))?;
    let value: serde_json::Value =
        serde_json::from_str(&line).map_err(|e| format!("IPC JSON: {e}: {line:?}"))?;
    if let Some(error) = value.get("err") {
        return Err(format!("IPC error: {error}"));
    }
    Ok(value)
}

/// Ask Umbriel's private IPC for all mapped windows. Only an explicit socket
/// path is used; no display or runtime environment is inspected.
pub fn ipc_windows(ipc: &Path, timeout: Duration) -> Result<Vec<IpcWindow>, String> {
    let value = ipc_request(ipc, &serde_json::json!({"cmd": "windows"}), timeout)?;
    let rows = value
        .get("ok")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| format!("IPC windows response has no ok array: {value}"))?;
    rows.iter()
        .map(|row| {
            let text = |key: &str| {
                row.get(key)
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            let integer = |key: &str| {
                row.get(key)
                    .and_then(serde_json::Value::as_i64)
                    .and_then(|n| i32::try_from(n).ok())
                    .ok_or_else(|| format!("IPC window has no integer {key}: {row}"))
            };
            Ok(IpcWindow {
                pid: row
                    .get("pid")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok()),
                identifier: text("id"),
                title: text("title"),
                app_id: text("app_id"),
                x: integer("x")?,
                y: integer("y")?,
                width: integer("w")?,
                height: integer("h")?,
                active: row.get("active").and_then(serde_json::Value::as_bool) == Some(true),
                focused: row.get("focused").and_then(serde_json::Value::as_bool) == Some(true),
            })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct IpcOutput {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Read logical output geometry from the same explicit private IPC socket.
pub fn ipc_outputs(ipc: &Path, timeout: Duration) -> Result<Vec<IpcOutput>, String> {
    let value = ipc_request(ipc, &serde_json::json!({"cmd": "outputs"}), timeout)?;
    let rows = value
        .get("ok")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| format!("IPC outputs response has no ok array: {value}"))?;
    rows.iter()
        .map(|row| {
            let number = |value: &serde_json::Value, what: &str| -> Result<i32, String> {
                value
                    .as_i64()
                    .and_then(|n| i32::try_from(n).ok())
                    .ok_or_else(|| format!("IPC output has no integer {what}: {row}"))
            };
            let enabled = row
                .get("enabled")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let powered = row
                .get("powered")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            if !enabled || !powered {
                return Err(format!("IPC output is not enabled and powered: {row}"));
            }
            Ok(IpcOutput {
                name: row
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                x: number(&row["position"]["x"], "position.x")?,
                y: number(&row["position"]["y"], "position.y")?,
                width: number(&row["logical_size"]["width"], "logical_size.width")?,
                height: number(&row["logical_size"]["height"], "logical_size.height")?,
            })
        })
        .collect()
}

/// Test setup only: make one identified window the private compositor's
/// focus. The adapter under test has no privileged action access.
pub fn ipc_focus_window(ipc: &Path, identifier: &str, timeout: Duration) -> Result<(), String> {
    let value = ipc_request(
        ipc,
        &serde_json::json!({
            "cmd": "action",
            "action": "window-focus",
            "window": identifier,
        }),
        timeout,
    )?;
    if value.get("ok") != Some(&serde_json::Value::Null) {
        return Err(format!("window-focus did not return ok: {value}"));
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct CapturedImage {
    pub width: u32,
    pub height: u32,
    /// RGBA8, rows top to bottom, tightly packed.
    pub pixels: Vec<u8>,
    pub identifier: String,
    pub title: String,
    pub app_id: String,
    pub presentation_time_ns: u128,
}

impl CapturedImage {
    pub fn rgba(&self) -> image::RgbaImage {
        image::RgbaImage::from_raw(self.width, self.height, self.pixels.clone())
            .expect("capture dimensions match RGBA payload")
    }
}

#[derive(Default)]
struct CaptureState {
    toplevels: HashMap<ObjectId, ToplevelInfo>,
    session_size: Option<(u32, u32)>,
    session_formats: Vec<wl_shm::Format>,
    session_done: bool,
    session_stopped: bool,
    frame_ready: bool,
    frame_failure: Option<String>,
    transform_normal: bool,
    presentation_time_ns: u128,
    damages: Vec<(i32, i32, i32, i32)>,
}

struct ToplevelInfo {
    handle: ExtForeignToplevelHandleV1,
    identifier: String,
    title: String,
    app_id: String,
    done: bool,
    closed: bool,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for CaptureState {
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
delegate_noop!(CaptureState: ignore wl_shm::WlShm);
delegate_noop!(CaptureState: ignore wl_shm_pool::WlShmPool);
delegate_noop!(CaptureState: ignore wl_buffer::WlBuffer);
delegate_noop!(CaptureState: ignore ExtImageCaptureSourceV1);

impl Dispatch<ExtForeignToplevelListV1, ()> for CaptureState {
    wayland_client::event_created_child!(CaptureState, ExtForeignToplevelListV1, [
        // ext_foreign_toplevel_list_v1.toplevel (opcode 0) creates a handle
        // whose per-object user data is the unit value.
        0 => (ExtForeignToplevelHandleV1, ()),
    ]);

    fn event(
        state: &mut Self,
        _: &ExtForeignToplevelListV1,
        event: ListEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ListEvent::Toplevel { toplevel } = event {
            state.toplevels.insert(
                toplevel.id(),
                ToplevelInfo {
                    handle: toplevel,
                    identifier: String::new(),
                    title: String::new(),
                    app_id: String::new(),
                    done: false,
                    closed: false,
                },
            );
        }
    }
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for CaptureState {
    fn event(
        state: &mut Self,
        handle: &ExtForeignToplevelHandleV1,
        event: HandleEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(info) = state.toplevels.get_mut(&handle.id()) else {
            return;
        };
        match event {
            HandleEvent::Identifier { identifier } => info.identifier = identifier,
            HandleEvent::Title { title } => info.title = title,
            HandleEvent::AppId { app_id } => info.app_id = app_id,
            HandleEvent::Done => info.done = true,
            HandleEvent::Closed => info.closed = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtForeignToplevelImageCaptureSourceManagerV1, ()> for CaptureState {
    fn event(
        _: &mut Self,
        _: &ExtForeignToplevelImageCaptureSourceManagerV1,
        _: <ExtForeignToplevelImageCaptureSourceManagerV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<ExtImageCopyCaptureManagerV1, ()> for CaptureState {
    fn event(
        _: &mut Self,
        _: &ExtImageCopyCaptureManagerV1,
        _: <ExtImageCopyCaptureManagerV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for CaptureState {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: SessionEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            SessionEvent::BufferSize { width, height } => {
                state.session_size = Some((width, height));
            }
            SessionEvent::ShmFormat {
                format: WEnum::Value(format),
            } => {
                state.session_formats.push(format);
            }
            SessionEvent::Done => state.session_done = true,
            SessionEvent::Stopped => state.session_stopped = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ()> for CaptureState {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureFrameV1,
        event: FrameEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            FrameEvent::Transform { transform } => {
                state.transform_normal =
                    matches!(transform, WEnum::Value(wl_output::Transform::Normal));
            }
            FrameEvent::Damage {
                x,
                y,
                width,
                height,
            } => state.damages.push((x, y, width, height)),
            FrameEvent::PresentationTime {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
            } => {
                let seconds = (u128::from(tv_sec_hi) << 32) | u128::from(tv_sec_lo);
                state.presentation_time_ns = seconds * 1_000_000_000 + u128::from(tv_nsec);
            }
            FrameEvent::Ready => state.frame_ready = true,
            FrameEvent::Failed { reason } => {
                state.frame_failure = Some(match reason {
                    WEnum::Value(FailureReason::BufferConstraints) => "buffer constraints".into(),
                    WEnum::Value(FailureReason::Stopped) => "session stopped".into(),
                    _ => format!("{reason:?}"),
                });
            }
            _ => {}
        }
    }
}

fn socket_connection(socket: &Path) -> Result<Connection, String> {
    if !socket.is_absolute() {
        return Err("Wayland socket must be an explicit absolute path".into());
    }
    let stream = UnixStream::connect(socket).map_err(|e| format!("Wayland connect: {e}"))?;
    Connection::from_socket(stream).map_err(|e| format!("Wayland connection: {e}"))
}

/// Capture one toplevel using only its ext identifier.
pub fn capture_toplevel(socket: &Path, identifier: &str) -> Result<CapturedImage, String> {
    let conn = socket_connection(socket)?;
    let (globals, mut queue) =
        registry_queue_init::<CaptureState>(&conn).map_err(|e| format!("Wayland globals: {e}"))?;
    let qh = queue.handle();
    let list: ExtForeignToplevelListV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|e| format!("bind ext_foreign_toplevel_list_v1: {e}"))?;
    let source_manager: ExtForeignToplevelImageCaptureSourceManagerV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|e| format!("bind ext_foreign_toplevel_image_capture_source_manager_v1: {e}"))?;
    let capture_manager: ExtImageCopyCaptureManagerV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|e| format!("bind ext_image_copy_capture_manager_v1: {e}"))?;
    let shm: wl_shm::WlShm = globals
        .bind(&qh, 1..=1, ())
        .map_err(|e| format!("bind wl_shm: {e}"))?;
    let mut state = CaptureState::default();
    queue
        .roundtrip(&mut state)
        .map_err(|e| format!("toplevel roundtrip: {e}"))?;
    let matching: Vec<_> = state
        .toplevels
        .values()
        .filter(|entry| entry.identifier == identifier && !entry.closed && entry.done)
        .collect();
    let chosen = match matching.as_slice() {
        [one] => one.handle.clone(),
        [] => return Err(format!("no live ext toplevel for {identifier}")),
        _ => return Err(format!("duplicate ext toplevel identifier {identifier}")),
    };
    let chosen_info = state
        .toplevels
        .values()
        .find(|entry| entry.handle.id() == chosen.id())
        .expect("chosen toplevel remains in the state")
        .cloned_fields();
    let source = source_manager.create_source(&chosen, &qh, ());
    let session = capture_manager.create_session(&source, Options::empty(), &qh, ());
    queue
        .roundtrip(&mut state)
        .map_err(|e| format!("session constraints: {e}"))?;
    if state.session_stopped {
        return Err("capture session stopped before constraints".into());
    }
    if !state.session_done {
        return Err("capture session sent no done".into());
    }
    let (width, height) = state
        .session_size
        .ok_or("capture session sent no buffer_size")?;
    let (width, height) = (
        i32::try_from(width).map_err(|_| "capture width exceeds i32")?,
        i32::try_from(height).map_err(|_| "capture height exceeds i32")?,
    );
    if width <= 0 || height <= 0 {
        return Err(format!("invalid capture size {width}x{height}"));
    }
    let format = state
        .session_formats
        .iter()
        .copied()
        .find(|format| matches!(format, wl_shm::Format::Argb8888 | wl_shm::Format::Xrgb8888))
        .ok_or_else(|| format!("no ARGB/XRGB shm format in {:?}", state.session_formats))?;
    let stride = width
        .checked_mul(4)
        .ok_or_else(|| "capture stride overflow".to_string())?;
    let len = stride
        .checked_mul(height)
        .ok_or_else(|| "capture buffer overflow".to_string())?;
    // SAFETY: name is a static NUL-terminated string and flags are plain constants.
    let raw_fd = unsafe { libc::memfd_create(c"umbriel-capture".as_ptr(), libc::MFD_CLOEXEC) };
    if raw_fd < 0 {
        return Err(format!(
            "capture memfd: {}",
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: raw_fd is fresh and becomes owned by File.
    let file = unsafe { File::from_raw_fd(raw_fd) };
    file.set_len(len as u64)
        .map_err(|e| format!("capture buffer size: {e}"))?;
    // SAFETY: map exactly len bytes for the duration of this function.
    let mapped = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len as usize,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            file.as_raw_fd(),
            0,
        )
    };
    if mapped == libc::MAP_FAILED {
        return Err(format!("capture mmap: {}", std::io::Error::last_os_error()));
    }
    let result = (|| -> Result<CapturedImage, String> {
        let pool = shm.create_pool(file.as_fd(), len, &qh, ());
        let buffer = pool.create_buffer(0, width, height, stride, format, &qh, ());
        let frame = session.create_frame(&qh, ());
        frame.attach_buffer(&buffer);
        frame.damage_buffer(0, 0, width, height);
        frame.capture();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !state.frame_ready && state.frame_failure.is_none() {
            if Instant::now() >= deadline {
                return Err("capture frame timed out".into());
            }
            queue
                .roundtrip(&mut state)
                .map_err(|e| format!("capture frame: {e}"))?;
        }
        if let Some(reason) = &state.frame_failure {
            return Err(format!("capture frame failed: {reason}"));
        }
        if !state.transform_normal {
            return Err("capture returned an untested non-normal transform".into());
        }
        let mut pixels = vec![0_u8; (width as usize) * (height as usize) * 4];
        // SAFETY: the mapping is readable for exactly width*height*4 bytes.
        let raw = unsafe {
            std::slice::from_raw_parts(mapped.cast::<u8>(), (width * height * 4) as usize)
        };
        for y in 0..height as usize {
            for x in 0..width as usize {
                let source = y * stride as usize + x * 4;
                let target = (y * width as usize + x) * 4;
                pixels[target] = raw[source + 2];
                pixels[target + 1] = raw[source + 1];
                pixels[target + 2] = raw[source];
                pixels[target + 3] = if format == wl_shm::Format::Argb8888 {
                    raw[source + 3]
                } else {
                    255
                };
            }
        }
        frame.destroy();
        buffer.destroy();
        pool.destroy();
        Ok(CapturedImage {
            width: width as u32,
            height: height as u32,
            pixels,
            identifier: chosen_info.identifier,
            title: chosen_info.title,
            app_id: chosen_info.app_id,
            presentation_time_ns: state.presentation_time_ns,
        })
    })();
    // SAFETY: the mapping was created above and is no longer used.
    unsafe {
        libc::munmap(mapped, len as usize);
    }
    session.destroy();
    source.destroy();
    capture_manager.destroy();
    source_manager.destroy();
    list.stop();
    let _ = queue.roundtrip(&mut state);
    list.destroy();
    result
}

// Small helpers keep the borrowed state free of exposing implementation types.
impl ToplevelInfo {
    fn cloned_fields(&self) -> ToplevelInfo {
        ToplevelInfo {
            handle: self.handle.clone(),
            identifier: self.identifier.clone(),
            title: self.title.clone(),
            app_id: self.app_id.clone(),
            done: self.done,
            closed: self.closed,
        }
    }
}
