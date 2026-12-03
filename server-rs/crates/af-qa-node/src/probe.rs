use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::process::Command;

pub const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProbedDevice {
    pub platform: String,
    #[serde(rename = "udidOrAvd", alias = "id")]
    pub id: String,
    pub name: String,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os_version: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceProbeResult {
    pub android: Vec<ProbedDevice>,
    pub ios: Vec<ProbedDevice>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

impl DeviceProbeResult {
    pub fn available_platforms(&self) -> Vec<String> {
        let mut platforms = Vec::new();
        if !self.android.is_empty() {
            platforms.push("android".to_string());
        }
        if !self.ios.is_empty() {
            platforms.push("ios".to_string());
        }
        platforms
    }

    pub fn all_devices(&self) -> Vec<ProbedDevice> {
        let mut devices = Vec::with_capacity(self.android.len() + self.ios.len());
        devices.extend(self.android.iter().cloned());
        devices.extend(self.ios.iter().cloned());
        devices
    }

    pub fn first_device_for(&self, platform: &str) -> Option<&ProbedDevice> {
        match platform {
            "android" => self.android.first(),
            "ios" => self.ios.first(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HygieneFinding {
    pub check: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HygieneReport {
    pub clean: bool,
    pub findings: Vec<HygieneFinding>,
}

impl HygieneReport {
    pub fn clean() -> Self {
        Self {
            clean: true,
            findings: Vec::new(),
        }
    }

    pub fn from_findings(findings: Vec<HygieneFinding>) -> Self {
        Self {
            clean: findings.is_empty(),
            findings,
        }
    }
}

pub type ProbeDevicesFuture<'a> = Pin<Box<dyn Future<Output = DeviceProbeResult> + Send + 'a>>;
pub type ProbeHygieneFuture<'a> = Pin<Box<dyn Future<Output = HygieneReport> + Send + 'a>>;

pub trait DeviceProbe: Send + Sync {
    fn probe_devices(&self) -> ProbeDevicesFuture<'_>;
    fn probe_hygiene(&self) -> ProbeHygieneFuture<'_>;
}

#[derive(Debug, Clone)]
pub struct SystemDeviceProbe {
    pub ssh_dir_override: Option<PathBuf>,
    pub probe_timeout: Duration,
    pub adb_bin: PathBuf,
    pub xcrun_bin: PathBuf,
    pub ssh_add_bin: PathBuf,
    pub security_bin: PathBuf,
    pub gh_bin: PathBuf,
}

impl Default for SystemDeviceProbe {
    fn default() -> Self {
        Self {
            ssh_dir_override: None,
            probe_timeout: DEFAULT_PROBE_TIMEOUT,
            adb_bin: PathBuf::from("adb"),
            xcrun_bin: PathBuf::from("xcrun"),
            ssh_add_bin: PathBuf::from("ssh-add"),
            security_bin: PathBuf::from("security"),
            gh_bin: PathBuf::from("gh"),
        }
    }
}

impl SystemDeviceProbe {
    fn resolve_ssh_dir(&self) -> Option<PathBuf> {
        if let Some(ref dir) = self.ssh_dir_override {
            return Some(dir.clone());
        }
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(|h| PathBuf::from(h).join(".ssh"))
    }
}

impl DeviceProbe for SystemDeviceProbe {
    fn probe_devices(&self) -> ProbeDevicesFuture<'_> {
        Box::pin(async move {
            let mut result = DeviceProbeResult::default();
            match probe_android_adb(&self.adb_bin, self.probe_timeout).await {
                Ok(devices) => result.android = devices,
                Err(warning) => result.warnings.push(warning),
            }
            match probe_ios_simctl(&self.xcrun_bin, self.probe_timeout).await {
                Ok(devices) => result.ios = devices,
                Err(warning) => result.warnings.push(warning),
            }
            result
        })
    }

    fn probe_hygiene(&self) -> ProbeHygieneFuture<'_> {
        Box::pin(async move {
            let mut findings = Vec::new();
            match self.resolve_ssh_dir() {
                Some(ssh_dir) => {
                    if let Some(finding) = check_ssh_dir_private_key_names(&ssh_dir) {
                        findings.push(finding);
                    }
                }
                None => {
                    findings.push(HygieneFinding {
                        check: "ssh_private_keys".to_string(),
                        detail: "HOME is unset; unable to verify ssh directory hygiene".to_string(),
                    });
                }
            }
            if let Some(finding) = check_ssh_agent_keys(&self.ssh_add_bin, self.probe_timeout).await
            {
                findings.push(finding);
            }
            if let Some(finding) =
                check_codesign_identities(&self.security_bin, self.probe_timeout).await
            {
                findings.push(finding);
            }
            if let Some(finding) = check_gh_auth_status(&self.gh_bin, self.probe_timeout).await {
                findings.push(finding);
            }
            HygieneReport::from_findings(findings)
        })
    }
}

enum BoundedCmdOutcome {
    Exited(std::process::Output),
    NotFound,
    TimedOut,
    Failed,
}

async fn run_bounded_cmd(bin: &Path, args: &[&str], timeout: Duration) -> BoundedCmdOutcome {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return BoundedCmdOutcome::NotFound;
        }
        Err(_) => return BoundedCmdOutcome::Failed,
    };
    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(out)) => BoundedCmdOutcome::Exited(out),
        Ok(Err(_)) => BoundedCmdOutcome::Failed,
        Err(_) => BoundedCmdOutcome::TimedOut,
    }
}

pub fn parse_adb_devices_output(stdout: &str) -> Vec<ProbedDevice> {
    let mut devices = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("List of devices") || trimmed.starts_with('*')
        {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(serial) = parts.next() else {
            continue;
        };
        let Some(state) = parts.next() else {
            continue;
        };
        if state != "device" {
            continue;
        }
        let mut model = serial.to_string();
        for token in parts {
            if let Some(val) = token.strip_prefix("model:")
                && !val.is_empty()
            {
                model = val.to_string();
            }
        }
        devices.push(ProbedDevice {
            platform: "android".to_string(),
            id: serial.to_string(),
            name: model,
            state: state.to_string(),
            os_version: None,
        });
    }
    devices
}

pub fn parse_simctl_booted_json(stdout: &str) -> Result<Vec<ProbedDevice>, String> {
    let parsed: Value =
        serde_json::from_str(stdout).map_err(|err| format!("simctl json parse error: {err}"))?;
    let Some(map) = parsed.get("devices").and_then(Value::as_object) else {
        return Ok(Vec::new());
    };
    let mut devices = Vec::new();
    for (runtime, list_val) in map {
        let os_version = runtime
            .rsplit("iOS-")
            .next()
            .filter(|s| *s != runtime)
            .map(|s| s.replace('-', "."));
        let Some(arr) = list_val.as_array() else {
            continue;
        };
        for dev in arr {
            let state = dev.get("state").and_then(Value::as_str).unwrap_or_default();
            if !state.eq_ignore_ascii_case("booted") {
                continue;
            }
            let Some(udid) = dev.get("udid").and_then(Value::as_str) else {
                continue;
            };
            let name = dev
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(udid)
                .to_string();
            devices.push(ProbedDevice {
                platform: "ios".to_string(),
                id: udid.to_string(),
                name,
                state: "booted".to_string(),
                os_version: os_version.clone(),
            });
        }
    }
    Ok(devices)
}

async fn probe_android_adb(bin: &Path, timeout: Duration) -> Result<Vec<ProbedDevice>, String> {
    match run_bounded_cmd(bin, &["devices", "-l"], timeout).await {
        BoundedCmdOutcome::Exited(output) => {
            if !output.status.success() {
                return Err(format!("adb exited with status {}", output.status));
            }
            let stdout = String::from_utf8_lossy(&output.stdout);
            Ok(parse_adb_devices_output(&stdout))
        }
        BoundedCmdOutcome::NotFound => Err("adb unavailable: not found".to_string()),
        BoundedCmdOutcome::TimedOut => {
            Err(format!("adb timed out after {}ms", timeout.as_millis()))
        }
        BoundedCmdOutcome::Failed => Err("adb probe failed".to_string()),
    }
}

async fn probe_ios_simctl(bin: &Path, timeout: Duration) -> Result<Vec<ProbedDevice>, String> {
    match run_bounded_cmd(bin, &["simctl", "list", "devices", "booted", "-j"], timeout).await {
        BoundedCmdOutcome::Exited(output) => {
            if !output.status.success() {
                return Err(format!("xcrun simctl exited with status {}", output.status));
            }
            let stdout = String::from_utf8_lossy(&output.stdout);
            parse_simctl_booted_json(&stdout)
        }
        BoundedCmdOutcome::NotFound => Err("xcrun simctl unavailable: not found".to_string()),
        BoundedCmdOutcome::TimedOut => Err(format!(
            "xcrun simctl timed out after {}ms",
            timeout.as_millis()
        )),
        BoundedCmdOutcome::Failed => Err("xcrun simctl probe failed".to_string()),
    }
}

pub fn is_ssh_private_key_filename(name: &str) -> bool {
    if name.ends_with(".pub")
        || matches!(
            name,
            "known_hosts" | "known_hosts.old" | "config" | "authorized_keys" | "environment"
        )
    {
        return false;
    }
    name.starts_with("id_") || name.ends_with(".pem") || name.ends_with(".key")
}

pub fn check_ssh_dir_private_key_names(ssh_dir: &Path) -> Option<HygieneFinding> {
    let entries = match fs::read_dir(ssh_dir) {
        Ok(rd) => rd,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => {
            return Some(HygieneFinding {
                check: "ssh_private_keys".to_string(),
                detail: "unable to inspect ssh directory metadata".to_string(),
            });
        }
    };
    let mut matched_count = 0usize;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() && !file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_ssh_private_key_filename(&name) {
            matched_count += 1;
        }
    }
    if matched_count > 0 {
        Some(HygieneFinding {
            check: "ssh_private_keys".to_string(),
            detail: format!("found {matched_count} ssh private key file(s)"),
        })
    } else {
        None
    }
}

