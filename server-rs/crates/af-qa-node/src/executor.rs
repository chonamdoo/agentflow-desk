use std::fs;
use std::future::Future;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{ChildStdin, ChildStdout, Command};

use crate::client::{ReportedTestResult, validate_content_type};
use crate::journal::ProcessIdentity;

const PGID_POLL_INTERVAL: Duration = Duration::from_millis(25);
const CANCEL_REAP_GRACE: Duration = Duration::from_millis(400);
const CANCEL_EXIT_WAIT: Duration = Duration::from_millis(1000);

const ALLOWED_CHILD_ENV_VARS: &[&str] = &[
    "PATH",
    "HOME",
    "LANG",
    "TMPDIR",
    "DEVELOPER_DIR",
    "ANDROID_HOME",
    "ANDROID_SDK_ROOT",
    "JAVA_HOME",
];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum QaVerdict {
    Pass,
    Fail,
    Blocked,
}

impl QaVerdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Fail => "FAIL",
            Self::Blocked => "BLOCKED",
        }
    }
}

pub fn map_closed_world_verdict(raw: &str) -> QaVerdict {
    match raw.trim().to_ascii_uppercase().as_str() {
        "PASS" => QaVerdict::Pass,
        "FAIL" => QaVerdict::Fail,
        _ => QaVerdict::Blocked,
    }
}

