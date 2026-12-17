//! Test-only in-process prototype of the DSH policy boundary around
//! Umbriel-specific metadata. It is not linked into the driver. Consent is
//! modelled as explicit test decisions so the real Host approval UI is not
//! touched; this can prove enforcement order and effects, not the UI flow.
use super::umbriel_ipc::{capture_toplevel, ipc_outputs, ipc_windows, CapturedImage, IpcWindow};
use dsh_cua_linux_driver::seat::Seat;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

pub const TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Geometry {
    fn from_window(window: &IpcWindow) -> Result<Self, AdapterError> {
        Ok(Self {
            x: window.x,
            y: window.y,
            width: u32::try_from(window.width)
                .ok()
                .filter(|w| *w > 0)
                .ok_or(AdapterError::InvalidGeometry)?,
            height: u32::try_from(window.height)
                .ok()
                .filter(|h| *h > 0)
                .ok_or(AdapterError::InvalidGeometry)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemInputApproval {
    /// No approval for this individual operation.
    Denied,
    /// The user approved exactly this one operation. It is intentionally not
    /// stored in the adapter and cannot authorize a later call.
    ApprovedOnce,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdapterError {
    InvalidGrant,
    GrantIdentityChanged,
    TargetNotOwned,
    InvalidGeometry,
    CaptureUnsupported,
    InputNotApproved,
    CoordinatesStale,
    OutsideTarget,
    UnsupportedLayout,
    InputFailed,
}

#[derive(Clone, Debug)]
pub struct CaptureProof {
    grant_id: u64,
    pid: u32,
    identifier: String,
    pub geometry: Geometry,
    pub image: CapturedImage,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dispatch {
    pub absolute_x: i32,
    pub absolute_y: i32,
    pub local_x: u32,
    pub local_y: u32,
    pub button: u32,
}

struct Grant {
    pid: u32,
    start_time_ticks: u64,
}

/// Explicit constructor inputs only: a private Wayland socket and its sibling
/// IPC socket. No ambient display, runtime directory, or consent is consulted.
pub struct Adapter {
    socket: PathBuf,
    ipc: PathBuf,
    layout: (u32, u32),
    grants: HashMap<u64, Grant>,
    next_grant: u64,
    seat_connections: u32,
}

impl Adapter {
    pub fn new(socket: &Path, ipc: &Path) -> Result<Self, AdapterError> {
        if !socket.is_absolute() || !ipc.is_absolute() {
            return Err(AdapterError::UnsupportedLayout);
        }
        let outputs = ipc_outputs(ipc, TIMEOUT).map_err(|_| AdapterError::CaptureUnsupported)?;
        if outputs.len() != 1 || outputs[0].x != 0 || outputs[0].y != 0 {
            return Err(AdapterError::UnsupportedLayout);
        }
        let width = u32::try_from(outputs[0].width).map_err(|_| AdapterError::UnsupportedLayout)?;
        let height =
            u32::try_from(outputs[0].height).map_err(|_| AdapterError::UnsupportedLayout)?;
        if width == 0 || height == 0 {
            return Err(AdapterError::UnsupportedLayout);
        }
        Ok(Self {
            socket: socket.to_path_buf(),
            ipc: ipc.to_path_buf(),
            layout: (width, height),
            grants: HashMap::new(),
            next_grant: 1,
            seat_connections: 0,
        })
    }

    /// A direct test decision models the DSH app-selection grant. The App is
    /// pinned to the observed process start time, not only a reusable PID.
    pub fn grant(&mut self, pid: u32) -> Result<u64, AdapterError> {
        let start_time_ticks =
            process_start_time(pid).map_err(|_| AdapterError::GrantIdentityChanged)?;
        let id = self.next_grant;
        self.next_grant = self
            .next_grant
            .checked_add(1)
            .ok_or(AdapterError::InputFailed)?;
        self.grants.insert(
            id,
            Grant {
                pid,
                start_time_ticks,
            },
        );
        Ok(id)
    }

    /// Revocation is checked before capture, validation or input connection.
    /// Each input connection is already one-shot and dropped after its click.
    pub fn revoke(&mut self, grant_id: u64) -> bool {
        self.grants.remove(&grant_id).is_some()
    }

    fn check_grant(&self, grant_id: u64) -> Result<&Grant, AdapterError> {
        let grant = self
            .grants
            .get(&grant_id)
            .ok_or(AdapterError::InvalidGrant)?;
        let current =
            process_start_time(grant.pid).map_err(|_| AdapterError::GrantIdentityChanged)?;
        if current != grant.start_time_ticks {
            return Err(AdapterError::GrantIdentityChanged);
        }
        Ok(grant)
    }

    fn live_window(
        &self,
        grant_id: u64,
        identifier: &str,
    ) -> Result<(Grant, IpcWindow), AdapterError> {
        let grant = self.check_grant(grant_id)?;
        let owned = Grant {
            pid: grant.pid,
            start_time_ticks: grant.start_time_ticks,
        };
        let windows =
            ipc_windows(&self.ipc, TIMEOUT).map_err(|_| AdapterError::CaptureUnsupported)?;
        let mut matching = windows
            .into_iter()
            .filter(|window| window.identifier == identifier);
        let window = matching.next().ok_or(AdapterError::CoordinatesStale)?;
        if matching.next().is_some() || window.pid != Some(owned.pid) {
            return Err(AdapterError::TargetNotOwned);
        }
        if window.title.is_empty()
            || window.app_id.is_empty()
            || Geometry::from_window(&window).is_err()
        {
            return Err(AdapterError::InvalidGeometry);
        }
        Ok((owned, window))
    }

    /// Capture one window only when a live app grant owns the IPC-reported PID
    /// and the ext handle belongs to that same IPC window. Capture runs after
    /// all identity checks; the returned pixels must match the reported size.
    pub fn capture(
        &mut self,
        grant_id: u64,
        identifier: &str,
    ) -> Result<CaptureProof, AdapterError> {
        let (grant, window) = self.live_window(grant_id, identifier)?;
        let geometry = Geometry::from_window(&window)?;
        let image = capture_toplevel(&self.socket, identifier)
            .map_err(|_| AdapterError::CaptureUnsupported)?;
        if image.width != geometry.width
            || image.height != geometry.height
            || image.identifier != window.identifier
            || image.title != window.title
            || image.app_id != window.app_id
        {
            return Err(AdapterError::CoordinatesStale);
        }
        Ok(CaptureProof {
            grant_id,
            pid: grant.pid,
            identifier: identifier.to_owned(),
            geometry,
            image,
        })
    }

    pub fn seat_connections(&self) -> u32 {
        self.seat_connections
    }

    /// Deliver exactly one left button click. The operation authorization is a
    /// per-call value, not stored state. Identity, geometry and bounds are
    /// checked against a fresh IPC snapshot before a short-lived virtual
    /// device can even be connected. Denial and revocation produce no motion.
    /// The check and dispatch are separate calls, not an atomic compositor
    /// transaction; a concurrent move after the check remains untested.
    pub fn click(
        &mut self,
        proof: &CaptureProof,
        local_x: u32,
        local_y: u32,
        approval: SystemInputApproval,
    ) -> Result<Dispatch, AdapterError> {
        let (grant, window) = self.live_window(proof.grant_id, &proof.identifier)?;
        if grant.pid != proof.pid {
            return Err(AdapterError::GrantIdentityChanged);
        }
        if Geometry::from_window(&window)? != proof.geometry {
            return Err(AdapterError::CoordinatesStale);
        }
        if local_x >= proof.geometry.width || local_y >= proof.geometry.height {
            return Err(AdapterError::OutsideTarget);
        }
        if approval != SystemInputApproval::ApprovedOnce {
            return Err(AdapterError::InputNotApproved);
        }
        let absolute_x = proof
            .geometry
            .x
            .checked_add(i32::try_from(local_x).map_err(|_| AdapterError::OutsideTarget)?)
            .ok_or(AdapterError::OutsideTarget)?;
        let absolute_y = proof
            .geometry
            .y
            .checked_add(i32::try_from(local_y).map_err(|_| AdapterError::OutsideTarget)?)
            .ok_or(AdapterError::OutsideTarget)?;
        if absolute_x < 0
            || absolute_y < 0
            || u32::try_from(absolute_x).map_or(true, |x| x >= self.layout.0)
            || u32::try_from(absolute_y).map_or(true, |y| y >= self.layout.1)
        {
            return Err(AdapterError::OutsideTarget);
        }
        // Connect for one approved operation only. Dropping Seat releases any
        // held buttons and destroys both virtual devices; no ambient input
        // connection or persistent approval survives this call.
        let mut seat =
            Seat::connect(&self.socket, &|| Ok(())).map_err(|_| AdapterError::InputFailed)?;
        self.seat_connections += 1;
        seat.motion(
            absolute_x as u32,
            absolute_y as u32,
            self.layout.0,
            self.layout.1,
        )
        .map_err(|_| AdapterError::InputFailed)?;
        const LEFT: u32 = 272;
        std::thread::sleep(Duration::from_millis(50));
        seat.button(LEFT, true)
            .map_err(|_| AdapterError::InputFailed)?;
        std::thread::sleep(Duration::from_millis(50));
        let released = seat.button(LEFT, false);
        released.map_err(|_| AdapterError::InputFailed)?;
        Ok(Dispatch {
            absolute_x,
            absolute_y,
            local_x,
            local_y,
            button: LEFT,
        })
    }
}

fn process_start_time(pid: u32) -> Result<u64, std::io::Error> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat"))?;
    let after_name = stat
        .rfind(')')
        .and_then(|end| stat.get(end + 1..))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "stat comm"))?;
    // Fields after comm begin with field 3 (state). Field 22 is starttime,
    // consequently index 19 in the remaining whitespace-separated fields.
    after_name
        .split_whitespace()
        .nth(19)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "stat starttime"))?
        .parse::<u64>()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}
