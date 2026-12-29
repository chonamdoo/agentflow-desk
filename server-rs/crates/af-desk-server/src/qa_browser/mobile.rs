use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex as StdMutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::time::Instant;
use uuid::Uuid;

use super::diagnostics;
use super::png_diff::{DEFAULT_PIXEL_THRESHOLD, compare_pngs};
use super::policy::PNG_MAGIC;
use super::process::PrivateDirectory;
use super::{QaError, QaResult};
use af_desk_core::capability_status::{Capability, Reason};
use af_desk_core::qa_tooling::tool_path;
pub use af_desk_core::qa_tooling::{device_tooling_present, ios_input_tooling_present};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(15);
const AVD_PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const AVD_LAUNCH_COOLDOWN: Duration = Duration::from_secs(30);
const SHUTDOWN_WAIT_TIMEOUT: Duration = Duration::from_secs(5);
const SHUTDOWN_POLL_INTERVAL: Duration = Duration::from_millis(100);

pub const DEVICE_LIFECYCLE_FORBIDDEN_CODE: &str = "forbidden";
pub const PROJECT_SCOPED_DEVICE_LIFECYCLE_FORBIDDEN_MESSAGE: &str =
    "Project-scoped mobile sessions cannot boot or shut down shared host devices.";

pub fn ensure_device_lifecycle_allowed(is_project_scoped: bool) -> QaResult<()> {
    if is_project_scoped {
        return Err(QaError::new(
            hyper::StatusCode::FORBIDDEN,
            DEVICE_LIFECYCLE_FORBIDDEN_CODE,
            PROJECT_SCOPED_DEVICE_LIFECYCLE_FORBIDDEN_MESSAGE,
        ));
    }
    Ok(())
}

pub fn device_lifecycle_blocked_reason(
    is_project_scoped: bool,
    state: &str,
) -> Option<&'static str> {
    (is_project_scoped && !is_running_state(state))
        .then_some(PROJECT_SCOPED_DEVICE_LIFECYCLE_FORBIDDEN_MESSAGE)
}
const AXE_COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_INPUT_TEXT_BYTES: usize = 4096;
const MAX_HIERARCHY_NODES: usize = 512;
const MAX_MOBILE_BASELINES: usize = 16;
const MAX_WAIT_TIMEOUT_MS: u64 = 15_000;
const MIN_WAIT_TIMEOUT_MS: u64 = 100;
const MIN_POLL_INTERVAL_MS: u64 = 50;
const MAX_POLL_INTERVAL_MS: u64 = 2_000;
const MAX_SCROLL_SWIPES: u8 = 10;
const JANK_FRAME_THRESHOLD_MS: f64 = 16.666_667;

pub(crate) const IOS_INPUT_TOOLING_MISSING_REASON: &str = "iOS 시뮬레이터 터치·텍스트 입력 도구(axe)를 찾지 못했습니다. 현재 부팅, 앱 실행, 화면 캡처만 지원됩니다.";
pub(crate) const IOS_UNSUPPORTED_PLATFORM_REASON: &str =
    "iOS 시뮬레이터 터치와 텍스트 자동 입력은 macOS에서만 지원됩니다.";
pub(crate) const IOS_ELEMENT_ACTION_BLOCKED_REASON: &str = "iOS 시뮬레이터는 UI 계층 기반 요소 선택 터치·입력을 지원하지 않습니다. 좌표 터치와 텍스트 입력만 지원됩니다.";
pub(crate) const IOS_HIERARCHY_BLOCKED_REASON: &str = "iOS 시뮬레이터는 현재 UI 계층 조회를 지원하지 않습니다. 부팅, 앱 실행, 화면 캡처만 지원합니다.";
pub(crate) const IOS_BASELINE_BLOCKED_REASON: &str = "iOS 시뮬레이터는 현재 UI 계층 기반 전후 비교를 지원하지 않습니다. 화면 캡처로 직접 확인해 주세요.";
pub(crate) const IOS_FRAMESTATS_BLOCKED_REASON: &str = "iOS 시뮬레이터는 현재 프레임 통계 수집을 지원하지 않습니다. Android 에뮬레이터·기기에서만 사용할 수 있습니다.";

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Platform {
    Android,
    Ios,
}

impl Platform {
    pub fn parse(platform: &str) -> QaResult<Self> {
        match platform {
            "android" => Ok(Self::Android),
            "ios" => Ok(Self::Ios),
            _ => Err(QaError::invalid("Unknown mobile platform")),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::Ios => "ios",
        }
    }
}

struct Device {
    platform: Platform,
    id: String,
    name: String,
    state: String,
    can_touch: bool,
    touch_blocked_reason: Option<&'static str>,
}

impl Device {
    fn json(&self) -> Value {
        let mut payload = json!({
            "platform": self.platform.name(),
            "deviceId": self.id,
            "name": self.name,
            "state": self.state,
            "canTouch": self.can_touch,
        });
        if let Some(reason) = self.touch_blocked_reason
            && let Some(obj) = payload.as_object_mut()
        {
            obj.insert(
                "touchBlockedReason".to_string(),
                Value::String(reason.to_string()),
            );
        }
        payload
    }

    fn json_for_scope(&self, is_project_scoped: bool) -> Value {
        let mut payload = self.json();
        if let Some(obj) = payload.as_object_mut() {
            if let Some(reason) = device_lifecycle_blocked_reason(is_project_scoped, &self.state) {
                obj.insert("canBoot".to_string(), Value::Bool(false));
                obj.insert(
                    "bootBlockedReason".to_string(),
                    Value::String(reason.to_string()),
                );
            } else if !is_project_scoped && !is_running_state(&self.state) {
                obj.insert("canBoot".to_string(), Value::Bool(true));
            }
        }
        payload
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) struct UiBounds {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl UiBounds {
    pub(crate) fn center_x(self) -> i32 {
        ((i64::from(self.left) + i64::from(self.right)) / 2) as i32
    }

    pub(crate) fn center_y(self) -> i32 {
        ((i64::from(self.top) + i64::from(self.bottom)) / 2) as i32
    }

    pub(crate) fn is_non_empty(self) -> bool {
        self.right > self.left && self.bottom > self.top
    }

    fn area(self) -> i64 {
        let w = (i64::from(self.right) - i64::from(self.left)).max(0);
        let h = (i64::from(self.bottom) - i64::from(self.top)).max(0);
        w.saturating_mul(h)
    }

    fn json(self) -> Value {
        json!({
            "left": self.left,
            "top": self.top,
            "right": self.right,
            "bottom": self.bottom,
            "centerX": self.center_x(),
            "centerY": self.center_y(),
        })
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) struct UiNode {
    pub text: String,
    pub content_desc: String,
    pub resource_id: String,
    pub class_name: String,
    pub package_name: String,
    pub bounds: UiBounds,
    pub clickable: bool,
    pub enabled: bool,
    pub focused: bool,
    pub scrollable: bool,
}

impl UiNode {
    fn json(&self) -> Value {
        json!({
            "text": self.text,
            "contentDesc": self.content_desc,
            "resourceId": self.resource_id,
            "className": self.class_name,
            "packageName": self.package_name,
            "bounds": self.bounds.json(),
            "clickable": self.clickable,
            "enabled": self.enabled,
            "focused": self.focused,
            "scrollable": self.scrollable,
        })
    }

    fn signature(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}",
            self.resource_id, self.class_name, self.package_name, self.text, self.content_desc
        )
    }
}

#[derive(Debug, Clone, Default, Eq, PartialEq)]
pub(crate) struct UiSelector {
    pub text: Option<String>,
    pub content_desc: Option<String>,
    pub resource_id: Option<String>,
    pub class_name: Option<String>,
    pub package_name: Option<String>,
}

impl UiSelector {
    pub fn is_empty(&self) -> bool {
        self.text.is_none()
            && self.content_desc.is_none()
            && self.resource_id.is_none()
            && self.class_name.is_none()
            && self.package_name.is_none()
    }