pub fn validate_suite_id(raw: &str) -> Result<(), String> {
    if raw.is_empty()
        || raw.len() > 128
        || raw.starts_with('-')
        || raw.contains("..")
        || !raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(format!("invalid suite_id: {raw}"));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct QaJobContext {
    pub request_id: String,
    pub project_id: String,
    pub af_run: String,
    pub platform: String,
    pub attempt: i64,
    pub lease_id: String,
    pub commit_sha: String,
    pub suite_id: String,
    pub suite_version: String,
    pub app_qa_run_id: String,
    pub device_id: String,
    pub device_name: String,
    pub os_version: Option<String>,
    pub required_test_ids: Vec<String>,
    pub expected_artifact_sha256: Option<String>,
    pub result_json_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProducedArtifact {
    pub rel_path: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionOutput {
    pub verdict: QaVerdict,
    pub code: Option<String>,
    pub built_commit_sha: Option<String>,
    pub checkout_sha: Option<String>,
    pub artifact_sha256: Option<String>,
    pub installed_sha256: Option<String>,
    pub app_qa_run_id: Option<String>,
    pub device_id: Option<String>,
    pub device_name: Option<String>,
    pub os_version: Option<String>,
    pub devices: Vec<Value>,
    pub required_test_ids: Vec<String>,
    pub tests: Vec<ReportedTestResult>,
    pub failed_step: Option<String>,
    pub artifacts: Vec<ProducedArtifact>,
}

const REPORT_ARTIFACT_PREFIX: &str = "report.";
const SPAWN_GATE_READY_TIMEOUT: Duration = Duration::from_secs(10);
const SPAWN_GATE_READY_BYTE: u8 = b'r';

pub type CancelFuture = Pin<Box<dyn Future<Output = ()> + Send>>;
pub type ResultFuture = Pin<Box<dyn Future<Output = ExecutionOutput> + Send>>;

struct SpawnGate {
    ready: Option<ChildStdout>,
    go: Option<ChildStdin>,
}

pub struct ExecutionHandle {
    pub pgid: Option<u32>,
    pub process_identity: Option<ProcessIdentity>,
    cancel_fn: Option<Box<dyn FnOnce() -> CancelFuture + Send>>,
    gate: Option<SpawnGate>,
    gate_failure: Option<&'static str>,
    pub result: ResultFuture,
}

impl ExecutionHandle {
    pub fn new(
        pgid: Option<u32>,
        process_identity: Option<ProcessIdentity>,
        cancel_fn: impl FnOnce() -> CancelFuture + Send + 'static,
        result: ResultFuture,
    ) -> Self {
        Self {
            pgid,
            process_identity,
            cancel_fn: Some(Box::new(cancel_fn)),
            gate: None,
            gate_failure: None,
            result,
        }
    }

    fn with_spawn_gate(mut self, ready: ChildStdout, go: ChildStdin) -> Self {
        self.gate = Some(SpawnGate {
            ready: Some(ready),
            go: Some(go),
        });
        self
    }

    pub async fn wait_ready(&mut self) -> Option<ProcessIdentity> {
        let Some(gate) = self.gate.as_mut() else {
            return self.process_identity.clone();
        };
        let gate_ready = match gate.ready.take() {
            Some(mut ready) => {
                let mut byte = [0u8; 1];
                matches!(
                    tokio::time::timeout(SPAWN_GATE_READY_TIMEOUT, ready.read(&mut byte)).await,
                    Ok(Ok(1))
                ) && byte[0] == SPAWN_GATE_READY_BYTE
            }
            None => false,
        };
        self.process_identity = if gate_ready {
            self.pgid.and_then(capture_process_identity)
        } else {
            None
        };
        self.gate_failure = match (gate_ready, &self.process_identity) {
            (false, _) => Some("spawn_gate_not_ready"),
            (true, None) => Some("process_identity_unavailable"),
            (true, Some(_)) => None,
        };
        self.process_identity.clone()
    }

    pub async fn release(&mut self) {
        let Some(mut go) = self.gate.as_mut().and_then(|gate| gate.go.take()) else {
            return;
        };
        if self.process_identity.is_some() {
            let _ = go.write_all(b"go\n").await;
            let _ = go.flush().await;
            return;
        }
        drop(go);
        let failed_step = self
            .gate_failure
            .take()
            .unwrap_or("process_identity_unavailable");
        self.withhold(failed_step);
    }

    pub fn withhold(&mut self, failed_step: &'static str) {
        if let Some(gate) = self.gate.as_mut() {
            gate.go.take();
        }
        let withheld = std::mem::replace(&mut self.result, Box::pin(std::future::pending()));
        self.result = Box::pin(async move {
            let mut output = withheld.await;
            output.verdict = QaVerdict::Blocked;
            output.code = Some("infra_error".to_string());
            output.failed_step = Some(failed_step.to_string());
            output
        });
    }

    pub async fn cancel(&mut self) {
        if let Some(gate) = self.gate.as_mut() {
            gate.go.take();
        }
        if let Some(cancel) = self.cancel_fn.take() {
            cancel().await;
        }
    }
}

pub trait QaExecutor: Send + Sync {
    fn start(&self, job: QaJobContext) -> ExecutionHandle;
}

pub fn build_app_qa_run_args(job: &QaJobContext) -> Result<Vec<String>, String> {
    validate_suite_id(&job.suite_id)?;
    let mut args = vec![
        "run".to_string(),
        job.suite_id.clone(),
        "--platform".to_string(),
        job.platform.clone(),
        "--run-id".to_string(),
        job.app_qa_run_id.clone(),
        "--result-json".to_string(),
        job.result_json_path.to_string_lossy().into_owned(),
    ];
    let device_id = job.device_id.trim();
    if !device_id.is_empty() {
        args.push("--device".to_string());
        args.push(format!("{}:{device_id}", job.platform));
    }
    Ok(args)
}

pub fn format_app_qa_run_id(request_id: &str, platform: &str, attempt: i64) -> String {
    format!("dq-{request_id}-{platform}-{attempt}")
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawAppQaStep {
    name: Option<String>,
    action: Option<String>,
    verdict: Option<String>,
    status: Option<String>,
    reason: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawAppQaTestResult {
    id: Option<String>,
    device_id: Option<String>,
    device_name: Option<String>,
    verdict: Option<String>,
    code: Option<String>,
    qa_status: Option<String>,
    status: Option<String>,
    reason: Option<String>,
    message: Option<String>,
    duration_ms: Option<f64>,
    steps: Option<Vec<RawAppQaStep>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawAppQaDevice {
    platform: Option<String>,
    id: Option<String>,
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawAppQaArtifactRef {
    rel_path: Option<String>,
    artifact_id: Option<String>,
    name: Option<String>,
    path: Option<String>,
    content_type: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawAppQaRunSummary {
    #[serde(rename = "$schema")]
    schema: Option<String>,
    run_id: Option<String>,
    status: Option<String>,
    qa_status: Option<String>,
    code: Option<String>,
    built_commit_sha: Option<String>,
    checkout_sha: Option<String>,
    artifact_sha256: Option<String>,
    installed_sha256: Option<String>,
    device_name: Option<String>,
    os_version: Option<String>,
    devices: Option<Vec<RawAppQaDevice>>,
    counts: Option<serde_json::Map<String, Value>>,
    qa_counts: Option<serde_json::Map<String, Value>>,
    tests: Option<Vec<RawAppQaTestResult>>,
    failed_step: Option<String>,
    report_path: Option<String>,
    artifacts: Option<Vec<RawAppQaArtifactRef>>,
}

pub fn parse_app_qa_summary_v2(raw_text: &str, job: &QaJobContext) -> ExecutionOutput {
    let raw_value: Value = match serde_json::from_str(raw_text) {
        Ok(v) => v,
        Err(_) => {
            return blocked_output(
                job,
                "report_parse_error",
                Some("summary_json_parse".to_string()),
            );
        }
    };
    let parsed: RawAppQaRunSummary = match serde_json::from_value(raw_value.clone()) {
        Ok(v) => v,
        Err(_) => {
            return blocked_output(
                job,
                "report_parse_error",
                Some("summary_json_parse".to_string()),
            );
        }
    };

    match parsed.schema.as_deref().map(str::trim) {
        Some("app-qa/summary/v2") => {}
        Some(other) => {
            return blocked_output(
                job,
                "unsupported_summary_schema",
                Some(format!("unsupported schema: {other}")),
            );
        }
        None => {
            return blocked_output(
                job,
                "unsupported_summary_schema",
                Some("missing $schema field".to_string()),
            );
        }
    }

    let raw_tests = parsed.tests.unwrap_or_default();
    let mut tests = Vec::new();
    let mut has_fail = false;
    let mut has_blocked = false;
    let mut first_test_code: Option<String> = None;

    for raw_test in &raw_tests {
        let Some(id) = raw_test
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            has_blocked = true;
            continue;
        };
        let raw_status = raw_test
            .qa_status
            .as_deref()
            .or(raw_test.verdict.as_deref())
            .or(raw_test.status.as_deref())
            .unwrap_or("BLOCKED");
        let mapped = map_closed_world_verdict(raw_status);
        match mapped {
            QaVerdict::Pass => {}
            QaVerdict::Fail => has_fail = true,
            QaVerdict::Blocked => has_blocked = true,
        }
        if first_test_code.is_none()
            && let Some(c) = raw_test
                .code
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            first_test_code = Some(c.to_string());
        }
        let message = raw_test.reason.clone().or_else(|| raw_test.message.clone());
        let duration_ms = raw_test
            .duration_ms
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|v| v.round() as u64);
        tests.push(ReportedTestResult {
            id: id.to_string(),
            status: mapped.as_str().to_string(),
            device_id: raw_test.device_id.as_deref().and_then(non_empty_opt),
            message,
            duration_ms,
        });
    }

    if tests.is_empty() {
        has_blocked = true;
    }

    if let Some(ref counts) = parsed.qa_counts {
        inspect_counts_map(counts, &mut has_fail, &mut has_blocked);
    }
    if let Some(ref counts) = parsed.counts {
        inspect_counts_map(counts, &mut has_fail, &mut has_blocked);
    }

    for req_id in &job.required_test_ids {
        match tests.iter().find(|t| &t.id == req_id) {
            Some(found) if found.status == "PASS" => {}
            Some(found) if found.status == "FAIL" => has_fail = true,
            _ => has_blocked = true,
        }
    }

    let top_raw = parsed
        .qa_status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            parsed
                .status
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
    if let Some(top) = top_raw {
        match map_closed_world_verdict(top) {
            QaVerdict::Pass => {}
            QaVerdict::Fail => has_fail = true,
            QaVerdict::Blocked => has_blocked = true,
        }
    }

    let built_commit_sha = parsed.built_commit_sha.and_then(|s| non_empty_opt(&s));
    let checkout_sha = parsed.checkout_sha.and_then(|s| non_empty_opt(&s));
    let artifact_sha256 = parsed.artifact_sha256.and_then(|s| non_empty_opt(&s));
    let installed_sha256 = parsed.installed_sha256.and_then(|s| non_empty_opt(&s));
    let app_qa_run_id = parsed.run_id.and_then(|s| non_empty_opt(&s));

    let mut verdict = if has_fail {
        QaVerdict::Fail
    } else if has_blocked {
        QaVerdict::Blocked
    } else {
        QaVerdict::Pass
    };

    let mut override_code: Option<String> = None;
    let mut override_failed_step: Option<String> = None;

    if matches!(verdict, QaVerdict::Pass | QaVerdict::Fail)
        && (built_commit_sha.is_none() || artifact_sha256.is_none() || installed_sha256.is_none())
    {
        verdict = QaVerdict::Blocked;
        override_code = Some("binding_mismatch".to_string());
        override_failed_step = Some("missing_binding_evidence".to_string());
    } else if verdict == QaVerdict::Pass && job.required_test_ids.is_empty() {
        verdict = QaVerdict::Blocked;
        override_code = Some("required_missing".to_string());
        override_failed_step = Some("required_test_ids_missing".to_string());
    }

    let expected_device = non_empty_opt(&job.device_id);
    let (devices_valid, saw_device_match, validated_devices) =
        validate_summary_devices(&raw_value, &job.platform, expected_device.as_deref());
    let device_id = if devices_valid && saw_device_match {
        expected_device
    } else {
        None
    };
    let devices = if device_id.is_some() {
        validated_devices
    } else {
        for test in &mut tests {
            test.device_id = None;
        }
        Vec::new()
    };
    if verdict == QaVerdict::Pass && device_id.is_none() {
        verdict = QaVerdict::Blocked;
        override_code = Some("binding_mismatch".to_string());
        override_failed_step = Some("device_id_mismatch".to_string());
    }

    let matched_device = parsed.devices.as_ref().and_then(|devs| {
        devs.iter().find(|d| {
            d.platform
                .as_deref()
                .is_some_and(|p| p.trim().eq_ignore_ascii_case(&job.platform))
                && d.id.as_deref().and_then(non_empty_opt) == device_id
        })
    });
    let first_test = raw_tests.first();

    let device_name = matched_device
        .and_then(|d| d.name.clone())
        .or_else(|| first_test.and_then(|t| t.device_name.clone()))
        .or(parsed.device_name)
        .or_else(|| non_empty_opt(&job.device_name));
    let os_version = parsed.os_version.or_else(|| job.os_version.clone());

    let failed_step = override_failed_step
        .or_else(|| parsed.failed_step.filter(|s| !s.trim().is_empty()))
        .or_else(|| find_first_failed_step(&raw_tests));

    let code = override_code
        .or_else(|| parsed.code.filter(|s| !s.trim().is_empty()))
        .or(first_test_code)
        .or_else(|| {
            if verdict == QaVerdict::Blocked && tests.is_empty() {
                Some("empty_test_results".to_string())
            } else {
                None
            }
        });

    let mut artifacts = vec![ProducedArtifact {
        rel_path: "summary.json".to_string(),
        content_type: "application/json".to_string(),
        bytes: raw_text.as_bytes().to_vec(),
    }];

    let base_dir = job
        .result_json_path
        .parent()
        .unwrap_or_else(|| Path::new("."));

    if let Some(ref report_rel) = parsed.report_path
        && let Some(bytes) = read_contained_artifact(base_dir, report_rel)
    {
        artifacts.push(ProducedArtifact {
            rel_path: "report.html".to_string(),
            content_type: "text/html".to_string(),
            bytes,
        });
    }

    if let Some(ref extra_refs) = parsed.artifacts {
        for item in extra_refs {
            let Some(raw_path) = item
                .path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let rel_name = item
                .rel_path
                .as_deref()
                .or(item.artifact_id.as_deref())
                .or(item.name.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| Path::new(raw_path).file_name().and_then(|n| n.to_str()));
            let Some(rel_name) = rel_name else {
                continue;
            };
            if !is_safe_artifact_filename(rel_name)
                || artifacts.iter().any(|a| a.rel_path == rel_name)
            {
                continue;
            }
            if let Some(bytes) = read_contained_artifact(base_dir, raw_path) {
                let content_type = item
                    .content_type
                    .as_deref()
                    .and_then(|ct| validate_content_type(ct).ok())
                    .unwrap_or_else(|| infer_content_type(rel_name).to_string());
                artifacts.push(ProducedArtifact {
                    rel_path: rel_name.to_string(),
                    content_type,
                    bytes,
                });
            }
        }
    }

    let report_attached = artifacts
        .iter()
        .any(|a| a.rel_path.starts_with(REPORT_ARTIFACT_PREFIX) && !a.bytes.is_empty());
    let approved_sha = job.commit_sha.trim();
    let binding_chain_matches = built_commit_sha
        .as_deref()
        .is_some_and(|sha| sha.eq_ignore_ascii_case(approved_sha))
        && checkout_sha
            .as_deref()
            .is_some_and(|sha| sha.eq_ignore_ascii_case(approved_sha))
        && artifact_chain_matches(
            artifact_sha256.as_deref(),
            installed_sha256.as_deref(),
            job.expected_artifact_sha256.as_deref(),
        )
        && app_qa_run_id.as_deref() == Some(job.app_qa_run_id.as_str())
        && device_id.is_some();
    let (verdict, code, failed_step) = if matches!(verdict, QaVerdict::Pass | QaVerdict::Fail)
        && binding_chain_matches
        && !report_attached
    {
        (
            QaVerdict::Blocked,
            Some("no_report".to_string()),
            Some("report_artifact_missing".to_string()),
        )
    } else {
        (verdict, code, failed_step)
    };

    ExecutionOutput {
        verdict,
        code,
        built_commit_sha,
        checkout_sha,
        artifact_sha256,
        installed_sha256,
        app_qa_run_id,
        device_id,
        device_name,
        os_version,
        devices,
        required_test_ids: job.required_test_ids.clone(),
        tests,
        failed_step,
        artifacts,
    }
}

fn inspect_counts_map(
    counts: &serde_json::Map<String, Value>,
    has_fail: &mut bool,
    has_blocked: &mut bool,
) {
    for (k, v) in counts {
        let n = v.as_u64().unwrap_or(0);
        if n == 0 {
            continue;
        }
        match k.trim().to_ascii_uppercase().as_str() {
            "PASS" | "TOTAL" => {}
            "FAIL" => *has_fail = true,
            _ => *has_blocked = true,
        }
    }
}

fn find_first_failed_step(raw_tests: &[RawAppQaTestResult]) -> Option<String> {
    for test in raw_tests {
        let raw_status = test
            .qa_status
            .as_deref()
            .or(test.verdict.as_deref())
            .or(test.status.as_deref())
            .unwrap_or("BLOCKED");
        if map_closed_world_verdict(raw_status) == QaVerdict::Pass {
            continue;
        }
        if let Some(ref steps) = test.steps {
            for step in steps {
                let st = step
                    .verdict
                    .as_deref()
                    .or(step.status.as_deref())
                    .unwrap_or("");
                if !st.is_empty()
                    && map_closed_world_verdict(st) != QaVerdict::Pass
                    && let Some(label) = step
                        .name
                        .as_deref()
                        .or(step.action.as_deref())
                        .or(step.reason.as_deref())
                {
                    return Some(match test.id.as_deref() {
                        Some(tid) => format!("{tid}: {label}"),
                        None => label.to_string(),
                    });
                }
            }
        }
        if let Some(ref tid) = test.id {
            return Some(tid.clone());
        }
    }
    None
}

fn validate_summary_devices(
    raw: &Value,
    expected_platform: &str,
    expected_device: Option<&str>,
) -> (bool, bool, Vec<Value>) {
    let mut all_valid = true;
    let mut saw_positive = false;
    let mut validated_devices = Vec::new();

    if let Some(top_dev) = raw.get("deviceId") {
        let matched = top_dev
            .as_str()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty() && Some(s) == expected_device);
        if matched {
            saw_positive = true;
        } else {
            all_valid = false;
        }
    }

    if let Some(devices_val) = raw.get("devices") {
        match devices_val.as_array() {
            Some(arr) if !arr.is_empty() => {
                for entry in arr {
                    let Some(obj) = entry.as_object() else {
                        all_valid = false;
                        continue;
                    };
                    let plat_ok = obj
                        .get("platform")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .is_some_and(|p| p.eq_ignore_ascii_case(expected_platform));
                    let id_ok = obj
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .is_some_and(|id| !id.is_empty() && Some(id) == expected_device);
                    let aliases_ok = ["deviceId", "udidOrAvd"].iter().all(|alias_key| {
                        obj.get(*alias_key).is_none_or(|val| {
                            val.as_str()
                                .map(str::trim)
                                .is_some_and(|s| !s.is_empty() && Some(s) == expected_device)
                        })
                    });
                    if plat_ok && id_ok && aliases_ok {
                        saw_positive = true;
                        validated_devices.push(entry.clone());
                    } else {
                        all_valid = false;
                    }
                }
            }
            _ => {
                all_valid = false;
            }
        }
    }

    if let Some(tests_val) = raw.get("tests") {
        match tests_val.as_array() {
            Some(arr) => {
                for test in arr {
                    let Some(obj) = test.as_object() else {
                        all_valid = false;
                        continue;
                    };
                    if let Some(dev_val) = obj.get("deviceId") {
                        let matched = dev_val
                            .as_str()
                            .map(str::trim)
                            .is_some_and(|s| !s.is_empty() && Some(s) == expected_device);
                        if matched {
                            saw_positive = true;
                        } else {
                            all_valid = false;
                        }
                    }
                    if let Some(plat_val) = obj.get("platform") {
                        let matched = plat_val
                            .as_str()
                            .map(str::trim)
                            .is_some_and(|p| p.eq_ignore_ascii_case(expected_platform));
                        if !matched {
                            all_valid = false;
                        }
                    }
                }
            }
            None => {
                all_valid = false;
            }
        }
    }

    (all_valid, saw_positive, validated_devices)
}

fn blocked_output(job: &QaJobContext, code: &str, failed_step: Option<String>) -> ExecutionOutput {
    ExecutionOutput {
        verdict: QaVerdict::Blocked,
        code: Some(code.to_string()),
        built_commit_sha: None,
        checkout_sha: None,
        artifact_sha256: None,
        installed_sha256: None,
        app_qa_run_id: None,
        device_id: non_empty_opt(&job.device_id),
        device_name: non_empty_opt(&job.device_name),
        os_version: job.os_version.clone(),
        devices: Vec::new(),
        required_test_ids: job.required_test_ids.clone(),
        tests: Vec::new(),
        failed_step,
        artifacts: Vec::new(),
    }
}

fn is_sha256_hex(raw: &str) -> bool {
    raw.len() == 64 && raw.bytes().all(|b| b.is_ascii_hexdigit())
}

fn artifact_chain_matches(
    artifact_sha256: Option<&str>,
    installed_sha256: Option<&str>,
    expected_artifact_sha256: Option<&str>,
) -> bool {
    match (artifact_sha256, installed_sha256) {
        (Some(artifact), Some(installed)) => {
            is_sha256_hex(artifact)
                && is_sha256_hex(installed)
                && artifact.eq_ignore_ascii_case(installed)
                && expected_artifact_sha256
                    .is_none_or(|expected| artifact.eq_ignore_ascii_case(expected))
        }
        _ => false,
    }
}

fn non_empty_opt(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn is_safe_artifact_filename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.contains("..")
        && !name.contains('/')
        && !name.contains('\\')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn read_contained_artifact(base_dir: &Path, raw_rel: &str) -> Option<Vec<u8>> {
    let canonical_base = fs::canonicalize(base_dir).ok()?;
    let candidate = base_dir.join(raw_rel);
    let canonical_target = fs::canonicalize(candidate).ok()?;
    if !canonical_target.starts_with(&canonical_base) || !canonical_target.is_file() {
        return None;
    }
    fs::read(canonical_target).ok()
}

pub fn infer_content_type(filename: &str) -> &'static str {
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".json") {
        "application/json"
    } else if lower.ends_with(".html") || lower.ends_with(".htm") {
        "text/html"
    } else if lower.ends_with(".txt") || lower.ends_with(".log") {
        "text/plain"
    } else {
        "application/octet-stream"
    }
}

pub fn is_safe_child_pgid(pgid: u32) -> bool {
    pgid > 1 && pgid <= i32::MAX as u32 && pgid != std::process::id()
}

#[cfg(unix)]
pub fn current_boot_id() -> Option<String> {
    if let Ok(raw) = fs::read_to_string("/proc/sys/kernel/random/boot_id") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    for sysctl_bin in ["/usr/sbin/sysctl", "/sbin/sysctl", "sysctl"] {
        if let Ok(out) = std::process::Command::new(sysctl_bin)
            .args(["-n", "kern.boottime"])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            && out.status.success()
        {
            let val = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !val.is_empty() {
                return Some(val);
            }
        }
    }
    None
}

#[cfg(not(unix))]
pub fn current_boot_id() -> Option<String> {
    None
}

#[cfg(unix)]
pub fn capture_process_identity(pgid: u32) -> Option<ProcessIdentity> {
    if !is_safe_child_pgid(pgid) {
        return None;
    }
    let boot_id = current_boot_id()?;
    let pid_arg = pgid.to_string();
    for ps_bin in ["/bin/ps", "/usr/bin/ps", "ps"] {
        let Ok(stat_out) = std::process::Command::new(ps_bin)
            .args(["-p", pid_arg.as_str(), "-o", "stat="])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            continue;
        };
        if !stat_out.status.success() {
            return None;
        }
        let stat = String::from_utf8_lossy(&stat_out.stdout).trim().to_string();
        if stat.is_empty() || stat.starts_with('Z') || stat.starts_with('z') {
            return None;
        }
        let Ok(out) = std::process::Command::new(ps_bin)
            .args(["-p", pid_arg.as_str(), "-o", "lstart="])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            return None;
        };
        if !out.status.success() {
            return None;
        }
        let lstart = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if lstart.is_empty() {
            return None;
        }
        let Ok(comm_out) = std::process::Command::new(ps_bin)
            .args(["-p", pid_arg.as_str(), "-o", "comm="])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            return None;
        };
        if !comm_out.status.success() {
            return None;
        }
        let exe = String::from_utf8_lossy(&comm_out.stdout).trim().to_string();
        if exe.is_empty() {
            return None;
        }
        return Some(ProcessIdentity {
            pgid,
            lstart,
            exe,
            boot_id,
        });
    }
    None
}

