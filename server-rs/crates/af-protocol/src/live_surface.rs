use std::fmt;

use serde::{Deserialize, Serialize};

pub const LIVE_SURFACE_CONTRACT_SCHEMA: u32 = 1;
pub const LIVE_SURFACE_FRAME_MAGIC: [u8; 4] = *b"AFLS";
pub const LIVE_SURFACE_FRAME_VERSION: u8 = 1;
pub const LIVE_SURFACE_FRAME_HEADER_LEN: usize = 36;
pub const LIVE_SURFACE_MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
pub const LIVE_SURFACE_MAX_ID_LEN: usize = 128;
pub const LIVE_SURFACE_MAX_TEXT_BYTES: usize = 4_096;
pub const LIVE_SURFACE_MAX_URL_LEN: usize = 2_048;
pub const LIVE_SURFACE_MIN_FPS: u8 = 1;
pub const LIVE_SURFACE_MAX_FPS: u8 = 30;
pub const LIVE_SURFACE_IDLE_CAPTURE_STOP_MS: u64 = 2_000;
pub const LIVE_SURFACE_DEFAULT_TICKET_TTL_SECS: u64 = 30;
pub const LIVE_SURFACE_MAX_IN_FLIGHT_FRAMES_PER_VIEWER: u32 = 1;
pub const LIVE_SURFACE_MOBILE_MAX_OPEN_DEVICES: u8 = 1;

pub const LIVE_SURFACE_WS_PATH: &str = "/ws/live-surface";
pub const LEGACY_BROWSER_WS_PATH: &str = "/ws/browser";
pub const LIVE_SURFACE_TICKET_SCOPE: &str = "live_surface";

pub const CAP_LIVE_SURFACE: &str = "live.surface";
pub const CAP_LIVE_ANDROID: &str = "live.android";
pub const CAP_LIVE_IOS: &str = "live.ios";
pub const CAP_LIVE_CHROME: &str = "live.chrome";
pub const CAP_LIVE_REMOTE_CONTROL: &str = "live.remote_control";
pub const LIVE_SURFACE_CAPABILITY_KEYS: &[&str] = &[
    CAP_LIVE_SURFACE,
    CAP_LIVE_ANDROID,
    CAP_LIVE_IOS,
    CAP_LIVE_CHROME,
    CAP_LIVE_REMOTE_CONTROL,
];

pub const LIVE_SURFACE_ERROR_FORBIDDEN: &str = "forbidden";
pub const LIVE_SURFACE_ERROR_STALE_CONTROL_EPOCH: &str = "stale_control_epoch";
pub const LIVE_SURFACE_ERROR_CONTROL_NOT_HELD: &str = "control_not_held";
pub const LIVE_SURFACE_ERROR_DEVICE_LOCKED: &str = "device_locked";
pub const LIVE_SURFACE_ERROR_TICKET_INVALID: &str = "invalid_live_surface_ticket";
pub const LIVE_SURFACE_ERROR_INVALID_INPUT: &str = "invalid_input";
pub const LIVE_SURFACE_ERROR_VIEWER_LIMIT: &str = "mobile_single_surface_limit";
pub const LIVE_SURFACE_ERROR_SENSITIVE_SCREEN: &str = "sensitive_screen_redacted";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveSurfaceKind {
    Android,
    Ios,
    Chrome,
    #[serde(other)]
    Unknown,
}

impl LiveSurfaceKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::Ios => "ios",
            Self::Chrome => "chrome",
            Self::Unknown => "unknown",
        }
    }

    pub const fn capability_key(self) -> Option<&'static str> {
        match self {
            Self::Android => Some(CAP_LIVE_ANDROID),
            Self::Ios => Some(CAP_LIVE_IOS),
            Self::Chrome => Some(CAP_LIVE_CHROME),
            Self::Unknown => None,
        }
    }

    pub const fn supports_back_button(self) -> bool {
        matches!(self, Self::Android | Self::Chrome)
    }
}

impl fmt::Display for LiveSurfaceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveSurfaceState {
    Starting,
    Live,
    Paused,
    Reconnecting,
    Ended,
    Error,
    #[serde(other)]
    Unknown,
}

impl LiveSurfaceState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Live => "live",
            Self::Paused => "paused",
            Self::Reconnecting => "reconnecting",
            Self::Ended => "ended",
            Self::Error => "error",
            Self::Unknown => "unknown",
        }
    }

    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Ended | Self::Error)
    }

    pub const fn can_transition_to(self, next: Self) -> bool {
        match self {
            Self::Starting => matches!(next, Self::Live | Self::Paused | Self::Ended | Self::Error),
            Self::Live => matches!(
                next,
                Self::Paused | Self::Reconnecting | Self::Ended | Self::Error
            ),
            Self::Paused => matches!(
                next,
                Self::Live | Self::Reconnecting | Self::Ended | Self::Error
            ),
            Self::Reconnecting => {
                matches!(next, Self::Live | Self::Paused | Self::Ended | Self::Error)
            }
            Self::Ended | Self::Error | Self::Unknown => false,
        }
    }
}

impl fmt::Display for LiveSurfaceState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveSurfaceViewerMode {
    Pip,
    Docked,
    Expanded,
    MobileSingle,
    #[serde(other)]
    Unknown,
}

impl LiveSurfaceViewerMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pip => "pip",
            Self::Docked => "docked",
            Self::Expanded => "expanded",
            Self::MobileSingle => "mobile_single",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveSurfaceControlOwnerKind {
    None,
    Agent,
    User,
    #[serde(other)]
    Unknown,
}

impl LiveSurfaceControlOwnerKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Agent => "agent",
            Self::User => "user",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveSurfacePauseReason {
    ClientRequested,
    Backgrounded,
    Collapsed,
    SensitiveScreen,
    DeviceLocked,
    NoActiveViewers,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveSurfaceFrameCodec {
    Jpeg = 1,
    Png = 2,
}

impl LiveSurfaceFrameCodec {
    pub const fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            1 => Some(Self::Jpeg),
            2 => Some(Self::Png),
            _ => None,
        }
    }

    pub const fn as_byte(self) -> u8 {
        self as u8
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Jpeg => "jpeg",
            Self::Png => "png",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveSurfaceKey {
    Home,
    Back,
    Enter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSurfaceActionCapabilities {
    #[serde(default)]
    pub tap: bool,
    #[serde(default)]
    pub swipe: bool,
    #[serde(default)]
    pub unicode_text: bool,
    #[serde(default)]
    pub home: bool,
    #[serde(default)]
    pub back: bool,
    #[serde(default)]
    pub enter: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSurfaceGeometry {
    pub width: u32,
    pub height: u32,
    pub rotation_deg: u16,
}

impl LiveSurfaceGeometry {
    pub const fn is_valid(self) -> bool {
        self.width > 0 && self.height > 0 && matches!(self.rotation_deg, 0 | 90 | 180 | 270)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LiveSurfaceNormalizedPoint {
    pub x: f64,
    pub y: f64,
}

impl LiveSurfaceNormalizedPoint {
    pub fn validate(self) -> Result<(), String> {
        validate_unit_interval(self.x, "x")?;
        validate_unit_interval(self.y, "y")?;
        Ok(())
    }
}

fn validate_unit_interval(value: f64, field: &str) -> Result<(), String> {
    if !value.is_finite() {
        return Err(format!("{field} must be finite"));
    }
    if !(0.0..=1.0).contains(&value) {
        return Err(format!("{field} must be within 0.0..=1.0"));
    }
    Ok(())
}

fn validate_opaque_id(value: &str, field: &str) -> Result<(), String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!("{field} is required"));
    }
    if trimmed != value {
        return Err(format!("{field} must not have surrounding whitespace"));
    }
    if value.len() > LIVE_SURFACE_MAX_ID_LEN {
        return Err(format!(
            "{field} exceeds maximum length of {LIVE_SURFACE_MAX_ID_LEN}"
        ));
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
    {
        return Err(format!("{field} contains invalid characters"));
    }
    Ok(())
}

fn validate_fps(fps: u8) -> Result<(), String> {
    if !(LIVE_SURFACE_MIN_FPS..=LIVE_SURFACE_MAX_FPS).contains(&fps) {
        return Err(format!(
            "maxFps must be within {LIVE_SURFACE_MIN_FPS}..={LIVE_SURFACE_MAX_FPS}"
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateLiveSurfaceRequest {
    pub kind: LiveSurfaceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer_mode: Option<LiveSurfaceViewerMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_fps: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl CreateLiveSurfaceRequest {
    pub fn validate(&self) -> Result<(), String> {
        if self.kind == LiveSurfaceKind::Unknown {
            return Err("kind must be android, ios, or chrome".to_owned());
        }
        if let Some(target_id) = &self.target_id {
            validate_opaque_id(target_id, "targetId")?;
        }
        if self.viewer_mode == Some(LiveSurfaceViewerMode::Unknown) {
            return Err("viewerMode is unsupported".to_owned());
        }
        if let Some(fps) = self.max_fps {
            validate_fps(fps)?;
        }
        if let Some(url) = &self.url {
            if self.kind != LiveSurfaceKind::Chrome {
                return Err("url is only allowed for chrome surfaces".to_owned());
            }
            if url.is_empty() || url.len() > LIVE_SURFACE_MAX_URL_LEN {
                return Err("url length is invalid".to_owned());
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSurfaceSummary {
    pub surface_id: String,
    pub session_id: String,
    pub kind: LiveSurfaceKind,
    pub state: LiveSurfaceState,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    pub actions: LiveSurfaceActionCapabilities,
    pub control_epoch: u64,
    pub control_owner: LiveSurfaceControlOwnerKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_owner_label: Option<String>,
    pub can_control: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<LiveSurfaceGeometry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_frame_at: Option<String>,
    pub active_viewers: u32,
    pub generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSurfaceListResponse {
    pub surfaces: Vec<LiveSurfaceSummary>,
    pub mobile_single_surface_enforced: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSurfaceTicketResponse {
    pub surface_id: String,
    pub ticket: String,
    pub ws_path: String,
    pub expires_at: String,
    pub ttl_secs: u64,
    pub ticket_scope: String,
    pub can_control: bool,
}

impl LiveSurfaceTicketResponse {
    pub fn has_dedicated_scope(&self) -> bool {
        let valid_path =
            self.ws_path == LIVE_SURFACE_WS_PATH || self.ws_path.starts_with("/ws/live-surface?");
        self.ticket_scope == LIVE_SURFACE_TICKET_SCOPE
            && valid_path
            && !self.ticket.trim().is_empty()
            && self.ttl_secs > 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSurfaceFrameHeader {
    pub version: u8,
    pub codec: LiveSurfaceFrameCodec,
    pub rotation_deg: u16,
    pub generation: u64,
    pub frame_seq: u64,
    pub timestamp_ms: u64,
    pub width: u16,
    pub height: u16,
}

impl LiveSurfaceFrameHeader {
    pub fn validate(self) -> Result<(), String> {
        if self.version != LIVE_SURFACE_FRAME_VERSION {
            return Err(format!("unsupported frame version: {}", self.version));
        }
        if !matches!(self.rotation_deg, 0 | 90 | 180 | 270) {
            return Err(format!("invalid rotation degrees: {}", self.rotation_deg));
        }
        if self.width == 0 || self.height == 0 {
            return Err("frame width and height must be positive".to_owned());
        }
        Ok(())
    }

    pub fn encode(self) -> Result<[u8; LIVE_SURFACE_FRAME_HEADER_LEN], String> {
        self.validate()?;
        let mut buf = [0u8; LIVE_SURFACE_FRAME_HEADER_LEN];
        buf[0..4].copy_from_slice(&LIVE_SURFACE_FRAME_MAGIC);
        buf[4] = self.version;
        buf[5] = self.codec.as_byte();
        buf[6..8].copy_from_slice(&self.rotation_deg.to_be_bytes());
        buf[8..16].copy_from_slice(&self.generation.to_be_bytes());
        buf[16..24].copy_from_slice(&self.frame_seq.to_be_bytes());
        buf[24..32].copy_from_slice(&self.timestamp_ms.to_be_bytes());
        buf[32..34].copy_from_slice(&self.width.to_be_bytes());
        buf[34..36].copy_from_slice(&self.height.to_be_bytes());
        Ok(buf)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < LIVE_SURFACE_FRAME_HEADER_LEN {
            return Err("frame header is truncated".to_owned());
        }
        if bytes[0..4] != LIVE_SURFACE_FRAME_MAGIC {
            return Err("invalid frame header magic".to_owned());
        }
        let version = bytes[4];
        if version != LIVE_SURFACE_FRAME_VERSION {
            return Err(format!("unsupported frame version: {version}"));
        }
        let codec = LiveSurfaceFrameCodec::from_byte(bytes[5])
            .ok_or_else(|| format!("unknown frame codec: {}", bytes[5]))?;
        let rotation_deg = u16::from_be_bytes([bytes[6], bytes[7]]);
        let generation = u64::from_be_bytes([
            bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15],
        ]);
        let frame_seq = u64::from_be_bytes([
            bytes[16], bytes[17], bytes[18], bytes[19], bytes[20], bytes[21], bytes[22], bytes[23],
        ]);
        let timestamp_ms = u64::from_be_bytes([
            bytes[24], bytes[25], bytes[26], bytes[27], bytes[28], bytes[29], bytes[30], bytes[31],
        ]);
        let width = u16::from_be_bytes([bytes[32], bytes[33]]);
        let height = u16::from_be_bytes([bytes[34], bytes[35]]);
        let header = Self {
            version,
            codec,
            rotation_deg,
            generation,
            frame_seq,
            timestamp_ms,
            width,
            height,
        };
        header.validate()?;
        Ok(header)
    }
}

pub fn decode_live_surface_frame(bytes: &[u8]) -> Result<(LiveSurfaceFrameHeader, &[u8]), String> {
    let header = LiveSurfaceFrameHeader::decode(bytes)?;
    let payload = &bytes[LIVE_SURFACE_FRAME_HEADER_LEN..];
    if payload.is_empty() {
        return Err("frame payload is empty".to_owned());
    }
    if payload.len() > LIVE_SURFACE_MAX_FRAME_BYTES {
        return Err("frame payload exceeds maximum allowed bytes".to_owned());
    }
    Ok((header, payload))
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FramePacer {
    generation: u64,
    in_flight_seq: Option<u64>,
    latest_queued_seq: Option<u64>,
    dropped_frames: u32,
}

impl FramePacer {
    pub const fn new() -> Self {
        Self {
            generation: 0,
            in_flight_seq: None,
            latest_queued_seq: None,
            dropped_frames: 0,
        }
    }

    pub const fn generation(&self) -> u64 {
        self.generation
    }

    pub const fn dropped_frames(&self) -> u32 {
        self.dropped_frames
    }

    pub fn reset_generation(&mut self, generation: u64) {
        self.generation = generation;
        self.in_flight_seq = None;
        self.latest_queued_seq = None;
    }

    pub fn on_frame(&mut self, generation: u64, seq: u64) -> bool {
        if generation < self.generation {
            return false;
        }
        if generation > self.generation {
            self.reset_generation(generation);
        }
        if self.in_flight_seq.is_none() {
            self.in_flight_seq = Some(seq);
            return true;
        }
        if self.latest_queued_seq.replace(seq).is_some() {
            self.dropped_frames = self.dropped_frames.saturating_add(1);
        }
        false
    }

    pub fn on_ack(&mut self, generation: u64, ack_seq: u64) -> Option<u64> {
        if generation != self.generation || self.in_flight_seq != Some(ack_seq) {
            return None;
        }
        self.in_flight_seq = None;
        let next = self.latest_queued_seq.take();
        if let Some(seq) = next {
            self.in_flight_seq = Some(seq);
        }
        next
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LiveSurfaceHello {
    pub surface_id: String,
    pub viewer_mode: LiveSurfaceViewerMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_fps: Option<u8>,
}

impl LiveSurfaceHello {
    pub fn validate(&self) -> Result<(), String> {
        validate_opaque_id(&self.surface_id, "surfaceId")?;
        if self.viewer_mode == LiveSurfaceViewerMode::Unknown {
            return Err("viewerMode is unsupported".to_owned());
        }
        if let Some(fps) = self.max_fps {
            validate_fps(fps)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LiveSurfaceWatch {
    pub surface_id: String,
}

impl LiveSurfaceWatch {
    pub fn validate(&self) -> Result<(), String> {
        validate_opaque_id(&self.surface_id, "surfaceId")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LiveSurfaceConfigure {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_fps: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
}

impl LiveSurfaceConfigure {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(fps) = self.max_fps {
            validate_fps(fps)?;
        }
        if let Some(quality) = self.quality
            && !(1..=100).contains(&quality)
        {
            return Err("quality must be within 1..=100".to_owned());
        }
        if let Some(scale) = self.scale
            && (!scale.is_finite() || !(0.1..=1.0).contains(&scale))
        {
            return Err("scale must be finite and within 0.1..=1.0".to_owned());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LiveSurfacePause {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<LiveSurfacePauseReason>,
}

impl LiveSurfacePause {
    pub fn validate(&self) -> Result<(), String> {
        if self.reason == Some(LiveSurfacePauseReason::Unknown) {
            return Err("pause reason is unsupported".to_owned());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LiveSurfaceResume {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FrameAck {
    pub generation: u64,
    pub frame_seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dropped_since_last: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ControlAcquire {
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_epoch: Option<u64>,
}

impl ControlAcquire {
    pub fn validate(&self) -> Result<(), String> {
        validate_opaque_id(&self.request_id, "requestId")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ControlRelease {
    pub control_epoch: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LiveSurfaceInputAction {
    Tap {
        point: LiveSurfaceNormalizedPoint,
    },
    Swipe {
        start: LiveSurfaceNormalizedPoint,
        end: LiveSurfaceNormalizedPoint,
        #[serde(rename = "durationMs")]
        duration_ms: u32,
    },
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        composing: Option<bool>,
    },
    Key {
        key: LiveSurfaceKey,
    },
    Scroll {
        point: LiveSurfaceNormalizedPoint,
        #[serde(rename = "deltaX")]
        delta_x: f64,
        #[serde(rename = "deltaY")]
        delta_y: f64,
    },
}

impl LiveSurfaceInputAction {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Tap { point } => point.validate(),
            Self::Swipe {
                start,
                end,
                duration_ms,
            } => {
                start.validate()?;
                end.validate()?;
                if *duration_ms == 0 {
                    return Err("durationMs must be positive".to_owned());
                }
                Ok(())
            }
            Self::Text { text, composing } => {
                if *composing == Some(true) {
                    return Err("cannot send text while IME composition is active".to_owned());
                }
                if text.len() > LIVE_SURFACE_MAX_TEXT_BYTES {
                    return Err(format!(
                        "text exceeds maximum UTF-8 length of {LIVE_SURFACE_MAX_TEXT_BYTES} bytes"
                    ));
                }
                Ok(())
            }
            Self::Key { .. } => Ok(()),
            Self::Scroll {
                point,
                delta_x,
                delta_y,
            } => {
                point.validate()?;
                if !delta_x.is_finite() || !delta_y.is_finite() {
                    return Err("scroll deltas must be finite".to_owned());
                }
                Ok(())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ControlInput {
    pub input_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_epoch: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_composing: Option<bool>,
    pub action: LiveSurfaceInputAction,
}

impl ControlInput {
    pub const fn matches_control_epoch(&self, active_epoch: u64) -> bool {
        match self.control_epoch {
            Some(epoch) => epoch == active_epoch,
            None => false,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        validate_opaque_id(&self.input_id, "inputId")?;
        if self.control_epoch.is_none() {
            return Err("controlEpoch is required".to_owned());
        }
        if self.is_composing == Some(true) {
            return Err("cannot send input while IME composition is active".to_owned());
        }
        self.action.validate()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LiveSurfaceClose {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum LiveSurfaceClientMessage {
    #[serde(rename = "hello")]
    Hello(LiveSurfaceHello),
    #[serde(rename = "watch")]
    Watch(LiveSurfaceWatch),
    #[serde(rename = "configure")]
    Configure(LiveSurfaceConfigure),
    #[serde(rename = "pause")]
    Pause(LiveSurfacePause),
    #[serde(rename = "resume")]
    Resume(LiveSurfaceResume),
    #[serde(rename = "frame.ack")]
    FrameAck(FrameAck),
    #[serde(rename = "control.claim")]
    ControlAcquire(ControlAcquire),
    #[serde(rename = "control.release")]
    ControlRelease(ControlRelease),
    #[serde(rename = "input")]
    ControlInput(ControlInput),
    #[serde(rename = "close")]
    Close(LiveSurfaceClose),
}

impl LiveSurfaceClientMessage {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Hello(msg) => msg.validate(),
            Self::Watch(msg) => msg.validate(),
            Self::Configure(msg) => msg.validate(),
            Self::Pause(msg) => msg.validate(),
            Self::ControlAcquire(msg) => msg.validate(),
            Self::ControlInput(msg) => msg.validate(),
            Self::Resume(_) | Self::FrameAck(_) | Self::ControlRelease(_) | Self::Close(_) => {
                Ok(())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSurfaceReadyEvent {
    pub surface_id: String,
    pub kind: LiveSurfaceKind,
    pub state: LiveSurfaceState,
    pub generation: u64,
    pub control_epoch: u64,
    pub control_owner: LiveSurfaceControlOwnerKind,
    pub can_control: bool,
    pub actions: LiveSurfaceActionCapabilities,
    pub max_in_flight_frames: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<LiveSurfaceGeometry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceStateEvent {
    pub surface_id: String,
    pub state: LiveSurfaceState,
    pub generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_frame_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause_reason: Option<LiveSurfacePauseReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlEpochEvent {
    pub surface_id: String,
    pub control_epoch: u64,
    pub control_owner: LiveSurfaceControlOwnerKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_owner_label: Option<String>,
    pub can_control: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_epoch: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSurfaceGeometryEvent {
    pub surface_id: String,
    pub generation: u64,
    pub geometry: LiveSurfaceGeometry,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSurfaceInputAckEvent {
    pub input_id: String,
    pub control_epoch: u64,
    pub accepted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorEvent {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retryable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_epoch: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSurfaceEndedEvent {
    pub surface_id: String,
    pub generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum LiveSurfaceServerMessage {
    #[serde(rename = "ready")]
    Ready(LiveSurfaceReadyEvent),
    #[serde(rename = "state")]
    State(SurfaceStateEvent),
    #[serde(rename = "control.changed")]
    ControlChanged(ControlEpochEvent),
    #[serde(rename = "geometry")]
    Geometry(LiveSurfaceGeometryEvent),
    #[serde(rename = "input.ack")]
    InputAck(LiveSurfaceInputAckEvent),
    #[serde(rename = "error")]
    Error(ErrorEvent),
    #[serde(rename = "ended")]
    Ended(LiveSurfaceEndedEvent),
    #[serde(other)]
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const REST_AND_TICKET_FIXTURE: &str =
        include_str!("../../../../design/fixtures/live-surface/v1/01-rest-and-ticket.json");
    const WS_CONTROL_FIXTURE: &str =
        include_str!("../../../../design/fixtures/live-surface/v1/02-ws-control-and-input.json");
    const STATES_AND_FENCING_FIXTURE: &str =
        include_str!("../../../../design/fixtures/live-surface/v1/03-states-and-fencing.json");
    const ACCESS_AND_CAPS_FIXTURE: &str = include_str!(
        "../../../../design/fixtures/live-surface/v1/04-access-control-and-capabilities.json"
    );
    const BINARY_HEADER_FIXTURE: &str =
        include_str!("../../../../design/fixtures/live-surface/v1/05-binary-frame-header.json");

    fn decode_hex(raw: &str) -> Vec<u8> {
        assert_eq!(raw.len() % 2, 0, "hex length must be even");
        let bytes = raw.as_bytes();
        let mut out = Vec::with_capacity(bytes.len() / 2);
        let mut idx = 0;
        while idx < bytes.len() {
            let chunk = std::str::from_utf8(&bytes[idx..idx + 2]).expect("ascii hex");
            out.push(u8::from_str_radix(chunk, 16).expect("valid hex byte"));
            idx += 2;
        }
        out
    }

    fn encode_hex(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            out.push_str(&format!("{b:02x}"));
        }
        out
    }

    #[test]
    fn all_fixtures_share_schema_version_one() {
        for (name, raw) in [
            ("01-rest-and-ticket.json", REST_AND_TICKET_FIXTURE),
            ("02-ws-control-and-input.json", WS_CONTROL_FIXTURE),
            ("03-states-and-fencing.json", STATES_AND_FENCING_FIXTURE),
            (
                "04-access-control-and-capabilities.json",
                ACCESS_AND_CAPS_FIXTURE,
            ),
            ("05-binary-frame-header.json", BINARY_HEADER_FIXTURE),
        ] {
            let doc: Value = serde_json::from_str(raw).expect("fixture json");
            assert_eq!(
                doc["schema"].as_u64(),
                Some(u64::from(LIVE_SURFACE_CONTRACT_SCHEMA)),
                "schema mismatch in {name}"
            );
        }
    }

    #[test]
    fn rest_and_ticket_fixture_roundtrips_and_enforces_ticket_scope() {
        let doc: Value = serde_json::from_str(REST_AND_TICKET_FIXTURE).expect("fixture json");
        assert_eq!(doc["wsPath"].as_str(), Some(LIVE_SURFACE_WS_PATH));
        assert_eq!(
            doc["legacyBrowserWsPath"].as_str(),
            Some(LEGACY_BROWSER_WS_PATH)
        );
        assert_eq!(doc["legacyBrowserWsPreserved"].as_bool(), Some(true));
        assert_eq!(
            doc["otherProjectServerPolicy"].as_str(),
            Some("open_default_system_browser")
        );

        for case in doc["createValid"].as_array().expect("createValid") {
            let req: CreateLiveSurfaceRequest =
                serde_json::from_value(case["request"].clone()).expect("valid create request");
            req.validate().expect("validate create request");
            assert_ne!(req.kind, LiveSurfaceKind::Unknown);
            let roundtrip = serde_json::to_value(&req).expect("serialize create request");
            assert_eq!(roundtrip, case["request"]);
        }

        for case in doc["createInvalid"].as_array().expect("createInvalid") {
            let parsed =
                serde_json::from_value::<CreateLiveSurfaceRequest>(case["request"].clone());
            let rejected = match parsed {
                Err(_) => true,
                Ok(req) => req.validate().is_err(),
            };
            assert!(
                rejected,
                "expected rejection for {}",
                case["name"].as_str().unwrap_or("unnamed")
            );
        }

        let list: LiveSurfaceListResponse =
            serde_json::from_value(doc["listResponse"].clone()).expect("listResponse");
        assert!(list.mobile_single_surface_enforced);
        assert_eq!(list.surfaces.len(), 3);
        for surface in &list.surfaces {
            assert_ne!(surface.kind, LiveSurfaceKind::Unknown);
            assert_ne!(surface.state, LiveSurfaceState::Unknown);
            assert_ne!(surface.control_owner, LiveSurfaceControlOwnerKind::Unknown);
            if let Some(geom) = surface.geometry {
                assert!(geom.is_valid());
            }
        }
        assert_eq!(
            serde_json::to_value(&list).expect("serialize list"),
            doc["listResponse"]
        );

        assert_eq!(
            doc["endpoints"]["list"].as_str(),
            Some("GET /api/sessions/:sid/live-surfaces")
        );
        assert_eq!(
            doc["endpoints"]["create"].as_str(),
            Some("POST /api/sessions/:sid/live-surfaces")
        );
        assert_eq!(
            doc["endpoints"]["get"].as_str(),
            Some("GET /api/live-surfaces/:id")
        );
        assert_eq!(
            doc["endpoints"]["delete"].as_str(),
            Some("DELETE /api/live-surfaces/:id")
        );
        assert_eq!(
            doc["endpoints"]["ticket"].as_str(),
            Some("POST /api/live-surfaces/:id/ticket")
        );
        assert_eq!(
            doc["endpoints"]["ws"].as_str(),
            Some("GET /ws/live-surface?surfaceId=:id&ticket=<ticket>")
        );

        let ticket: LiveSurfaceTicketResponse =
            serde_json::from_value(doc["ticketResponse"].clone()).expect("ticketResponse");
        assert!(ticket.has_dedicated_scope());
        assert_eq!(ticket.ttl_secs, LIVE_SURFACE_DEFAULT_TICKET_TTL_SECS);
        assert_eq!(
            serde_json::to_value(&ticket).expect("serialize ticket"),
            doc["ticketResponse"]
        );

        let mut bare_ws_path = ticket.clone();
        bare_ws_path.ws_path = LIVE_SURFACE_WS_PATH.to_owned();
        assert!(bare_ws_path.has_dedicated_scope());

        let mut reused_ws_ticket = ticket.clone();
        reused_ws_ticket.ticket_scope = "general_ws".to_owned();
        assert!(!reused_ws_ticket.has_dedicated_scope());
        let mut wrong_path_ticket = ticket.clone();
        wrong_path_ticket.ws_path = "/ws".to_owned();
        assert!(!wrong_path_ticket.has_dedicated_scope());
        let mut prefix_confusion_ticket = ticket.clone();
        prefix_confusion_ticket.ws_path = "/ws/live-surface-evil".to_owned();
        assert!(!prefix_confusion_ticket.has_dedicated_scope());
        let mut empty_ticket = ticket.clone();
        empty_ticket.ticket = "   ".to_owned();
        assert!(!empty_ticket.has_dedicated_scope());
        let mut zero_ttl_ticket = ticket;
        zero_ttl_ticket.ttl_secs = 0;
        assert!(!zero_ttl_ticket.has_dedicated_scope());
    }

    #[test]
    fn ws_control_and_input_fixture_validates_messages_bounds_and_events() {
        let doc: Value = serde_json::from_str(WS_CONTROL_FIXTURE).expect("fixture json");
        assert_eq!(
            doc["maxTextBytes"].as_u64(),
            Some(LIVE_SURFACE_MAX_TEXT_BYTES as u64)
        );

        for case in doc["clientMessagesValid"]
            .as_array()
            .expect("clientMessagesValid")
        {
            let msg: LiveSurfaceClientMessage =
                serde_json::from_value(case["message"].clone()).expect("valid client message");
            msg.validate().expect("client message valid");
            let roundtrip = serde_json::to_value(&msg).expect("serialize client message");
            assert_eq!(
                roundtrip,
                case["message"],
                "roundtrip mismatch for {}",
                case["name"].as_str().unwrap_or("unnamed")
            );
        }

        for invalid_msg in [
            LiveSurfaceClientMessage::Hello(LiveSurfaceHello {
                surface_id: "surf-1".to_owned(),
                viewer_mode: LiveSurfaceViewerMode::Unknown,
                max_fps: Some(15),
            }),
            LiveSurfaceClientMessage::Hello(LiveSurfaceHello {
                surface_id: " surf-1\n".to_owned(),
                viewer_mode: LiveSurfaceViewerMode::Pip,
                max_fps: Some(15),
            }),
            LiveSurfaceClientMessage::Hello(LiveSurfaceHello {
                surface_id: "surf-1".to_owned(),
                viewer_mode: LiveSurfaceViewerMode::Pip,
                max_fps: Some(0),
            }),
            LiveSurfaceClientMessage::Hello(LiveSurfaceHello {
                surface_id: "surf-1".to_owned(),
                viewer_mode: LiveSurfaceViewerMode::Pip,
                max_fps: Some(LIVE_SURFACE_MAX_FPS + 1),
            }),
            LiveSurfaceClientMessage::Watch(LiveSurfaceWatch {
                surface_id: "surf-1 ".to_owned(),
            }),
            LiveSurfaceClientMessage::Pause(LiveSurfacePause {
                reason: Some(LiveSurfacePauseReason::Unknown),
            }),
            LiveSurfaceClientMessage::ControlAcquire(ControlAcquire {
                request_id: " ".to_owned(),
                expected_epoch: None,
            }),
        ] {
            assert!(
                invalid_msg.validate().is_err(),
                "expected validate() failure for {invalid_msg:?}"
            );
        }

        for case in doc["clientMessagesInvalidSyntax"]
            .as_array()
            .expect("clientMessagesInvalidSyntax")
        {
            let parsed =
                serde_json::from_value::<LiveSurfaceClientMessage>(case["message"].clone());
            assert!(
                parsed.is_err(),
                "expected syntax rejection for {}",
                case["name"].as_str().unwrap_or("unnamed")
            );
        }

        for case in doc["clientInputsInvalidValidation"]
            .as_array()
            .expect("clientInputsInvalidValidation")
        {
            let msg: LiveSurfaceClientMessage =
                serde_json::from_value(case["message"].clone()).expect("parse input message");
            match msg {
                LiveSurfaceClientMessage::ControlInput(input) => assert!(
                    input.validate().is_err(),
                    "expected validation error for {}",
                    case["name"].as_str().unwrap_or("unnamed")
                ),
                other => panic!("expected ControlInput, got {other:?}"),
            }
        }

        for bad_coord in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.001, 1.001] {
            assert!(
                LiveSurfaceNormalizedPoint {
                    x: bad_coord,
                    y: 0.5
                }
                .validate()
                .is_err()
            );
            assert!(
                LiveSurfaceNormalizedPoint {
                    x: 0.5,
                    y: bad_coord
                }
                .validate()
                .is_err()
            );
        }

        let oversized_text = ControlInput {
            input_id: "inp-big-text".to_owned(),
            control_epoch: Some(1),
            is_composing: Some(false),
            action: LiveSurfaceInputAction::Text {
                text: "a".repeat(LIVE_SURFACE_MAX_TEXT_BYTES + 1),
                composing: Some(false),
            },
        };
        assert!(oversized_text.validate().is_err());

        for case in doc["serverEvents"].as_array().expect("serverEvents") {
            let event: LiveSurfaceServerMessage =
                serde_json::from_value(case["event"].clone()).expect("server event parse");
            assert_ne!(event, LiveSurfaceServerMessage::Unknown);
            let roundtrip = serde_json::to_value(&event).expect("server event serialize");
            assert_eq!(
                roundtrip,
                case["event"],
                "server event roundtrip mismatch for {}",
                case["name"].as_str().unwrap_or("unnamed")
            );
        }

        let future_event: LiveSurfaceServerMessage =
            serde_json::from_value(serde_json::json!({ "type": "future.event", "value": 1 }))
                .expect("future event");
        assert_eq!(future_event, LiveSurfaceServerMessage::Unknown);
    }

    #[test]
    fn states_fencing_and_backpressure_fixture_hold() {
        let doc: Value = serde_json::from_str(STATES_AND_FENCING_FIXTURE).expect("fixture json");

        for entry in doc["surfaceKinds"].as_array().expect("surfaceKinds") {
            let kind: LiveSurfaceKind =
                serde_json::from_value(entry["kind"].clone()).expect("kind parse");
            assert_ne!(kind, LiveSurfaceKind::Unknown);
            assert_eq!(kind.capability_key(), entry["capability"].as_str());
            assert_eq!(
                kind.supports_back_button(),
                entry["supportsBackButton"].as_bool().expect("bool")
            );
        }

        for mode_val in doc["viewerModes"].as_array().expect("viewerModes") {
            let mode: LiveSurfaceViewerMode =
                serde_json::from_value(mode_val.clone()).expect("mode parse");
            assert_ne!(mode, LiveSurfaceViewerMode::Unknown);
        }

        for edge in doc["transitions"]["allowed"].as_array().expect("allowed") {
            let from: LiveSurfaceState =
                serde_json::from_value(edge["from"].clone()).expect("from");
            let to: LiveSurfaceState = serde_json::from_value(edge["to"].clone()).expect("to");
            assert!(from.can_transition_to(to), "{from:?} -> {to:?}");
        }
        for edge in doc["transitions"]["rejected"].as_array().expect("rejected") {
            let from: LiveSurfaceState =
                serde_json::from_value(edge["from"].clone()).expect("from");
            let to: LiveSurfaceState = serde_json::from_value(edge["to"].clone()).expect("to");
            assert!(!from.can_transition_to(to), "{from:?} -> {to:?}");
        }

        let fencing = &doc["controlEpochFencing"];
        let active_epoch = fencing["activeEpoch"].as_u64().expect("activeEpoch");
        for case in fencing["cases"].as_array().expect("fencing cases") {
            let input = ControlInput {
                input_id: "inp-fence".to_owned(),
                control_epoch: case["controlEpoch"].as_u64(),
                is_composing: Some(false),
                action: LiveSurfaceInputAction::Key {
                    key: LiveSurfaceKey::Home,
                },
            };
            assert_eq!(
                input.matches_control_epoch(active_epoch),
                case["expectedAccepted"].as_bool().expect("bool"),
                "fencing mismatch for {}",
                case["name"].as_str().unwrap_or("unnamed")
            );
        }

        let bp = &doc["frameAckBackpressure"];
        assert_eq!(
            bp["maxInFlightFramesPerViewer"].as_u64(),
            Some(u64::from(LIVE_SURFACE_MAX_IN_FLIGHT_FRAMES_PER_VIEWER))
        );
        assert_eq!(
            bp["idleCaptureStopMs"].as_u64(),
            Some(LIVE_SURFACE_IDLE_CAPTURE_STOP_MS)
        );
        let mut pacer = FramePacer::new();
        for step in bp["sequence"].as_array().expect("sequence") {
            let generation = step["generation"].as_u64().expect("generation");
            match step["op"].as_str().expect("op") {
                "frame" => {
                    let seq = step["seq"].as_u64().expect("seq");
                    assert_eq!(
                        pacer.on_frame(generation, seq),
                        step["expectSend"].as_bool().expect("expectSend")
                    );
                }
                "ack" => {
                    let seq = step["seq"].as_u64().expect("seq");
                    assert_eq!(
                        pacer.on_ack(generation, seq),
                        step["expectFlushSeq"].as_u64()
                    );
                }
                other => panic!("unexpected op {other}"),
            }
            assert_eq!(
                u64::from(pacer.dropped_frames()),
                step["expectDroppedTotal"]
                    .as_u64()
                    .expect("expectDroppedTotal")
            );
        }
        assert_eq!(pacer.generation(), 2);
        assert!(!pacer.on_frame(1, 999));
        pacer.reset_generation(3);
        assert_eq!(pacer.generation(), 3);
        assert!(pacer.on_frame(3, 1));
    }

    #[test]
    fn access_control_and_capabilities_fixture_matches_contract() {
        let doc: Value = serde_json::from_str(ACCESS_AND_CAPS_FIXTURE).expect("fixture json");
        let caps: Vec<&str> = doc["capabilities"]
            .as_array()
            .expect("capabilities")
            .iter()
            .map(|v| v.as_str().expect("cap string"))
            .collect();
        assert_eq!(caps, LIVE_SURFACE_CAPABILITY_KEYS);
        assert_eq!(doc["defaultCapabilityState"].as_str(), Some("disabled"));
        assert_eq!(
            doc["ticketPolicy"]["requiredScope"].as_str(),
            Some(LIVE_SURFACE_TICKET_SCOPE)
        );
        assert_eq!(
            doc["ticketPolicy"]["defaultTtlSecs"].as_u64(),
            Some(LIVE_SURFACE_DEFAULT_TICKET_TTL_SECS)
        );
        assert_eq!(
            doc["ticketPolicy"]["generalWsTicketRejected"].as_bool(),
            Some(true)
        );
        assert_eq!(
            doc["ticketPolicy"]["revokeEnforcedOnActiveStream"].as_bool(),
            Some(true)
        );
        assert_eq!(
            doc["mobileSingleSurfaceConstraint"]["enforced"].as_bool(),
            Some(true)
        );
        assert_eq!(
            doc["mobileSingleSurfaceConstraint"]["maxOpenDevices"].as_u64(),
            Some(u64::from(LIVE_SURFACE_MOBILE_MAX_OPEN_DEVICES))
        );
        assert_eq!(
            doc["mobileSingleSurfaceConstraint"]["switchingPolicy"].as_str(),
            Some("replace_or_pause_previous")
        );
        assert_eq!(
            doc["otherProjectLocalServerOpensInSystemBrowser"].as_bool(),
            Some(true)
        );
        assert_eq!(doc["sensitiveScreenRedacted"].as_bool(), Some(true));
        assert_eq!(doc["hostClipboardSyncAllowed"].as_bool(), Some(false));
        assert_eq!(doc["qaMobileActivityIncludesVideo"].as_bool(), Some(false));

        let callers = doc["callerMatrix"].as_array().expect("callerMatrix");
        assert_eq!(callers.len(), 5);
        for (name, list_watch, issue_ticket, create_del, remote_ctrl, scope_enforced) in [
            ("local_owner", "allow", "allow", "allow", "allow", false),
            ("ssh_attach", "allow", "allow", "allow", "allow", false),
            (
                "mobile_standard",
                "allowed_project_only",
                "allowed_project_only",
                "allowed_project_only",
                "allowed_project_only",
                true,
            ),
            (
                "mobile_readonly",
                "allowed_project_only",
                "allowed_project_only_readonly_ticket",
                "403 forbidden",
                "403 forbidden",
                true,
            ),
            (
                "remote_browser",
                "existing_auth_scope_only",
                "existing_auth_scope_only",
                "existing_auth_scope_only",
                "existing_auth_scope_only",
                true,
            ),
        ] {
            let row = callers
                .iter()
                .find(|c| c["caller"].as_str() == Some(name))
                .unwrap_or_else(|| panic!("missing caller row {name}"));
            assert_eq!(row["listAndWatch"].as_str(), Some(list_watch), "{name}");
            assert_eq!(row["issueTicket"].as_str(), Some(issue_ticket), "{name}");
            assert_eq!(row["createAndDelete"].as_str(), Some(create_del), "{name}");
            assert_eq!(row["remoteControl"].as_str(), Some(remote_ctrl), "{name}");
            assert_eq!(
                row["projectScopeEnforced"].as_bool(),
                Some(scope_enforced),
                "{name}"
            );
        }

        assert_eq!(
            doc["mobileReadonlyControlForbiddenResponse"]["status"].as_u64(),
            Some(403)
        );
        assert_eq!(
            doc["mobileReadonlyControlForbiddenResponse"]["body"]["error"]["code"].as_str(),
            Some(LIVE_SURFACE_ERROR_FORBIDDEN)
        );
    }

    #[test]
    fn binary_frame_header_fixture_roundtrips_and_rejects_invalid_headers() {
        let doc: Value = serde_json::from_str(BINARY_HEADER_FIXTURE).expect("fixture json");
        assert_eq!(
            doc["magicAscii"].as_str(),
            Some(std::str::from_utf8(&LIVE_SURFACE_FRAME_MAGIC).expect("utf8"))
        );
        assert_eq!(
            doc["headerVersion"].as_u64(),
            Some(u64::from(LIVE_SURFACE_FRAME_VERSION))
        );
        assert_eq!(
            doc["headerLengthBytes"].as_u64(),
            Some(LIVE_SURFACE_FRAME_HEADER_LEN as u64)
        );
        assert_eq!(
            doc["maxFrameBytes"].as_u64(),
            Some(LIVE_SURFACE_MAX_FRAME_BYTES as u64)
        );

        for case in doc["validHeaders"].as_array().expect("validHeaders") {
            let header: LiveSurfaceFrameHeader =
                serde_json::from_value(case["header"].clone()).expect("header json");
            let encoded = header.encode().expect("encode header");
            let expected_hex = case["hex"].as_str().expect("hex");
            assert_eq!(
                encode_hex(&encoded),
                expected_hex,
                "hex mismatch for {}",
                case["name"].as_str().unwrap_or("unnamed")
            );
            let decoded = LiveSurfaceFrameHeader::decode(&encoded).expect("decode header");
            assert_eq!(decoded, header);

            let mut full_frame = encoded.to_vec();
            full_frame.extend_from_slice(&[0xff, 0xd8, 0xff, 0xd9]);
            let (frame_hdr, payload) =
                decode_live_surface_frame(&full_frame).expect("decode frame");
            assert_eq!(frame_hdr, header);
            assert_eq!(payload, &[0xff, 0xd8, 0xff, 0xd9]);
            assert!(decode_live_surface_frame(&encoded).is_err());
        }

        for case in doc["invalidHeaders"].as_array().expect("invalidHeaders") {
            let bytes = decode_hex(case["hex"].as_str().expect("hex"));
            assert!(
                LiveSurfaceFrameHeader::decode(&bytes).is_err(),
                "expected invalid header rejection for {}",
                case["name"].as_str().unwrap_or("unnamed")
            );
        }

        let mut v2_unknown_codec = [0u8; LIVE_SURFACE_FRAME_HEADER_LEN];
        v2_unknown_codec[0..4].copy_from_slice(&LIVE_SURFACE_FRAME_MAGIC);
        v2_unknown_codec[4] = 2;
        v2_unknown_codec[5] = 0x7f;
        let version_err =
            LiveSurfaceFrameHeader::decode(&v2_unknown_codec).expect_err("version rejected first");
        assert!(
            version_err.contains("unsupported frame version"),
            "unexpected error: {version_err}"
        );

        let valid_hdr = LiveSurfaceFrameHeader {
            version: LIVE_SURFACE_FRAME_VERSION,
            codec: LiveSurfaceFrameCodec::Jpeg,
            rotation_deg: 0,
            generation: 1,
            frame_seq: 1,
            timestamp_ms: 1,
            width: 10,
            height: 10,
        };
        let mut oversized = valid_hdr.encode().expect("encode valid header").to_vec();
        oversized.resize(
            LIVE_SURFACE_FRAME_HEADER_LEN + LIVE_SURFACE_MAX_FRAME_BYTES + 1,
            0,
        );
        assert!(decode_live_surface_frame(&oversized).is_err());
    }

    #[test]
    fn unknown_wire_enums_decode_to_unknown_fallback() {
        assert_eq!(
            serde_json::from_value::<LiveSurfaceKind>(serde_json::json!("future_kind"))
                .expect("kind"),
            LiveSurfaceKind::Unknown
        );
        assert_eq!(
            serde_json::from_value::<LiveSurfaceState>(serde_json::json!("future_state"))
                .expect("state"),
            LiveSurfaceState::Unknown
        );
        assert_eq!(
            serde_json::from_value::<LiveSurfaceViewerMode>(serde_json::json!("future_mode"))
                .expect("mode"),
            LiveSurfaceViewerMode::Unknown
        );
        assert_eq!(
            serde_json::from_value::<LiveSurfaceControlOwnerKind>(serde_json::json!(
                "future_owner"
            ))
            .expect("owner"),
            LiveSurfaceControlOwnerKind::Unknown
        );
        assert_eq!(
            serde_json::from_value::<LiveSurfacePauseReason>(serde_json::json!("future_reason"))
                .expect("reason"),
            LiveSurfacePauseReason::Unknown
        );
    }
}
