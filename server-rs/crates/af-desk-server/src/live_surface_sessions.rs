use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use af_protocol::live_surface::{
    ControlAcquire, ControlEpochEvent, ControlInput, ControlRelease, CreateLiveSurfaceRequest,
    ErrorEvent, FrameAck, FramePacer, LIVE_SURFACE_DEFAULT_TICKET_TTL_SECS,
    LIVE_SURFACE_ERROR_CONTROL_NOT_HELD, LIVE_SURFACE_ERROR_DEVICE_LOCKED,
    LIVE_SURFACE_ERROR_FORBIDDEN, LIVE_SURFACE_ERROR_INVALID_INPUT,
    LIVE_SURFACE_ERROR_SENSITIVE_SCREEN, LIVE_SURFACE_ERROR_STALE_CONTROL_EPOCH,
    LIVE_SURFACE_ERROR_TICKET_INVALID, LIVE_SURFACE_ERROR_VIEWER_LIMIT,
    LIVE_SURFACE_FRAME_HEADER_LEN, LIVE_SURFACE_FRAME_VERSION, LIVE_SURFACE_IDLE_CAPTURE_STOP_MS,
    LIVE_SURFACE_MAX_FRAME_BYTES, LIVE_SURFACE_MAX_IN_FLIGHT_FRAMES_PER_VIEWER,
    LIVE_SURFACE_TICKET_SCOPE, LIVE_SURFACE_WS_PATH, LiveSurfaceActionCapabilities,
    LiveSurfaceControlOwnerKind, LiveSurfaceFrameHeader, LiveSurfaceGeometry,
    LiveSurfaceGeometryEvent, LiveSurfaceInputAckEvent, LiveSurfaceInputAction, LiveSurfaceKey,
    LiveSurfaceKind, LiveSurfaceListResponse, LiveSurfacePauseReason, LiveSurfaceReadyEvent,
    LiveSurfaceServerMessage, LiveSurfaceState, LiveSurfaceSummary, LiveSurfaceTicketResponse,
    LiveSurfaceViewerMode, SurfaceStateEvent,
};
use chrono::{SecondsFormat, Utc};
use http::StatusCode;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::sync::{broadcast, watch};
use uuid::Uuid;

pub const LIVE_SURFACE_READONLY_FORBIDDEN_MESSAGE: &str =
    "Read-only mobile sessions cannot control live surfaces.";
pub const LIVE_SURFACE_ERROR_IN_USE: &str = "in_use";
pub const LIVE_SURFACE_ERROR_PORT_IN_USE: &str = "port_in_use";
pub const LIVE_SURFACE_ERROR_PROFILE_IN_USE: &str = "profile_dir_in_use";
pub const LIVE_SURFACE_IN_USE_MESSAGE: &str =
    "Target device is already in use by another session (사용 중).";
pub const LIVE_SURFACE_PORT_IN_USE_MESSAGE: &str =
    "Requested port is already in use by another live surface.";
pub const LIVE_SURFACE_PROFILE_IN_USE_MESSAGE: &str =
    "Requested profile directory is already in use by another live surface.";
pub const LIVE_SURFACE_TICKET_PREFIX: &str = "lst_";
pub const LIVE_SURFACE_DEFAULT_IDLE_STOP: Duration =
    Duration::from_millis(LIVE_SURFACE_IDLE_CAPTURE_STOP_MS);
pub const LIVE_SURFACE_DEFAULT_TICKET_TTL: Duration =
    Duration::from_secs(LIVE_SURFACE_DEFAULT_TICKET_TTL_SECS);
pub const LIVE_SURFACE_MAX_SURFACES_PER_SESSION: usize = 16;
pub const LIVE_SURFACE_MAX_SURFACES_TOTAL: usize = 128;
const CONTROL_BROADCAST_CAPACITY: usize = 64;
const MAX_STORED_TICKETS: usize = 2048;
const MAX_PORT_ALLOC_ATTEMPTS: usize = 16;
const PROCESS_TERM_WAIT: Duration = Duration::from_millis(200);
const PROCESS_KILL_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceClaimKey {
    pub kind: LiveSurfaceKind,
    pub target_id: String,
}

impl PartialOrd for DeviceClaimKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for DeviceClaimKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.kind.as_str(), &self.target_id).cmp(&(other.kind.as_str(), &other.target_id))
    }
}

impl DeviceClaimKey {
    pub fn new(kind: LiveSurfaceKind, raw_target_id: &str) -> Option<Self> {
        if kind == LiveSurfaceKind::Unknown {
            return None;
        }
        let trimmed = raw_target_id.trim();
        if trimmed.is_empty() {
            return None;
        }
        Some(Self {
            kind,
            target_id: trimmed.to_ascii_lowercase(),
        })
    }

    pub fn from_request(req: &CreateLiveSurfaceRequest) -> Option<Self> {
        let raw = req.target_id.as_deref()?;
        Self::new(req.kind, raw)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnedChildProcess {
    pub pid: u32,
    pub is_process_group_leader: bool,
}

#[derive(Debug, Clone, Default)]
struct SlotResources {
    device_key: Option<DeviceClaimKey>,
    profile_dir: Option<PathBuf>,
    profile_dir_owned: bool,
    allocated_port: Option<u16>,
    owned_processes: Vec<OwnedChildProcess>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveSurfaceIsolationSnapshot {
    pub profile_dir: Option<PathBuf>,
    pub allocated_port: Option<u16>,
    pub device_target: Option<String>,
    pub owned_pids: Vec<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LiveSurfaceCleanupReport {
    pub closed_surfaces: usize,
    pub revoked_tickets: usize,
    pub released_devices: usize,
    pub released_ports: usize,
    pub removed_profiles: usize,
    pub terminated_pids: Vec<u32>,
}

#[derive(Default)]
struct IsolationRegistry {
    device_claims: BTreeMap<DeviceClaimKey, String>,
    port_claims: BTreeMap<u16, String>,
    profile_dir_claims: BTreeMap<PathBuf, String>,
}

impl IsolationRegistry {
    fn release_for_surface(
        &mut self,
        surface_id: &str,
        resources: &SlotResources,
    ) -> (usize, usize) {
        let mut released_devices = 0usize;
        let mut released_ports = 0usize;
        if let Some(ref key) = resources.device_key
            && self.device_claims.get(key).map(String::as_str) == Some(surface_id)
        {
            self.device_claims.remove(key);
            released_devices = 1;
        }
        if let Some(port) = resources.allocated_port
            && self.port_claims.get(&port).map(String::as_str) == Some(surface_id)
        {
            self.port_claims.remove(&port);
            released_ports = 1;
        }
        if let Some(ref dir) = resources.profile_dir
            && self.profile_dir_claims.get(dir).map(String::as_str) == Some(surface_id)
        {
            self.profile_dir_claims.remove(dir);
        }
        (released_devices, released_ports)
    }
}

pub type LiveSurfaceResult<T> = Result<T, LiveSurfaceError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveSurfaceError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

impl LiveSurfaceError {
    pub fn bad_request(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code,
            message: message.into(),
        }
    }

    pub fn unauthorized(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            code,
            message: message.into(),
        }
    }

    pub fn forbidden(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            code,
            message: message.into(),
        }
    }

    pub fn not_found(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code,
            message: message.into(),
        }
    }

    pub fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code,
            message: message.into(),
        }
    }

    pub fn too_many_requests(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::TOO_MANY_REQUESTS,
            code,
            message: message.into(),
        }
    }

    pub fn service_unavailable(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TicketBinding {
    Local,
    TailscaleServe { bound_host: String },
    SshAttach { bound_origin: String },
}

#[derive(Clone, PartialEq, Eq)]
pub struct VerifiedLiveSurfaceTicket {
    pub surface_id: String,
    pub session_id: String,
    pub actor: String,
    pub can_control: bool,
    pub mobile_session_id: Option<String>,
    pub mobile_bound_host: Option<String>,
    pub binding: TicketBinding,
    pub expires_at: Instant,
    pub ttl_secs: u64,
}

impl fmt::Debug for VerifiedLiveSurfaceTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifiedLiveSurfaceTicket")
            .field("surface_id", &self.surface_id)
            .field("session_id", &self.session_id)
            .field("actor", &self.actor)
            .field("can_control", &self.can_control)
            .field("mobile_session_id", &self.mobile_session_id)
            .field("mobile_bound_host", &self.mobile_bound_host)
            .field("binding", &self.binding)
            .field("ttl_secs", &self.ttl_secs)
            .finish()
    }
}

struct StoredTicket {
    digest: [u8; 32],
    verified: VerifiedLiveSurfaceTicket,
}

#[derive(Debug, Clone)]
pub struct LiveSurfaceFramePacket {
    pub header: LiveSurfaceFrameHeader,
    pub payload: Arc<[u8]>,
}

#[derive(Debug, Clone)]
pub enum LiveSurfaceBroadcast {
    Event(LiveSurfaceServerMessage),
    ViewerReplaced {
        viewer_id: String,
        surface_id: String,
        reason: String,
    },
    SessionRevoked {
        viewer_id: String,
        reason_code: String,
        message: String,
    },
    Shutdown {
        surface_id: String,
        generation: u64,
        reason_code: String,
        message: String,
    },
}

pub enum ResyncSnapshot {
    Closed {
        surface_id: String,
        generation: u64,
        reason_code: String,
        message: String,
    },
    Evicted {
        reason: String,
        control_epoch: u64,
    },
    Active {
        state: SurfaceStateEvent,
        control: ControlEpochEvent,
        server_forced_pause: bool,
    },
}

pub type InputSinkFuture<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), (String, String)>> + Send + 'a>>;

pub trait LiveSurfaceInputSink: Send + Sync {
    fn dispatch_input<'a>(
        &'a self,
        surface_id: &'a str,
        kind: LiveSurfaceKind,
        action: &'a LiveSurfaceInputAction,
    ) -> InputSinkFuture<'a>;
}

pub struct LiveSurfaceViewer {
    pub viewer_id: String,
    pub actor: String,
    pub can_control: bool,
    pub viewer_mode: LiveSurfaceViewerMode,
    pub max_fps: u8,
    pub quality: u8,
    pub scale: f64,
    pub paused: bool,
    pub server_forced_pause: bool,
    pacer: FramePacer,
    pending_frame: Option<(LiveSurfaceFrameHeader, Arc<[u8]>)>,
}

impl LiveSurfaceViewer {
    fn new(
        viewer_id: String,
        actor: String,
        can_control: bool,
        viewer_mode: LiveSurfaceViewerMode,
        max_fps: u8,
        server_forced_pause: bool,
    ) -> Self {
        Self {
            viewer_id,
            actor,
            can_control,
            viewer_mode,
            max_fps,
            quality: 80,
            scale: 1.0,
            paused: false,
            server_forced_pause,
            pacer: FramePacer::new(),
            pending_frame: None,
        }
    }

    pub fn on_frame(
        &mut self,
        header: LiveSurfaceFrameHeader,
        payload: Arc<[u8]>,
    ) -> Option<Vec<u8>> {
        if self.paused || self.server_forced_pause {
            return None;
        }
        let prev_gen = self.pacer.generation();
        if header.generation > prev_gen {
            self.pending_frame = None;
        }
        if self.pacer.on_frame(header.generation, header.frame_seq) {
            self.pending_frame = None;
            return encode_binary_frame(header, &payload).ok();
        }
        if header.generation >= self.pacer.generation() {
            self.pending_frame = Some((header, payload));
        }
        None
    }

    pub fn on_ack(&mut self, ack: &FrameAck) -> Option<Vec<u8>> {
        if self.paused || self.server_forced_pause {
            self.pending_frame = None;
            return None;
        }
        let next_seq = self.pacer.on_ack(ack.generation, ack.frame_seq)?;
        let (header, payload) = self.pending_frame.take()?;
        if header.generation == ack.generation && header.frame_seq == next_seq {
            return encode_binary_frame(header, &payload).ok();
        }
        None
    }

    pub fn reset_generation(&mut self, generation: u64) {
        self.pacer.reset_generation(generation);
        self.pending_frame = None;
    }

    pub fn apply_server_forced_pause(&mut self, generation: u64) {
        self.server_forced_pause = true;
        self.reset_generation(generation);
    }