#[cfg(not(unix))]
pub fn capture_process_identity(_pgid: u32) -> Option<ProcessIdentity> {
    None
}

pub fn verify_process_identity(expected: &ProcessIdentity) -> bool {
    if !is_safe_child_pgid(expected.pgid) {
        return false;
    }
    let Some(live) = capture_process_identity(expected.pgid) else {
        return false;
    };
    live.pgid == expected.pgid
        && live.boot_id == expected.boot_id
        && live.lstart == expected.lstart
        && live.exe == expected.exe
}

#[cfg(unix)]
fn signal_process_group(pgid: u32, signal: &str) -> bool {
    if !is_safe_child_pgid(pgid) {
        return false;
    }
    let sig_arg = format!("-{signal}");
    let target = format!("-{pgid}");
    for kill_bin in ["/bin/kill", "/usr/bin/kill"] {
        match std::process::Command::new(kill_bin)
            .args([sig_arg.as_str(), "--", target.as_str()])
            .env("LC_ALL", "C")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            Ok(status) => return status.success(),
            Err(err) => {
                if err.kind() == ErrorKind::NotFound {
                    continue;
                }
                return false;
            }
        }
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReapOutcome {
    Reaped,
    AlreadyGone,
    StillAlive,
}

impl ReapOutcome {
    pub fn is_gone(self) -> bool {
        matches!(self, Self::Reaped | Self::AlreadyGone)
    }
}

#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProcessGroupProbe {
    Alive,
    Gone,
    Unknown,
}