    pub(crate) fn matches(&self, node: &UiNode) -> bool {
        self.text.as_deref().is_none_or(|v| node.text == v)
            && self
                .content_desc
                .as_deref()
                .is_none_or(|v| node.content_desc == v)
            && self
                .resource_id
                .as_deref()
                .is_none_or(|v| node.resource_id == v)
            && self
                .class_name
                .as_deref()
                .is_none_or(|v| node.class_name == v)
            && self
                .package_name
                .as_deref()
                .is_none_or(|v| node.package_name == v)
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum ScrollDirection {
    Up,
    Down,
    Left,
    Right,
}

impl ScrollDirection {
    pub(crate) fn parse(raw: &str) -> QaResult<Self> {
        match raw {
            "up" => Ok(Self::Up),
            "down" => Ok(Self::Down),
            "left" => Ok(Self::Left),
            "right" => Ok(Self::Right),
            _ => Err(QaError::invalid("Invalid scroll direction")),
        }
    }

    fn swipe_coords(self, bounds: UiBounds) -> (i32, i32, i32, i32) {
        let left = i64::from(bounds.left);
        let top = i64::from(bounds.top);
        let width = (i64::from(bounds.right) - left).max(1);
        let height = (i64::from(bounds.bottom) - top).max(1);
        let cx = (left + width / 2) as i32;
        let cy = (top + height / 2) as i32;
        let y_low = (top + (height * 3) / 4) as i32;
        let y_high = (top + height / 4) as i32;
        let x_right = (left + (width * 4) / 5) as i32;
        let x_left = (left + width / 5) as i32;
        match self {
            Self::Down => (cx, y_low, cx, y_high),
            Self::Up => (cx, y_high, cx, y_low),
            Self::Left => (x_right, cy, x_left, cy),
            Self::Right => (x_left, cy, x_right, cy),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum ElementAction {
    Tap {
        selector: UiSelector,
    },
    Input {
        selector: UiSelector,
        text: String,
    },
    Wait {
        selector: UiSelector,
        timeout_ms: u64,
        poll_interval_ms: u64,
    },
    Scroll {
        selector: UiSelector,
        direction: ScrollDirection,
        max_swipes: u8,
    },
    LaunchApp {
        package: String,
        activity: Option<String>,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct HierarchySnapshot {
    pub nodes: Vec<UiNode>,
    pub truncated: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct MobileBaseline {
    pub captured_at_ms: i64,
    pub last_accessed_seq: u64,
    pub screenshot_png: Vec<u8>,
    pub nodes: Vec<UiNode>,
}

#[derive(Default)]
pub(crate) struct BaselineStore {
    entries: BTreeMap<String, MobileBaseline>,
    next_seq: u64,
}

impl BaselineStore {
    pub(crate) fn insert(
        &mut self,
        device_id: String,
        captured_at_ms: i64,
        screenshot_png: Vec<u8>,
        nodes: Vec<UiNode>,
    ) {
        self.next_seq = self.next_seq.saturating_add(1);
        let seq = self.next_seq;
        if !self.entries.contains_key(&device_id)
            && self.entries.len() >= MAX_MOBILE_BASELINES
            && let Some(lru_key) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_accessed_seq)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&lru_key);
        }
        self.entries.insert(
            device_id,
            MobileBaseline {
                captured_at_ms,
                last_accessed_seq: seq,
                screenshot_png,
                nodes,
            },
        );
    }

    pub(crate) fn get_touch(&mut self, device_id: &str) -> Option<MobileBaseline> {
        self.next_seq = self.next_seq.saturating_add(1);
        let seq = self.next_seq;
        let entry = self.entries.get_mut(device_id)?;
        entry.last_accessed_seq = seq;
        Some(entry.clone())
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FrameStatsSummary {
    pub package: String,
    pub total_frames: usize,
    pub janky_frames: usize,
    pub jank_ratio: f64,
    pub p50_ms: f64,
    pub p90_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
    pub avg_ms: f64,
}

impl FrameStatsSummary {
    fn json(&self, device_id: &str) -> Value {
        let has_frames = self.total_frames > 0;
        let status = if has_frames {
            "collected"
        } else {
            "no_frames_recorded"
        };
        json!({
            "deviceId": device_id,
            "package": self.package,
            "hasFrames": has_frames,
            "status": status,
            "totalFrames": self.total_frames,
            "jankyFrames": self.janky_frames,
            "jankRatio": self.jank_ratio,
            "p50Ms": self.p50_ms,
            "p90Ms": self.p90_ms,
            "p95Ms": self.p95_ms,
            "p99Ms": self.p99_ms,
            "maxMs": self.max_ms,
            "avgMs": self.avg_ms,
            "isAfRunDone": false,
        })
    }
}

pub async fn devices() -> Value {
    devices_for_scope(false).await
}

pub async fn devices_for_scope(is_project_scoped: bool) -> Value {
    let (android, ios) = tokio::join!(android_devices(), ios_devices());
    let mut all: Vec<Device> = android.into_iter().chain(ios).collect();
    sort_devices(&mut all);
    json!({
        "devices": all
            .iter()
            .map(|device| device.json_for_scope(is_project_scoped))
            .collect::<Vec<_>>()
    })
}

fn is_running_state(state: &str) -> bool {
    matches!(
        state.trim().to_ascii_lowercase().as_str(),
        "device" | "booted" | "ready"
    )
}

fn sort_devices(devices: &mut [Device]) {
    devices.sort_by_key(|device| !is_running_state(&device.state));
}

async fn android_devices() -> Vec<Device> {
    let (adb, avds) = tokio::join!(
        tool("adb", &["devices", "-l"]),
        tool("emulator", &["-list-avds"]),
    );
    let mut devices = adb.map_or_else(
        |_| Vec::new(),
        |bytes| parse_adb(&String::from_utf8_lossy(&bytes)),
    );
    let avds = avds.map_or_else(
        |_| Vec::new(),
        |bytes| parse_avds(&String::from_utf8_lossy(&bytes)),
    );
    let names = futures_util::future::join_all(devices.iter().map(avd_name)).await;
    let mut running = HashSet::new();
    for (device, name) in devices.iter_mut().zip(names) {
        if let Some(name) = name {
            running.insert(name.clone());
            device.name = name;
        }
    }
    devices.extend(
        avds.into_iter()
            .filter(|name| !running.contains(name))
            .map(|name| Device {
                platform: Platform::Android,
                id: format!("avd:{name}"),
                name,
                state: "stopped".into(),
                can_touch: false,
                touch_blocked_reason: None,
            }),
    );
    devices
}

async fn avd_name(device: &Device) -> Option<String> {
    if !device.can_touch || !device.id.starts_with("emulator-") {
        return None;
    }
    avd_name_with_adb(&device.id, &tool_path("adb")).await
}

fn parse_avd_name_output(raw: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(raw).ok()?;
    let (name, status) = text.trim().split_once('\n')?;
    let trimmed = name.trim();
    (status.trim() == "OK" && valid_avd_name(trimmed)).then(|| trimmed.to_owned())
}

pub async fn avd_name_with_adb(serial: &str, adb_path: &Path) -> Option<String> {
    if !serial.starts_with("emulator-") || !valid_id(serial) {
        return None;
    }
    let output = tool_output_with_timeout(
        adb_path,
        &["-s", serial, "emu", "avd", "name"],
        AVD_PROBE_TIMEOUT,
    )
    .await
    .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_avd_name_output(&output.stdout)
}

pub async fn check_android_boot_completed(serial: &str, adb_path: &Path) -> QaResult<bool> {
    check_id(Platform::Android, serial)?;
    let output = tool_output_with_timeout(
        adb_path,
        &["-s", serial, "shell", "getprop", "sys.boot_completed"],
        AVD_PROBE_TIMEOUT,
    )
    .await?;
    if !output.status.success() {
        return Ok(false);
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim() == "1")
}

pub async fn list_android_avds_with_emulator(emulator_path: &Path) -> QaResult<Vec<String>> {
    let output =
        tool_output_with_timeout(emulator_path, &["-list-avds"], AVD_PROBE_TIMEOUT).await?;
    if !output.status.success() {
        return Err(QaError::browser("Could not list Android virtual devices"));
    }
    Ok(parse_avds(&String::from_utf8_lossy(&output.stdout)))
}

pub async fn find_running_android_avd_serial(
    avd: &str,
    adb_path: &Path,
) -> QaResult<Option<(String, bool)>> {
    if !valid_avd_name(avd) {
        return Err(QaError::invalid("Invalid Android AVD device ID"));
    }
    let output = tool_output_with_timeout(adb_path, &["devices", "-l"], AVD_PROBE_TIMEOUT).await?;
    if !output.status.success() {
        return Err(QaError::browser("Could not list Android devices"));
    }
    let devices = parse_adb(&String::from_utf8_lossy(&output.stdout));
    let mut matched: Option<(String, bool)> = None;
    let mut saw_unknown_emulator = false;
    for device in devices {
        if !device.id.starts_with("emulator-") {
            continue;
        }
        let Some(name) = avd_name_with_adb(&device.id, adb_path).await else {
            saw_unknown_emulator = true;
            continue;
        };
        if name == avd {
            if matched.is_some() {
                return Err(QaError::new(
                    hyper::StatusCode::CONFLICT,
                    "ambiguous_device",
                    "Multiple running Android emulators match this AVD name.",
                ));
            }
            let boot_completed = if device.state == "device" {
                check_android_boot_completed(&device.id, adb_path)
                    .await
                    .unwrap_or(false)
            } else {
                false
            };
            matched = Some((device.id, boot_completed));
        }
    }
    if let Some((serial, boot_completed)) = matched {
        if saw_unknown_emulator {
            return Err(QaError::new(
                hyper::StatusCode::CONFLICT,
                "ambiguous_device",
                "An attached Android emulator could not be identified; refusing to select by AVD name.",
            ));
        }
        if boot_completed {
            clear_pending_android_avd(avd);
        } else {
            note_pending_android_avd_serial(avd, &serial);
        }
        return Ok(Some((serial, boot_completed)));
    }
    if saw_unknown_emulator {
        return Err(QaError::new(
            hyper::StatusCode::CONFLICT,
            "device_identity_unknown",
            "An attached Android emulator could not be identified; refusing to launch a duplicate.",
        ));
    }
    Ok(None)
}

async fn ios_devices() -> Vec<Device> {
    tool("xcrun", &["simctl", "list", "devices", "-j"])
        .await
        .map_or_else(|_| Vec::new(), |bytes| parse_simctl(&bytes))
}

fn parse_adb(raw: &str) -> Vec<Device> {
    raw.lines()
        .skip_while(|line| !line.starts_with("List of devices attached"))
        .skip(1)
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let id = parts.next().filter(|id| valid_id(id))?;
            let state = parts.next()?;
            let name = parts
                .find_map(|part| part.strip_prefix("model:"))
                .unwrap_or(id)
                .replace('_', " ");
            Some(Device {
                platform: Platform::Android,
                id: id.into(),
                name,
                state: state.into(),
                can_touch: state == "device",
                touch_blocked_reason: None,
            })
        })
        .collect()
}

fn parse_avds(raw: &str) -> Vec<String> {
    raw.lines()
        .map(str::trim)
        .filter(|name| valid_id(name))
        .map(str::to_owned)
        .collect()
}

fn parse_simctl(raw: &[u8]) -> Vec<Device> {
    parse_simctl_with_input(raw, ios_input_tooling_present())
}

fn parse_simctl_with_input(raw: &[u8], ios_input_available: bool) -> Vec<Device> {
    let Some(runtimes) = serde_json::from_slice::<Value>(raw)
        .ok()
        .and_then(|value| value["devices"].as_object().cloned())
    else {
        return Vec::new();
    };
    let blocked_reason = (!ios_input_available).then(ios_touch_blocked_reason);
    runtimes
        .iter()
        .filter(|(runtime, _)| runtime.starts_with("com.apple.CoreSimulator.SimRuntime.iOS-"))
        .filter_map(|(_, devices)| devices.as_array())
        .flatten()
        .filter_map(|device| {
            if device["isAvailable"].as_bool() == Some(false) {
                return None;
            }
            let id = device["udid"]
                .as_str()
                .filter(|id| Uuid::parse_str(id).is_ok())?;
            let state = device["state"].as_str()?;
            let can_touch = ios_input_available && is_running_state(state);
            Some(Device {
                platform: Platform::Ios,
                id: id.into(),
                name: device["name"].as_str()?.into(),
                state: state.into(),
                can_touch,
                touch_blocked_reason: blocked_reason,
            })
        })
        .collect()
}

pub async fn screenshot(platform: Platform, id: &str) -> QaResult<Vec<u8>> {
    check_id(platform, id)?;
    let png = match platform {
        Platform::Android => tool("adb", &["-s", id, "exec-out", "screencap", "-p"]).await?,
        Platform::Ios => ios_screenshot(id).await?,
    };
    if !png.starts_with(PNG_MAGIC) {
        return Err(QaError::browser("Device returned an invalid PNG"));
    }
    Ok(png)
}

async fn ios_screenshot(id: &str) -> QaResult<Vec<u8>> {
    let dir = PrivateDirectory::create(
        std::env::temp_dir().join(format!("qa-mobile-{}", Uuid::new_v4())),
    )
    .map_err(|_| QaError::browser("Could not create mobile screenshot directory"))?;
    let path = dir.path().join("screenshot.png");
    let argument = path
        .to_str()
        .ok_or_else(|| QaError::browser("Invalid mobile screenshot path"))?;
    tool(
        "xcrun",
        &["simctl", "io", id, "screenshot", "--type=png", argument],
    )
    .await?;
    tokio::fs::read(path)
        .await
        .map_err(|_| QaError::browser("Could not read simulator screenshot"))
}

pub(crate) async fn ios_launch(id: &str, bundle_id: &str) -> QaResult<Value> {
    check_id(Platform::Ios, id)?;
    validate_ios_bundle_id(bundle_id)?;
    tool("xcrun", &["simctl", "launch", id, bundle_id]).await?;
    let can_touch = ios_input_tooling_present();
    let mut payload = json!({
        "ok": true,
        "platform": "ios",
        "deviceId": id,
        "bundleId": bundle_id,
        "canTouch": can_touch,
        "isAfRunDone": false,
    });
    if !can_touch && let Some(obj) = payload.as_object_mut() {
        obj.insert(
            "touchBlockedReason".to_string(),
            Value::String(ios_touch_blocked_reason().to_string()),
        );
    }
    Ok(payload)
}

pub(crate) async fn android_hierarchy(id: &str) -> QaResult<Value> {
    check_id(Platform::Android, id)?;
    let snapshot = fetch_android_hierarchy(id).await?;
    Ok(json!({
        "deviceId": id,
        "nodeCount": snapshot.nodes.len(),
        "truncated": snapshot.truncated,
        "nodes": snapshot.nodes.iter().map(UiNode::json).collect::<Vec<_>>(),
        "isAfRunDone": false,
    }))
}

async fn fetch_android_hierarchy(id: &str) -> QaResult<HierarchySnapshot> {
    let raw = tool(
        "adb",
        &["-s", id, "exec-out", "uiautomator", "dump", "/dev/tty"],
    )
    .await?;
    let xml = String::from_utf8_lossy(&raw);
    parse_uiautomator_xml(&xml)
}

pub(crate) async fn android_element_action(id: &str, action: ElementAction) -> QaResult<Value> {
    check_id(Platform::Android, id)?;
    match action {
        ElementAction::LaunchApp { package, activity } => {
            validate_android_package(&package)?;
            if let Some(act) = activity.as_deref() {
                validate_android_activity(act)?;
                let shell_cmd = build_am_start_command(&package, act);
                let output = tool_output("adb", &["-s", id, "shell", &shell_cmd]).await?;
                verify_am_start_output(&output)?;
            } else {
                let shell_cmd = build_monkey_command(&package);
                tool("adb", &["-s", id, "shell", &shell_cmd]).await?;
            }
            Ok(json!({
                "ok": true,
                "action": "launch_app",
                "deviceId": id,
                "package": package,
                "activity": activity,
                "isAfRunDone": false,
            }))
        }
        ElementAction::Tap { selector } => {
            ensure_selector_non_empty(&selector)?;
            let snapshot = fetch_android_hierarchy(id).await?;
            let node = resolve_unique_node(&snapshot.nodes, &selector)?.clone();
            if !node.enabled {
                return Err(QaError::element_disabled());
            }
            let cx = node.bounds.center_x();
            let cy = node.bounds.center_y();
            android_tap(id, f64::from(cx), f64::from(cy)).await?;
            Ok(json!({
                "ok": true,
                "action": "tap",
                "deviceId": id,
                "matched": node.json(),
                "tapped": {"x": cx, "y": cy},
                "isAfRunDone": false,
            }))
        }
        ElementAction::Input {
            selector,
            text: input_text,
        } => {
            ensure_selector_non_empty(&selector)?;
            text_command(&input_text)?;
            let snapshot = fetch_android_hierarchy(id).await?;
            let node = resolve_unique_node(&snapshot.nodes, &selector)?.clone();
            if !node.enabled {
                return Err(QaError::element_disabled());
            }
            let cx = node.bounds.center_x();
            let cy = node.bounds.center_y();
            android_tap(id, f64::from(cx), f64::from(cy)).await?;
            android_text(id, &input_text).await?;
            Ok(json!({
                "ok": true,
                "action": "input",
                "deviceId": id,
                "matched": node.json(),
                "tapped": {"x": cx, "y": cy},
                "isAfRunDone": false,
            }))
        }
        ElementAction::Wait {
            selector,
            timeout_ms,
            poll_interval_ms,
        } => {
            ensure_selector_non_empty(&selector)?;
            let timeout =
                Duration::from_millis(timeout_ms.clamp(MIN_WAIT_TIMEOUT_MS, MAX_WAIT_TIMEOUT_MS));
            let poll = Duration::from_millis(
                poll_interval_ms.clamp(MIN_POLL_INTERVAL_MS, MAX_POLL_INTERVAL_MS),
            );
            let deadline = Instant::now() + timeout;
            let mut attempts = 0u32;
            loop {
                attempts = attempts.saturating_add(1);
                let snapshot = fetch_android_hierarchy(id).await?;
                match resolve_unique_node(&snapshot.nodes, &selector) {
                    Ok(node) => {
                        return Ok(json!({
                            "ok": true,
                            "action": "wait",
                            "deviceId": id,
                            "attempts": attempts,
                            "matched": node.json(),
                            "isAfRunDone": false,
                        }));
                    }
                    Err(err) if err.code == "ambiguous_selector" => return Err(err),
                    Err(_) => {}
                }
                if Instant::now() >= deadline {
                    return Err(QaError::element_not_found(
                        "Timed out waiting for selector to match a UI node",
                    ));
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                tokio::time::sleep(poll.min(remaining)).await;
            }
        }
        ElementAction::Scroll {
            selector,
            direction,
            max_swipes,
        } => {
            ensure_selector_non_empty(&selector)?;
            let limit = max_swipes.clamp(1, MAX_SCROLL_SWIPES);
            let mut cached_screen_bounds: Option<UiBounds> = None;
            for swipe_idx in 0..=limit {
                let snapshot = fetch_android_hierarchy(id).await?;
                match resolve_unique_node(&snapshot.nodes, &selector) {
                    Ok(node) => {
                        return Ok(json!({
                            "ok": true,
                            "action": "scroll",
                            "deviceId": id,
                            "swipes": swipe_idx,
                            "matched": node.json(),
                            "isAfRunDone": false,
                        }));
                    }
                    Err(err) if err.code == "ambiguous_selector" => return Err(err),
                    Err(_) => {}
                }
                if swipe_idx < limit {
                    let bounds = match scrollable_bounds_from_hierarchy(&snapshot.nodes) {
                        Some(container) => container,
                        None => {
                            if cached_screen_bounds.is_none() {
                                cached_screen_bounds =
                                    Some(resolve_screen_bounds(id, &snapshot.nodes).await);
                            }
                            cached_screen_bounds.unwrap_or(UiBounds {
                                left: 0,
                                top: 0,
                                right: 720,
                                bottom: 1280,
                            })
                        }
                    };
                    let (x1, y1, x2, y2) = direction.swipe_coords(bounds);
                    swipe(id, x1, y1, x2, y2, 300).await?;
                }
            }
            Err(QaError::element_not_found(
                "Element was not found after scrolling",
            ))
        }
    }
}

pub(crate) async fn android_capture_baseline(
    id: &str,
    store: &tokio::sync::Mutex<BaselineStore>,
) -> QaResult<Value> {
    check_id(Platform::Android, id)?;
    let (screenshot_png, snapshot) = tokio::try_join!(
        screenshot(Platform::Android, id),
        fetch_android_hierarchy(id),
    )?;
    let captured_at_ms = now_ms();
    let screenshot_bytes = screenshot_png.len();
    let node_count = snapshot.nodes.len();
    store.lock().await.insert(
        id.to_string(),
        captured_at_ms,
        screenshot_png,
        snapshot.nodes,
    );
    Ok(json!({
        "ok": true,
        "deviceId": id,
        "capturedAtMs": captured_at_ms,
        "screenshotBytes": screenshot_bytes,
        "nodeCount": node_count,
        "truncated": snapshot.truncated,
        "isAfRunDone": false,
    }))
}

pub(crate) async fn android_compare_baseline(
    id: &str,
    store: &tokio::sync::Mutex<BaselineStore>,
) -> QaResult<Value> {
    check_id(Platform::Android, id)?;
    let baseline = store
        .lock()
        .await
        .get_touch(id)
        .ok_or_else(|| QaError::baseline_not_found(id))?;
    let (current_png, current_snapshot) = tokio::try_join!(
        screenshot(Platform::Android, id),
        fetch_android_hierarchy(id),
    )?;
    let baseline_png = baseline.screenshot_png;
    let pixel_diff = tokio::task::spawn_blocking(move || {
        compare_pngs(&baseline_png, &current_png, DEFAULT_PIXEL_THRESHOLD)
    })
    .await
    .map_err(|_| QaError::browser("Image comparison task failed"))??;
    let (added, removed) = diff_ui_elements(&baseline.nodes, &current_snapshot.nodes);
    Ok(json!({
        "deviceId": id,
        "baselineCapturedAtMs": baseline.captured_at_ms,
        "comparedAtMs": now_ms(),
        "pixelThreshold": DEFAULT_PIXEL_THRESHOLD,
        "pixelChangeRatio": pixel_diff.pixel_change_ratio,
        "changedPixels": pixel_diff.changed_pixels,
        "totalPixels": pixel_diff.total_pixels,
        "dimensionsChanged": pixel_diff.dimensions_changed,
        "baselineWidth": pixel_diff.baseline_width,
        "baselineHeight": pixel_diff.baseline_height,
        "currentWidth": pixel_diff.current_width,
        "currentHeight": pixel_diff.current_height,
        "addedCount": added.len(),
        "removedCount": removed.len(),
        "addedElements": added.iter().map(UiNode::json).collect::<Vec<_>>(),
        "removedElements": removed.iter().map(UiNode::json).collect::<Vec<_>>(),
        "isAfRunDone": false,
    }))
}

pub(crate) async fn android_framestats(id: &str, package: &str) -> QaResult<Value> {
    check_id(Platform::Android, id)?;
    validate_android_package(package)?;
    let shell_cmd = build_framestats_command(package);
    let raw = tool("adb", &["-s", id, "shell", &shell_cmd]).await?;
    let summary = parse_framestats(package, &String::from_utf8_lossy(&raw))?;
    Ok(summary.json(id))
}

fn shell_single_quote(raw: &str) -> String {
    let mut quoted = String::with_capacity(raw.len() + 2);
    quoted.push('\'');
    quoted.push_str(&raw.replace('\'', "'\\''"));
    quoted.push('\'');
    quoted
}

fn build_am_start_command(package: &str, activity: &str) -> String {
    let component = format!("{package}/{activity}");
    format!("am start -n {}", shell_single_quote(&component))
}

fn build_monkey_command(package: &str) -> String {
    format!(
        "monkey -p {} -c android.intent.category.LAUNCHER 1",
        shell_single_quote(package)
    )
}

fn build_framestats_command(package: &str) -> String {
    format!("dumpsys gfxinfo {} framestats", shell_single_quote(package))
}

fn verify_am_start_output(output: &std::process::Output) -> QaResult<()> {
    if !output.status.success() {
        return Err(QaError::browser("Android activity launch failed"));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{stdout}\n{stderr}");
    if combined.lines().any(|line| {
        let trimmed = line.trim_start();
        trimmed.starts_with("Error:")
            || trimmed.starts_with("Error type")
            || trimmed.contains("Activity class") && trimmed.contains("does not exist")
            || trimmed.contains("SecurityException")
    }) {
        return Err(QaError::browser(
            "Android activity launch reported an error",
        ));
    }
    Ok(())
}

fn scrollable_bounds_from_hierarchy(nodes: &[UiNode]) -> Option<UiBounds> {
    nodes
        .iter()
        .filter(|n| n.scrollable && n.bounds.is_non_empty())
        .max_by_key(|n| n.bounds.area())
        .map(|n| n.bounds)
}

async fn resolve_screen_bounds(id: &str, nodes: &[UiNode]) -> UiBounds {
    if let Ok(bytes) = tool("adb", &["-s", id, "shell", "wm", "size"]).await
        && let Some((w, h)) = parse_wm_size(&String::from_utf8_lossy(&bytes))
    {
        return UiBounds {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
    }
    let max_right = nodes.iter().map(|n| n.bounds.right).max().unwrap_or(0);
    let max_bottom = nodes.iter().map(|n| n.bounds.bottom).max().unwrap_or(0);
    if max_right > 0 && max_bottom > 0 {
        UiBounds {
            left: 0,
            top: 0,
            right: max_right,
            bottom: max_bottom,
        }
    } else {
        UiBounds {
            left: 0,
            top: 0,
            right: 720,
            bottom: 1280,
        }
    }
}

fn parse_wm_size(raw: &str) -> Option<(i32, i32)> {
    let mut physical: Option<(i32, i32)> = None;
    let mut override_size: Option<(i32, i32)> = None;
    for line in raw.lines() {
        let trimmed = line.trim();
        let target = if let Some(rest) = trimmed.strip_prefix("Override size:") {
            Some((rest.trim(), &mut override_size))
        } else {
            trimmed
                .strip_prefix("Physical size:")
                .map(|rest| (rest.trim(), &mut physical))
        };
        if let Some((dim_str, slot)) = target
            && let Some((w_raw, h_raw)) = dim_str.split_once('x')
            && let (Ok(w), Ok(h)) = (w_raw.trim().parse::<i32>(), h_raw.trim().parse::<i32>())
            && w > 0
            && h > 0
        {
            *slot = Some((w, h));
        }
    }
    override_size.or(physical)
}

fn ensure_selector_non_empty(selector: &UiSelector) -> QaResult<()> {
    if selector.is_empty() {
        return Err(QaError::invalid(
            "Selector requires at least one of text, contentDesc, resourceId, className, or packageName",
        ));
    }
    Ok(())
}

pub(crate) fn resolve_unique_node<'a>(
    nodes: &'a [UiNode],
    selector: &UiSelector,
) -> QaResult<&'a UiNode> {
    ensure_selector_non_empty(selector)?;
    let matches: Vec<&UiNode> = nodes.iter().filter(|n| selector.matches(n)).collect();
    match matches.as_slice() {
        [] => Err(QaError::element_not_found(
            "No UI node matched the exact selector",
        )),
        [only] => Ok(*only),
        many => Err(QaError::ambiguous_selector(many.len())),
    }
}

pub(crate) fn diff_ui_elements(
    baseline: &[UiNode],
    current: &[UiNode],
) -> (Vec<UiNode>, Vec<UiNode>) {
    let mut base_counts: BTreeMap<String, usize> = BTreeMap::new();
    for node in baseline {
        *base_counts.entry(node.signature()).or_insert(0) += 1;
    }
    let mut added = Vec::new();
    for node in current {
        let sig = node.signature();
        if let Some(count) = base_counts.get_mut(&sig)
            && *count > 0
        {
            *count -= 1;
            continue;
        }
        added.push(node.clone());
    }

    let mut curr_counts: BTreeMap<String, usize> = BTreeMap::new();
    for node in current {
        *curr_counts.entry(node.signature()).or_insert(0) += 1;
    }
    let mut removed = Vec::new();
    for node in baseline {
        let sig = node.signature();
        if let Some(count) = curr_counts.get_mut(&sig)
            && *count > 0
        {
            *count -= 1;
            continue;
        }
        removed.push(node.clone());
    }
    (added, removed)
}

pub(crate) fn parse_uiautomator_xml(raw: &str) -> QaResult<HierarchySnapshot> {
    let Some(start) = raw.find("<hierarchy") else {
        return Err(QaError::browser(
            "Android hierarchy dump did not contain XML",
        ));
    };
    let slice = &raw[start..];
    let xml = match slice.find("</hierarchy>") {
        Some(end) => &slice[..end + "</hierarchy>".len()],
        None => slice,
    };

    let mut nodes = Vec::new();
    let mut truncated = false;
    let bytes = xml.as_bytes();
    let mut pos = 0usize;

    while let Some(rel) = xml[pos..].find("<node") {
        let tag_start = pos + rel + "<node".len();
        let Some(&after_name) = bytes.get(tag_start) else {
            break;
        };
        if !after_name.is_ascii_whitespace() && after_name != b'>' && after_name != b'/' {
            pos = tag_start;
            continue;
        }
        let Some(tag_end) = find_xml_tag_end(xml, tag_start) else {
            break;
        };
        let attrs = parse_xml_attributes(&xml[tag_start..tag_end]);
        pos = tag_end + 1;

        let Some(bounds) = attrs.get("bounds").and_then(|raw| parse_bounds(raw)) else {
            continue;
        };
        if !bounds.is_non_empty() {
            continue;
        }

        let is_password = attrs.get("password").is_some_and(|v| v == "true");
        let raw_text = attrs.get("text").map(String::as_str).unwrap_or_default();
        let text = if is_password && !raw_text.is_empty() {
            "[REDACTED]".to_string()
        } else {
            diagnostics::redact(raw_text)
        };
        let content_desc = diagnostics::redact(
            attrs
                .get("content-desc")
                .map(String::as_str)
                .unwrap_or_default(),
        );
        let resource_id = attrs.get("resource-id").cloned().unwrap_or_default();
        let class_name = attrs.get("class").cloned().unwrap_or_default();
        let package_name = attrs.get("package").cloned().unwrap_or_default();
        let clickable = attrs.get("clickable").is_some_and(|v| v == "true");
        let enabled = attrs.get("enabled").is_none_or(|v| v == "true");
        let focused = attrs.get("focused").is_some_and(|v| v == "true");
        let scrollable = attrs.get("scrollable").is_some_and(|v| v == "true");

        let interesting = clickable
            || focused
            || scrollable
            || !text.is_empty()
            || !content_desc.is_empty()
            || !resource_id.is_empty();
        if !interesting {
            continue;
        }

        if nodes.len() >= MAX_HIERARCHY_NODES {
            truncated = true;
            break;
        }
        nodes.push(UiNode {
            text,
            content_desc,
            resource_id,
            class_name,
            package_name,
            bounds,
            clickable,
            enabled,
            focused,
            scrollable,
        });
    }

    Ok(HierarchySnapshot { nodes, truncated })
}

fn find_xml_tag_end(xml: &str, start: usize) -> Option<usize> {
    let bytes = xml.as_bytes();
    let mut i = start;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            None => {}
        }
        i += 1;
    }
    None
}

fn parse_xml_attributes(raw: &str) -> BTreeMap<String, String> {
    let mut attrs = BTreeMap::new();
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = &raw[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || (bytes[i] != b'"' && bytes[i] != b'\'') {
            continue;
        }
        let quote = bytes[i];
        i += 1;
        let val_start = i;
        while i < bytes.len() && bytes[i] != quote {
            i += 1;
        }
        let val_end = i;
        if i < bytes.len() {
            i += 1;
        }
        if !name.is_empty() {
            attrs.insert(
                name.to_string(),
                decode_xml_entities(&raw[val_start..val_end]),
            );
        }
    }
    attrs
}

fn decode_xml_entities(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';') else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                if let Ok(code) = u32::from_str_radix(&entity[2..], 16)
                    && let Some(ch) = char::from_u32(code)
                {
                    out.push(ch);
                }
            }
            _ if entity.starts_with('#') => {
                if let Ok(code) = entity[1..].parse::<u32>()
                    && let Some(ch) = char::from_u32(code)
                {
                    out.push(ch);
                }
            }
            _ => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

fn parse_bounds(raw: &str) -> Option<UiBounds> {
    let trimmed = raw.trim();
    let rest = trimmed.strip_prefix('[')?;
    let (first, second) = rest.split_once("][")?;
    let second = second.strip_suffix(']')?;
    let (left, top) = first.split_once(',')?;
    let (right, bottom) = second.split_once(',')?;
    Some(UiBounds {
        left: left.parse().ok()?,
        top: top.parse().ok()?,
        right: right.parse().ok()?,
        bottom: bottom.parse().ok()?,
    })
}

pub(crate) fn parse_framestats(package: &str, raw: &str) -> QaResult<FrameStatsSummary> {
    let mut in_profile = false;
    let mut flags_col: Option<usize> = None;
    let mut intended_col: Option<usize> = None;
    let mut completed_col: Option<usize> = None;
    let mut durations_ms: Vec<f64> = Vec::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed == "---PROFILEDATA---" {
            in_profile = !in_profile;
            if in_profile {
                flags_col = None;
                intended_col = None;
                completed_col = None;
            }
            continue;
        }
        if !in_profile || trimmed.is_empty() {
            continue;
        }
        let cols: Vec<&str> = trimmed
            .trim_end_matches(',')
            .split(',')
            .map(str::trim)
            .collect();
        if flags_col.is_none() && cols.first().copied() == Some("Flags") {
            flags_col = cols.iter().position(|&c| c == "Flags");
            intended_col = cols.iter().position(|&c| c == "IntendedVsync");
            completed_col = cols.iter().position(|&c| c == "FrameCompleted");
            continue;
        }
        let (Some(f_idx), Some(i_idx), Some(c_idx)) = (flags_col, intended_col, completed_col)
        else {
            continue;
        };
        let (Some(f_raw), Some(i_raw), Some(c_raw)) =
            (cols.get(f_idx), cols.get(i_idx), cols.get(c_idx))
        else {
            continue;
        };
        let (Ok(flags), Ok(intended), Ok(completed)) = (
            f_raw.parse::<u64>(),
            i_raw.parse::<u64>(),
            c_raw.parse::<u64>(),
        ) else {
            continue;
        };
        if flags != 0 || intended == 0 || completed < intended {
            continue;
        }
        let duration_ms = ((completed - intended) as f64) / 1_000_000.0;
        if duration_ms.is_finite() {
            durations_ms.push(duration_ms);
        }
    }

    durations_ms.sort_by(|a, b| a.total_cmp(b));
    let total_frames = durations_ms.len();
    if total_frames == 0 {
        return Ok(FrameStatsSummary {
            package: package.to_string(),
            total_frames: 0,
            janky_frames: 0,
            jank_ratio: 0.0,
            p50_ms: 0.0,
            p90_ms: 0.0,
            p95_ms: 0.0,
            p99_ms: 0.0,
            max_ms: 0.0,
            avg_ms: 0.0,
        });
    }
    let janky_frames = durations_ms
        .iter()
        .filter(|&&ms| ms > JANK_FRAME_THRESHOLD_MS)
        .count();
    let sum: f64 = durations_ms.iter().sum();
    let max_ms = *durations_ms.last().unwrap_or(&0.0);
    Ok(FrameStatsSummary {
        package: package.to_string(),
        total_frames,
        janky_frames,
        jank_ratio: (janky_frames as f64) / (total_frames as f64),
        p50_ms: percentile(&durations_ms, 50.0),
        p90_ms: percentile(&durations_ms, 90.0),
        p95_ms: percentile(&durations_ms, 95.0),
        p99_ms: percentile(&durations_ms, 99.0),
        max_ms,
        avg_ms: sum / (total_frames as f64),
    })
}

fn percentile(sorted: &[f64], pct: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = ((pct / 100.0) * ((sorted.len() - 1) as f64)).round() as usize;
    sorted[rank.min(sorted.len() - 1)]
}

pub(crate) fn validate_android_package(package: &str) -> QaResult<()> {
    if package.len() < 3 || package.len() > 128 || !package.contains('.') {
        return Err(QaError::invalid("Invalid Android package name"));
    }
    let valid = package.split('.').all(|segment| {
        let bytes = segment.as_bytes();
        !bytes.is_empty()
            && bytes[0].is_ascii_alphabetic()
            && bytes
                .iter()
                .all(|&b| b.is_ascii_alphanumeric() || b == b'_')
    });
    if !valid {
        return Err(QaError::invalid("Invalid Android package name"));
    }
    Ok(())
}

pub(crate) fn validate_android_activity(activity: &str) -> QaResult<()> {
    let bytes = activity.as_bytes();
    if bytes.is_empty() || bytes.len() > 128 || activity.contains("..") {
        return Err(QaError::invalid("Invalid Android activity name"));
    }
    if !(bytes[0] == b'.' || bytes[0].is_ascii_alphabetic()) {
        return Err(QaError::invalid("Invalid Android activity name"));
    }
    let valid = bytes
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'$'));
    if !valid || activity.ends_with('.') {
        return Err(QaError::invalid("Invalid Android activity name"));
    }
    Ok(())
}

pub(crate) fn validate_ios_bundle_id(bundle_id: &str) -> QaResult<()> {
    if bundle_id.len() < 3 || bundle_id.len() > 128 || !bundle_id.contains('.') {
        return Err(QaError::invalid("Invalid iOS bundle identifier"));
    }
    let valid = bundle_id.split('.').all(|segment| {
        let bytes = segment.as_bytes();
        !bytes.is_empty()
            && bytes[0].is_ascii_alphanumeric()
            && bytes
                .iter()
                .all(|&b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    });
    if !valid {
        return Err(QaError::invalid("Invalid iOS bundle identifier"));
    }
    Ok(())
}

pub(crate) fn ios_touch_blocked_reason() -> &'static str {
    if cfg!(target_os = "macos") {
        IOS_INPUT_TOOLING_MISSING_REASON
    } else {
        IOS_UNSUPPORTED_PLATFORM_REASON
    }
}

pub(crate) fn ensure_ios_input_available() -> QaResult<()> {
    if !cfg!(target_os = "macos") {
        return Err(QaError::unavailable(
            Capability::QaIosSimulatorInput,
            Reason::UnsupportedPlatform,
            IOS_UNSUPPORTED_PLATFORM_REASON,
        ));
    }
    if !ios_input_tooling_present() {
        return Err(QaError::unavailable(
            Capability::QaIosSimulatorInput,
            Reason::MissingDependency,
            IOS_INPUT_TOOLING_MISSING_REASON,
        ));
    }
    Ok(())
}

pub(super) async fn tap(platform: Platform, id: &str, x: f64, y: f64) -> QaResult<()> {
    match platform {
        Platform::Android => android_tap(id, x, y).await,
        Platform::Ios => ios_tap(id, x, y).await,
    }
}

async fn android_tap(id: &str, x: f64, y: f64) -> QaResult<()> {
    let x = coordinate(x)?.to_string();
    let y = coordinate(y)?.to_string();
    tool("adb", &["-s", id, "shell", "input", "tap", &x, &y]).await?;
    Ok(())
}

async fn ios_tap(id: &str, x: f64, y: f64) -> QaResult<()> {
    ensure_ios_input_available()?;
    let x = finite_non_negative_coord(x)?;
    let y = finite_non_negative_coord(y)?;
    let scale = ios_booted_device_scale(id).await?;
    let sx = format_point(x / scale);
    let sy = format_point(y / scale);
    match axe_tool_capture(&["tap", "-x", &sx, "-y", &sy, "--udid", id], None).await {
        Ok(()) => Ok(()),
        Err(AxeExecError::Failed(detail)) if is_remote_automation_timeout(&detail) => {
            axe_tool(
                &[
                    "touch", "-x", &sx, "-y", &sy, "--down", "--up", "--udid", id,
                ],
                None,
            )
            .await
        }
        Err(AxeExecError::Failed(_)) => Err(QaError::browser("iOS simulator input command failed")),
        Err(AxeExecError::Qa(err)) => Err(err),
    }
}

async fn swipe(id: &str, x1: i32, y1: i32, x2: i32, y2: i32, duration_ms: u32) -> QaResult<()> {
    let sx1 = x1.to_string();
    let sy1 = y1.to_string();
    let sx2 = x2.to_string();
    let sy2 = y2.to_string();
    let dur = duration_ms.to_string();
    tool(
        "adb",
        &[
            "-s", id, "shell", "input", "swipe", &sx1, &sy1, &sx2, &sy2, &dur,
        ],
    )
    .await?;
    Ok(())
}

pub(super) async fn text(platform: Platform, id: &str, text: &str) -> QaResult<()> {
    match platform {
        Platform::Android => android_text(id, text).await,
        Platform::Ios => ios_text(id, text).await,
    }
}

async fn android_text(id: &str, text: &str) -> QaResult<()> {
    let command = text_command(text)?;
    tool("adb", &["-s", id, "shell", &command]).await?;
    Ok(())
}

async fn ios_text(id: &str, text: &str) -> QaResult<()> {
    ensure_ios_input_available()?;
    validate_ascii_input_text(
        text,
        "iOS simulator input text requires 1 to 4096 printable ASCII bytes",
    )?;
    let _ = ios_booted_device_scale(id).await?;
    axe_tool(&["type", "--stdin", "--udid", id], Some(text.as_bytes())).await
}

fn validate_ascii_input_text(text: &str, err_msg: &str) -> QaResult<()> {
    if text.is_empty()
        || text.len() > MAX_INPUT_TEXT_BYTES
        || !text.bytes().all(|byte| (b' '..=b'~').contains(&byte))
    {
        return Err(QaError::invalid(err_msg));
    }
    Ok(())
}

fn text_command(text: &str) -> QaResult<String> {
    validate_ascii_input_text(
        text,
        "Android input text requires 1 to 4096 printable ASCII bytes",
    )?;
    let mut command = String::new();
    let mut remaining = text;
    while let Some(index) = remaining.find("%s") {
        let (chunk, rest) = remaining.split_at(index + 1);
        append_text_command(&mut command, chunk);
        command.push_str(" && ");
        remaining = rest;
    }
    append_text_command(&mut command, remaining);
    Ok(command)
}

fn append_text_command(command: &mut String, text: &str) {
    command.push_str("input text '");
    command.push_str(&text.replace('\'', "'\\''"));
    command.push('\'');
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum AndroidBootMode {
    Normal,
    MirrorWindowless,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AndroidAvdBootOutcome {
    AlreadyRunning { serial: String },
    AlreadyBooting { serial: String },
    Launched,
    Cancelled,
}

struct PendingAvdLaunch {
    launched_at: std::time::Instant,
    child: Option<tokio::process::Child>,
    serial: Option<String>,
}

fn pending_avd_launches() -> &'static StdMutex<HashMap<String, PendingAvdLaunch>> {
    static PENDING: OnceLock<StdMutex<HashMap<String, PendingAvdLaunch>>> = OnceLock::new();
    PENDING.get_or_init(|| StdMutex::new(HashMap::new()))
}

pub fn clear_pending_android_avd(avd: &str) {
    if let Ok(mut guard) = pending_avd_launches().lock() {
        guard.remove(avd);
    }
}

fn note_pending_android_avd_serial(avd: &str, serial: &str) {
    if let Ok(mut guard) = pending_avd_launches().lock()
        && let Some(entry) = guard.get_mut(avd)
    {
        entry.serial = Some(serial.to_owned());
    }
}

#[derive(Default)]
struct ShuttingDownTargets {
    serials: HashSet<String>,
    avds: HashSet<String>,
}

fn shutting_down_targets() -> &'static StdMutex<ShuttingDownTargets> {
    static TARGETS: OnceLock<StdMutex<ShuttingDownTargets>> = OnceLock::new();
    TARGETS.get_or_init(|| StdMutex::new(ShuttingDownTargets::default()))
}

pub fn is_android_serial_shutting_down(serial: &str) -> bool {
    shutting_down_targets()
        .lock()
        .is_ok_and(|targets| targets.serials.contains(serial))
}

pub fn is_android_avd_shutting_down(avd: &str) -> bool {
    shutting_down_targets()
        .lock()
        .is_ok_and(|targets| targets.avds.contains(avd))
}

fn pending_avd_for_serial(serial: &str) -> Option<String> {
    pending_avd_launches()
        .lock()
        .ok()?
        .iter()
        .find(|(_, entry)| entry.serial.as_deref() == Some(serial))
        .map(|(avd, _)| avd.clone())
}

struct ShutdownGuard {
    serial: String,
    avd: Option<String>,
}

impl ShutdownGuard {
    fn acquire(serial: &str, avd: Option<String>) -> Self {
        if let Ok(mut targets) = shutting_down_targets().lock() {
            targets.serials.insert(serial.to_owned());
            if let Some(ref name) = avd {
                targets.avds.insert(name.clone());
            }
        }
        Self {
            serial: serial.to_owned(),
            avd,
        }
    }
}

impl Drop for ShutdownGuard {
    fn drop(&mut self) {
        if let Ok(mut targets) = shutting_down_targets().lock() {
            targets.serials.remove(&self.serial);
            if let Some(ref name) = self.avd {
                targets.avds.remove(name);
            }
        }
    }
}

fn clear_pending_android_avd_by_serial(serial: &str) {
    if let Ok(mut guard) = pending_avd_launches().lock() {
        guard.retain(|_, entry| entry.serial.as_deref() != Some(serial));
    }
}

pub fn poll_pending_android_avd_failure(avd: &str) -> Option<String> {
    let mut guard = pending_avd_launches().lock().ok()?;
    let entry = guard.get_mut(avd)?;
    if let Some(child) = entry.child.as_mut() {
        match child.try_wait() {
            Ok(Some(status)) if !status.success() => {
                guard.remove(avd);
                return Some(format!(
                    "Android emulator exited with {status} before finishing boot."
                ));
            }
            Ok(Some(_)) => {
                entry.child = None;
            }
            Ok(None) | Err(_) => {}
        }
    }
    None
}

fn is_pending_android_avd_active(avd: &str) -> bool {
    if poll_pending_android_avd_failure(avd).is_some() {
        return false;
    }
    let Ok(mut guard) = pending_avd_launches().lock() else {
        return false;
    };
    let Some(entry) = guard.get(avd) else {
        return false;
    };
    if entry.launched_at.elapsed() >= AVD_LAUNCH_COOLDOWN && entry.child.is_none() {
        guard.remove(avd);
        return false;
    }
    true
}

fn record_pending_android_avd(avd: &str, child: tokio::process::Child) {
    if let Ok(mut guard) = pending_avd_launches().lock() {
        guard.insert(
            avd.to_owned(),
            PendingAvdLaunch {
                launched_at: std::time::Instant::now(),
                child: Some(child),
                serial: None,
            },
        );
    }
}

async fn wait_cancel(cancel_rx: Option<&mut tokio::sync::watch::Receiver<bool>>) {
    let Some(rx) = cancel_rx else {
        std::future::pending::<()>().await;
        return;
    };
    loop {
        if *rx.borrow() || rx.changed().await.is_err() {
            return;
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum BootTarget<'a> {
    AndroidAvd(&'a str),
    IosSimulator(&'a str),
}

pub fn parse_android_avd_target(raw: &str) -> Option<&str> {
    raw.strip_prefix("avd:").filter(|name| valid_avd_name(name))
}

fn build_android_emulator_args(avd: &str, mode: AndroidBootMode) -> Vec<String> {
    let mut args = vec!["-avd".to_owned(), avd.to_owned()];
    if mode == AndroidBootMode::MirrorWindowless {
        args.extend([
            "-no-window".to_owned(),
            "-no-audio".to_owned(),
            "-no-boot-anim".to_owned(),
        ]);
    }
    args
}

fn android_boot_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

pub async fn boot(platform: Platform, id: &str) -> QaResult<()> {
    boot_with_mode(platform, id, AndroidBootMode::Normal)
        .await
        .map(|_| ())
}

pub async fn boot_with_mode(
    platform: Platform,
    id: &str,
    mode: AndroidBootMode,
) -> QaResult<AndroidAvdBootOutcome> {
    match parse_boot_target(platform, id)? {
        BootTarget::AndroidAvd(avd) => {
            let adb = tool_path("adb");
            let emulator = tool_path("emulator");
            boot_android_avd_with_tools(avd, mode, &adb, &emulator).await
        }
        BootTarget::IosSimulator(udid) => {
            if mode == AndroidBootMode::MirrorWindowless {
                return Err(QaError::invalid(
                    "windowless is only supported for Android emulators",
                ));
            }
            boot_ios_simulator(udid)
                .await
                .map(|()| AndroidAvdBootOutcome::Launched)
        }
    }
}

fn parse_boot_target(platform: Platform, id: &str) -> QaResult<BootTarget<'_>> {
    match platform {
        Platform::Android => {
            let avd = parse_android_avd_target(id)
                .ok_or_else(|| QaError::invalid("Invalid Android AVD device ID"))?;
            Ok(BootTarget::AndroidAvd(avd))
        }
        Platform::Ios => {
            check_id(Platform::Ios, id)?;
            Ok(BootTarget::IosSimulator(id))
        }
    }
}

fn valid_avd_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
}

async fn boot_ios_simulator(udid: &str) -> QaResult<()> {
    let output = tool_output("xcrun", &["simctl", "boot", udid]).await?;
    if output.status.success()
        || String::from_utf8_lossy(&output.stderr)
            .contains("Unable to boot device in current state: Booted")
    {
        return Ok(());
    }
    Err(QaError::browser("Could not boot iOS simulator"))
}

pub async fn boot_android_avd_with_tools(
    avd: &str,
    mode: AndroidBootMode,
    adb_path: &Path,
    emulator_path: &Path,
) -> QaResult<AndroidAvdBootOutcome> {
    boot_android_avd_cancellable(avd, mode, adb_path, emulator_path, None).await
}

pub async fn boot_android_avd_cancellable(
    avd: &str,
    mode: AndroidBootMode,
    adb_path: &Path,
    emulator_path: &Path,
    mut cancel_rx: Option<&mut tokio::sync::watch::Receiver<bool>>,
) -> QaResult<AndroidAvdBootOutcome> {
    if !valid_avd_name(avd) {
        return Err(QaError::invalid("Invalid Android AVD device ID"));
    }
    if cancel_rx.as_deref().is_some_and(|rx| *rx.borrow()) {
        return Ok(AndroidAvdBootOutcome::Cancelled);
    }
    let _guard = tokio::select! {
        biased;
        () = wait_cancel(cancel_rx.as_deref_mut()) => {
            return Ok(AndroidAvdBootOutcome::Cancelled);
        }
        guard = android_boot_lock().lock() => guard,
    };
    if cancel_rx.as_deref().is_some_and(|rx| *rx.borrow()) {
        return Ok(AndroidAvdBootOutcome::Cancelled);
    }
    if is_android_avd_shutting_down(avd) {
        return Err(QaError::new(
            hyper::StatusCode::CONFLICT,
            "device_shutting_down",
            "Android emulator is currently shutting down.",
        ));
    }
    let running_probe = tokio::select! {
        biased;
        () = wait_cancel(cancel_rx.as_deref_mut()) => {
            return Ok(AndroidAvdBootOutcome::Cancelled);
        }
        res = find_running_android_avd_serial(avd, adb_path) => res,
    };
    match running_probe {
        Ok(Some((serial, boot_completed))) => {
            if is_android_serial_shutting_down(&serial) {
                return Err(QaError::new(
                    hyper::StatusCode::CONFLICT,
                    "device_shutting_down",
                    "Android emulator is currently shutting down.",
                ));
            }
            clear_pending_android_avd(avd);
            return Ok(if boot_completed {
                AndroidAvdBootOutcome::AlreadyRunning { serial }
            } else {
                AndroidAvdBootOutcome::AlreadyBooting { serial }
            });
        }
        Ok(None) => {}
        Err(err) => {
            if mode == AndroidBootMode::MirrorWindowless
                || err.code == "ambiguous_device"
                || err.code == "device_identity_unknown"
            {
                return Err(err);
            }
        }
    }
    if is_pending_android_avd_active(avd) {
        return Ok(AndroidAvdBootOutcome::AlreadyBooting {
            serial: String::new(),
        });
    }
    if mode == AndroidBootMode::MirrorWindowless {
        let available = tokio::select! {
            biased;
            () = wait_cancel(cancel_rx.as_deref_mut()) => {
                return Ok(AndroidAvdBootOutcome::Cancelled);
            }
            res = list_android_avds_with_emulator(emulator_path) => res?,
        };
        if !available.iter().any(|name| name == avd) {
            return Err(QaError::new(
                hyper::StatusCode::NOT_FOUND,
                "device_not_found",
                "Android virtual device not found",
            ));
        }
    }
    if cancel_rx.as_deref().is_some_and(|rx| *rx.borrow()) {
        return Ok(AndroidAvdBootOutcome::Cancelled);
    }
    let args = build_android_emulator_args(avd, mode);
    let mut cmd = Command::new(emulator_path);
    af_desk_core::publish_credential::strip_publish_credential_env(&mut cmd);
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(false);
    #[cfg(unix)]
    cmd.process_group(0);
    let child = cmd.spawn().map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            QaError::unavailable(
                Capability::QaMobileTooling,
                Reason::MissingDependency,
                "Mobile device tooling is unavailable",
            )
        } else {
            QaError::browser("Could not launch Android emulator")
        }
    })?;
    record_pending_android_avd(avd, child);
    Ok(AndroidAvdBootOutcome::Launched)
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum ShutdownTarget<'a> {
    AndroidEmulator(&'a str),
    IosSimulator(&'a str),
}

pub(crate) async fn shutdown(platform: Platform, id: &str) -> QaResult<()> {
    match parse_shutdown_target(platform, id)? {
        ShutdownTarget::AndroidEmulator(serial) => shutdown_android_emulator(serial).await,
        ShutdownTarget::IosSimulator(udid) => shutdown_ios_simulator(udid).await,
    }
}

fn parse_shutdown_target(platform: Platform, id: &str) -> QaResult<ShutdownTarget<'_>> {
    match platform {
        Platform::Android => {
            check_id(Platform::Android, id)?;
            if !id.starts_with("emulator-") {
                return Err(QaError::invalid("Only Android emulators can be shut down"));
            }
            Ok(ShutdownTarget::AndroidEmulator(id))
        }
        Platform::Ios => {
            check_id(Platform::Ios, id)?;
            Ok(ShutdownTarget::IosSimulator(id))
        }
    }
}

async fn shutdown_ios_simulator(udid: &str) -> QaResult<()> {
    let output = tool_output("xcrun", &["simctl", "shutdown", udid]).await?;
    if output.status.success()
        || String::from_utf8_lossy(&output.stderr)
            .contains("Unable to shutdown device in current state: Shutdown")
    {
        return Ok(());
    }
    Err(QaError::browser("Could not shut down iOS simulator"))
}

async fn shutdown_android_emulator(serial: &str) -> QaResult<()> {
    shutdown_android_emulator_with_adb(serial, &tool_path("adb")).await
}

pub async fn shutdown_android_emulator_with_adb(serial: &str, adb_path: &Path) -> QaResult<()> {
    shutdown_android_emulator_with_timeout(
        serial,
        adb_path,
        SHUTDOWN_WAIT_TIMEOUT,
        SHUTDOWN_POLL_INTERVAL,
    )
    .await
}

async fn android_serial_attached(serial: &str, adb_path: &Path) -> Option<bool> {
    let output = tool_output_with_timeout(adb_path, &["devices", "-l"], AVD_PROBE_TIMEOUT)
        .await
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let devices = parse_adb(&String::from_utf8_lossy(&output.stdout));
    Some(devices.iter().any(|device| device.id == serial))
}

pub async fn shutdown_android_emulator_with_timeout(
    serial: &str,
    adb_path: &Path,
    wait_timeout: Duration,
    poll_interval: Duration,
) -> QaResult<()> {
    check_id(Platform::Android, serial)?;
    if !serial.starts_with("emulator-") {
        return Err(QaError::invalid("Only Android emulators can be shut down"));
    }
    let resolved_avd = avd_name_with_adb(serial, adb_path)
        .await
        .or_else(|| pending_avd_for_serial(serial));
    let _shutdown_guard = ShutdownGuard::acquire(serial, resolved_avd.clone());
    let output =
        tool_output_with_timeout(adb_path, &["-s", serial, "emu", "kill"], COMMAND_TIMEOUT).await?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.success() || stderr.contains("not found") || stderr.contains("offline") {
        let deadline = std::time::Instant::now() + wait_timeout;
        loop {
            match android_serial_attached(serial, adb_path).await {
                Some(false) | None => break,
                Some(true) => {
                    if std::time::Instant::now() >= deadline {
                        return Err(QaError::new(
                            hyper::StatusCode::CONFLICT,
                            "device_shutting_down",
                            "Android emulator is still shutting down.",
                        ));
                    }
                    tokio::time::sleep(poll_interval).await;
                }
            }
        }
        if let Some(avd) = resolved_avd.as_deref() {
            clear_pending_android_avd(avd);
        }
        clear_pending_android_avd_by_serial(serial);
        return Ok(());
    }
    Err(QaError::browser("Could not shut down Android emulator"))
}

pub fn check_id(platform: Platform, id: &str) -> QaResult<()> {
    if platform == Platform::Android && id.starts_with("avd:") {
        return Err(QaError::unavailable(
            Capability::QaMobileTooling,
            Reason::MissingDependency,
            "Android virtual device is not running",
        ));
    }
    let valid = match platform {
        Platform::Android => valid_id(id),
        Platform::Ios => Uuid::parse_str(id)
            .is_ok_and(|parsed| parsed.hyphenated().to_string().eq_ignore_ascii_case(id)),
    };
    if !valid {
        return Err(QaError::invalid("Invalid mobile device ID"));
    }
    Ok(())
}

fn valid_id(id: &str) -> bool {
    id.len() <= 128
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.:[]".contains(&byte))
}

fn finite_non_negative_coord(value: f64) -> QaResult<f64> {
    if !(0.0..=f64::from(i32::MAX)).contains(&value) || !value.is_finite() {
        return Err(QaError::invalid("Invalid tap coordinates"));
    }
    Ok(value)
}

fn coordinate(value: f64) -> QaResult<i32> {
    Ok(finite_non_negative_coord(value)?.round() as i32)
}

fn format_point(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    if (rounded.fract()).abs() < 1e-6 {
        format!("{:.0}", rounded)
    } else {
        let s = format!("{rounded:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn parse_simctl_device_entry(raw: &[u8], udid: &str) -> Option<(String, Option<String>)> {
    let runtimes = serde_json::from_slice::<Value>(raw)
        .ok()
        .and_then(|value| value["devices"].as_object().cloned())?;
    runtimes
        .iter()
        .filter(|(runtime, _)| runtime.starts_with("com.apple.CoreSimulator.SimRuntime.iOS-"))
        .filter_map(|(_, devices)| devices.as_array())
        .flatten()
        .find_map(|device| {
            let entry_udid = device["udid"].as_str()?;
            if !entry_udid.eq_ignore_ascii_case(udid) {
                return None;
            }
            if device["isAvailable"].as_bool() == Some(false) {
                return None;
            }
            let state = device["state"].as_str()?.to_string();
            let device_type = device["deviceTypeIdentifier"].as_str().map(str::to_string);
            Some((state, device_type))
        })
}

fn parse_devicetype_bundle_path(raw: &[u8], device_type_id: &str) -> Option<PathBuf> {
    let list = serde_json::from_slice::<Value>(raw)
        .ok()
        .and_then(|value| value["devicetypes"].as_array().cloned())?;
    list.into_iter().find_map(|entry| {
        (entry["identifier"].as_str() == Some(device_type_id))
            .then(|| entry["bundlePath"].as_str().map(PathBuf::from))
            .flatten()
    })
}

fn parse_capabilities_scale(raw: &[u8]) -> Option<f64> {
    let parsed = serde_json::from_slice::<Value>(raw).ok()?;
    let caps = &parsed["capabilities"];
    let display_scale = caps["displays"]
        .as_array()
        .and_then(|displays| displays.first())
        .and_then(|display| display["scale"].as_f64());
    let artwork_scale = caps["ArtworkTraits"]["ArtworkDeviceScaleFactor"].as_f64();
    display_scale
        .or(artwork_scale)
        .filter(|scale| scale.is_finite() && *scale >= 1.0)
}

fn ios_scale_cache() -> &'static StdMutex<HashMap<PathBuf, f64>> {
    static CACHE: OnceLock<StdMutex<HashMap<PathBuf, f64>>> = OnceLock::new();
    CACHE.get_or_init(|| StdMutex::new(HashMap::new()))
}

async fn ios_booted_device_scale(udid: &str) -> QaResult<f64> {
    let raw_devices = tool("xcrun", &["simctl", "list", "devices", "-j"]).await?;
    let Some((state, device_type)) = parse_simctl_device_entry(&raw_devices, udid) else {
        return Err(QaError::browser("iOS simulator device not found"));
    };
    if !is_running_state(&state) {
        return Err(QaError::browser("iOS simulator is not booted"));
    }
    let Some(device_type_id) = device_type else {
        return Ok(1.0);
    };
    let Ok(raw_types) = tool("xcrun", &["simctl", "list", "devicetypes", "-j"]).await else {
        return Ok(1.0);
    };
    let Some(bundle_path) = parse_devicetype_bundle_path(&raw_types, &device_type_id) else {
        return Ok(1.0);
    };
    let plist_path = bundle_path.join("Contents/Resources/capabilities.plist");
    if let Ok(guard) = ios_scale_cache().lock()
        && let Some(&cached) = guard.get(&plist_path)
    {
        return Ok(cached);
    }
    let Some(plist_arg) = plist_path.to_str() else {
        return Ok(1.0);
    };
    let Ok(json_bytes) = tool("plutil", &["-convert", "json", "-o", "-", plist_arg]).await else {
        return Ok(1.0);
    };
    let scale = parse_capabilities_scale(&json_bytes).unwrap_or(1.0);
    if let Ok(mut guard) = ios_scale_cache().lock() {
        guard.insert(plist_path, scale);
    }
    Ok(scale)
}

enum AxeExecError {
    Qa(QaError),
    Failed(String),
}

fn is_remote_automation_timeout(detail: &str) -> bool {
    detail
        .to_ascii_lowercase()
        .contains("remote automation session")
}

async fn axe_tool(args: &[&str], stdin_bytes: Option<&[u8]>) -> QaResult<()> {
    match axe_tool_capture(args, stdin_bytes).await {
        Ok(()) => Ok(()),
        Err(AxeExecError::Failed(_)) => Err(QaError::browser("iOS simulator input command failed")),
        Err(AxeExecError::Qa(err)) => Err(err),
    }
}

async fn axe_tool_capture(args: &[&str], stdin_bytes: Option<&[u8]>) -> Result<(), AxeExecError> {
    let executable = tool_path("axe");
    if !executable.is_file() {
        return Err(AxeExecError::Qa(QaError::unavailable(
            Capability::QaIosSimulatorInput,
            Reason::MissingDependency,
            IOS_INPUT_TOOLING_MISSING_REASON,
        )));
    }
    let mut cmd = Command::new(executable);
    af_desk_core::publish_credential::strip_publish_credential_env(&mut cmd);
    cmd.env_remove(af_desk_core::config::TOKEN_ENV_VAR);
    cmd.args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if stdin_bytes.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    let mut child = cmd.spawn().map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            AxeExecError::Qa(QaError::unavailable(
                Capability::QaIosSimulatorInput,
                Reason::MissingDependency,
                IOS_INPUT_TOOLING_MISSING_REASON,
            ))
        } else {
            AxeExecError::Qa(QaError::browser(
                "Could not run iOS simulator input command",
            ))
        }
    })?;
    if let Some(bytes) = stdin_bytes
        && let Some(mut stdin) = child.stdin.take()
    {
        stdin.write_all(bytes).await.map_err(|_| {
            AxeExecError::Qa(QaError::browser("Could not write iOS simulator text input"))
        })?;
    }
    let output = tokio::time::timeout(AXE_COMMAND_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| AxeExecError::Qa(QaError::timeout("iOS simulator input command timed out")))?
        .map_err(|_| {
            AxeExecError::Qa(QaError::browser(
                "Could not collect iOS simulator input output",
            ))
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(AxeExecError::Failed(format!("{stderr}\n{stdout}")));
    }
    Ok(())
}