    pub fn clear_server_forced_pause(&mut self, generation: u64) {
        if self.server_forced_pause {
            self.server_forced_pause = false;
            self.reset_generation(generation);
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn dropped_frames(&self) -> u32 {
        self.pacer.dropped_frames()
    }
}

pub fn is_server_forced_pause(reason: Option<LiveSurfacePauseReason>) -> bool {
    matches!(
        reason,
        Some(LiveSurfacePauseReason::SensitiveScreen | LiveSurfacePauseReason::DeviceLocked)
    )
}

pub fn encode_binary_frame(
    header: LiveSurfaceFrameHeader,
    payload: &[u8],
) -> Result<Vec<u8>, String> {
    if header.version != LIVE_SURFACE_FRAME_VERSION {
        return Err(format!("unsupported frame version: {}", header.version));
    }
    if payload.is_empty() {
        return Err("frame payload is empty".to_owned());
    }
    if payload.len() > LIVE_SURFACE_MAX_FRAME_BYTES {
        return Err("frame payload exceeds maximum allowed bytes".to_owned());
    }
    let encoded_header = header.encode()?;
    let mut frame = Vec::with_capacity(LIVE_SURFACE_FRAME_HEADER_LEN + payload.len());
    frame.extend_from_slice(&encoded_header);
    frame.extend_from_slice(payload);
    Ok(frame)
}

pub struct LiveSurfaceSlot {
    pub surface_id: String,
    pub session_id: String,
    pub kind: LiveSurfaceKind,
    pub target_id: Option<String>,
    pub display_name: String,
    pub subtitle: Option<String>,
    pub actions: LiveSurfaceActionCapabilities,
    pub viewer_mode: LiveSurfaceViewerMode,
    pub default_max_fps: u8,
    inner: RwLock<SurfaceInner>,
    idle_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    control_tx: broadcast::Sender<LiveSurfaceBroadcast>,
    frame_tx: watch::Sender<Option<LiveSurfaceFramePacket>>,
}

struct SurfaceInner {
    state: LiveSurfaceState,
    pause_reason: Option<LiveSurfacePauseReason>,
    generation: u64,
    control_epoch: u64,
    control_owner: LiveSurfaceControlOwnerKind,
    control_owner_viewer_id: Option<String>,
    control_owner_label: Option<String>,
    geometry: Option<LiveSurfaceGeometry>,
    last_frame_at: Option<String>,
    reason_code: Option<String>,
    message: Option<String>,
    viewers: BTreeMap<String, ViewerPresence>,
    mobile_single_owner_key: Option<String>,
    next_frame_seq: u64,
    idle_gen: u64,
    shutdown_flag: bool,
    resources: SlotResources,
}

#[derive(Clone)]
struct ViewerPresence {
    viewer_mode: LiveSurfaceViewerMode,
    paused: bool,
    mobile_lease_key: Option<String>,
}

fn read_lock<T>(lock: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|e| e.into_inner())
}

fn write_lock<T>(lock: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(|e| e.into_inner())
}

fn mutex_lock<T>(lock: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

impl LiveSurfaceSlot {
    fn new(surface_id: String, session_id: String, req: &CreateLiveSurfaceRequest) -> Self {
        let (display_name, subtitle, actions) = default_surface_metadata(req);
        let viewer_mode = req.viewer_mode.unwrap_or(LiveSurfaceViewerMode::Docked);
        let default_max_fps = req.max_fps.unwrap_or(15);
        let (control_tx, _) = broadcast::channel(CONTROL_BROADCAST_CAPACITY);
        let (frame_tx, _) = watch::channel(None);
        Self {
            surface_id,
            session_id,
            kind: req.kind,
            target_id: req.target_id.clone(),
            display_name,
            subtitle,
            actions,
            viewer_mode,
            default_max_fps,
            inner: RwLock::new(SurfaceInner {
                state: LiveSurfaceState::Live,
                pause_reason: None,
                generation: 1,
                control_epoch: 1,
                control_owner: LiveSurfaceControlOwnerKind::None,
                control_owner_viewer_id: None,
                control_owner_label: None,
                geometry: None,
                last_frame_at: None,
                reason_code: None,
                message: None,
                viewers: BTreeMap::new(),
                mobile_single_owner_key: None,
                next_frame_seq: 1,
                idle_gen: 0,
                shutdown_flag: false,
                resources: SlotResources::default(),
            }),
            idle_task: Mutex::new(None),
            control_tx,
            frame_tx,
        }
    }

    pub fn subscribe_control(&self) -> broadcast::Receiver<LiveSurfaceBroadcast> {
        self.control_tx.subscribe()
    }

    pub fn subscribe_frames(&self) -> watch::Receiver<Option<LiveSurfaceFramePacket>> {
        self.frame_tx.subscribe()
    }

    pub fn summary(&self, caller_can_control: bool) -> LiveSurfaceSummary {
        let inner = read_lock(&self.inner);
        LiveSurfaceSummary {
            surface_id: self.surface_id.clone(),
            session_id: self.session_id.clone(),
            kind: self.kind,
            state: inner.state,
            display_name: self.display_name.clone(),
            subtitle: self.subtitle.clone(),
            actions: self.actions,
            control_epoch: inner.control_epoch,
            control_owner: inner.control_owner,
            control_owner_label: inner.control_owner_label.clone(),
            can_control: caller_can_control && !inner.state.is_terminal(),
            geometry: inner.geometry,
            last_frame_at: inner.last_frame_at.clone(),
            active_viewers: count_active_viewers(&inner.viewers),
            generation: inner.generation,
            reason_code: inner.reason_code.clone(),
            message: inner.message.clone(),
        }
    }

    pub fn ready_event(&self, viewer_can_control: bool) -> LiveSurfaceReadyEvent {
        let inner = read_lock(&self.inner);
        LiveSurfaceReadyEvent {
            surface_id: self.surface_id.clone(),
            kind: self.kind,
            state: inner.state,
            generation: inner.generation,
            control_epoch: inner.control_epoch,
            control_owner: inner.control_owner,
            can_control: viewer_can_control && !inner.state.is_terminal(),
            actions: self.actions,
            max_in_flight_frames: LIVE_SURFACE_MAX_IN_FLIGHT_FRAMES_PER_VIEWER,
            geometry: inner.geometry,
        }
    }

    pub fn resync_snapshot(&self, viewer_id: &str, viewer_can_control: bool) -> ResyncSnapshot {
        let inner = read_lock(&self.inner);
        if inner.shutdown_flag || inner.state.is_terminal() {
            return ResyncSnapshot::Closed {
                surface_id: self.surface_id.clone(),
                generation: inner.generation,
                reason_code: inner
                    .reason_code
                    .clone()
                    .unwrap_or_else(|| "surface_closed".to_owned()),
                message: inner
                    .message
                    .clone()
                    .unwrap_or_else(|| "Live surface closed.".to_owned()),
            };
        }
        if !inner.viewers.contains_key(viewer_id) {
            return ResyncSnapshot::Evicted {
                reason: "Replaced by a newer mobile live surface.".to_owned(),
                control_epoch: inner.control_epoch,
            };
        }
        let server_forced_pause =
            inner.state == LiveSurfaceState::Paused && is_server_forced_pause(inner.pause_reason);
        ResyncSnapshot::Active {
            state: SurfaceStateEvent {
                surface_id: self.surface_id.clone(),
                state: inner.state,
                generation: inner.generation,
                last_frame_at: inner.last_frame_at.clone(),
                pause_reason: inner.pause_reason,
                reason_code: inner.reason_code.clone(),
                message: inner.message.clone(),
            },
            control: ControlEpochEvent {
                surface_id: self.surface_id.clone(),
                control_epoch: inner.control_epoch,
                control_owner: inner.control_owner,
                control_owner_label: inner.control_owner_label.clone(),
                can_control: viewer_can_control && !inner.state.is_terminal(),
                previous_epoch: None,
                reason_code: None,
            },
            server_forced_pause,
        }
    }

    pub fn current_generation(&self) -> u64 {
        read_lock(&self.inner).generation
    }

    pub fn current_control_epoch(&self) -> u64 {
        read_lock(&self.inner).control_epoch
    }

    pub fn current_state(&self) -> LiveSurfaceState {
        read_lock(&self.inner).state
    }

    pub fn cancel_idle_timer(&self) {
        {
            let mut inner = write_lock(&self.inner);
            inner.idle_gen = inner.idle_gen.wrapping_add(1);
        }
        if let Some(handle) = mutex_lock(&self.idle_task).take() {
            handle.abort();
        }
    }

    fn set_idle_task(&self, handle: tokio::task::JoinHandle<()>) {
        if let Some(prev) = mutex_lock(&self.idle_task).replace(handle) {
            prev.abort();
        }
    }

    pub fn transition_state(
        &self,
        next: LiveSurfaceState,
        pause_reason: Option<LiveSurfacePauseReason>,
        reason_code: Option<String>,
        message: Option<String>,
        bump_generation: bool,
    ) -> LiveSurfaceResult<SurfaceStateEvent> {
        let event = {
            let mut inner = write_lock(&self.inner);
            if inner.state != next && !inner.state.can_transition_to(next) {
                return Err(LiveSurfaceError::conflict(
                    "invalid_state_transition",
                    format!("Cannot transition from {} to {}", inner.state, next),
                ));
            }
            inner.state = next;
            if next == LiveSurfaceState::Paused {
                inner.pause_reason = pause_reason;
                self.frame_tx.send_replace(None);
            } else {
                inner.pause_reason = None;
            }
            if bump_generation {
                inner.generation = inner.generation.saturating_add(1);
                inner.next_frame_seq = 1;
            }
            inner.reason_code = reason_code.clone();
            inner.message = message.clone();
            if next.is_terminal() {
                inner.control_owner = LiveSurfaceControlOwnerKind::None;
                inner.control_owner_viewer_id = None;
                inner.control_owner_label = None;
                inner.control_epoch = inner.control_epoch.saturating_add(1);
                self.frame_tx.send_replace(None);
            }
            SurfaceStateEvent {
                surface_id: self.surface_id.clone(),
                state: inner.state,
                generation: inner.generation,
                last_frame_at: inner.last_frame_at.clone(),
                pause_reason: inner.pause_reason,
                reason_code,
                message,
            }
        };
        let _ = self.control_tx.send(LiveSurfaceBroadcast::Event(
            LiveSurfaceServerMessage::State(event.clone()),
        ));
        Ok(event)
    }

    pub fn publish_frame(
        &self,
        mut header: LiveSurfaceFrameHeader,
        payload: Vec<u8>,
    ) -> LiveSurfaceResult<LiveSurfaceFrameHeader> {
        if payload.is_empty() || payload.len() > LIVE_SURFACE_MAX_FRAME_BYTES {
            return Err(LiveSurfaceError::bad_request(
                LIVE_SURFACE_ERROR_INVALID_INPUT,
                "Invalid frame payload size",
            ));
        }
        let geom_event = {
            let mut inner = write_lock(&self.inner);
            if inner.state.is_terminal() || inner.shutdown_flag {
                return Err(LiveSurfaceError::conflict(
                    "live_surface_closed",
                    "Live surface is closed",
                ));
            }
            if inner.state == LiveSurfaceState::Paused {
                return Err(LiveSurfaceError::conflict(
                    "live_surface_paused",
                    "Live surface is paused",
                ));
            }
            if header.generation == 0 {
                header.generation = inner.generation;
            }
            if header.generation < inner.generation {
                return Err(LiveSurfaceError::conflict(
                    "stale_generation",
                    "Frame generation is older than active surface generation",
                ));
            }
            if header.generation > inner.generation {
                inner.generation = header.generation;
                inner.next_frame_seq = 1;
            }
            if header.frame_seq == 0 {
                header.frame_seq = inner.next_frame_seq;
                inner.next_frame_seq = inner.next_frame_seq.saturating_add(1);
            } else if header.frame_seq >= inner.next_frame_seq {
                inner.next_frame_seq = header.frame_seq.saturating_add(1);
            }
            header.validate().map_err(|msg| {
                LiveSurfaceError::bad_request(LIVE_SURFACE_ERROR_INVALID_INPUT, msg)
            })?;
            let new_geom = LiveSurfaceGeometry {
                width: u32::from(header.width),
                height: u32::from(header.height),
                rotation_deg: header.rotation_deg,
            };
            let ev = if inner.geometry != Some(new_geom) {
                inner.geometry = Some(new_geom);
                Some(LiveSurfaceServerMessage::Geometry(
                    LiveSurfaceGeometryEvent {
                        surface_id: self.surface_id.clone(),
                        generation: header.generation,
                        geometry: new_geom,
                    },
                ))
            } else {
                None
            };
            inner.last_frame_at = Some(now_iso());
            if inner.state == LiveSurfaceState::Starting
                || inner.state == LiveSurfaceState::Reconnecting
            {
                inner.state = LiveSurfaceState::Live;
                inner.pause_reason = None;
                inner.reason_code = None;
                inner.message = None;
            }
            let shared: Arc<[u8]> = Arc::from(payload);
            self.frame_tx.send_replace(Some(LiveSurfaceFramePacket {
                header,
                payload: shared,
            }));
            ev
        };
        if let Some(ev) = geom_event {
            let _ = self.control_tx.send(LiveSurfaceBroadcast::Event(ev));
        }
        Ok(header)
    }

    pub fn claim_control(
        &self,
        viewer_id: &str,
        viewer_can_control: bool,
        req: &ControlAcquire,
    ) -> Result<ControlEpochEvent, ErrorEvent> {
        let event = {
            let mut inner = write_lock(&self.inner);
            if !viewer_can_control {
                return Err(ErrorEvent {
                    code: LIVE_SURFACE_ERROR_FORBIDDEN.to_owned(),
                    message: LIVE_SURFACE_READONLY_FORBIDDEN_MESSAGE.to_owned(),
                    retryable: Some(false),
                    control_epoch: Some(inner.control_epoch),
                    input_id: None,
                });
            }
            if inner.state.is_terminal() {
                return Err(ErrorEvent {
                    code: LIVE_SURFACE_ERROR_INVALID_INPUT.to_owned(),
                    message: "Live surface is closed.".to_owned(),
                    retryable: Some(false),
                    control_epoch: Some(inner.control_epoch),
                    input_id: None,
                });
            }
            match req.expected_epoch {
                Some(expected) if expected != inner.control_epoch => {
                    return Err(ErrorEvent {
                        code: LIVE_SURFACE_ERROR_STALE_CONTROL_EPOCH.to_owned(),
                        message: "Control epoch does not match active lease.".to_owned(),
                        retryable: Some(false),
                        control_epoch: Some(inner.control_epoch),
                        input_id: None,
                    });
                }
                None if inner.control_owner == LiveSurfaceControlOwnerKind::User
                    && inner.control_owner_viewer_id.as_deref() != Some(viewer_id) =>
                {
                    return Err(ErrorEvent {
                        code: LIVE_SURFACE_ERROR_STALE_CONTROL_EPOCH.to_owned(),
                        message:
                            "Control lease is held by another viewer; expectedEpoch is required."
                                .to_owned(),
                        retryable: Some(false),
                        control_epoch: Some(inner.control_epoch),
                        input_id: None,
                    });
                }
                _ => {}
            }
            let previous = inner.control_epoch;
            inner.control_epoch = inner.control_epoch.saturating_add(1);
            inner.control_owner = LiveSurfaceControlOwnerKind::User;
            inner.control_owner_viewer_id = Some(viewer_id.to_owned());
            inner.control_owner_label = Some("You".to_owned());
            ControlEpochEvent {
                surface_id: self.surface_id.clone(),
                control_epoch: inner.control_epoch,
                control_owner: inner.control_owner,
                control_owner_label: inner.control_owner_label.clone(),
                can_control: true,
                previous_epoch: Some(previous),
                reason_code: None,
            }
        };
        let _ = self.control_tx.send(LiveSurfaceBroadcast::Event(
            LiveSurfaceServerMessage::ControlChanged(event.clone()),
        ));
        Ok(event)
    }

    pub fn release_control(
        &self,
        viewer_id: &str,
        viewer_can_control: bool,
        req: &ControlRelease,
    ) -> Result<ControlEpochEvent, ErrorEvent> {
        let event = {
            let mut inner = write_lock(&self.inner);
            if !viewer_can_control {
                return Err(ErrorEvent {
                    code: LIVE_SURFACE_ERROR_FORBIDDEN.to_owned(),
                    message: LIVE_SURFACE_READONLY_FORBIDDEN_MESSAGE.to_owned(),
                    retryable: Some(false),
                    control_epoch: Some(inner.control_epoch),
                    input_id: None,
                });
            }
            if req.control_epoch != inner.control_epoch {
                return Err(ErrorEvent {
                    code: LIVE_SURFACE_ERROR_STALE_CONTROL_EPOCH.to_owned(),
                    message: "Control epoch does not match active lease.".to_owned(),
                    retryable: Some(false),
                    control_epoch: Some(inner.control_epoch),
                    input_id: None,
                });
            }
            if inner.control_owner_viewer_id.as_deref() != Some(viewer_id) {
                return Err(ErrorEvent {
                    code: LIVE_SURFACE_ERROR_CONTROL_NOT_HELD.to_owned(),
                    message: "Control lease is not held by this viewer.".to_owned(),
                    retryable: Some(false),
                    control_epoch: Some(inner.control_epoch),
                    input_id: None,
                });
            }
            let previous = inner.control_epoch;
            inner.control_epoch = inner.control_epoch.saturating_add(1);
            inner.control_owner = LiveSurfaceControlOwnerKind::None;
            inner.control_owner_viewer_id = None;
            inner.control_owner_label = None;
            ControlEpochEvent {
                surface_id: self.surface_id.clone(),
                control_epoch: inner.control_epoch,
                control_owner: inner.control_owner,
                control_owner_label: None,
                can_control: true,
                previous_epoch: Some(previous),
                reason_code: None,
            }
        };
        let _ = self.control_tx.send(LiveSurfaceBroadcast::Event(
            LiveSurfaceServerMessage::ControlChanged(event.clone()),
        ));
        Ok(event)
    }

    pub fn validate_and_authorize_input(
        &self,
        viewer_id: &str,
        viewer_can_control: bool,
        input: &ControlInput,
    ) -> Result<u64, ErrorEvent> {
        let inner = read_lock(&self.inner);
        let active_epoch = inner.control_epoch;
        if !viewer_can_control {
            return Err(ErrorEvent {
                code: LIVE_SURFACE_ERROR_FORBIDDEN.to_owned(),
                message: LIVE_SURFACE_READONLY_FORBIDDEN_MESSAGE.to_owned(),
                retryable: Some(false),
                control_epoch: Some(active_epoch),
                input_id: Some(input.input_id.clone()),
            });
        }
        if let Err(err) = input.validate() {
            return Err(ErrorEvent {
                code: if input.control_epoch.is_none() {
                    LIVE_SURFACE_ERROR_STALE_CONTROL_EPOCH.to_owned()
                } else {
                    LIVE_SURFACE_ERROR_INVALID_INPUT.to_owned()
                },
                message: err,
                retryable: Some(false),
                control_epoch: Some(active_epoch),
                input_id: Some(input.input_id.clone()),
            });
        }
        if !input.matches_control_epoch(active_epoch) {
            return Err(ErrorEvent {
                code: LIVE_SURFACE_ERROR_STALE_CONTROL_EPOCH.to_owned(),
                message: "Control epoch does not match active lease.".to_owned(),
                retryable: Some(false),
                control_epoch: Some(active_epoch),
                input_id: Some(input.input_id.clone()),
            });
        }
        if inner.control_owner_viewer_id.as_deref() != Some(viewer_id) {
            return Err(ErrorEvent {
                code: LIVE_SURFACE_ERROR_CONTROL_NOT_HELD.to_owned(),
                message: "Control lease is not held by this viewer.".to_owned(),
                retryable: Some(false),
                control_epoch: Some(active_epoch),
                input_id: Some(input.input_id.clone()),
            });
        }
        if inner.state.is_terminal() {
            return Err(ErrorEvent {
                code: LIVE_SURFACE_ERROR_INVALID_INPUT.to_owned(),
                message: "Live surface is closed.".to_owned(),
                retryable: Some(false),
                control_epoch: Some(active_epoch),
                input_id: Some(input.input_id.clone()),
            });
        }
        if inner.state == LiveSurfaceState::Paused {
            let code = match inner.pause_reason {
                Some(LiveSurfacePauseReason::DeviceLocked) => LIVE_SURFACE_ERROR_DEVICE_LOCKED,
                Some(LiveSurfacePauseReason::SensitiveScreen) => {
                    LIVE_SURFACE_ERROR_SENSITIVE_SCREEN
                }
                _ => match inner.reason_code.as_deref() {
                    Some(LIVE_SURFACE_ERROR_DEVICE_LOCKED) => LIVE_SURFACE_ERROR_DEVICE_LOCKED,
                    Some(LIVE_SURFACE_ERROR_SENSITIVE_SCREEN) => {
                        LIVE_SURFACE_ERROR_SENSITIVE_SCREEN
                    }
                    _ => LIVE_SURFACE_ERROR_INVALID_INPUT,
                },
            };
            let message = inner
                .message
                .clone()
                .unwrap_or_else(|| "Live surface is paused.".to_owned());
            return Err(ErrorEvent {
                code: code.to_owned(),
                message,
                retryable: Some(false),
                control_epoch: Some(active_epoch),
                input_id: Some(input.input_id.clone()),
            });
        }
        Ok(active_epoch)
    }

    pub async fn dispatch_input(
        &self,
        viewer_id: &str,
        viewer_can_control: bool,
        input: &ControlInput,
        sink: Option<&Arc<dyn LiveSurfaceInputSink>>,
    ) -> Result<LiveSurfaceInputAckEvent, ErrorEvent> {
        let active_epoch =
            self.validate_and_authorize_input(viewer_id, viewer_can_control, input)?;
        if matches!(
            input.action,
            LiveSurfaceInputAction::Key {
                key: LiveSurfaceKey::Back
            }
        ) && !self.actions.back
        {
            return Ok(LiveSurfaceInputAckEvent {
                input_id: input.input_id.clone(),
                control_epoch: active_epoch,
                accepted: false,
                reason_code: Some("unsupported_action".to_owned()),
            });
        }
        if let Some(sink) = sink {
            match sink
                .dispatch_input(&self.surface_id, self.kind, &input.action)
                .await
            {
                Ok(()) => {}
                Err((reason_code, _msg)) => {
                    return Ok(LiveSurfaceInputAckEvent {
                        input_id: input.input_id.clone(),
                        control_epoch: active_epoch,
                        accepted: false,
                        reason_code: Some(reason_code),
                    });
                }
            }
        }
        Ok(LiveSurfaceInputAckEvent {
            input_id: input.input_id.clone(),
            control_epoch: active_epoch,
            accepted: true,
            reason_code: None,
        })
    }

    pub fn release_control_if_owner(&self, viewer_id: &str, reason_code: &str) {
        let event = {
            let mut inner = write_lock(&self.inner);
            if inner.control_owner_viewer_id.as_deref() != Some(viewer_id) {
                return;
            }
            let previous = inner.control_epoch;
            inner.control_epoch = inner.control_epoch.saturating_add(1);
            inner.control_owner = LiveSurfaceControlOwnerKind::None;
            inner.control_owner_viewer_id = None;
            inner.control_owner_label = None;
            ControlEpochEvent {
                surface_id: self.surface_id.clone(),
                control_epoch: inner.control_epoch,
                control_owner: LiveSurfaceControlOwnerKind::None,
                control_owner_label: None,
                can_control: !inner.state.is_terminal(),
                previous_epoch: Some(previous),
                reason_code: Some(reason_code.to_owned()),
            }
        };
        let _ = self.control_tx.send(LiveSurfaceBroadcast::Event(
            LiveSurfaceServerMessage::ControlChanged(event),
        ));
    }

    fn evict_replaced_viewer(&self, replaced_viewer_id: &str, pause_if_empty: bool) {
        self.release_control_if_owner(replaced_viewer_id, LIVE_SURFACE_ERROR_VIEWER_LIMIT);
        let paused_event = {
            let mut inner = write_lock(&self.inner);
            inner.viewers.remove(replaced_viewer_id);
            if pause_if_empty
                && count_active_viewers(&inner.viewers) == 0
                && inner.state == LiveSurfaceState::Live
            {
                inner.state = LiveSurfaceState::Paused;
                inner.pause_reason = Some(LiveSurfacePauseReason::Collapsed);
                inner.reason_code = Some(LIVE_SURFACE_ERROR_VIEWER_LIMIT.to_owned());
                inner.message =
                    Some("Paused because another mobile live surface is open.".to_owned());
                self.frame_tx.send_replace(None);
                Some(SurfaceStateEvent {
                    surface_id: self.surface_id.clone(),
                    state: inner.state,
                    generation: inner.generation,
                    last_frame_at: inner.last_frame_at.clone(),
                    pause_reason: inner.pause_reason,
                    reason_code: inner.reason_code.clone(),
                    message: inner.message.clone(),
                })
            } else {
                None
            }
        };
        let _ = self.control_tx.send(LiveSurfaceBroadcast::ViewerReplaced {
            viewer_id: replaced_viewer_id.to_owned(),
            surface_id: self.surface_id.clone(),
            reason: "Replaced by a newer mobile live surface.".to_owned(),
        });
        if let Some(event) = paused_event {
            let _ = self.control_tx.send(LiveSurfaceBroadcast::Event(
                LiveSurfaceServerMessage::State(event),
            ));
        }
    }

    fn pause_for_mobile_replacement(&self, replaced_viewer_id: Option<&str>) {
        if let Some(vid) = replaced_viewer_id {
            self.evict_replaced_viewer(vid, true);
            return;
        }
        let paused_event = {
            let mut inner = write_lock(&self.inner);
            if count_active_viewers(&inner.viewers) == 0 && inner.state == LiveSurfaceState::Live {
                inner.state = LiveSurfaceState::Paused;
                inner.pause_reason = Some(LiveSurfacePauseReason::Collapsed);
                inner.reason_code = Some(LIVE_SURFACE_ERROR_VIEWER_LIMIT.to_owned());
                inner.message =
                    Some("Paused because another mobile live surface is open.".to_owned());
                self.frame_tx.send_replace(None);
                Some(SurfaceStateEvent {
                    surface_id: self.surface_id.clone(),
                    state: inner.state,
                    generation: inner.generation,
                    last_frame_at: inner.last_frame_at.clone(),
                    pause_reason: inner.pause_reason,
                    reason_code: inner.reason_code.clone(),
                    message: inner.message.clone(),
                })
            } else {
                None
            }
        };
        if let Some(event) = paused_event {
            let _ = self.control_tx.send(LiveSurfaceBroadcast::Event(
                LiveSurfaceServerMessage::State(event),
            ));
        }
    }

    fn close_and_broadcast(&self, reason_code: &str, message: &str) {
        self.cancel_idle_timer();
        let generation = {
            let mut inner = write_lock(&self.inner);
            if inner.shutdown_flag {
                return;
            }
            inner.shutdown_flag = true;
            if !inner.state.is_terminal() {
                inner.state = LiveSurfaceState::Ended;
            }
            inner.pause_reason = None;
            inner.control_owner = LiveSurfaceControlOwnerKind::None;
            inner.control_owner_viewer_id = None;
            inner.control_owner_label = None;
            inner.control_epoch = inner.control_epoch.saturating_add(1);
            inner.reason_code = Some(reason_code.to_owned());
            inner.message = Some(message.to_owned());
            self.frame_tx.send_replace(None);
            inner.generation
        };
        let _ = self.control_tx.send(LiveSurfaceBroadcast::Shutdown {
            surface_id: self.surface_id.clone(),
            generation,
            reason_code: reason_code.to_owned(),
            message: message.to_owned(),
        });
    }
}

pub struct LiveSurfaceSessionManager {
    surfaces: RwLock<BTreeMap<String, Arc<LiveSurfaceSlot>>>,
    resources: Mutex<IsolationRegistry>,
    profiles_root: RwLock<Option<PathBuf>>,
    tickets: Mutex<Vec<StoredTicket>>,
    mobile_active_leases: Mutex<BTreeMap<String, (String, String)>>,
    input_sink: RwLock<Option<Arc<dyn LiveSurfaceInputSink>>>,
    shutting_down: AtomicBool,
    idle_stop_timeout: Duration,
    ticket_ttl: Duration,
    max_per_session: usize,
    max_total: usize,
}

impl Default for LiveSurfaceSessionManager {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveSurfaceSessionManager {
    pub fn new() -> Self {
        Self {
            surfaces: RwLock::new(BTreeMap::new()),
            resources: Mutex::new(IsolationRegistry::default()),
            profiles_root: RwLock::new(None),
            tickets: Mutex::new(Vec::new()),
            mobile_active_leases: Mutex::new(BTreeMap::new()),
            input_sink: RwLock::new(None),
            shutting_down: AtomicBool::new(false),
            idle_stop_timeout: LIVE_SURFACE_DEFAULT_IDLE_STOP,
            ticket_ttl: LIVE_SURFACE_DEFAULT_TICKET_TTL,
            max_per_session: LIVE_SURFACE_MAX_SURFACES_PER_SESSION,
            max_total: LIVE_SURFACE_MAX_SURFACES_TOTAL,
        }
    }

    pub fn set_profiles_root(&self, root: PathBuf) -> io::Result<PathBuf> {
        create_private_dir_no_symlink(&root)?;
        let canonical = fs::canonicalize(&root)?;
        *write_lock(&self.profiles_root) = Some(canonical.clone());
        Ok(canonical)
    }

    pub fn profiles_root(&self) -> Option<PathBuf> {
        read_lock(&self.profiles_root).clone()
    }

    pub fn is_device_in_use(&self, kind: LiveSurfaceKind, target_id: &str) -> bool {
        let Some(key) = DeviceClaimKey::new(kind, target_id) else {
            return false;
        };
        mutex_lock(&self.resources).device_claims.contains_key(&key)
    }

    pub fn surface_isolation_snapshot(
        &self,
        surface_id: &str,
    ) -> Option<LiveSurfaceIsolationSnapshot> {
        let slot = self.get_slot(surface_id)?;
        let inner = read_lock(&slot.inner);
        Some(LiveSurfaceIsolationSnapshot {
            profile_dir: inner.resources.profile_dir.clone(),
            allocated_port: inner.resources.allocated_port,
            device_target: inner
                .resources
                .device_key
                .as_ref()
                .map(|k| k.target_id.clone()),
            owned_pids: inner
                .resources
                .owned_processes
                .iter()
                .map(|p| p.pid)
                .collect(),
        })
    }

    pub fn claim_port(&self, surface_id: &str, port: u16) -> LiveSurfaceResult<()> {
        if port == 0 {
            return Err(LiveSurfaceError::bad_request(
                LIVE_SURFACE_ERROR_INVALID_INPUT,
                "Port must be between 1 and 65535.",
            ));
        }
        let surfaces = read_lock(&self.surfaces);
        let slot = surfaces.get(surface_id).ok_or_else(|| {
            LiveSurfaceError::not_found("live_surface_not_found", "Live surface not found")
        })?;
        let mut registry = mutex_lock(&self.resources);
        let mut inner = write_lock(&slot.inner);
        if inner.state.is_terminal() || inner.shutdown_flag {
            return Err(LiveSurfaceError::conflict(
                "live_surface_closed",
                "Live surface is closed",
            ));
        }
        if let Some(owner) = registry.port_claims.get(&port)
            && owner != surface_id
        {
            return Err(LiveSurfaceError::conflict(
                LIVE_SURFACE_ERROR_PORT_IN_USE,
                LIVE_SURFACE_PORT_IN_USE_MESSAGE,
            ));
        }
        if let Some(prev) = inner.resources.allocated_port
            && prev != port
            && registry.port_claims.get(&prev).map(String::as_str) == Some(surface_id)
        {
            registry.port_claims.remove(&prev);
        }
        registry.port_claims.insert(port, surface_id.to_owned());
        inner.resources.allocated_port = Some(port);
        Ok(())
    }

    pub fn register_profile_dir(
        &self,
        surface_id: &str,
        dir: PathBuf,
        owned: bool,
    ) -> LiveSurfaceResult<PathBuf> {
        let normalized = normalize_and_validate_profile_dir(&dir)?;
        if owned {
            let root = self.profiles_root().ok_or_else(|| {
                LiveSurfaceError::service_unavailable(
                    "profiles_root_unavailable",
                    "Live surface profiles root is not configured.",
                )
            })?;
            if !is_strictly_inside_root(&root, &normalized) {
                return Err(LiveSurfaceError::bad_request(
                    LIVE_SURFACE_ERROR_INVALID_INPUT,
                    "Owned profile directory must reside under profiles root.",
                ));
            }
        }
        let surfaces = read_lock(&self.surfaces);
        let slot = surfaces.get(surface_id).ok_or_else(|| {
            LiveSurfaceError::not_found("live_surface_not_found", "Live surface not found")
        })?;
        let mut registry = mutex_lock(&self.resources);
        let mut inner = write_lock(&slot.inner);
        if inner.state.is_terminal() || inner.shutdown_flag {
            return Err(LiveSurfaceError::conflict(
                "live_surface_closed",
                "Live surface is closed",
            ));
        }
        if let Some(owner) = registry.profile_dir_claims.get(&normalized)
            && owner != surface_id
        {
            return Err(LiveSurfaceError::conflict(
                LIVE_SURFACE_ERROR_PROFILE_IN_USE,
                LIVE_SURFACE_PROFILE_IN_USE_MESSAGE,
            ));
        }
        if let Some(ref prev) = inner.resources.profile_dir
            && prev != &normalized
            && registry.profile_dir_claims.get(prev).map(String::as_str) == Some(surface_id)
        {
            registry.profile_dir_claims.remove(prev);
        }
        registry
            .profile_dir_claims
            .insert(normalized.clone(), surface_id.to_owned());
        inner.resources.profile_dir = Some(normalized.clone());
        inner.resources.profile_dir_owned = owned;
        Ok(normalized)
    }

    pub fn register_owned_process(
        &self,
        surface_id: &str,
        pid: u32,
        is_process_group_leader: bool,
    ) -> LiveSurfaceResult<()> {
        if !is_safe_child_pid(pid) {
            return Err(LiveSurfaceError::bad_request(
                LIVE_SURFACE_ERROR_INVALID_INPUT,
                "Invalid child process identifier.",
            ));
        }
        let surfaces = read_lock(&self.surfaces);
        let slot = surfaces.get(surface_id).ok_or_else(|| {
            LiveSurfaceError::not_found("live_surface_not_found", "Live surface not found")
        })?;
        let mut inner = write_lock(&slot.inner);
        if inner.state.is_terminal() || inner.shutdown_flag {
            return Err(LiveSurfaceError::conflict(
                "live_surface_closed",
                "Live surface is closed",
            ));
        }
        let proc_entry = OwnedChildProcess {
            pid,
            is_process_group_leader,
        };
        if !inner
            .resources
            .owned_processes
            .iter()
            .any(|existing| existing.pid == pid)
        {
            inner.resources.owned_processes.push(proc_entry);
        }
        Ok(())
    }

    pub fn with_timeouts(idle_stop_timeout: Duration, ticket_ttl: Duration) -> Self {
        Self {
            idle_stop_timeout,
            ticket_ttl,
            ..Self::new()
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_limits(mut self, max_per_session: usize, max_total: usize) -> Self {
        self.max_per_session = max_per_session.max(1);
        self.max_total = max_total.max(1);
        self
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_input_sink(&self, sink: Option<Arc<dyn LiveSurfaceInputSink>>) {
        *write_lock(&self.input_sink) = sink;
    }

    pub fn input_sink(&self) -> Option<Arc<dyn LiveSurfaceInputSink>> {
        read_lock(&self.input_sink).clone()
    }

    pub fn create_surface(
        &self,
        session_id: &str,
        req: CreateLiveSurfaceRequest,
        caller_can_control: bool,
    ) -> LiveSurfaceResult<LiveSurfaceSummary> {
        if self.shutting_down.load(Ordering::Acquire) {
            return Err(LiveSurfaceError::service_unavailable(
                "server_shutting_down",
                "Server is shutting down",
            ));
        }
        req.validate()
            .map_err(|msg| LiveSurfaceError::bad_request(LIVE_SURFACE_ERROR_INVALID_INPUT, msg))?;
        let device_key = DeviceClaimKey::from_request(&req);
        {
            let map = read_lock(&self.surfaces);
            if map.len() >= self.max_total {
                return Err(LiveSurfaceError::too_many_requests(
                    "live_surface_limit_exceeded",
                    "Maximum live surfaces limit reached.",
                ));
            }
            let session_count = map
                .values()
                .filter(|existing| existing.session_id == session_id)
                .count();
            if session_count >= self.max_per_session {
                return Err(LiveSurfaceError::too_many_requests(
                    "live_surface_limit_exceeded",
                    "Maximum live surfaces for this session reached.",
                ));
            }
            if let Some(ref key) = device_key
                && mutex_lock(&self.resources).device_claims.contains_key(key)
            {
                return Err(LiveSurfaceError::conflict(
                    LIVE_SURFACE_ERROR_IN_USE,
                    LIVE_SURFACE_IN_USE_MESSAGE,
                ));
            }
        }

        let surface_id = format!("surf-{}-{}", req.kind.as_str(), Uuid::new_v4().simple());
        let profiles_root = self.profiles_root();
        let created_profile_dir = match profiles_root.as_deref() {
            Some(root) => {
                let dir = build_session_surface_profile_dir(root, session_id, &surface_id);
                create_private_dir_no_symlink(&dir).map_err(|_| {
                    LiveSurfaceError::service_unavailable(
                        "profile_dir_unavailable",
                        "Could not create isolated live surface profile directory.",
                    )
                })?;
                let canonical = fs::canonicalize(&dir).map_err(|_| {
                    let _ = fs::remove_dir_all(&dir);
                    LiveSurfaceError::service_unavailable(
                        "profile_dir_unavailable",
                        "Could not resolve isolated live surface profile directory.",
                    )
                })?;
                if !is_strictly_inside_root(root, &canonical) {
                    let _ = fs::remove_dir_all(&dir);
                    return Err(LiveSurfaceError::service_unavailable(
                        "profile_dir_unavailable",
                        "Isolated profile directory escaped profiles root.",
                    ));
                }
                Some(canonical)
            }
            None => None,
        };

        let allocated_port = if req.kind == LiveSurfaceKind::Chrome {
            match self.allocate_unique_loopback_port() {
                Ok(port) => Some(port),
                Err(err) => {
                    if let Some(ref dir) = created_profile_dir {
                        let _ = remove_owned_profile_dir(profiles_root.as_deref(), dir);
                    }
                    return Err(err);
                }
            }
        } else {
            None
        };

        let slot = Arc::new(LiveSurfaceSlot::new(
            surface_id.clone(),
            session_id.to_owned(),
            &req,
        ));
        let commit: LiveSurfaceResult<Vec<Arc<LiveSurfaceSlot>>> = {
            let mut map = write_lock(&self.surfaces);
            if self.shutting_down.load(Ordering::Acquire) {
                Err(LiveSurfaceError::service_unavailable(
                    "server_shutting_down",
                    "Server is shutting down",
                ))
            } else if map.len() >= self.max_total {
                Err(LiveSurfaceError::too_many_requests(
                    "live_surface_limit_exceeded",
                    "Maximum live surfaces limit reached.",
                ))
            } else if map
                .values()
                .filter(|existing| existing.session_id == session_id)
                .count()
                >= self.max_per_session
            {
                Err(LiveSurfaceError::too_many_requests(
                    "live_surface_limit_exceeded",
                    "Maximum live surfaces for this session reached.",
                ))
            } else {
                let mut registry = mutex_lock(&self.resources);
                if let Some(ref key) = device_key
                    && registry.device_claims.contains_key(key)
                {
                    Err(LiveSurfaceError::conflict(
                        LIVE_SURFACE_ERROR_IN_USE,
                        LIVE_SURFACE_IN_USE_MESSAGE,
                    ))
                } else if let Some(port) = allocated_port
                    && registry.port_claims.contains_key(&port)
                {
                    Err(LiveSurfaceError::conflict(
                        LIVE_SURFACE_ERROR_PORT_IN_USE,
                        LIVE_SURFACE_PORT_IN_USE_MESSAGE,
                    ))
                } else if let Some(ref dir) = created_profile_dir
                    && registry.profile_dir_claims.contains_key(dir)
                {
                    Err(LiveSurfaceError::conflict(
                        LIVE_SURFACE_ERROR_PROFILE_IN_USE,
                        LIVE_SURFACE_PROFILE_IN_USE_MESSAGE,
                    ))
                } else {
                    if let Some(ref key) = device_key {
                        registry
                            .device_claims
                            .insert(key.clone(), surface_id.clone());
                    }
                    if let Some(port) = allocated_port {
                        registry.port_claims.insert(port, surface_id.clone());
                    }
                    if let Some(ref dir) = created_profile_dir {
                        registry
                            .profile_dir_claims
                            .insert(dir.clone(), surface_id.clone());
                    }
                    {
                        let mut inner = write_lock(&slot.inner);
                        inner.resources = SlotResources {
                            device_key,
                            profile_dir: created_profile_dir.clone(),
                            profile_dir_owned: created_profile_dir.is_some(),
                            allocated_port,
                            owned_processes: Vec::new(),
                        };
                    }
                    let previous_mobile = if req.viewer_mode
                        == Some(LiveSurfaceViewerMode::MobileSingle)
                    {
                        map.values()
                            .filter(|existing| {
                                existing.session_id == session_id
                                    && existing.viewer_mode == LiveSurfaceViewerMode::MobileSingle
                            })
                            .cloned()
                            .collect()
                    } else {
                        Vec::new()
                    };
                    map.insert(surface_id, Arc::clone(&slot));
                    Ok(previous_mobile)
                }
            }
        };
        let to_pause = match commit {
            Ok(list) => list,
            Err(err) => {
                if let Some(ref dir) = created_profile_dir {
                    let _ = remove_owned_profile_dir(profiles_root.as_deref(), dir);
                }
                return Err(err);
            }
        };
        for prev in to_pause {
            prev.pause_for_mobile_replacement(None);
        }
        Ok(slot.summary(caller_can_control))
    }

    fn allocate_unique_loopback_port(&self) -> LiveSurfaceResult<u16> {
        for _ in 0..MAX_PORT_ALLOC_ATTEMPTS {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|_| {
                LiveSurfaceError::service_unavailable(
                    "port_allocation_failed",
                    "Could not allocate an isolated loopback port.",
                )
            })?;
            let port = listener
                .local_addr()
                .map_err(|_| {
                    LiveSurfaceError::service_unavailable(
                        "port_allocation_failed",
                        "Could not read allocated loopback port.",
                    )
                })?
                .port();
            drop(listener);
            if port != 0 && !mutex_lock(&self.resources).port_claims.contains_key(&port) {
                return Ok(port);
            }
        }
        Err(LiveSurfaceError::service_unavailable(
            "port_allocation_failed",
            "Could not allocate a unique loopback port.",
        ))
    }

    pub fn list_surfaces(
        &self,
        session_id: &str,
        caller_can_control: bool,
    ) -> LiveSurfaceListResponse {
        let slots: Vec<Arc<LiveSurfaceSlot>> = read_lock(&self.surfaces)
            .values()
            .filter(|slot| slot.session_id == session_id)
            .cloned()
            .collect();
        let surfaces = slots
            .into_iter()
            .map(|slot| slot.summary(caller_can_control))
            .collect();
        LiveSurfaceListResponse {
            surfaces,
            mobile_single_surface_enforced: true,
        }
    }

    pub fn get_slot(&self, surface_id: &str) -> Option<Arc<LiveSurfaceSlot>> {
        read_lock(&self.surfaces).get(surface_id).cloned()
    }

    pub fn delete_surface(&self, surface_id: &str) -> LiveSurfaceResult<()> {
        let (slot, detached) = {
            let mut map = write_lock(&self.surfaces);
            let slot = map.remove(surface_id).ok_or_else(|| {
                LiveSurfaceError::not_found("live_surface_not_found", "Live surface not found")
            })?;
            let mut registry = mutex_lock(&self.resources);
            let detached = {
                let mut inner = write_lock(&slot.inner);
                std::mem::take(&mut inner.resources)
            };
            registry.release_for_surface(surface_id, &detached);
            (slot, detached)
        };
        self.release_mobile_leases_for_surfaces(&[surface_id.to_owned()]);
        self.revoke_tickets_for_surface(surface_id);
        slot.close_and_broadcast("surface_deleted", "Live surface closed.");
        let profiles_root = self.profiles_root();
        terminate_owned_processes_sync(&detached.owned_processes);
        if detached.profile_dir_owned
            && let Some(ref dir) = detached.profile_dir
        {
            let _ = remove_owned_profile_dir(profiles_root.as_deref(), dir);
        }
        Ok(())
    }

    pub async fn delete_surface_async(&self, surface_id: &str) -> LiveSurfaceResult<()> {
        let (slot, detached) = {
            let mut map = write_lock(&self.surfaces);
            let slot = map.remove(surface_id).ok_or_else(|| {
                LiveSurfaceError::not_found("live_surface_not_found", "Live surface not found")
            })?;
            let mut registry = mutex_lock(&self.resources);
            let detached = {
                let mut inner = write_lock(&slot.inner);
                std::mem::take(&mut inner.resources)
            };
            registry.release_for_surface(surface_id, &detached);
            (slot, detached)
        };
        self.release_mobile_leases_for_surfaces(&[surface_id.to_owned()]);
        self.revoke_tickets_for_surface(surface_id);
        slot.close_and_broadcast("surface_deleted", "Live surface closed.");
        let profiles_root = self.profiles_root();
        self.finalize_resources_async(detached, profiles_root).await;
        Ok(())
    }

    pub async fn cleanup_session_async(
        &self,
        session_id: &str,
        reason_code: &str,
        message: &str,
    ) -> LiveSurfaceCleanupReport {
        let removed: Vec<(Arc<LiveSurfaceSlot>, SlotResources, usize, usize)> = {
            let mut map = write_lock(&self.surfaces);
            let target_ids: Vec<String> = map
                .iter()
                .filter(|(_, slot)| slot.session_id == session_id)
                .map(|(id, _)| id.clone())
                .collect();
            let mut registry = mutex_lock(&self.resources);
            let mut out = Vec::with_capacity(target_ids.len());
            for id in target_ids {
                if let Some(slot) = map.remove(&id) {
                    let detached = {
                        let mut inner = write_lock(&slot.inner);
                        std::mem::take(&mut inner.resources)
                    };
                    let (rel_dev, rel_port) = registry.release_for_surface(&id, &detached);
                    out.push((slot, detached, rel_dev, rel_port));
                }
            }
            out
        };
        let removed_ids: Vec<String> = removed
            .iter()
            .map(|(slot, _, _, _)| slot.surface_id.clone())
            .collect();
        self.release_mobile_leases_for_surfaces(&removed_ids);
        let revoked_tickets = self.revoke_tickets_for_session(session_id);
        let mut report = LiveSurfaceCleanupReport {
            closed_surfaces: removed.len(),
            revoked_tickets,
            ..Default::default()
        };
        let profiles_root = self.profiles_root();
        for (slot, detached, rel_dev, rel_port) in removed {
            report.released_devices += rel_dev;
            report.released_ports += rel_port;
            slot.close_and_broadcast(reason_code, message);
            let (pids, removed_profile) = self
                .finalize_resources_async(detached, profiles_root.clone())
                .await;
            report.terminated_pids.extend(pids);
            if removed_profile {
                report.removed_profiles += 1;
            }
        }
        report
    }

    async fn finalize_resources_async(
        &self,
        detached: SlotResources,
        profiles_root: Option<PathBuf>,
    ) -> (Vec<u32>, bool) {
        let terminated = terminate_owned_processes_async(&detached.owned_processes).await;
        let removed_profile = if detached.profile_dir_owned
            && let Some(ref dir) = detached.profile_dir
        {
            remove_owned_profile_dir(profiles_root.as_deref(), dir)
        } else {
            false
        };
        (terminated, removed_profile)
    }

    fn release_mobile_leases_for_surfaces(&self, surface_ids: &[String]) {
        if surface_ids.is_empty() {
            return;
        }
        let mut leases = mutex_lock(&self.mobile_active_leases);
        leases.retain(|_, (sid, _)| !surface_ids.iter().any(|target| target == sid));
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn redact_sensitive_screen(
        &self,
        surface_id: &str,
        message: &str,
    ) -> LiveSurfaceResult<SurfaceStateEvent> {
        let slot = self.get_slot(surface_id).ok_or_else(|| {
            LiveSurfaceError::not_found("live_surface_not_found", "Live surface not found")
        })?;
        slot.transition_state(
            LiveSurfaceState::Paused,
            Some(LiveSurfacePauseReason::SensitiveScreen),
            Some(LIVE_SURFACE_ERROR_SENSITIVE_SCREEN.to_owned()),
            Some(message.to_owned()),
            true,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn pause_for_device_lock(
        &self,
        surface_id: &str,
        message: &str,
    ) -> LiveSurfaceResult<SurfaceStateEvent> {
        let slot = self.get_slot(surface_id).ok_or_else(|| {
            LiveSurfaceError::not_found("live_surface_not_found", "Live surface not found")
        })?;
        slot.transition_state(
            LiveSurfaceState::Paused,
            Some(LiveSurfacePauseReason::DeviceLocked),
            Some(LIVE_SURFACE_ERROR_DEVICE_LOCKED.to_owned()),
            Some(message.to_owned()),
            true,
        )
    }

    pub fn clear_server_forced_pause(
        &self,
        surface_id: &str,
    ) -> LiveSurfaceResult<SurfaceStateEvent> {
        let slot = self.get_slot(surface_id).ok_or_else(|| {
            LiveSurfaceError::not_found("live_surface_not_found", "Live surface not found")
        })?;
        slot.transition_state(LiveSurfaceState::Live, None, None, None, true)
    }

    pub fn issue_ticket(
        &self,
        surface_id: &str,
        actor: &str,
        requested_can_control: bool,
        mobile_session_id: Option<String>,
        mobile_bound_host: Option<String>,
        binding: TicketBinding,
    ) -> LiveSurfaceResult<LiveSurfaceTicketResponse> {
        if self.shutting_down.load(Ordering::Acquire) {
            return Err(LiveSurfaceError::service_unavailable(
                "server_shutting_down",
                "Server is shutting down",
            ));
        }
        let slot = self.get_slot(surface_id).ok_or_else(|| {
            LiveSurfaceError::not_found("live_surface_not_found", "Live surface not found")
        })?;
        if slot.current_state().is_terminal() {
            return Err(LiveSurfaceError::conflict(
                "live_surface_closed",
                "Live surface is closed",
            ));
        }
        let can_control = requested_can_control && actor != "mobile:readonly";
        let raw_ticket = generate_live_surface_ticket();
        let digest = sha256_bytes(raw_ticket.as_bytes());
        let now = Instant::now();
        let ttl_secs = self.ticket_ttl.as_secs().max(1);
        let expires_at = (Utc::now() + chrono::Duration::seconds(ttl_secs as i64))
            .to_rfc3339_opts(SecondsFormat::Secs, true);
        let verified = VerifiedLiveSurfaceTicket {
            surface_id: slot.surface_id.clone(),
            session_id: slot.session_id.clone(),
            actor: actor.to_owned(),
            can_control,
            mobile_session_id,
            mobile_bound_host,
            binding,
            expires_at: now + self.ticket_ttl,
            ttl_secs,
        };
        let mut tickets = mutex_lock(&self.tickets);
        tickets.retain(|entry| entry.verified.expires_at > now);
        if tickets.len() >= MAX_STORED_TICKETS {
            let drain_count = tickets.len() + 1 - MAX_STORED_TICKETS;
            tickets.drain(0..drain_count);
        }
        tickets.push(StoredTicket { digest, verified });
        Ok(LiveSurfaceTicketResponse {
            surface_id: slot.surface_id.clone(),
            ticket: raw_ticket,
            ws_path: format!("{LIVE_SURFACE_WS_PATH}?surfaceId={}", slot.surface_id),
            expires_at,
            ttl_secs,
            ticket_scope: LIVE_SURFACE_TICKET_SCOPE.to_owned(),
            can_control,
        })
    }

    pub fn take_ticket_for_ingress(
        &self,
        raw_ticket: &str,
        expected_surface_id: &str,
        expected_ingress: &TicketBinding,
        request_host: Option<&str>,
        session_valid: impl FnOnce(&VerifiedLiveSurfaceTicket) -> bool,
    ) -> Option<VerifiedLiveSurfaceTicket> {
        if self.shutting_down.load(Ordering::Acquire) {
            return None;
        }
        let trimmed = raw_ticket.trim();
        if !trimmed.starts_with(LIVE_SURFACE_TICKET_PREFIX) || trimmed.len() <= 8 {
            return None;
        }
        let candidate = sha256_bytes(trimmed.as_bytes());
        let now = Instant::now();
        let surfaces = read_lock(&self.surfaces);
        let mut tickets = mutex_lock(&self.tickets);
        tickets.retain(|entry| entry.verified.expires_at > now);
        let match_idx = tickets
            .iter()
            .position(|entry| bool::from(entry.digest.ct_eq(&candidate)))?;
        let entry = &tickets[match_idx];
        if entry.verified.surface_id != expected_surface_id {
            return None;
        }
        if !ticket_binding_matches(&entry.verified, expected_ingress, request_host) {
            return None;
        }
        let slot = surfaces.get(&entry.verified.surface_id)?;
        if read_lock(&slot.inner).state.is_terminal() {
            return None;
        }
        if !session_valid(&entry.verified) {
            return None;
        }
        Some(tickets.remove(match_idx).verified)
    }

    pub fn revoke_tickets_for_surface(&self, surface_id: &str) {
        mutex_lock(&self.tickets).retain(|entry| entry.verified.surface_id != surface_id);
    }

    pub fn revoke_tickets_for_session(&self, session_id: &str) -> usize {
        let mut tickets = mutex_lock(&self.tickets);
        let before = tickets.len();
        tickets.retain(|entry| entry.verified.session_id != session_id);
        before.saturating_sub(tickets.len())
    }

    pub fn revoke_tickets_for_mobile_session(&self, mobile_session_id: Option<&str>) {
        let mut tickets = mutex_lock(&self.tickets);
        match mobile_session_id {
            Some(sid) => {
                tickets.retain(|entry| entry.verified.mobile_session_id.as_deref() != Some(sid));
            }
            None => {
                tickets.retain(|entry| entry.verified.mobile_session_id.is_none());
            }
        }
    }

    pub fn revoke_mobile_session(self: &Arc<Self>, mobile_session_id: Option<&str>) {
        self.revoke_tickets_for_mobile_session(mobile_session_id);
        {
            let mut leases = mutex_lock(&self.mobile_active_leases);
            match mobile_session_id {
                Some(sid) => leases.retain(|key, _| key != sid),
                None => leases.clear(),
            }
        }
        let slots: Vec<Arc<LiveSurfaceSlot>> =
            read_lock(&self.surfaces).values().cloned().collect();
        for slot in slots {
            let (revoked_ids, released_event, should_arm_idle) = {
                let mut inner = write_lock(&slot.inner);
                let revoked_ids: Vec<String> = inner
                    .viewers
                    .iter()
                    .filter(|(_, entry)| match mobile_session_id {
                        Some(sid) => entry.mobile_lease_key.as_deref() == Some(sid),
                        None => entry.mobile_lease_key.is_some(),
                    })
                    .map(|(vid, _)| vid.clone())
                    .collect();
                if revoked_ids.is_empty() {
                    continue;
                }
                for vid in &revoked_ids {
                    inner.viewers.remove(vid);
                }
                let released_event = if inner
                    .control_owner_viewer_id
                    .as_deref()
                    .is_some_and(|owner| revoked_ids.iter().any(|vid| vid == owner))
                {
                    let previous = inner.control_epoch;
                    inner.control_epoch = inner.control_epoch.saturating_add(1);
                    inner.control_owner = LiveSurfaceControlOwnerKind::None;
                    inner.control_owner_viewer_id = None;
                    inner.control_owner_label = None;
                    Some(ControlEpochEvent {
                        surface_id: slot.surface_id.clone(),
                        control_epoch: inner.control_epoch,
                        control_owner: LiveSurfaceControlOwnerKind::None,
                        control_owner_label: None,
                        can_control: !inner.state.is_terminal(),
                        previous_epoch: Some(previous),
                        reason_code: Some("session_revoked".to_owned()),
                    })
                } else {
                    None
                };
                let should_arm_idle = count_active_viewers(&inner.viewers) == 0
                    && !inner.state.is_terminal()
                    && !inner.shutdown_flag;
                (revoked_ids, released_event, should_arm_idle)
            };
            if let Some(event) = released_event {
                let _ = slot.control_tx.send(LiveSurfaceBroadcast::Event(
                    LiveSurfaceServerMessage::ControlChanged(event),
                ));
            }
            for viewer_id in revoked_ids {
                let _ = slot.control_tx.send(LiveSurfaceBroadcast::SessionRevoked {
                    viewer_id,
                    reason_code: "unauthorized".to_owned(),
                    message: "Mobile session revoked.".to_owned(),
                });
            }
            if should_arm_idle {
                self.arm_idle_stop_if_zero(&slot);
            }
        }
        let mut leases = mutex_lock(&self.mobile_active_leases);
        match mobile_session_id {
            Some(sid) => leases.retain(|key, _| key != sid),
            None => leases.clear(),
        }
    }

    pub fn register_viewer(
        self: &Arc<Self>,
        slot: &Arc<LiveSurfaceSlot>,
        actor: &str,
        can_control: bool,
        requested_mode: LiveSurfaceViewerMode,
        max_fps: Option<u8>,
        mobile_session_id: Option<String>,
    ) -> LiveSurfaceResult<LiveSurfaceViewer> {
        let is_mobile = actor.starts_with("mobile:");
        let effective_mode = if is_mobile {
            LiveSurfaceViewerMode::MobileSingle
        } else {
            requested_mode
        };
        let mobile_lease_key = if is_mobile {
            let sid = mobile_session_id.ok_or_else(|| {
                LiveSurfaceError::unauthorized(
                    LIVE_SURFACE_ERROR_TICKET_INVALID,
                    "Mobile live surface ticket is missing session identity.",
                )
            })?;
            Some(sid)
        } else if effective_mode == LiveSurfaceViewerMode::MobileSingle {
            mobile_session_id
        } else {
            None
        };
        let viewer_id = format!("lsv-{}", Uuid::new_v4().simple());
        let resolved_fps = max_fps.unwrap_or(slot.default_max_fps).clamp(1, 30);
        let is_closed = {
            let inner = read_lock(&slot.inner);
            inner.state.is_terminal() || inner.shutdown_flag
        };
        if is_closed {
            return Err(LiveSurfaceError::conflict(
                "live_surface_closed",
                "Live surface is closed",
            ));
        }
        let replaced = if effective_mode == LiveSurfaceViewerMode::MobileSingle
            && let Some(key) = mobile_lease_key.as_ref()
        {
            let mut leases = mutex_lock(&self.mobile_active_leases);
            leases.insert(key.clone(), (slot.surface_id.clone(), viewer_id.clone()))
        } else {
            None
        };
        if let Some((prev_surface_id, prev_viewer_id)) = replaced {
            if prev_surface_id == slot.surface_id {
                slot.evict_replaced_viewer(&prev_viewer_id, false);
            } else if let Some(prev_slot) = self.get_slot(&prev_surface_id) {
                prev_slot.pause_for_mobile_replacement(Some(&prev_viewer_id));
            }
        }
        slot.cancel_idle_timer();
        let registration = {
            let mut inner = write_lock(&slot.inner);
            if inner.state.is_terminal() || inner.shutdown_flag {
                Err(mobile_lease_key.clone())
            } else {
                let forced_pause = inner.state == LiveSurfaceState::Paused
                    && is_server_forced_pause(inner.pause_reason);
                let resumed = if inner.state == LiveSurfaceState::Paused && !forced_pause {
                    inner.state = LiveSurfaceState::Live;
                    inner.pause_reason = None;
                    inner.reason_code = None;
                    inner.message = None;
                    inner.generation = inner.generation.saturating_add(1);
                    inner.next_frame_seq = 1;
                    Some(SurfaceStateEvent {
                        surface_id: slot.surface_id.clone(),
                        state: inner.state,
                        generation: inner.generation,
                        last_frame_at: inner.last_frame_at.clone(),
                        pause_reason: None,
                        reason_code: None,
                        message: None,
                    })
                } else {
                    None
                };
                if effective_mode == LiveSurfaceViewerMode::MobileSingle {
                    inner.mobile_single_owner_key = mobile_lease_key.clone();
                }
                inner.viewers.insert(
                    viewer_id.clone(),
                    ViewerPresence {
                        viewer_mode: effective_mode,
                        paused: false,
                        mobile_lease_key,
                    },
                );
                Ok((inner.generation, forced_pause, resumed))
            }
        };
        let (current_gen, server_forced_pause, resumed_event) = match registration {
            Ok(ok) => ok,
            Err(rollback_key) => {
                if effective_mode == LiveSurfaceViewerMode::MobileSingle
                    && let Some(key) = rollback_key.as_ref()
                {
                    let mut leases = mutex_lock(&self.mobile_active_leases);
                    if leases.get(key).map(|(_, vid)| vid.as_str()) == Some(viewer_id.as_str()) {
                        leases.remove(key);
                    }
                }
                return Err(LiveSurfaceError::conflict(
                    "live_surface_closed",
                    "Live surface is closed",
                ));
            }
        };
        if let Some(ev) = resumed_event {
            let _ = slot.control_tx.send(LiveSurfaceBroadcast::Event(
                LiveSurfaceServerMessage::State(ev),
            ));
        }
        let mut viewer = LiveSurfaceViewer::new(
            viewer_id,
            actor.to_owned(),
            can_control,
            effective_mode,
            resolved_fps,
            server_forced_pause,
        );
        viewer.reset_generation(current_gen);
        Ok(viewer)
    }

    pub fn update_viewer_mode(
        self: &Arc<Self>,
        slot: &Arc<LiveSurfaceSlot>,
        viewer: &mut LiveSurfaceViewer,
        requested_mode: LiveSurfaceViewerMode,
        mobile_session_id: Option<String>,
    ) {
        let is_mobile = viewer.actor.starts_with("mobile:");
        let effective_mode = if is_mobile {
            LiveSurfaceViewerMode::MobileSingle
        } else {
            requested_mode
        };
        if viewer.viewer_mode == effective_mode {
            return;
        }
        let mobile_lease_key = if effective_mode == LiveSurfaceViewerMode::MobileSingle {
            mobile_session_id
        } else {
            None
        };
        let replaced = if effective_mode == LiveSurfaceViewerMode::MobileSingle
            && let Some(key) = mobile_lease_key.as_ref()
        {
            let mut leases = mutex_lock(&self.mobile_active_leases);
            let prev = leases.insert(
                key.clone(),
                (slot.surface_id.clone(), viewer.viewer_id.clone()),
            );
            prev.filter(|(sid, vid)| sid != &slot.surface_id || vid != &viewer.viewer_id)
        } else {
            None
        };
        if let Some((prev_surface_id, prev_viewer_id)) = replaced {
            if prev_surface_id == slot.surface_id {
                slot.evict_replaced_viewer(&prev_viewer_id, false);
            } else if let Some(prev_slot) = self.get_slot(&prev_surface_id) {
                prev_slot.pause_for_mobile_replacement(Some(&prev_viewer_id));
            }
        }
        let mut inner = write_lock(&slot.inner);
        if let Some(entry) = inner.viewers.get_mut(&viewer.viewer_id) {
            entry.viewer_mode = effective_mode;
            if effective_mode == LiveSurfaceViewerMode::MobileSingle {
                entry.mobile_lease_key = mobile_lease_key;
            }
        }
        viewer.viewer_mode = effective_mode;
    }

    pub fn set_viewer_paused(
        self: &Arc<Self>,
        slot: &Arc<LiveSurfaceSlot>,
        viewer: &mut LiveSurfaceViewer,
        paused: bool,
        pause_reason: Option<LiveSurfacePauseReason>,
    ) -> Result<(), ErrorEvent> {
        if paused
            && (is_server_forced_pause(pause_reason)
                || pause_reason == Some(LiveSurfacePauseReason::Unknown))
        {
            let control_epoch = read_lock(&slot.inner).control_epoch;
            return Err(ErrorEvent {
                code: LIVE_SURFACE_ERROR_INVALID_INPUT.to_owned(),
                message: "Server-enforced pause reasons cannot be requested by a client."
                    .to_owned(),
                retryable: Some(false),
                control_epoch: Some(control_epoch),
                input_id: None,
            });
        }
        if !paused {
            let inner = read_lock(&slot.inner);
            if inner.state == LiveSurfaceState::Paused && is_server_forced_pause(inner.pause_reason)
            {
                let code = match inner.pause_reason {
                    Some(LiveSurfacePauseReason::DeviceLocked) => LIVE_SURFACE_ERROR_DEVICE_LOCKED,
                    _ => LIVE_SURFACE_ERROR_SENSITIVE_SCREEN,
                };
                let message = inner
                    .message
                    .clone()
                    .unwrap_or_else(|| "Live surface is paused by server policy.".to_owned());
                let generation = inner.generation;
                let control_epoch = inner.control_epoch;
                drop(inner);
                viewer.apply_server_forced_pause(generation);
                return Err(ErrorEvent {
                    code: code.to_owned(),
                    message,
                    retryable: Some(false),
                    control_epoch: Some(control_epoch),
                    input_id: None,
                });
            }
        }
        viewer.paused = paused;
        if paused {
            viewer.pending_frame = None;
        } else {
            viewer.reset_generation(slot.current_generation());
        }
        let (should_pause, should_resume) = {
            let mut inner = write_lock(&slot.inner);
            if let Some(entry) = inner.viewers.get_mut(&viewer.viewer_id) {
                entry.paused = paused;
            }
            let active = count_active_viewers(&inner.viewers);
            let forced_pause = inner.state == LiveSurfaceState::Paused
                && is_server_forced_pause(inner.pause_reason);
            (
                paused && active == 0 && inner.state == LiveSurfaceState::Live,
                !paused && !forced_pause && active > 0 && inner.state == LiveSurfaceState::Paused,
            )
        };
        if should_pause {
            let _ = slot.transition_state(
                LiveSurfaceState::Paused,
                pause_reason.or(Some(LiveSurfacePauseReason::ClientRequested)),
                Some("paused_by_viewer".to_owned()),
                None,
                false,
            );
            self.arm_idle_stop_if_zero(slot);
        } else if should_resume {
            slot.cancel_idle_timer();
            let _ = slot.transition_state(LiveSurfaceState::Live, None, None, None, true);
        }
        Ok(())
    }

    pub fn unregister_viewer(self: &Arc<Self>, slot: &Arc<LiveSurfaceSlot>, viewer_id: &str) {
        let removed = write_lock(&slot.inner).viewers.remove(viewer_id);
        if let Some(entry) = removed
            && entry.viewer_mode == LiveSurfaceViewerMode::MobileSingle
            && let Some(key) = entry.mobile_lease_key.as_deref()
        {
            let mut leases = mutex_lock(&self.mobile_active_leases);
            if leases.get(key).map(|(_, vid)| vid.as_str()) == Some(viewer_id) {
                leases.remove(key);
            }
        }
        slot.release_control_if_owner(viewer_id, "viewer_disconnected");
        self.arm_idle_stop_if_zero(slot);
    }

    fn arm_idle_stop_if_zero(self: &Arc<Self>, slot: &Arc<LiveSurfaceSlot>) {
        let expected_gen = {
            let mut inner = write_lock(&slot.inner);
            if count_active_viewers(&inner.viewers) > 0
                || inner.state.is_terminal()
                || inner.shutdown_flag
            {
                return;
            }
            inner.idle_gen = inner.idle_gen.wrapping_add(1);
            inner.idle_gen
        };
        let manager = Arc::clone(self);
        let target_slot = Arc::clone(slot);
        let timeout = self.idle_stop_timeout;
        let handle = tokio::spawn(async move {
            tokio::time::sleep(timeout).await;
            if manager.shutting_down.load(Ordering::Acquire) {
                return;
            }
            let (shutdown_gen, detached) = {
                let mut surfaces = write_lock(&manager.surfaces);
                let mut registry = mutex_lock(&manager.resources);
                let mut inner = write_lock(&target_slot.inner);
                if inner.idle_gen != expected_gen
                    || count_active_viewers(&inner.viewers) > 0
                    || inner.state.is_terminal()
                    || inner.shutdown_flag
                {
                    return;
                }
                inner.shutdown_flag = true;
                inner.state = LiveSurfaceState::Ended;
                inner.pause_reason = None;
                inner.control_owner = LiveSurfaceControlOwnerKind::None;
                inner.control_owner_viewer_id = None;
                inner.control_owner_label = None;
                inner.control_epoch = inner.control_epoch.saturating_add(1);
                inner.reason_code = Some("idle_timeout".to_owned());
                inner.message = Some("Live surface closed after zero active viewers.".to_owned());
                target_slot.frame_tx.send_replace(None);
                surfaces.remove(&target_slot.surface_id);
                let detached = std::mem::take(&mut inner.resources);
                registry.release_for_surface(&target_slot.surface_id, &detached);
                (inner.generation, detached)
            };
            manager
                .release_mobile_leases_for_surfaces(std::slice::from_ref(&target_slot.surface_id));
            manager.revoke_tickets_for_surface(&target_slot.surface_id);
            let _ = target_slot.control_tx.send(LiveSurfaceBroadcast::Shutdown {
                surface_id: target_slot.surface_id.clone(),
                generation: shutdown_gen,
                reason_code: "idle_timeout".to_owned(),
                message: "Live surface closed after zero active viewers.".to_owned(),
            });
            let profiles_root = manager.profiles_root();
            manager
                .finalize_resources_async(detached, profiles_root)
                .await;
        });
        slot.set_idle_task(handle);
    }

    pub async fn shutdown(&self) {
        self.shutting_down.store(true, Ordering::Release);
        mutex_lock(&self.tickets).clear();
        mutex_lock(&self.mobile_active_leases).clear();
        let removed: Vec<(Arc<LiveSurfaceSlot>, SlotResources)> = {
            let mut map = write_lock(&self.surfaces);
            let mut registry = mutex_lock(&self.resources);
            let slots: Vec<Arc<LiveSurfaceSlot>> =
                std::mem::take(&mut *map).into_values().collect();
            let mut out = Vec::with_capacity(slots.len());
            for slot in slots {
                let detached = {
                    let mut inner = write_lock(&slot.inner);
                    std::mem::take(&mut inner.resources)
                };
                out.push((slot, detached));
            }
            registry.device_claims.clear();
            registry.port_claims.clear();
            registry.profile_dir_claims.clear();
            out
        };
        let profiles_root = self.profiles_root();
        for (slot, detached) in removed {
            slot.close_and_broadcast("server_shutdown", "Server is shutting down.");
            self.finalize_resources_async(detached, profiles_root.clone())
                .await;
        }
    }
}

fn ticket_binding_matches(
    verified: &VerifiedLiveSurfaceTicket,
    expected_ingress: &TicketBinding,
    request_host: Option<&str>,
) -> bool {
    match (&verified.binding, expected_ingress) {
        (TicketBinding::Local, TicketBinding::Local) => match verified.mobile_bound_host.as_deref()
        {
            Some(bound) => request_host.is_some_and(|req| tailnet_hosts_match(bound, req)),
            None => true,
        },
        (
            TicketBinding::TailscaleServe { bound_host },
            TicketBinding::TailscaleServe {
                bound_host: expected_host,
            },
        ) => {
            tailnet_hosts_match(bound_host, expected_host)
                && request_host.is_some_and(|req| tailnet_hosts_match(bound_host, req))
                && verified
                    .mobile_bound_host
                    .as_deref()
                    .is_none_or(|mobile_host| tailnet_hosts_match(mobile_host, expected_host))
        }
        (
            TicketBinding::SshAttach { bound_origin },
            TicketBinding::SshAttach {
                bound_origin: expected_origin,
            },
        ) => !expected_origin.is_empty() && bound_origin == expected_origin,
        _ => false,
    }
}

fn count_active_viewers(viewers: &BTreeMap<String, ViewerPresence>) -> u32 {
    viewers.values().filter(|v| !v.paused).count() as u32
}

fn default_surface_metadata(
    req: &CreateLiveSurfaceRequest,
) -> (String, Option<String>, LiveSurfaceActionCapabilities) {
    match req.kind {
        LiveSurfaceKind::Android => (
            req.target_id
                .clone()
                .unwrap_or_else(|| "Android Emulator".to_owned()),
            Some("Android emulator".to_owned()),
            LiveSurfaceActionCapabilities {
                tap: true,
                swipe: true,
                unicode_text: false,
                home: true,
                back: true,
                enter: true,
            },
        ),
        LiveSurfaceKind::Ios => (
            req.target_id
                .clone()
                .unwrap_or_else(|| "iOS Simulator".to_owned()),
            Some("iOS simulator".to_owned()),
            LiveSurfaceActionCapabilities {
                tap: true,
                swipe: true,
                unicode_text: false,
                home: true,
                back: false,
                enter: true,
            },
        ),
        LiveSurfaceKind::Chrome => (
            "Chrome".to_owned(),
            req.url
                .as_deref()
                .and_then(|u| u.split("://").nth(1).or(Some(u)))
                .map(ToString::to_string),
            LiveSurfaceActionCapabilities {
                tap: true,
                swipe: true,
                unicode_text: true,
                home: true,
                back: true,
                enter: true,
            },
        ),
        LiveSurfaceKind::Unknown => (
            "Unknown".to_owned(),
            None,
            LiveSurfaceActionCapabilities::default(),
        ),
    }
}

fn generate_live_surface_ticket() -> String {
    let mut bytes = [0u8; 32];
    if getrandom::fill(&mut bytes).is_err() {
        let fallback = Uuid::new_v4();
        let fallback2 = Uuid::new_v4();
        bytes[..16].copy_from_slice(fallback.as_bytes());
        bytes[16..].copy_from_slice(fallback2.as_bytes());
    }
    let mut out = String::with_capacity(LIVE_SURFACE_TICKET_PREFIX.len() + 64);
    out.push_str(LIVE_SURFACE_TICKET_PREFIX);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn sha256_bytes(input: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(input);
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest[..32]);
    out
}

fn tailnet_hosts_match(left: &str, right: &str) -> bool {
    normalize_tailnet_host(left) == normalize_tailnet_host(right)
}

fn normalize_tailnet_host(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    lower.strip_suffix(":443").unwrap_or(&lower).to_owned()
}

fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn is_safe_child_pid(pid: u32) -> bool {
    pid > 1 && pid != std::process::id()
}

fn session_dir_hash(session_id: &str) -> String {
    let digest = sha256_bytes(session_id.as_bytes());
    let mut out = String::with_capacity(16);
    for byte in &digest[..8] {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn build_session_surface_profile_dir(root: &Path, session_id: &str, surface_id: &str) -> PathBuf {
    root.join(session_dir_hash(session_id)).join(surface_id)
}

fn create_private_dir_no_symlink(path: &Path) -> io::Result<()> {
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "parent directory traversal is not allowed",
        ));
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "refusing symlink directory",
            ));
        }
        Ok(meta) if !meta.is_dir() => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "profile path exists and is not a directory",
            ));
        }
        Ok(_) => return Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn normalize_and_validate_profile_dir(dir: &Path) -> LiveSurfaceResult<PathBuf> {
    if dir.as_os_str().is_empty()
        || !dir.is_absolute()
        || dir.components().any(|c| matches!(c, Component::ParentDir))
    {
        return Err(LiveSurfaceError::bad_request(
            LIVE_SURFACE_ERROR_INVALID_INPUT,
            "Profile directory must be an absolute normalized path.",
        ));
    }
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.file_type().is_symlink() => Err(LiveSurfaceError::bad_request(
            LIVE_SURFACE_ERROR_INVALID_INPUT,
            "Profile directory must not be a symlink.",
        )),
        Ok(_) => fs::canonicalize(dir).map_err(|_| {
            LiveSurfaceError::bad_request(
                LIVE_SURFACE_ERROR_INVALID_INPUT,
                "Could not resolve profile directory.",
            )
        }),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let parent = dir.parent().ok_or_else(|| {
                LiveSurfaceError::bad_request(
                    LIVE_SURFACE_ERROR_INVALID_INPUT,
                    "Profile directory must have a parent.",
                )
            })?;
            let name = dir.file_name().ok_or_else(|| {
                LiveSurfaceError::bad_request(
                    LIVE_SURFACE_ERROR_INVALID_INPUT,
                    "Profile directory must have a leaf name.",
                )
            })?;
            let parent_canon = fs::canonicalize(parent).map_err(|_| {
                LiveSurfaceError::bad_request(
                    LIVE_SURFACE_ERROR_INVALID_INPUT,
                    "Profile directory parent does not exist.",
                )
            })?;
            Ok(parent_canon.join(name))
        }
        Err(_) => Err(LiveSurfaceError::bad_request(
            LIVE_SURFACE_ERROR_INVALID_INPUT,
            "Could not inspect profile directory.",
        )),
    }
}

fn is_strictly_inside_root(root: &Path, candidate: &Path) -> bool {
    if candidate
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return false;
    }
    candidate != root && candidate.starts_with(root)
}

