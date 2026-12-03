use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProbedDevice {
    pub platform: String,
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

pub trait DeviceProbe: Send + Sync {
    fn probe_devices(&self) -> DeviceProbeResult;
    fn probe_hygiene(&self) -> HygieneReport;
}

#[derive(Debug, Default, Clone)]
pub struct SystemDeviceProbe {
    pub ssh_dir_override: Option<PathBuf>,
}

impl SystemDeviceProbe {
    fn resolve_ssh_dir(&self) -> Option<PathBuf> {
        if let Some(ref dir) = self.ssh_dir_override {
            return Some(dir.clone());
        }
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".ssh"))
    }
}

impl DeviceProbe for SystemDeviceProbe {
    fn probe_devices(&self) -> DeviceProbeResult {
        let mut result = DeviceProbeResult::default();
        match probe_android_adb() {
            Ok(devices) => result.android = devices,
            Err(warning) => result.warnings.push(warning),
        }
        match probe_ios_simctl() {
            Ok(devices) => result.ios = devices,
            Err(warning) => result.warnings.push(warning),
        }
        result
    }

    fn probe_hygiene(&self) -> HygieneReport {
        let mut findings = Vec::new();
        if let Some(ssh_dir) = self.resolve_ssh_dir()
            && let Some(finding) = check_ssh_dir_private_key_names(&ssh_dir)
        {
            findings.push(finding);
        }
        if let Some(finding) = check_ssh_agent_keys() {
            findings.push(finding);
        }
        if let Some(finding) = check_codesign_identities() {
            findings.push(finding);
        }
        if let Some(finding) = check_gh_auth_status() {
            findings.push(finding);
        }
        HygieneReport::from_findings(findings)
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

fn probe_android_adb() -> Result<Vec<ProbedDevice>, String> {
    let output = Command::new("adb")
        .args(["devices", "-l"])
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("adb unavailable: {err}"))?;
    if !output.status.success() {
        return Err(format!("adb exited with status {}", output.status));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(parse_adb_devices_output(&stdout))
}

fn probe_ios_simctl() -> Result<Vec<ProbedDevice>, String> {
    let output = Command::new("xcrun")
        .args(["simctl", "list", "devices", "booted", "-j"])
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("xcrun simctl unavailable: {err}"))?;
    if !output.status.success() {
        return Err(format!("xcrun simctl exited with status {}", output.status));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_simctl_booted_json(&stdout)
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

fn check_ssh_dir_private_key_names(ssh_dir: &PathBuf) -> Option<HygieneFinding> {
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
        if !file_type.is_file() {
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

fn check_ssh_agent_keys() -> Option<HygieneFinding> {
    let status = match Command::new("ssh-add")
        .arg("-l")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(st) => st,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => {
            return Some(HygieneFinding {
                check: "ssh_agent".to_string(),
                detail: "failed to probe ssh-agent".to_string(),
            });
        }
    };
    if status.success() {
        return Some(HygieneFinding {
            check: "ssh_agent".to_string(),
            detail: "ssh-agent has loaded identities".to_string(),
        });
    }
    None
}

fn check_codesign_identities() -> Option<HygieneFinding> {
    let output = match Command::new("security")
        .args(["find-identity", "-v", "-p", "codesigning"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    {
        Ok(out) => out,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => {
            return Some(HygieneFinding {
                check: "codesigning_identity".to_string(),
                detail: "failed to probe codesigning identities".to_string(),
            });
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    if stdout.contains("0 valid identities found") {
        return None;
    }
    if output.status.success() {
        return Some(HygieneFinding {
            check: "codesigning_identity".to_string(),
            detail: "codesigning identities present in keychain".to_string(),
        });
    }
    None
}

fn check_gh_auth_status() -> Option<HygieneFinding> {
    let status = match Command::new("gh")
        .args(["auth", "status"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(st) => st,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => {
            return Some(HygieneFinding {
                check: "gh_auth".to_string(),
                detail: "failed to probe gh auth status".to_string(),
            });
        }
    };
    if status.success() {
        return Some(HygieneFinding {
            check: "gh_auth".to_string(),
            detail: "gh cli has active authentication".to_string(),
        });
    }
    None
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
    fn probe_devices(&self) -> DeviceProbeResult {
        self.devices.clone()
    }

    fn probe_hygiene(&self) -> HygieneReport {
        self.hygiene.clone()
    }
}