async fn check_ssh_agent_keys(bin: &Path, timeout: Duration) -> Option<HygieneFinding> {
    match run_bounded_cmd(bin, &["-l"], timeout).await {
        BoundedCmdOutcome::NotFound => None,
        BoundedCmdOutcome::TimedOut => Some(HygieneFinding {
            check: "ssh_agent".to_string(),
            detail: "ssh-add probe timed out".to_string(),
        }),
        BoundedCmdOutcome::Failed => Some(HygieneFinding {
            check: "ssh_agent".to_string(),
            detail: "failed to probe ssh-agent".to_string(),
        }),
        BoundedCmdOutcome::Exited(out) => {
            if out.status.success() {
                return Some(HygieneFinding {
                    check: "ssh_agent".to_string(),
                    detail: "ssh-agent has loaded identities".to_string(),
                });
            }
            if matches!(out.status.code(), Some(1 | 2)) {
                return None;
            }
            Some(HygieneFinding {
                check: "ssh_agent".to_string(),
                detail: "ssh-add returned unexpected status".to_string(),
            })
        }
    }
}

async fn check_codesign_identities(bin: &Path, timeout: Duration) -> Option<HygieneFinding> {
    match run_bounded_cmd(bin, &["find-identity", "-v", "-p", "codesigning"], timeout).await {
        BoundedCmdOutcome::NotFound => None,
        BoundedCmdOutcome::TimedOut => Some(HygieneFinding {
            check: "codesigning_identity".to_string(),
            detail: "codesigning identity probe timed out".to_string(),
        }),
        BoundedCmdOutcome::Failed => Some(HygieneFinding {
            check: "codesigning_identity".to_string(),
            detail: "failed to probe codesigning identities".to_string(),
        }),
        BoundedCmdOutcome::Exited(output) => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let confirmed_zero = stdout
                .lines()
                .any(|line| line.trim() == "0 valid identities found");
            if output.status.success() && confirmed_zero {
                return None;
            }
            if output.status.success() {
                return Some(HygieneFinding {
                    check: "codesigning_identity".to_string(),
                    detail: "codesigning identities present in keychain".to_string(),
                });
            }
            Some(HygieneFinding {
                check: "codesigning_identity".to_string(),
                detail: "codesigning probe exited non-zero without clean confirmation".to_string(),
            })
        }
    }
}