fn remove_owned_profile_dir(profiles_root: Option<&Path>, path: &Path) -> bool {
    let Some(root) = profiles_root else {
        return false;
    };
    if !is_strictly_inside_root(root, path) {
        return false;
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => return false,
        Ok(meta) if !meta.is_dir() => return false,
        Ok(_) => {}
        Err(_) => return false,
    }
    let removed = fs::remove_dir_all(path).is_ok();
    if removed
        && let Some(parent) = path.parent()
        && is_strictly_inside_root(root, parent)
    {
        let _ = fs::remove_dir(parent);
    }
    removed
}

fn kill_target_arg(proc_entry: OwnedChildProcess) -> String {
    if proc_entry.is_process_group_leader {
        format!("-{}", proc_entry.pid)
    } else {
        proc_entry.pid.to_string()
    }
}

#[cfg(unix)]
async fn kill_signal_async(signal: &str, target: &str) -> bool {
    let mut cmd = tokio::process::Command::new("/bin/kill");
    cmd.args([signal, "--", target])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    tokio::time::timeout(PROCESS_KILL_TIMEOUT, cmd.status())
        .await
        .ok()
        .and_then(Result::ok)
        .is_some_and(|status| status.success())
}

#[cfg(unix)]
fn kill_signal_sync(signal: &str, target: &str) -> bool {
    std::process::Command::new("/bin/kill")
        .args([signal, "--", target])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

async fn terminate_owned_processes_async(processes: &[OwnedChildProcess]) -> Vec<u32> {
    let mut seen = Vec::new();
    for &proc_entry in processes {
        if !is_safe_child_pid(proc_entry.pid) || seen.contains(&proc_entry.pid) {
            continue;
        }
        seen.push(proc_entry.pid);
        #[cfg(unix)]
        {
            let target = kill_target_arg(proc_entry);
            let _ = kill_signal_async("-TERM", &target).await;
            let deadline = Instant::now() + PROCESS_TERM_WAIT;
            let mut still_alive = kill_signal_async("-0", &target).await;
            while still_alive && Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(20)).await;
                still_alive = kill_signal_async("-0", &target).await;
            }
            if still_alive {
                let _ = kill_signal_async("-KILL", &target).await;
            }
        }
    }
    seen
}