fn now_ms() -> i64 {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
}

async fn tool_output_with_timeout(
    executable: &Path,
    args: &[&str],
    timeout: Duration,
) -> QaResult<std::process::Output> {
    let mut cmd = Command::new(executable);
    af_desk_core::publish_credential::strip_publish_credential_env(&mut cmd);
    tokio::time::timeout(
        timeout,
        cmd.args(args)
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| QaError::timeout("Mobile device command timed out"))?
    .map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            QaError::unavailable(
                Capability::QaMobileTooling,
                Reason::MissingDependency,
                "Mobile device tooling is unavailable",
            )
        } else {
            QaError::browser("Could not run mobile device command")
        }
    })
}

async fn tool_output(program: &str, args: &[&str]) -> QaResult<std::process::Output> {
    let executable = tool_path(program);
    tool_output_with_timeout(&executable, args, COMMAND_TIMEOUT).await
}

async fn tool(program: &str, args: &[&str]) -> QaResult<Vec<u8>> {
    let output = tool_output(program, args).await?;
    if !output.status.success() {
        return Err(QaError::browser("Mobile device command failed"));
    }
    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adb_devices_include_state_and_touch_capability() {
        let devices = parse_adb(
            "* daemon started successfully\nList of devices attached\nemulator-5554 device product:test model:Pixel_8\nusb-1 offline\nusb-2 unauthorized\n",
        );
        assert_eq!(
            devices.iter().map(Device::json).collect::<Vec<_>>(),
            [
                json!({"platform": "android", "deviceId": "emulator-5554", "name": "Pixel 8", "state": "device", "canTouch": true}),
                json!({"platform": "android", "deviceId": "usb-1", "name": "usb-1", "state": "offline", "canTouch": false}),
                json!({"platform": "android", "deviceId": "usb-2", "name": "usb-2", "state": "unauthorized", "canTouch": false}),
            ]
        );
        assert_eq!(
            parse_avds("Pixel_API_35\n\nTablet\ninvalid name\n"),
            ["Pixel_API_35", "Tablet"]
        );
    }

    #[test]
    fn simctl_only_lists_available_ios_simulators() {
        let input = json!({"devices": {
            "com.apple.CoreSimulator.SimRuntime.iOS-18-0": [
                {"udid": "8010C576-41B5-4C64-BA6C-8D3CE304109B", "name": "Phone", "state": "Booted", "isAvailable": true},
                {"udid": "7224A642-4489-4042-9E66-212682FBA799", "name": "Old", "state": "Shutdown", "isAvailable": false},
            ],
            "com.apple.CoreSimulator.SimRuntime.tvOS-18-0": [
                {"udid": "AD11C77F-0104-49B6-8A29-FA9B025D5AB7", "name": "TV", "state": "Shutdown"}
            ],
        }});
        let devices = parse_simctl_with_input(&serde_json::to_vec(&input).unwrap(), false);
        assert_eq!(
            devices.iter().map(Device::json).collect::<Vec<_>>(),
            [json!({
                "platform": "ios",
                "deviceId": "8010C576-41B5-4C64-BA6C-8D3CE304109B",
                "name": "Phone",
                "state": "Booted",
                "canTouch": false,
                "touchBlockedReason": ios_touch_blocked_reason(),
            })]
        );
        let ready_devices = parse_simctl_with_input(&serde_json::to_vec(&input).unwrap(), true);
        assert_eq!(
            ready_devices.iter().map(Device::json).collect::<Vec<_>>(),
            [json!({
                "platform": "ios",
                "deviceId": "8010C576-41B5-4C64-BA6C-8D3CE304109B",
                "name": "Phone",
                "state": "Booted",
                "canTouch": true,
            })]
        );
    }

    #[test]
    fn ios_scale_and_point_formatting_resolve_devicetype_capabilities() {
        let devices_json = json!({"devices": {
            "com.apple.CoreSimulator.SimRuntime.iOS-27-0": [
                {
                    "udid": "19AF7BC2-8C14-4D0D-B748-EE4A40D85366",
                    "name": "iPhone 18 Pro",
                    "state": "Booted",
                    "isAvailable": true,
                    "deviceTypeIdentifier": "com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro"
                }
            ]
        }});
        let entry = parse_simctl_device_entry(
            &serde_json::to_vec(&devices_json).unwrap(),
            "19af7bc2-8c14-4d0d-b748-ee4a40d85366",
        )
        .unwrap();
        assert_eq!(entry.0, "Booted");
        assert_eq!(
            entry.1.as_deref(),
            Some("com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro")
        );

        let types_json = json!({"devicetypes": [
            {
                "identifier": "com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro",
                "bundlePath": "/tmp/FakePhone.simdevicetype"
            }
        ]});
        assert_eq!(
            parse_devicetype_bundle_path(
                &serde_json::to_vec(&types_json).unwrap(),
                "com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro",
            ),
            Some(PathBuf::from("/tmp/FakePhone.simdevicetype"))
        );

        let caps_json = json!({
            "capabilities": {
                "displays": [{"scale": 3}],
                "ArtworkTraits": {"ArtworkDeviceScaleFactor": 3}
            }
        });
        assert_eq!(
            parse_capabilities_scale(&serde_json::to_vec(&caps_json).unwrap()),
            Some(3.0)
        );
        assert_eq!(format_point(510.0 / 3.0), "170");
        assert_eq!(format_point(100.0 / 3.0), "33.33");
        assert!(validate_ascii_input_text("hello!", "err").is_ok());
        assert!(validate_ascii_input_text("한글", "err").is_err());
    }

    #[test]
    fn mobile_arguments_reject_flags_metacharacters_and_invalid_coordinates() {
        for id in ["-e", "id;command", "../device", "device name"] {
            assert!(check_id(Platform::Android, id).is_err());
        }
        assert!(check_id(Platform::Android, "127.0.0.1:5555").is_ok());
        assert!(coordinate(-1.0).is_err());
        assert!(coordinate(f64::NAN).is_err());
        assert_eq!(coordinate(3.6).unwrap(), 4);
    }

    #[test]
    fn android_text_quotes_shell_characters_and_preserves_literal_percent_s() {
        assert_eq!(
            text_command("a';$(cmd) %s%s").unwrap(),
            "input text 'a'\\'';$(cmd) %' && input text 's%' && input text 's'"
        );
        assert!(text_command("line\nbreak").is_err());
        assert!(text_command(&"a".repeat(MAX_INPUT_TEXT_BYTES + 1)).is_err());
    }

    #[test]
    fn running_and_booted_devices_sort_before_stopped_devices() {
        let mut devices = vec![
            Device {
                platform: Platform::Android,
                id: "avd:Medium_Phone".into(),
                name: "Medium_Phone".into(),
                state: "stopped".into(),
                can_touch: false,
                touch_blocked_reason: None,
            },
            Device {
                platform: Platform::Ios,
                id: "7224A642-4489-4042-9E66-212682FBA799".into(),
                name: "Shutdown Sim".into(),
                state: "Shutdown".into(),
                can_touch: false,
                touch_blocked_reason: Some(IOS_INPUT_TOOLING_MISSING_REASON),
            },
            Device {
                platform: Platform::Android,
                id: "emulator-5554".into(),
                name: "Pixel 8".into(),
                state: "device".into(),
                can_touch: true,
                touch_blocked_reason: None,
            },
            Device {
                platform: Platform::Ios,
                id: "8010C576-41B5-4C64-BA6C-8D3CE304109B".into(),
                name: "iPhone 18 Pro".into(),
                state: "Booted".into(),
                can_touch: false,
                touch_blocked_reason: Some(IOS_INPUT_TOOLING_MISSING_REASON),
            },
        ];
        sort_devices(&mut devices);
        let ids: Vec<&str> = devices.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "emulator-5554",
                "8010C576-41B5-4C64-BA6C-8D3CE304109B",
                "avd:Medium_Phone",
                "7224A642-4489-4042-9E66-212682FBA799",
            ]
        );
    }

    #[test]
    fn boot_target_validation_accepts_safe_ids_and_rejects_malformed_inputs() {
        assert_eq!(
            parse_boot_target(Platform::Android, "avd:Pixel_API_35.1").unwrap(),
            BootTarget::AndroidAvd("Pixel_API_35.1")
        );
        assert_eq!(
            parse_boot_target(Platform::Ios, "8010C576-41B5-4C64-BA6C-8D3CE304109B").unwrap(),
            BootTarget::IosSimulator("8010C576-41B5-4C64-BA6C-8D3CE304109B")
        );
        for bad_android in [
            "emulator-5554",
            "avd:",
            "avd:-flag",
            "avd:../escape",
            "avd:a;id",
            "avd:a b",
            "avd:foo:bar",
        ] {
            let err = parse_boot_target(Platform::Android, bad_android).unwrap_err();
            assert_eq!(err.status, hyper::StatusCode::BAD_REQUEST);
        }
        for bad_ios in [
            "not-a-uuid",
            "-e",
            "8010C57641B54C64BA6C8D3CE304109B",
            "../8010C576-41B5-4C64-BA6C-8D3CE304109B",
        ] {
            let err = parse_boot_target(Platform::Ios, bad_ios).unwrap_err();
            assert_eq!(err.status, hyper::StatusCode::BAD_REQUEST);
        }
    }

    #[test]
    fn hierarchy_parser_extracts_interactive_nodes_and_redacts_passwords() {
        let xml = r#"UI hierchary dumped to: /dev/tty
<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>
<hierarchy rotation="0">
  <node index="0" text="" resource-id="" class="android.widget.FrameLayout" package="com.example.shop" content-desc="" clickable="false" enabled="true" focused="false" scrollable="false" bounds="[0,0][1080,2400]">
    <node index="1" text="Search &amp; Filter" resource-id="com.example.shop:id/search_btn" class="android.widget.Button" package="com.example.shop" content-desc="Open search" clickable="true" enabled="true" focused="false" scrollable="false" bounds="[40,120][240,220]" />
    <node index="2" text="super-secret-pass" password="true" resource-id="com.example.shop:id/pw_input" class="android.widget.EditText" package="com.example.shop" content-desc="" clickable="true" enabled="true" focused="true" scrollable="false" bounds="[40,300][1040,420]" />
    <node index="3" text="" resource-id="" class="android.view.View" package="com.example.shop" content-desc="" clickable="false" enabled="true" focused="false" scrollable="false" bounds="[0,0][0,0]" />
  </node>
</hierarchy>"#;
        let snapshot = parse_uiautomator_xml(xml).unwrap();
        assert!(!snapshot.truncated);
        assert_eq!(snapshot.nodes.len(), 2);
        assert_eq!(snapshot.nodes[0].text, "Search & Filter");
        assert_eq!(snapshot.nodes[0].bounds.center_x(), 140);
        assert_eq!(snapshot.nodes[0].bounds.center_y(), 170);
        assert_eq!(snapshot.nodes[1].text, "[REDACTED]");
        assert!(snapshot.nodes[1].focused);
    }

    #[test]
    fn selector_resolution_is_strictly_unique_and_fail_closed() {
        let xml = r#"<hierarchy>
            <node text="Buy" resource-id="com.app:id/buy_1" class="android.widget.Button" package="com.app" content-desc="" clickable="true" enabled="true" focused="false" scrollable="false" bounds="[0,0][100,100]" />
            <node text="Buy" resource-id="com.app:id/buy_2" class="android.widget.Button" package="com.app" content-desc="" clickable="true" enabled="true" focused="false" scrollable="false" bounds="[0,120][100,220]" />
        </hierarchy>"#;
        let snapshot = parse_uiautomator_xml(xml).unwrap();

        let ambiguous = resolve_unique_node(
            &snapshot.nodes,
            &UiSelector {
                text: Some("Buy".into()),
                ..UiSelector::default()
            },
        )
        .unwrap_err();
        assert_eq!(ambiguous.status, hyper::StatusCode::CONFLICT);
        assert_eq!(ambiguous.code, "ambiguous_selector");

        let missing = resolve_unique_node(
            &snapshot.nodes,
            &UiSelector {
                text: Some("Checkout".into()),
                ..UiSelector::default()
            },
        )
        .unwrap_err();
        assert_eq!(missing.status, hyper::StatusCode::NOT_FOUND);
        assert_eq!(missing.code, "element_not_found");

        let exact = resolve_unique_node(
            &snapshot.nodes,
            &UiSelector {
                text: Some("Buy".into()),
                resource_id: Some("com.app:id/buy_2".into()),
                ..UiSelector::default()
            },
        )
        .unwrap();
        assert_eq!(exact.bounds.center_y(), 170);
    }

    #[test]
    fn package_activity_and_bundle_id_validators_reject_shell_injection() {
        assert!(validate_android_package("com.example.shop_app").is_ok());
        for bad in [
            "single",
            "-flag",
            "com.example;rm -rf /",
            "com.example$(id)",
            "com.example`id`",
            "com.example..bad",
            "com.example/Main",
            "123.bad.pkg",
        ] {
            assert!(validate_android_package(bad).is_err(), "{bad}");
        }

        assert!(validate_android_activity(".MainActivity").is_ok());
        assert!(validate_android_activity("com.example.Main$Inner").is_ok());
        for bad in ["", "-n", "..Main", "Main;id", "Main Activity", "Main."] {
            assert!(validate_android_activity(bad).is_err(), "{bad}");
        }

        assert!(validate_ios_bundle_id("com.example.desk-app").is_ok());
        for bad in [
            "nodot",
            "-flag.app",
            "com.example;id",
            "com.example..bad",
            "com.example/app",
            "com.example $(whoami)",
        ] {
            assert!(validate_ios_bundle_id(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn framestats_parser_computes_percentiles_and_jank_counts() {
        let raw = r#"Applications Graphics Acceleration Info:
---PROFILEDATA---
Flags,IntendedVsync,Vsync,OldestInputEvent,NewestInputEvent,HandleInputStart,AnimationStart,PerformTraversalsStart,DrawStart,SyncQueued,SyncStart,IssueDrawCommandsStart,SwapBuffers,FrameCompleted,
0,1000000000,1000000000,0,0,0,0,0,0,0,0,0,0,1010000000,
0,2000000000,2000000000,0,0,0,0,0,0,0,0,0,0,2012000000,
0,3000000000,3000000000,0,0,0,0,0,0,0,0,0,0,3020000000,
1,4000000000,4000000000,0,0,0,0,0,0,0,0,0,0,4099000000,
0,5000000000,5000000000,0,0,0,0,0,0,0,0,0,0,5025000000,
---PROFILEDATA---"#;
        let summary = parse_framestats("com.example.app", raw).unwrap();
        assert_eq!(summary.total_frames, 4);
        assert_eq!(summary.janky_frames, 2);
        assert!((summary.jank_ratio - 0.5).abs() < 1e-9);
        assert!((summary.max_ms - 25.0).abs() < 1e-6);
        assert!((summary.avg_ms - 16.75).abs() < 1e-6);
    }

    #[test]
    fn baseline_store_evicts_least_recently_used_entry() {
        let mut store = BaselineStore::default();
        for idx in 0..MAX_MOBILE_BASELINES {
            store.insert(
                format!("emulator-{idx}"),
                idx as i64,
                Vec::new(),
                Vec::new(),
            );
        }
        assert!(store.get_touch("emulator-0").is_some());
        store.insert("emulator-new".into(), 999, Vec::new(), Vec::new());
        assert_eq!(store.entries.len(), MAX_MOBILE_BASELINES);
        assert!(store.entries.contains_key("emulator-0"));
        assert!(!store.entries.contains_key("emulator-1"));
        assert!(store.entries.contains_key("emulator-new"));
    }

    #[test]
    fn adb_shell_commands_single_quote_dollar_and_dynamic_arguments() {
        assert_eq!(
            build_am_start_command("com.example.shop", "com.example.Main$Inner"),
            "am start -n 'com.example.shop/com.example.Main$Inner'"
        );
        assert_eq!(
            build_am_start_command("com.example.shop", "com.example.A$IFS"),
            "am start -n 'com.example.shop/com.example.A$IFS'"
        );
        assert_eq!(
            build_monkey_command("com.example.shop"),
            "monkey -p 'com.example.shop' -c android.intent.category.LAUNCHER 1"
        );
        assert_eq!(
            build_framestats_command("com.example.shop"),
            "dumpsys gfxinfo 'com.example.shop' framestats"
        );
    }

    #[test]
    fn swipe_coordinates_adapt_to_720p_1080p_and_scrollable_containers() {
        assert_eq!(
            parse_wm_size("Physical size: 720x1280\n"),
            Some((720, 1280))
        );
        assert_eq!(
            parse_wm_size("Physical size: 1080x2400\nOverride size: 720x1280\n"),
            Some((720, 1280))
        );

        let hd = UiBounds {
            left: 0,
            top: 0,
            right: 720,
            bottom: 1280,
        };
        assert_eq!(ScrollDirection::Down.swipe_coords(hd), (360, 960, 360, 320));
        assert_eq!(ScrollDirection::Left.swipe_coords(hd), (576, 640, 144, 640));

        let fhd = UiBounds {
            left: 0,
            top: 0,
            right: 1080,
            bottom: 2400,
        };
        assert_eq!(
            ScrollDirection::Down.swipe_coords(fhd),
            (540, 1800, 540, 600)
        );
        assert_eq!(ScrollDirection::Up.swipe_coords(fhd), (540, 600, 540, 1800));

        let large = UiBounds {
            left: i32::MAX - 10,
            top: i32::MAX - 20,
            right: i32::MAX,
            bottom: i32::MAX,
        };
        assert_eq!(large.center_x(), i32::MAX - 5);
        assert_eq!(large.center_y(), i32::MAX - 10);
    }

    #[test]
    fn empty_framestats_reports_no_frames_recorded_status() {
        let summary = parse_framestats("com.example.app", "No data").unwrap();
        let json = summary.json("emulator-5554");
        assert_eq!(json["hasFrames"], false);
        assert_eq!(json["status"], "no_frames_recorded");
        assert_eq!(json["totalFrames"], 0);
    }

    #[test]
    fn parse_shutdown_target_allows_virtual_devices_and_blocks_physical_android() {
        assert_eq!(
            parse_shutdown_target(Platform::Android, "emulator-5554").unwrap(),
            ShutdownTarget::AndroidEmulator("emulator-5554")
        );
        let ios_id = "8010C576-41B5-4C64-BA6C-8D3CE304109B";
        assert_eq!(
            parse_shutdown_target(Platform::Ios, ios_id).unwrap(),
            ShutdownTarget::IosSimulator(ios_id)
        );

        let physical = parse_shutdown_target(Platform::Android, "R3CW123456").unwrap_err();
        assert_eq!(physical.status, hyper::StatusCode::BAD_REQUEST);
        assert!(
            physical
                .message
                .contains("Only Android emulators can be shut down")
        );

        let stopped_avd = parse_shutdown_target(Platform::Android, "avd:Medium_Phone").unwrap_err();
        assert_eq!(stopped_avd.status, hyper::StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            stopped_avd.capability,
            Some((Capability::QaMobileTooling, Reason::MissingDependency))
        );

        let bad_android = parse_shutdown_target(Platform::Android, "../emulator-5554").unwrap_err();
        assert_eq!(bad_android.status, hyper::StatusCode::BAD_REQUEST);

        let bad_ios = parse_shutdown_target(Platform::Ios, "not-a-uuid").unwrap_err();
        assert_eq!(bad_ios.status, hyper::StatusCode::BAD_REQUEST);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn boot_android_avd_separates_normal_and_windowless_modes_and_prevents_duplicates() {
        use std::os::unix::fs::PermissionsExt;

        fn write_exec(path: &Path, body: &str) {
            std::fs::write(path, body).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        assert_eq!(
            build_android_emulator_args("Pixel_API_35", AndroidBootMode::Normal),
            vec!["-avd", "Pixel_API_35"]
        );
        assert_eq!(
            build_android_emulator_args("Pixel_API_35", AndroidBootMode::MirrorWindowless),
            vec![
                "-avd",
                "Pixel_API_35",
                "-no-window",
                "-no-audio",
                "-no-boot-anim"
            ]
        );

        let dir = std::env::temp_dir().join(format!("qa-mobile-avd-boot-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let emu_log = dir.join("emu.log");
        let adb_devices = dir.join("adb_devices.txt");
        let adb_avd = dir.join("adb_avd.txt");
        let adb_boot = dir.join("adb_boot.txt");
        let fake_emu = dir.join("emulator");
        let fake_adb = dir.join("adb");

        write_exec(
            &fake_emu,
            &format!(
                "#!/bin/sh\nif [ \"$1\" = \"-list-avds\" ]; then\n  printf 'Pixel_Mirror\\nOther_AVD\\n'\n  exit 0\nfi\nprintf '%s\\n' \"$*\" >> \"{}\"\nexit 0\n",
                emu_log.display()
            ),
        );
        write_exec(
            &fake_adb,
            &format!(
                "#!/bin/sh\nif [ \"$1\" = \"devices\" ]; then\n  cat \"{}\"\n  exit 0\nfi\nif [ \"$3\" = \"emu\" ] && [ \"$4\" = \"avd\" ] && [ \"$5\" = \"name\" ]; then\n  cat \"{}\"\n  exit 0\nfi\nif [ \"$3\" = \"shell\" ] && [ \"$4\" = \"getprop\" ]; then\n  cat \"{}\"\n  exit 0\nfi\nexit 0\n",
                adb_devices.display(),
                adb_avd.display(),
                adb_boot.display()
            ),
        );

        std::fs::write(&adb_devices, "List of devices attached\n").unwrap();
        std::fs::write(&adb_avd, "").unwrap();
        std::fs::write(&adb_boot, "0\n").unwrap();

        let unknown = boot_android_avd_with_tools(
            "Not_Installed",
            AndroidBootMode::MirrorWindowless,
            &fake_adb,
            &fake_emu,
        )
        .await
        .unwrap_err();
        assert_eq!(unknown.status, hyper::StatusCode::NOT_FOUND);
        assert_eq!(unknown.code, "device_not_found");
        assert!(!emu_log.exists());

        let ios_windowless = boot_with_mode(
            Platform::Ios,
            "8010C576-41B5-4C64-BA6C-8D3CE304109B",
            AndroidBootMode::MirrorWindowless,
        )
        .await
        .unwrap_err();
        assert_eq!(ios_windowless.status, hyper::StatusCode::BAD_REQUEST);

        let launched_mirror = boot_android_avd_with_tools(
            "Pixel_Mirror",
            AndroidBootMode::MirrorWindowless,
            &fake_adb,
            &fake_emu,
        )
        .await
        .unwrap();
        assert_eq!(launched_mirror, AndroidAvdBootOutcome::Launched);
        tokio::time::sleep(Duration::from_millis(80)).await;
        let mirror_args = std::fs::read_to_string(&emu_log).unwrap();
        assert!(
            mirror_args.contains("-avd Pixel_Mirror -no-window -no-audio -no-boot-anim"),
            "unexpected mirror args: {mirror_args}"
        );

        std::fs::write(&emu_log, "").unwrap();
        let launched_normal =
            boot_android_avd_with_tools("Other_AVD", AndroidBootMode::Normal, &fake_adb, &fake_emu)
                .await
                .unwrap();
        assert_eq!(launched_normal, AndroidAvdBootOutcome::Launched);
        tokio::time::sleep(Duration::from_millis(80)).await;
        let normal_args = std::fs::read_to_string(&emu_log).unwrap();
        assert_eq!(normal_args.trim(), "-avd Other_AVD");
        assert!(!normal_args.contains("-no-window"));

        std::fs::write(&emu_log, "").unwrap();
        std::fs::write(
            &adb_devices,
            "List of devices attached\nemulator-5554 offline model:Pixel_Mirror\n",
        )
        .unwrap();
        std::fs::write(&adb_avd, "Pixel_Mirror\nOK\n").unwrap();
        std::fs::write(&adb_boot, "0\n").unwrap();
        let booting = boot_android_avd_with_tools(
            "Pixel_Mirror",
            AndroidBootMode::MirrorWindowless,
            &fake_adb,
            &fake_emu,
        )
        .await
        .unwrap();
        assert_eq!(
            booting,
            AndroidAvdBootOutcome::AlreadyBooting {
                serial: "emulator-5554".into()
            }
        );
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(std::fs::read_to_string(&emu_log).unwrap().is_empty());

        std::fs::write(
            &adb_devices,
            "List of devices attached\nemulator-5554 device model:Pixel_Mirror\n",
        )
        .unwrap();
        std::fs::write(&adb_boot, "1\n").unwrap();
        let running = boot_android_avd_with_tools(
            "Pixel_Mirror",
            AndroidBootMode::MirrorWindowless,
            &fake_adb,
            &fake_emu,
        )
        .await
        .unwrap();
        assert_eq!(
            running,
            AndroidAvdBootOutcome::AlreadyRunning {
                serial: "emulator-5554".into()
            }
        );
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(std::fs::read_to_string(&emu_log).unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn pending_cooldown_normal_fallback_cancel_and_early_exit_behave_safely() {
        use std::os::unix::fs::PermissionsExt;

        fn write_exec(path: &Path, body: &str) {
            std::fs::write(path, body).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let dir = std::env::temp_dir().join(format!("qa-mobile-avd-edge-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let emu_log = dir.join("emu.log");
        let fake_emu = dir.join("emulator");
        let fake_adb_empty = dir.join("adb_empty");
        let fake_adb_slow = dir.join("adb_slow");
        let missing_adb = dir.join("adb_missing");
        let fail_emu = dir.join("emulator_fail");

        write_exec(
            &fake_emu,
            &format!(
                "#!/bin/sh\nif [ \"$1\" = \"-list-avds\" ]; then\n  printf 'Pending_AVD\\nNormal_NoAdb_AVD\\nCancel_AVD\\n'\n  exit 0\nfi\nprintf '%s\\n' \"$*\" >> \"{}\"\nexit 0\n",
                emu_log.display()
            ),
        );
        write_exec(
            &fake_adb_empty,
            "#!/bin/sh\nif [ \"$1\" = \"devices\" ]; then\n  printf 'List of devices attached\\n'\n  exit 0\nfi\nexit 0\n",
        );
        write_exec(
            &fake_adb_slow,
            "#!/bin/sh\nsleep 2\nprintf 'List of devices attached\\n'\nexit 0\n",
        );
        write_exec(
            &fail_emu,
            "#!/bin/sh\nif [ \"$1\" = \"-list-avds\" ]; then\n  printf 'Fail_Fast_AVD\\n'\n  exit 0\nfi\nexit 7\n",
        );

        let first = boot_android_avd_with_tools(
            "Pending_AVD",
            AndroidBootMode::MirrorWindowless,
            &fake_adb_empty,
            &fake_emu,
        )
        .await
        .unwrap();
        assert_eq!(first, AndroidAvdBootOutcome::Launched);
        let second = boot_android_avd_with_tools(
            "Pending_AVD",
            AndroidBootMode::MirrorWindowless,
            &fake_adb_empty,
            &fake_emu,
        )
        .await
        .unwrap();
        assert_eq!(
            second,
            AndroidAvdBootOutcome::AlreadyBooting {
                serial: String::new()
            }
        );
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(
            std::fs::read_to_string(&emu_log).unwrap().lines().count(),
            1
        );
        clear_pending_android_avd("Pending_AVD");

        std::fs::write(&emu_log, "").unwrap();
        let normal_no_adb = boot_android_avd_with_tools(
            "Normal_NoAdb_AVD",
            AndroidBootMode::Normal,
            &missing_adb,
            &fake_emu,
        )
        .await
        .unwrap();
        assert_eq!(normal_no_adb, AndroidAvdBootOutcome::Launched);
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(
            std::fs::read_to_string(&emu_log).unwrap().trim(),
            "-avd Normal_NoAdb_AVD"
        );
        clear_pending_android_avd("Normal_NoAdb_AVD");

        std::fs::write(&emu_log, "").unwrap();
        let (tx, mut rx) = tokio::sync::watch::channel(false);
        let cancel_sender = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(60)).await;
            let _ = tx.send(true);
        });
        let cancelled = boot_android_avd_cancellable(
            "Cancel_AVD",
            AndroidBootMode::MirrorWindowless,
            &fake_adb_slow,
            &fake_emu,
            Some(&mut rx),
        )
        .await
        .unwrap();
        cancel_sender.await.unwrap();
        assert_eq!(cancelled, AndroidAvdBootOutcome::Cancelled);
        assert!(std::fs::read_to_string(&emu_log).unwrap().is_empty());

        let failed_launch = boot_android_avd_with_tools(
            "Fail_Fast_AVD",
            AndroidBootMode::MirrorWindowless,
            &fake_adb_empty,
            &fail_emu,
        )
        .await
        .unwrap();
        assert_eq!(failed_launch, AndroidAvdBootOutcome::Launched);
        let mut saw_failure = None;
        for _ in 0..20 {
            if let Some(msg) = poll_pending_android_avd_failure("Fail_Fast_AVD") {
                saw_failure = Some(msg);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(saw_failure.is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn boot_complete_and_explicit_shutdown_clear_pending_for_immediate_reboot() {
        use std::os::unix::fs::PermissionsExt;

        fn write_exec(path: &Path, body: &str) {
            std::fs::write(path, body).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let dir = std::env::temp_dir().join(format!("qa-mobile-avd-reboot-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let emu_log = dir.join("emu.log");
        let adb_devices = dir.join("adb_devices.txt");
        let adb_avd = dir.join("adb_avd.txt");
        let adb_boot = dir.join("adb_boot.txt");
        let fake_emu = dir.join("emulator");
        let fake_adb = dir.join("adb");
        let fake_adb_no_name = dir.join("adb_no_name");

        write_exec(
            &fake_emu,
            &format!(
                "#!/bin/sh\nif [ \"$1\" = \"-list-avds\" ]; then\n  printf 'Reboot_Cycle_AVD\\nBooting_Shutdown_AVD\\n'\n  exit 0\nfi\nprintf '%s\\n' \"$*\" >> \"{}\"\nexit 0\n",
                emu_log.display()
            ),
        );
        write_exec(
            &fake_adb,
            &format!(
                "#!/bin/sh\nif [ \"$1\" = \"devices\" ]; then\n  cat \"{}\"\n  exit 0\nfi\nif [ \"$3\" = \"emu\" ] && [ \"$4\" = \"avd\" ] && [ \"$5\" = \"name\" ]; then\n  cat \"{}\"\n  exit 0\nfi\nif [ \"$3\" = \"shell\" ] && [ \"$4\" = \"getprop\" ]; then\n  cat \"{}\"\n  exit 0\nfi\nif [ \"$3\" = \"emu\" ] && [ \"$4\" = \"kill\" ]; then\n  printf 'List of devices attached\\n' > \"{}\"\n  exit 0\nfi\nexit 0\n",
                adb_devices.display(),
                adb_avd.display(),
                adb_boot.display(),
                adb_devices.display()
            ),
        );
        write_exec(
            &fake_adb_no_name,
            "#!/bin/sh\nif [ \"$3\" = \"emu\" ] && [ \"$4\" = \"avd\" ] && [ \"$5\" = \"name\" ]; then\n  exit 1\nfi\nif [ \"$3\" = \"emu\" ] && [ \"$4\" = \"kill\" ]; then\n  exit 0\nfi\nexit 0\n",
        );

        std::fs::write(&adb_devices, "List of devices attached\n").unwrap();
        std::fs::write(&adb_avd, "Reboot_Cycle_AVD\nOK\n").unwrap();
        std::fs::write(&adb_boot, "0\n").unwrap();

        let first = boot_android_avd_with_tools(
            "Reboot_Cycle_AVD",
            AndroidBootMode::MirrorWindowless,
            &fake_adb,
            &fake_emu,
        )
        .await
        .unwrap();
        assert_eq!(first, AndroidAvdBootOutcome::Launched);

        std::fs::write(
            &adb_devices,
            "List of devices attached\nemulator-5562 device model:Reboot_Cycle_AVD\n",
        )
        .unwrap();
        std::fs::write(&adb_boot, "1\n").unwrap();
        let ready = find_running_android_avd_serial("Reboot_Cycle_AVD", &fake_adb)
            .await
            .unwrap();
        assert_eq!(ready, Some(("emulator-5562".to_owned(), true)));
        assert!(!is_pending_android_avd_active("Reboot_Cycle_AVD"));

        shutdown_android_emulator_with_adb("emulator-5562", &fake_adb)
            .await
            .unwrap();
        std::fs::write(&adb_devices, "List of devices attached\n").unwrap();
        std::fs::write(&adb_boot, "0\n").unwrap();

        let second = boot_android_avd_with_tools(
            "Reboot_Cycle_AVD",
            AndroidBootMode::MirrorWindowless,
            &fake_adb,
            &fake_emu,
        )
        .await
        .unwrap();
        assert_eq!(second, AndroidAvdBootOutcome::Launched);
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(
            std::fs::read_to_string(&emu_log).unwrap().lines().count(),
            2
        );
        clear_pending_android_avd("Reboot_Cycle_AVD");

        std::fs::write(&emu_log, "").unwrap();
        let boot_one = boot_android_avd_with_tools(
            "Booting_Shutdown_AVD",
            AndroidBootMode::MirrorWindowless,
            &fake_adb,
            &fake_emu,
        )
        .await
        .unwrap();
        assert_eq!(boot_one, AndroidAvdBootOutcome::Launched);
        std::fs::write(
            &adb_devices,
            "List of devices attached\nemulator-5564 offline model:Booting_Shutdown_AVD\n",
        )
        .unwrap();
        std::fs::write(&adb_avd, "Booting_Shutdown_AVD\nOK\n").unwrap();
        let booting = find_running_android_avd_serial("Booting_Shutdown_AVD", &fake_adb)
            .await
            .unwrap();
        assert_eq!(booting, Some(("emulator-5564".to_owned(), false)));

        shutdown_android_emulator_with_adb("emulator-5564", &fake_adb_no_name)
            .await
            .unwrap();
        std::fs::write(&adb_devices, "List of devices attached\n").unwrap();
        let boot_two = boot_android_avd_with_tools(
            "Booting_Shutdown_AVD",
            AndroidBootMode::MirrorWindowless,
            &fake_adb,
            &fake_emu,
        )
        .await
        .unwrap();
        assert_eq!(boot_two, AndroidAvdBootOutcome::Launched);
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(
            std::fs::read_to_string(&emu_log).unwrap().lines().count(),
            2
        );
        clear_pending_android_avd("Booting_Shutdown_AVD");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ambiguous_unknown_avd_shutdown_wait_and_scope_policy_fail_closed() {
        use std::os::unix::fs::PermissionsExt;

        fn write_exec(path: &Path, body: &str) {
            std::fs::write(path, body).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let denied = ensure_device_lifecycle_allowed(true).unwrap_err();
        assert_eq!(denied.status, hyper::StatusCode::FORBIDDEN);
        assert_eq!(denied.code, DEVICE_LIFECYCLE_FORBIDDEN_CODE);
        assert_eq!(
            denied.message,
            PROJECT_SCOPED_DEVICE_LIFECYCLE_FORBIDDEN_MESSAGE
        );
        assert!(ensure_device_lifecycle_allowed(false).is_ok());

        let stopped = Device {
            platform: Platform::Android,
            id: "avd:Pixel_Policy".into(),
            name: "Pixel_Policy".into(),
            state: "stopped".into(),
            can_touch: false,
            touch_blocked_reason: None,
        };
        let scoped_json = stopped.json_for_scope(true);
        assert_eq!(scoped_json["canBoot"], false);
        assert_eq!(
            scoped_json["bootBlockedReason"],
            PROJECT_SCOPED_DEVICE_LIFECYCLE_FORBIDDEN_MESSAGE
        );
        let owner_json = stopped.json_for_scope(false);
        assert_eq!(owner_json["canBoot"], true);
        assert!(owner_json.get("bootBlockedReason").is_none());

        let dir = std::env::temp_dir().join(format!("qa-mobile-avd-policy-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let emu_log = dir.join("emu.log");
        let fake_emu = dir.join("emulator");
        let fake_adb_dup = dir.join("adb_dup");
        let fake_adb_unknown = dir.join("adb_unknown");
        let fake_adb_slow_kill = dir.join("adb_slow_kill");
        let kill_count = dir.join("kill_count");

        write_exec(
            &fake_emu,
            &format!(
                "#!/bin/sh\nif [ \"$1\" = \"-list-avds\" ]; then\n  printf 'Dup_AVD\\nUnknown_AVD\\n'\n  exit 0\nfi\nprintf '%s\\n' \"$*\" >> \"{}\"\nexit 0\n",
                emu_log.display()
            ),
        );
        write_exec(
            &fake_adb_dup,
            "#!/bin/sh\nif [ \"$1\" = \"devices\" ]; then\n  printf 'List of devices attached\\nemulator-5554 device model:Dup_AVD\\nemulator-5556 device model:Dup_AVD\\n'\n  exit 0\nfi\nif [ \"$3\" = \"emu\" ] && [ \"$4\" = \"avd\" ] && [ \"$5\" = \"name\" ]; then\n  printf 'Dup_AVD\\nOK\\n'\n  exit 0\nfi\nif [ \"$3\" = \"shell\" ] && [ \"$4\" = \"getprop\" ]; then\n  printf '1\\n'\n  exit 0\nfi\nexit 0\n",
        );
        write_exec(
            &fake_adb_unknown,
            "#!/bin/sh\nif [ \"$1\" = \"devices\" ]; then\n  printf 'List of devices attached\\nemulator-5558 device model:Unknown_AVD\\n'\n  exit 0\nfi\nif [ \"$3\" = \"emu\" ] && [ \"$4\" = \"avd\" ] && [ \"$5\" = \"name\" ]; then\n  exit 1\nfi\nexit 0\n",
        );
        write_exec(
            &fake_adb_slow_kill,
            &format!(
                "#!/bin/sh\nif [ \"$3\" = \"emu\" ] && [ \"$4\" = \"kill\" ]; then\n  touch \"{}\"\n  exit 0\nfi\nif [ \"$1\" = \"devices\" ]; then\n  printf 'List of devices attached\\nemulator-5568 device model:Stuck_AVD\\n'\n  exit 0\nfi\nif [ \"$3\" = \"emu\" ] && [ \"$4\" = \"avd\" ] && [ \"$5\" = \"name\" ]; then\n  printf 'Stuck_AVD\\nOK\\n'\n  exit 0\nfi\nexit 0\n",
                kill_count.display()
            ),
        );

        let dup_err = boot_android_avd_with_tools(
            "Dup_AVD",
            AndroidBootMode::MirrorWindowless,
            &fake_adb_dup,
            &fake_emu,
        )
        .await
        .unwrap_err();
        assert_eq!(dup_err.status, hyper::StatusCode::CONFLICT);
        assert_eq!(dup_err.code, "ambiguous_device");
        assert!(!emu_log.exists());

        let unknown_err = boot_android_avd_with_tools(
            "Unknown_AVD",
            AndroidBootMode::MirrorWindowless,
            &fake_adb_unknown,
            &fake_emu,
        )
        .await
        .unwrap_err();
        assert_eq!(unknown_err.status, hyper::StatusCode::CONFLICT);
        assert_eq!(unknown_err.code, "device_identity_unknown");
        assert!(!emu_log.exists());

        let unknown_normal = boot_android_avd_with_tools(
            "Unknown_AVD",
            AndroidBootMode::Normal,
            &fake_adb_unknown,
            &fake_emu,
        )
        .await
        .unwrap_err();
        assert_eq!(unknown_normal.code, "device_identity_unknown");
        assert!(!emu_log.exists());

        let shutdown_wait_err = shutdown_android_emulator_with_timeout(
            "emulator-5568",
            &fake_adb_slow_kill,
            Duration::from_millis(80),
            Duration::from_millis(20),
        )
        .await
        .unwrap_err();
        assert_eq!(shutdown_wait_err.status, hyper::StatusCode::CONFLICT);
        assert_eq!(shutdown_wait_err.code, "device_shutting_down");
        assert!(kill_count.exists());
        assert!(!is_android_serial_shutting_down("emulator-5568"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