async fn check_gh_auth_status(bin: &Path, timeout: Duration) -> Option<HygieneFinding> {
    match run_bounded_cmd(bin, &["auth", "status"], timeout).await {
        BoundedCmdOutcome::NotFound => None,
        BoundedCmdOutcome::TimedOut => Some(HygieneFinding {
            check: "gh_auth".to_string(),
            detail: "gh auth status probe timed out".to_string(),
        }),
        BoundedCmdOutcome::Failed => Some(HygieneFinding {
            check: "gh_auth".to_string(),
            detail: "failed to probe gh auth status".to_string(),
        }),
        BoundedCmdOutcome::Exited(out) => {
            if out.status.success() {
                return Some(HygieneFinding {
                    check: "gh_auth".to_string(),
                    detail: "gh cli has active authentication".to_string(),
                });
            }
            None
        }
    }
}

#[derive(Debug, Clone)]
pub struct FakeDeviceProbe {
    pub devices: DeviceProbeResult,
    pub hygiene: HygieneReport,
}

impl FakeDeviceProbe {
    pub fn with_devices(devices: DeviceProbeResult) -> Self {
        Self {
            devices,
            hygiene: HygieneReport::clean(),
        }
    }

    pub fn with_hygiene(devices: DeviceProbeResult, hygiene: HygieneReport) -> Self {
        Self { devices, hygiene }
    }
}

impl DeviceProbe for FakeDeviceProbe {
    fn probe_devices(&self) -> ProbeDevicesFuture<'_> {
        let devices = self.devices.clone();
        Box::pin(async move { devices })
    }

    fn probe_hygiene(&self) -> ProbeHygieneFuture<'_> {
        let hygiene = self.hygiene.clone();
        Box::pin(async move { hygiene })
    }
}