#[cfg(unix)]
fn probe_process_group(pgid: u32) -> ProcessGroupProbe {
    if !is_safe_child_pgid(pgid) {
        return ProcessGroupProbe::Unknown;
    }
    let target = format!("-{pgid}");
    for kill_bin in ["/bin/kill", "/usr/bin/kill"] {
        match std::process::Command::new(kill_bin)
            .args(["-0", "--", target.as_str()])
            .env("LC_ALL", "C")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
        {
            Ok(out) => {
                if out.status.success() {
                    return ProcessGroupProbe::Alive;
                }
                let stderr = String::from_utf8_lossy(&out.stderr).to_ascii_lowercase();
                if stderr.contains("operation not permitted") || stderr.contains("eperm") {
                    return ProcessGroupProbe::Alive;
                }
                if stderr.contains("no such process") || stderr.contains("esrch") {
                    return ProcessGroupProbe::Gone;
                }
                return ProcessGroupProbe::Unknown;
            }
            Err(err) => {
                if err.kind() == ErrorKind::NotFound {
                    continue;
                }
                return ProcessGroupProbe::Unknown;
            }
        }
    }
    ProcessGroupProbe::Unknown
}

#[cfg(unix)]
pub fn is_process_group_alive(pgid: u32) -> bool {
    matches!(probe_process_group(pgid), ProcessGroupProbe::Alive)
}