fn terminate_owned_processes_sync(processes: &[OwnedChildProcess]) -> Vec<u32> {
    let mut seen = Vec::new();
    for &proc_entry in processes {
        if !is_safe_child_pid(proc_entry.pid) || seen.contains(&proc_entry.pid) {
            continue;
        }
        seen.push(proc_entry.pid);
        #[cfg(unix)]
        {
            let target = kill_target_arg(proc_entry);
            let _ = kill_signal_sync("-TERM", &target);
            let deadline = Instant::now() + PROCESS_TERM_WAIT;
            let mut still_alive = kill_signal_sync("-0", &target);
            while still_alive && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
                still_alive = kill_signal_sync("-0", &target);
            }
            if still_alive {
                let _ = kill_signal_sync("-KILL", &target);
            }
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;
    use af_protocol::live_surface::{
        LiveSurfaceFrameCodec, LiveSurfaceNormalizedPoint, decode_live_surface_frame,
    };

    #[test]
    fn ticket_is_single_use_ingress_bound_and_never_consumed_on_failed_session_check() {
        let mgr = Arc::new(LiveSurfaceSessionManager::new());
        let created = mgr
            .create_surface(
                "sess-1",
                CreateLiveSurfaceRequest {
                    kind: LiveSurfaceKind::Android,
                    target_id: Some("avd-pixel-10".to_owned()),
                    viewer_mode: Some(LiveSurfaceViewerMode::Pip),
                    max_fps: Some(15),
                    url: None,
                },
                true,
            )
            .expect("create");
        let ts_binding = TicketBinding::TailscaleServe {
            bound_host: "host.tailnet.ts.net".to_owned(),
        };
        let issued = mgr
            .issue_ticket(
                &created.surface_id,
                "mobile:readonly",
                true,
                Some("mob-1".to_owned()),
                Some("host.tailnet.ts.net".to_owned()),
                ts_binding.clone(),
            )
            .expect("issue");
        assert!(issued.has_dedicated_scope());
        assert_eq!(issued.ticket_scope, LIVE_SURFACE_TICKET_SCOPE);
        assert_eq!(issued.ttl_secs, LIVE_SURFACE_DEFAULT_TICKET_TTL_SECS);
        assert!(!issued.can_control);
        assert!(issued.ticket.starts_with(LIVE_SURFACE_TICKET_PREFIX));
        assert!(
            mgr.take_ticket_for_ingress(
                &issued.ticket,
                &created.surface_id,
                &TicketBinding::Local,
                None,
                |_| true,
            )
            .is_none()
        );
        assert!(
            mgr.take_ticket_for_ingress(
                &issued.ticket,
                &created.surface_id,
                &TicketBinding::SshAttach {
                    bound_origin: "http://127.0.0.1:4311".to_owned(),
                },
                None,
                |_| true,
            )
            .is_none()
        );
        assert!(
            mgr.take_ticket_for_ingress(
                &issued.ticket,
                "surf-wrong",
                &ts_binding,
                Some("host.tailnet.ts.net"),
                |_| true,
            )
            .is_none()
        );
        assert!(
            mgr.take_ticket_for_ingress(
                &issued.ticket,
                &created.surface_id,
                &ts_binding,
                Some("evil.ts.net"),
                |_| true,
            )
            .is_none()
        );
        assert!(
            mgr.take_ticket_for_ingress(
                &issued.ticket,
                &created.surface_id,
                &ts_binding,
                Some("host.tailnet.ts.net"),
                |_| false,
            )
            .is_none()
        );
        let verified = mgr
            .take_ticket_for_ingress(
                &issued.ticket,
                &created.surface_id,
                &ts_binding,
                Some("host.tailnet.ts.net"),
                |_| true,
            )
            .expect("valid ticket not consumed by prior failed checks");
        assert!(!verified.can_control);
        assert!(!format!("{verified:?}").contains(&issued.ticket));
        assert!(
            mgr.take_ticket_for_ingress(
                &issued.ticket,
                &created.surface_id,
                &ts_binding,
                Some("host.tailnet.ts.net"),
                |_| true,
            )
            .is_none()
        );
    }

    #[tokio::test]
    async fn control_epoch_fencing_and_readonly_denial_and_frame_pacing() {
        let mgr = Arc::new(LiveSurfaceSessionManager::new());
        let created = mgr
            .create_surface(
                "sess-1",
                CreateLiveSurfaceRequest {
                    kind: LiveSurfaceKind::Ios,
                    target_id: Some("sim-iphone-17".to_owned()),
                    viewer_mode: Some(LiveSurfaceViewerMode::MobileSingle),
                    max_fps: Some(15),
                    url: None,
                },
                true,
            )
            .expect("create");
        let slot = mgr.get_slot(&created.surface_id).expect("slot");
        let mut viewer_a = mgr
            .register_viewer(
                &slot,
                "mobile:standard",
                true,
                LiveSurfaceViewerMode::Docked,
                Some(15),
                Some("mob-std".to_owned()),
            )
            .expect("viewer a");
        let viewer_ro = mgr
            .register_viewer(
                &slot,
                "mobile:readonly",
                false,
                LiveSurfaceViewerMode::Docked,
                Some(15),
                Some("mob-ro".to_owned()),
            )
            .expect("viewer ro");

        let ro_claim = slot
            .claim_control(
                &viewer_ro.viewer_id,
                false,
                &ControlAcquire {
                    request_id: "r1".to_owned(),
                    expected_epoch: Some(1),
                },
            )
            .expect_err("readonly denied");
        assert_eq!(ro_claim.code, LIVE_SURFACE_ERROR_FORBIDDEN);

        let claimed = slot
            .claim_control(
                &viewer_a.viewer_id,
                true,
                &ControlAcquire {
                    request_id: "r2".to_owned(),
                    expected_epoch: Some(1),
                },
            )
            .expect("claim ok");
        assert_eq!(claimed.control_epoch, 2);

        let stale = slot
            .dispatch_input(
                &viewer_a.viewer_id,
                true,
                &ControlInput {
                    input_id: "i1".to_owned(),
                    control_epoch: Some(1),
                    is_composing: Some(false),
                    action: LiveSurfaceInputAction::Tap {
                        point: LiveSurfaceNormalizedPoint { x: 0.5, y: 0.5 },
                    },
                },
                None,
            )
            .await
            .expect_err("stale rejected");
        assert_eq!(stale.code, LIVE_SURFACE_ERROR_STALE_CONTROL_EPOCH);

        let back_ack = slot
            .dispatch_input(
                &viewer_a.viewer_id,
                true,
                &ControlInput {
                    input_id: "i2".to_owned(),
                    control_epoch: Some(2),
                    is_composing: Some(false),
                    action: LiveSurfaceInputAction::Key {
                        key: LiveSurfaceKey::Back,
                    },
                },
                None,
            )
            .await
            .expect("back ack");
        assert!(!back_ack.accepted);
        assert_eq!(back_ack.reason_code.as_deref(), Some("unsupported_action"));

        let mk_hdr = |generation: u64, seq: u64| LiveSurfaceFrameHeader {
            version: LIVE_SURFACE_FRAME_VERSION,
            codec: LiveSurfaceFrameCodec::Jpeg,
            rotation_deg: 0,
            generation,
            frame_seq: seq,
            timestamp_ms: 1798296720000 + seq,
            width: 1080,
            height: 2400,
        };
        let f1 = viewer_a
            .on_frame(mk_hdr(1, 1), Arc::from(vec![0xff, 0xd8, 0x01]))
            .expect("f1 sent immediately");
        let (h1, p1) = decode_live_surface_frame(&f1).expect("decode f1");
        assert_eq!(h1.frame_seq, 1);
        assert_eq!(p1, &[0xff, 0xd8, 0x01]);
        assert!(
            viewer_a
                .on_frame(mk_hdr(1, 2), Arc::from(vec![0xff, 0xd8, 0x02]))
                .is_none()
        );
        assert!(
            viewer_a
                .on_frame(mk_hdr(1, 3), Arc::from(vec![0xff, 0xd8, 0x03]))
                .is_none()
        );
        assert_eq!(viewer_a.dropped_frames(), 1);
        assert!(
            viewer_a
                .on_ack(&FrameAck {
                    generation: 1,
                    frame_seq: 99,
                    dropped_since_last: None,
                })
                .is_none()
        );
        let flushed = viewer_a
            .on_ack(&FrameAck {
                generation: 1,
                frame_seq: 1,
                dropped_since_last: Some(1),
            })
            .expect("flushes latest frame 3");
        let (h3, _) = decode_live_surface_frame(&flushed).expect("decode f3");
        assert_eq!(h3.frame_seq, 3);
    }

    #[test]
    fn surface_limits_enforce_per_session_and_total_caps() {
        let mgr = LiveSurfaceSessionManager::new().with_limits(2, 3);
        let req = CreateLiveSurfaceRequest {
            kind: LiveSurfaceKind::Chrome,
            target_id: None,
            viewer_mode: Some(LiveSurfaceViewerMode::Pip),
            max_fps: Some(10),
            url: None,
        };
        assert!(mgr.create_surface("s1", req.clone(), true).is_ok());
        assert!(mgr.create_surface("s1", req.clone(), true).is_ok());
        let session_cap_err = mgr
            .create_surface("s1", req.clone(), true)
            .expect_err("per session limit");
        assert_eq!(session_cap_err.status, StatusCode::TOO_MANY_REQUESTS);
        assert!(mgr.create_surface("s2", req.clone(), true).is_ok());
        let total_cap_err = mgr
            .create_surface("s2", req, true)
            .expect_err("total limit");
        assert_eq!(total_cap_err.status, StatusCode::TOO_MANY_REQUESTS);
    }

    #[test]
    fn per_session_profile_dir_and_port_isolation_and_conflict_rejection() {
        let root = std::env::temp_dir().join(format!("af-ls-iso-{}", Uuid::new_v4().simple()));
        let mgr = LiveSurfaceSessionManager::new();
        let canonical_root = mgr.set_profiles_root(root.clone()).expect("profiles root");
        let chrome_req = CreateLiveSurfaceRequest {
            kind: LiveSurfaceKind::Chrome,
            target_id: None,
            viewer_mode: Some(LiveSurfaceViewerMode::Docked),
            max_fps: Some(15),
            url: Some("http://localhost:5173".to_owned()),
        };
        let a = mgr
            .create_surface("sess-iso-a", chrome_req.clone(), true)
            .expect("create a");
        let b = mgr
            .create_surface("sess-iso-b", chrome_req, true)
            .expect("create b");

        let snap_a = mgr
            .surface_isolation_snapshot(&a.surface_id)
            .expect("snap a");
        let snap_b = mgr
            .surface_isolation_snapshot(&b.surface_id)
            .expect("snap b");
        let dir_a = snap_a.profile_dir.expect("dir a");
        let dir_b = snap_b.profile_dir.expect("dir b");
        let port_a = snap_a.allocated_port.expect("port a");
        let port_b = snap_b.allocated_port.expect("port b");

        assert_ne!(dir_a, dir_b);
        assert!(dir_a.starts_with(&canonical_root));
        assert!(dir_b.starts_with(&canonical_root));
        assert!(dir_a.is_dir());
        assert!(dir_b.is_dir());
        assert!(port_a > 0);
        assert!(port_b > 0);
        assert_ne!(port_a, port_b);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode_a = fs::metadata(&dir_a).expect("meta a").permissions().mode() & 0o777;
            let mode_b = fs::metadata(&dir_b).expect("meta b").permissions().mode() & 0o777;
            assert_eq!(mode_a, 0o700);
            assert_eq!(mode_b, 0o700);
        }

        let port_err = mgr
            .claim_port(&b.surface_id, port_a)
            .expect_err("port collision");
        assert_eq!(port_err.status, StatusCode::CONFLICT);
        assert_eq!(port_err.code, LIVE_SURFACE_ERROR_PORT_IN_USE);

        let dir_err = mgr
            .register_profile_dir(&b.surface_id, dir_a.clone(), true)
            .expect_err("profile collision");
        assert_eq!(dir_err.status, StatusCode::CONFLICT);
        assert_eq!(dir_err.code, LIVE_SURFACE_ERROR_PROFILE_IN_USE);

        let outside = std::env::temp_dir().join(format!("af-ls-out-{}", Uuid::new_v4().simple()));
        let outside_err = mgr
            .register_profile_dir(&b.surface_id, outside, true)
            .expect_err("owned outside root rejected");
        assert_eq!(outside_err.status, StatusCode::BAD_REQUEST);

        mgr.delete_surface(&a.surface_id).expect("delete a");
        assert!(!dir_a.exists());
        assert!(dir_b.exists());
        mgr.claim_port(&b.surface_id, port_a)
            .expect("released port reusable");

        mgr.delete_surface(&b.surface_id).expect("delete b");
        assert!(!dir_b.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn device_exclusive_occupancy_returns_in_use_and_releases_on_close() {
        let mgr = LiveSurfaceSessionManager::new();
        let android_a = mgr
            .create_surface(
                "sess-dev-a",
                CreateLiveSurfaceRequest {
                    kind: LiveSurfaceKind::Android,
                    target_id: Some("emulator-5554".to_owned()),
                    viewer_mode: Some(LiveSurfaceViewerMode::MobileSingle),
                    max_fps: Some(15),
                    url: None,
                },
                true,
            )
            .expect("android a");
        assert!(mgr.is_device_in_use(LiveSurfaceKind::Android, "emulator-5554"));
        assert!(mgr.is_device_in_use(LiveSurfaceKind::Android, "EMULATOR-5554"));

        let conflict = mgr
            .create_surface(
                "sess-dev-b",
                CreateLiveSurfaceRequest {
                    kind: LiveSurfaceKind::Android,
                    target_id: Some("EMULATOR-5554".to_owned()),
                    viewer_mode: Some(LiveSurfaceViewerMode::Docked),
                    max_fps: Some(15),
                    url: None,
                },
                true,
            )
            .expect_err("must reject duplicate device");
        assert_eq!(conflict.status, StatusCode::CONFLICT);
        assert_eq!(conflict.code, LIVE_SURFACE_ERROR_IN_USE);
        assert!(conflict.message.contains("사용 중"));
        assert!(!conflict.message.contains("sess-dev-a"));
        assert!(!conflict.message.contains(&android_a.surface_id));

        let same_session_conflict = mgr
            .create_surface(
                "sess-dev-a",
                CreateLiveSurfaceRequest {
                    kind: LiveSurfaceKind::Android,
                    target_id: Some("emulator-5554".to_owned()),
                    viewer_mode: Some(LiveSurfaceViewerMode::MobileSingle),
                    max_fps: Some(15),
                    url: None,
                },
                true,
            )
            .expect_err("same session duplicate rejected");
        assert_eq!(same_session_conflict.status, StatusCode::CONFLICT);
        assert_eq!(same_session_conflict.code, LIVE_SURFACE_ERROR_IN_USE);
        let slot_a = mgr.get_slot(&android_a.surface_id).expect("slot a");
        assert_eq!(slot_a.current_state(), LiveSurfaceState::Live);

        let ios_b = mgr
            .create_surface(
                "sess-dev-b",
                CreateLiveSurfaceRequest {
                    kind: LiveSurfaceKind::Ios,
                    target_id: Some("Sim-17-UUID".to_owned()),
                    viewer_mode: Some(LiveSurfaceViewerMode::Pip),
                    max_fps: Some(15),
                    url: None,
                },
                true,
            )
            .expect("ios b");
        let ios_conflict = mgr
            .create_surface(
                "sess-dev-a",
                CreateLiveSurfaceRequest {
                    kind: LiveSurfaceKind::Ios,
                    target_id: Some("sim-17-uuid".to_owned()),
                    viewer_mode: Some(LiveSurfaceViewerMode::Pip),
                    max_fps: Some(15),
                    url: None,
                },
                true,
            )
            .expect_err("ios conflict");
        assert_eq!(ios_conflict.code, LIVE_SURFACE_ERROR_IN_USE);

        let pid1_err = mgr
            .register_owned_process(&android_a.surface_id, 1, true)
            .expect_err("pid 1 refused");
        assert_eq!(pid1_err.status, StatusCode::BAD_REQUEST);
        let self_err = mgr
            .register_owned_process(&android_a.surface_id, std::process::id(), false)
            .expect_err("self pid refused");
        assert_eq!(self_err.status, StatusCode::BAD_REQUEST);

        mgr.delete_surface(&android_a.surface_id).expect("delete a");
        assert!(!mgr.is_device_in_use(LiveSurfaceKind::Android, "emulator-5554"));
        let android_b = mgr
            .create_surface(
                "sess-dev-b",
                CreateLiveSurfaceRequest {
                    kind: LiveSurfaceKind::Android,
                    target_id: Some("emulator-5554".to_owned()),
                    viewer_mode: Some(LiveSurfaceViewerMode::Docked),
                    max_fps: Some(15),
                    url: None,
                },
                true,
            )
            .expect("reacquire after release");
        assert_eq!(android_b.session_id, "sess-dev-b");
        mgr.delete_surface(&ios_b.surface_id).expect("delete ios b");
        mgr.delete_surface(&android_b.surface_id)
            .expect("delete android b");
    }

    #[tokio::test]
    async fn cleanup_session_terminates_only_target_process_group_and_preserves_other_session() {
        let root = std::env::temp_dir().join(format!("af-ls-clean-{}", Uuid::new_v4().simple()));
        let mgr = Arc::new(LiveSurfaceSessionManager::new());
        mgr.set_profiles_root(root.clone()).expect("profiles root");

        let surf_a = mgr
            .create_surface(
                "sess-clean-a",
                CreateLiveSurfaceRequest {
                    kind: LiveSurfaceKind::Android,
                    target_id: Some("avd-clean-a".to_owned()),
                    viewer_mode: Some(LiveSurfaceViewerMode::Docked),
                    max_fps: Some(15),
                    url: None,
                },
                true,
            )
            .expect("surf a");
        let surf_b = mgr
            .create_surface(
                "sess-clean-b",
                CreateLiveSurfaceRequest {
                    kind: LiveSurfaceKind::Android,
                    target_id: Some("avd-clean-b".to_owned()),
                    viewer_mode: Some(LiveSurfaceViewerMode::Docked),
                    max_fps: Some(15),
                    url: None,
                },
                true,
            )
            .expect("surf b");

        let dir_a = mgr
            .surface_isolation_snapshot(&surf_a.surface_id)
            .expect("snap a")
            .profile_dir
            .expect("dir a");
        let dir_b = mgr
            .surface_isolation_snapshot(&surf_b.surface_id)
            .expect("snap b")
            .profile_dir
            .expect("dir b");

        let ticket_a = mgr
            .issue_ticket(
                &surf_a.surface_id,
                "desktop_owner",
                true,
                None,
                None,
                TicketBinding::Local,
            )
            .expect("ticket a");
        let ticket_b = mgr
            .issue_ticket(
                &surf_b.surface_id,
                "desktop_owner",
                true,
                None,
                None,
                TicketBinding::Local,
            )
            .expect("ticket b");

        let mut cmd_a = tokio::process::Command::new("sleep");
        cmd_a.arg("60").kill_on_drop(true);
        #[cfg(unix)]
        cmd_a.process_group(0);
        let mut child_a = cmd_a.spawn().expect("spawn child a");
        let pid_a = child_a.id().expect("pid a");

        let mut cmd_b = tokio::process::Command::new("sleep");
        cmd_b.arg("60").kill_on_drop(true);
        #[cfg(unix)]
        cmd_b.process_group(0);
        let mut child_b = cmd_b.spawn().expect("spawn child b");
        let pid_b = child_b.id().expect("pid b");

        mgr.register_owned_process(&surf_a.surface_id, pid_a, true)
            .expect("reg a");
        mgr.register_owned_process(&surf_b.surface_id, pid_b, true)
            .expect("reg b");

        let report = mgr
            .cleanup_session_async("sess-clean-a", "session_archived", "archived")
            .await;
        assert_eq!(report.closed_surfaces, 1);
        assert_eq!(report.revoked_tickets, 1);
        assert_eq!(report.released_devices, 1);
        assert_eq!(report.removed_profiles, 1);
        assert_eq!(report.terminated_pids, vec![pid_a]);

        let wait_a = tokio::time::timeout(Duration::from_secs(2), child_a.wait())
            .await
            .expect("child a exit timeout")
            .expect("child a wait");
        assert!(!wait_a.success());
        assert!(!dir_a.exists());
        assert!(mgr.get_slot(&surf_a.surface_id).is_none());
        assert!(!mgr.is_device_in_use(LiveSurfaceKind::Android, "avd-clean-a"));
        assert!(
            mgr.take_ticket_for_ingress(
                &ticket_a.ticket,
                &surf_a.surface_id,
                &TicketBinding::Local,
                None,
                |_| true,
            )
            .is_none()
        );

        assert!(child_b.try_wait().expect("try_wait b").is_none());
        assert!(dir_b.exists());
        assert!(mgr.get_slot(&surf_b.surface_id).is_some());
        assert!(mgr.is_device_in_use(LiveSurfaceKind::Android, "avd-clean-b"));
        assert!(
            mgr.take_ticket_for_ingress(
                &ticket_b.ticket,
                &surf_b.surface_id,
                &TicketBinding::Local,
                None,
                |_| true,
            )
            .is_some()
        );

        mgr.shutdown().await;
        let _ = tokio::time::timeout(Duration::from_secs(2), child_b.wait()).await;
        assert!(!dir_b.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn idle_timeout_releases_device_port_and_profile_dir() {
        let root = std::env::temp_dir().join(format!("af-ls-idle-{}", Uuid::new_v4().simple()));
        let mgr = Arc::new(LiveSurfaceSessionManager::with_timeouts(
            Duration::from_millis(60),
            Duration::from_secs(30),
        ));
        mgr.set_profiles_root(root.clone()).expect("profiles root");
        let surf = mgr
            .create_surface(
                "sess-idle",
                CreateLiveSurfaceRequest {
                    kind: LiveSurfaceKind::Chrome,
                    target_id: Some("chrome-idle-1".to_owned()),
                    viewer_mode: Some(LiveSurfaceViewerMode::Pip),
                    max_fps: Some(15),
                    url: Some("http://localhost:4173".to_owned()),
                },
                true,
            )
            .expect("create idle surf");
        let snap = mgr
            .surface_isolation_snapshot(&surf.surface_id)
            .expect("snap");
        let dir = snap.profile_dir.expect("dir");
        let port = snap.allocated_port.expect("port");
        let slot = mgr.get_slot(&surf.surface_id).expect("slot");
        let viewer = mgr
            .register_viewer(
                &slot,
                "desktop_owner",
                true,
                LiveSurfaceViewerMode::Pip,
                Some(15),
                None,
            )
            .expect("viewer");
        mgr.unregister_viewer(&slot, &viewer.viewer_id);

        let deadline = Instant::now() + Duration::from_secs(2);
        while mgr.get_slot(&surf.surface_id).is_some() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(mgr.get_slot(&surf.surface_id).is_none());
        assert!(!mgr.is_device_in_use(LiveSurfaceKind::Chrome, "chrome-idle-1"));
        assert!(!dir.exists());

        let next = mgr
            .create_surface(
                "sess-idle-2",
                CreateLiveSurfaceRequest {
                    kind: LiveSurfaceKind::Chrome,
                    target_id: Some("chrome-idle-1".to_owned()),
                    viewer_mode: Some(LiveSurfaceViewerMode::Pip),
                    max_fps: Some(15),
                    url: None,
                },
                true,
            )
            .expect("reacquire after idle timeout");
        mgr.claim_port(&next.surface_id, port)
            .expect("port released on idle timeout");
        mgr.shutdown().await;
        let _ = fs::remove_dir_all(&root);
    }
}