#[cfg(not(unix))]
pub fn is_process_group_alive(_pgid: u32) -> bool {
    false
}

#[cfg(unix)]
fn is_process_group_gone_or_reused(identity: &ProcessIdentity) -> bool {
    if matches!(probe_process_group(identity.pgid), ProcessGroupProbe::Gone) {
        return true;
    }
    matches!(
        capture_process_identity(identity.pgid),
        Some(live) if live != *identity
    )
}

#[cfg(unix)]
pub async fn reap_verified_process_group_async(
    identity: &ProcessIdentity,
    grace: Duration,
) -> ReapOutcome {
    if identity.pgid == std::process::id() {
        return ReapOutcome::AlreadyGone;
    }
    if !is_safe_child_pgid(identity.pgid) {
        return ReapOutcome::StillAlive;
    }
    if let Some(ref boot_id) = current_boot_id()
        && boot_id != &identity.boot_id
    {
        return ReapOutcome::AlreadyGone;
    }
    if is_process_group_gone_or_reused(identity) {
        return ReapOutcome::AlreadyGone;
    }
    if !verify_process_identity(identity) {
        return ReapOutcome::StillAlive;
    }
    let pgid = identity.pgid;
    let _ = signal_process_group(pgid, "TERM");
    let deadline = tokio::time::Instant::now() + grace;
    loop {
        if is_process_group_gone_or_reused(identity) {
            return ReapOutcome::Reaped;
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        tokio::time::sleep(PGID_POLL_INTERVAL.min(deadline - now)).await;
    }
    let reused_by_other = matches!(
        capture_process_identity(pgid),
        Some(live) if live != *identity
    );
    if reused_by_other {
        return ReapOutcome::Reaped;
    }
    let _ = signal_process_group(pgid, "KILL");
    let kill_deadline = tokio::time::Instant::now() + Duration::from_millis(250);
    loop {
        if is_process_group_gone_or_reused(identity) {
            return ReapOutcome::Reaped;
        }
        let now = tokio::time::Instant::now();
        if now >= kill_deadline {
            return ReapOutcome::StillAlive;
        }
        tokio::time::sleep(PGID_POLL_INTERVAL.min(kill_deadline - now)).await;
    }
}

#[cfg(not(unix))]
pub async fn reap_verified_process_group_async(
    _identity: &ProcessIdentity,
    _grace: Duration,
) -> ReapOutcome {
    ReapOutcome::StillAlive
}

#[derive(Debug, Clone)]
pub struct AppQaCliExecutor {
    pub app_qa_bin: PathBuf,
    pub cwd: Option<PathBuf>,
}

impl AppQaCliExecutor {
    pub fn new(app_qa_bin: impl Into<PathBuf>) -> Self {
        Self {
            app_qa_bin: app_qa_bin.into(),
            cwd: None,
        }
    }

    pub fn with_cwd(mut self, cwd: PathBuf) -> Self {
        self.cwd = Some(cwd);
        self
    }
}

impl Default for AppQaCliExecutor {
    fn default() -> Self {
        Self::new("app-qa")
    }
}

impl QaExecutor for AppQaCliExecutor {
    fn start(&self, job: QaJobContext) -> ExecutionHandle {
        let args = match build_app_qa_run_args(&job) {
            Ok(a) => a,
            Err(msg) => {
                let out = blocked_output(&job, "invalid_suite_id", Some(msg));
                return ExecutionHandle::new(
                    None,
                    None,
                    || Box::pin(async {}),
                    Box::pin(async move { out }),
                );
            }
        };
        if let Some(parent) = job.result_json_path.parent() {
            if is_dedicated_run_dir(parent, &job.app_qa_run_id) {
                let _ = fs::remove_dir_all(parent);
                if parent.exists() {
                    let out = blocked_output(
                        &job,
                        "infra_error",
                        Some("stale_run_dir_not_removable".to_string()),
                    );
                    return ExecutionHandle::new(
                        None,
                        None,
                        || Box::pin(async {}),
                        Box::pin(async move { out }),
                    );
                }
            }
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::remove_file(&job.result_json_path);
        if job.result_json_path.exists() {
            let out = blocked_output(
                &job,
                "infra_error",
                Some("stale_result_json_not_removable".to_string()),
            );
            return ExecutionHandle::new(
                None,
                None,
                || Box::pin(async {}),
                Box::pin(async move { out }),
            );
        }

        let mut cmd = spawn_gate_command(&self.app_qa_bin, &args);
        cmd.env_clear();
        for key in ALLOWED_CHILD_ENV_VARS {
            if let Ok(val) = std::env::var(key) {
                cmd.env(key, val);
            }
        }
        if let Some(ref cwd) = self.cwd {
            cmd.current_dir(cwd);
        }
        #[cfg(unix)]
        {
            cmd.process_group(0);
        }

        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(err) => {
                let msg = af_redact::redact_sensitive_text(&err.to_string());
                let out = blocked_output(&job, "app_qa_spawn_error", Some(msg));
                return ExecutionHandle::new(
                    None,
                    None,
                    || Box::pin(async {}),
                    Box::pin(async move { out }),
                );
            }
        };

        let pgid = child.id();
        let gate_ready = child.stdout.take();
        let gate_go = child.stdin.take();
        let process_identity = match (&gate_ready, &gate_go) {
            (Some(_), Some(_)) => None,
            _ => pgid.and_then(capture_process_identity),
        };
        let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
        let (cancel_done_tx, cancel_done_rx) = tokio::sync::oneshot::channel::<()>();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel::<ExecutionOutput>();
        let job_for_task = job.clone();

        tokio::spawn(async move {
            let mut child = child;
            let status = tokio::select! {
                res = child.wait() => res.ok(),
                _ = &mut cancel_rx => {
                    #[cfg(unix)]
                    if let Some(group_id) = pgid {
                        let _ = signal_process_group(group_id, "TERM");
                    }
                    let waited = tokio::time::timeout(CANCEL_REAP_GRACE, child.wait()).await;
                    if waited.is_err() || pgid.is_some_and(is_process_group_alive) {
                        #[cfg(unix)]
                        if let Some(group_id) = pgid {
                            let _ = signal_process_group(group_id, "KILL");
                        }
                        let _ = child.start_kill();
                        let _ = tokio::time::timeout(CANCEL_EXIT_WAIT, child.wait()).await;
                        if let Some(group_id) = pgid {
                            let kill_deadline =
                                tokio::time::Instant::now() + Duration::from_millis(250);
                            while is_process_group_alive(group_id)
                                && tokio::time::Instant::now() < kill_deadline
                            {
                                tokio::time::sleep(PGID_POLL_INTERVAL).await;
                            }
                        }
                    }
                    let _ = cancel_done_tx.send(());
                    return;
                }
            };
            #[cfg(unix)]
            if let Some(group_id) = pgid
                && is_process_group_alive(group_id)
            {
                let _ = signal_process_group(group_id, "TERM");
                let term_deadline = tokio::time::Instant::now() + CANCEL_REAP_GRACE;
                while is_process_group_alive(group_id)
                    && tokio::time::Instant::now() < term_deadline
                {
                    tokio::time::sleep(PGID_POLL_INTERVAL).await;
                }
                if is_process_group_alive(group_id) {
                    let _ = signal_process_group(group_id, "KILL");
                    let kill_deadline = tokio::time::Instant::now() + Duration::from_millis(250);
                    while is_process_group_alive(group_id)
                        && tokio::time::Instant::now() < kill_deadline
                    {
                        tokio::time::sleep(PGID_POLL_INTERVAL).await;
                    }
                }
            }
            let output = if !job_for_task.result_json_path.exists() {
                let step = match status {
                    Some(st) => format!("app_qa_result_json_missing (exit: {st})"),
                    None => "app_qa_result_json_missing".to_string(),
                };
                blocked_output(&job_for_task, "no_report", Some(step))
            } else {
                match fs::read_to_string(&job_for_task.result_json_path) {
                    Ok(raw) => parse_app_qa_summary_v2(&raw, &job_for_task),
                    Err(_) => blocked_output(
                        &job_for_task,
                        "report_read_error",
                        Some("failed to read summary json".to_string()),
                    ),
                }
            };
            let _ = result_tx.send(output);
        });

        let cancel_fn = move || -> CancelFuture {
            Box::pin(async move {
                let _ = cancel_tx.send(());
                let _ = tokio::time::timeout(
                    CANCEL_REAP_GRACE + CANCEL_EXIT_WAIT + Duration::from_millis(500),
                    cancel_done_rx,
                )
                .await;
            })
        };

        let result_fut: ResultFuture = Box::pin(async move {
            match result_rx.await {
                Ok(out) => out,
                Err(_) => blocked_output(
                    &job,
                    "executor_aborted",
                    Some("app_qa execution cancelled or aborted".to_string()),
                ),
            }
        });

        let handle = ExecutionHandle::new(pgid, process_identity, cancel_fn, result_fut);
        match (gate_ready, gate_go) {
            (Some(ready), Some(go)) => handle.with_spawn_gate(ready, go),
            _ => handle,
        }
    }
}

fn is_dedicated_run_dir(dir: &Path, app_qa_run_id: &str) -> bool {
    !app_qa_run_id.is_empty() && dir.file_name().and_then(|n| n.to_str()) == Some(app_qa_run_id)
}

#[cfg(unix)]
fn spawn_gate_command(app_qa_bin: &Path, args: &[String]) -> Command {
    const SPAWN_GATE_SCRIPT: &str = concat!(
        "printf r; exec >/dev/null; ",
        "IFS= read -r go || exit 75; [ \"$go\" = go ] || exit 75; ",
        "t=0; trap 't=1' TERM; ",
        "[ \"$t\" = 0 ] || exit 143; ",
        "\"$@\" </dev/null & c=$!; ",
        "[ \"$t\" = 0 ] || kill -TERM 0 2>/dev/null; ",
        "wait \"$c\"; rc=$?; ",
        "if [ \"$t\" = 1 ]; then wait \"$c\"; rc=$?; fi; exit \"$rc\"",
    );
    const SPAWN_GATE_ARG0: &str = "af-qa-gate";
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c")
        .arg(SPAWN_GATE_SCRIPT)
        .arg(SPAWN_GATE_ARG0)
        .arg(app_qa_bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    cmd
}

#[cfg(not(unix))]
fn spawn_gate_command(app_qa_bin: &Path, args: &[String]) -> Command {
    let mut cmd = Command::new(app_qa_bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}
