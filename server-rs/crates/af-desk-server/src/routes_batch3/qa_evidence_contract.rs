use af_desk_db::write::sha256_lower_hex;
use chrono::{DateTime, Datelike, SecondsFormat, Timelike, Utc};
use serde_json::{Map, Value, json};
use url::{Url, form_urlencoded};

pub(crate) const QA_EVIDENCE_SCHEMA_VERSION: &str = "mobile-qa-evidence/1";
const MAX_QA_ARTIFACTS_PER_RECORD: usize = 32;
const MAX_QA_TRANSITIONS_PER_RECORD: usize = 64;
const MAX_QA_VERDICT_REASONS: usize = 32;
const MAX_QA_ARTIFACT_SIZE_BYTES: u64 = 250 * 1024 * 1024;
const MAX_MORU_FRAME_STRIP_FRAMES: u64 = 16;
const MAX_MORU_FRAME_STRIP_DURATION_SEC: f64 = 10.0;
const MAX_MORU_FRAME_STRIP_FPS: f64 = 4.0;
const JS_MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const LEGACY_EVIDENCE_ID_PREFIX: &str = "qa-legacy-";

const QA_EVIDENCE_LAYERS: [&str; 5] = [
    "release_build",
    "android_qa_observation",
    "static_preflight",
    "manual_verification",
    "store_decision",
];

const QA_HOST_CLIS: [&str; 4] = [
    "codex",
    "claude",
    "manual_external",
    "agy_standalone_manual",
];

const QA_PLATFORMS: [&str; 4] = ["android", "ios", "web", "unknown"];
const QA_BUILD_VARIANTS: [&str; 4] = ["debug", "release", "internal_test", "unknown"];
const QA_DEVICE_RESET_STATUSES: [&str; 3] =
    ["not_applicable", "pending_human_reset", "reset_confirmed"];

const QA_TRIAGE_ACCESS_STATUSES: [&str; 5] = [
    "matched",
    "ambiguous_multiple_builds",
    "unmatched",
    "unauthorized",
    "unavailable",
];

const QA_INVOCATION_MODES: [&str; 5] = [
    "standalone_guard",
    "hook",
    "release_audit",
    "fleet_sweep",
    "other",
];

const QA_EXPECTED_PLATFORMS: [&str; 3] = ["android", "ios", "both"];
const QA_ACTUAL_PLATFORMS: [&str; 5] = ["android", "ios", "both", "web_only", "unknown"];

const QA_MANUAL_CHECK_KINDS: [&str; 4] = [
    "in_app_account_deletion",
    "play_external_web_deletion",
    "data_collection_disclosure_match",
    "reviewer_feature_access",
];

const QA_STORES: [&str; 2] = ["google_play", "apple_app_store"];
const QA_STORE_DECISIONS: [&str; 5] = ["approved", "rejected", "in_review", "pending", "unknown"];
const QA_STORE_ATTRIBUTIONS: [&str; 2] = ["official_notice_verified", "user_reported_unverified"];

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct QaEvidenceListQueryParams {
    pub(crate) project_id: Option<String>,
    pub(crate) run_id: Option<String>,
    pub(crate) layer: Option<String>,
    pub(crate) current_build_sha: Option<String>,
    pub(crate) current_declaration_version: Option<String>,
}

pub(crate) fn parse_qa_evidence_list_raw_query(
    raw_query: Option<&str>,
) -> Result<QaEvidenceListQueryParams, String> {
    let mut parsed = QaEvidenceListQueryParams::default();
    let Some(qs) = raw_query else {
        return Ok(parsed);
    };
    if qs.is_empty() {
        return Ok(parsed);
    }
    for (key, value) in form_urlencoded::parse(qs.as_bytes()) {
        let key_str = key.as_ref();
        let val_str = value.as_ref();
        match key_str {
            "projectId" => {
                if parsed.project_id.is_some() {
                    return Err("Duplicate projectId query parameter".to_string());
                }
                if !is_safe_segment_id(val_str) {
                    return Err("Invalid projectId query parameter".to_string());
                }
                parsed.project_id = Some(val_str.to_string());
            }
            "runId" => {
                if parsed.run_id.is_some() {
                    return Err("Duplicate runId query parameter".to_string());
                }
                if !is_safe_segment_id(val_str) {
                    return Err("Invalid runId query parameter".to_string());
                }
                parsed.run_id = Some(val_str.to_string());
            }
            "layer" => {
                if parsed.layer.is_some() {
                    return Err("Duplicate layer query parameter".to_string());
                }
                if !QA_EVIDENCE_LAYERS.contains(&val_str) {
                    return Err("Invalid layer query parameter".to_string());
                }
                parsed.layer = Some(val_str.to_string());
            }
            "currentBuildSha" => {
                if parsed.current_build_sha.is_some() {
                    return Err("Duplicate currentBuildSha query parameter".to_string());
                }
                if !is_lower_hex_len(val_str, 40) {
                    return Err("Invalid currentBuildSha query parameter".to_string());
                }
                parsed.current_build_sha = Some(val_str.to_string());
            }
            "currentDeclarationVersion" => {
                if parsed.current_declaration_version.is_some() {
                    return Err("Duplicate currentDeclarationVersion query parameter".to_string());
                }
                if !is_exact_safe_trimmed_text(val_str, 64) {
                    return Err("Invalid currentDeclarationVersion query parameter".to_string());
                }
                parsed.current_declaration_version = Some(val_str.to_string());
            }
            _ => {
                return Err(format!("Unsupported query parameter: {key_str}"));
            }
        }
    }
    Ok(parsed)
}

pub(crate) fn prepare_qa_evidence_submission(body: &mut Value) -> Result<(), String> {
    let Some(obj) = body.as_object_mut() else {
        return Err("Expected a JSON object".to_string());
    };
    if let Some(evidence_id) = obj.get("evidenceId") {
        let Some(s) = evidence_id.as_str().filter(|v| is_canonical_evidence_id(v)) else {
            return Err("Invalid evidenceId".to_string());
        };
        obj.insert("evidenceId".to_string(), Value::String(s.to_string()));
    }
    if let Some(project_id) = obj.get("projectId") {
        let Some(s) = project_id.as_str().filter(|v| is_safe_segment_id(v)) else {
            return Err("Invalid projectId".to_string());
        };
        obj.insert("projectId".to_string(), Value::String(s.to_string()));
    }
    if let Some(run_id) = obj.get("runId")
        && !run_id.is_null()
    {
        let Some(s) = run_id.as_str().filter(|v| is_safe_segment_id(v)) else {
            return Err("Invalid runId".to_string());
        };
        obj.insert("runId".to_string(), Value::String(s.to_string()));
    }
    if let Some(layer) = obj.get("layer")
        && !layer
            .as_str()
            .is_some_and(|v| QA_EVIDENCE_LAYERS.contains(&v))
    {
        return Err("Invalid layer".to_string());
    }
    if let Some(artifacts) = obj.get("artifacts").and_then(Value::as_array)
        && artifacts.len() > MAX_QA_ARTIFACTS_PER_RECORD
    {
        return Err(format!(
            "Too many artifacts (maximum {MAX_QA_ARTIFACTS_PER_RECORD})"
        ));
    }
    if !obj.contains_key("externalManualHandoff") {
        obj.insert("externalManualHandoff".to_string(), Value::Bool(true));
    }
    obj.remove("verdict");
    let serial_hash = obj
        .remove("rawDeviceSerial")
        .and_then(|v| v.as_str().map(str::trim).map(ToString::to_string))
        .filter(|s| !s.is_empty())
        .map(|s| sha256_lower_hex(s.as_bytes()));
    if let Some(hash) = serial_hash
        && let Some(device_obj) = obj.get_mut("device").and_then(Value::as_object_mut)
        && device_obj
            .get("deviceSerialHash")
            .is_none_or(Value::is_null)
    {
        device_obj.insert("deviceSerialHash".to_string(), Value::String(hash));
    }
    Ok(())
}

pub(crate) fn build_qa_evidence_list_response(
    raw_records: &[Value],
    query: &QaEvidenceListQueryParams,
) -> Value {
    let mut counts = Map::new();
    for layer in QA_EVIDENCE_LAYERS {
        counts.insert(layer.to_string(), Value::from(0u64));
    }

    let mut records = Vec::with_capacity(raw_records.len());
    for raw in raw_records {
        let normalized = normalize_qa_evidence_record(raw, Some(query));
        if let Some(layer) = normalized.get("layer").and_then(Value::as_str)
            && let Some(entry) = counts.get_mut(layer)
        {
            let next = entry.as_u64().unwrap_or(0) + 1;
            *entry = Value::from(next);
        }
        records.push(normalized);
    }

    json!({
        "schema": QA_EVIDENCE_SCHEMA_VERSION,
        "generatedAt": now_iso_utc_millis(),
        "records": records,
        "countsByLayer": Value::Object(counts),
    })
}

pub(crate) fn normalize_qa_evidence_record(
    raw: &Value,
    query: Option<&QaEvidenceListQueryParams>,
) -> Value {
    let fallback_ts = now_iso_utc_millis();
    let raw_evidence_id = raw
        .get("evidenceId")
        .or_else(|| raw.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let evidence_id = if is_canonical_evidence_id(raw_evidence_id) {
        raw_evidence_id.to_string()
    } else {
        legacy_evidence_alias(raw_evidence_id)
    };
    let project_id = raw
        .get("projectId")
        .and_then(Value::as_str)
        .filter(|s| is_safe_segment_id(s))
        .unwrap_or("default")
        .to_string();
    let run_id = raw
        .get("runId")
        .and_then(Value::as_str)
        .filter(|s| is_safe_segment_id(s))
        .map(ToString::to_string);
    let layer = raw
        .get("layer")
        .and_then(Value::as_str)
        .filter(|s| QA_EVIDENCE_LAYERS.contains(s))
        .unwrap_or("release_build");
    let host_cli = raw
        .get("hostCli")
        .and_then(Value::as_str)
        .filter(|s| QA_HOST_CLIS.contains(s))
        .unwrap_or("manual_external");
    let external_manual_handoff = raw
        .get("externalManualHandoff")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let submitted_by = raw
        .get("submittedBy")
        .and_then(Value::as_str)
        .and_then(|s| sanitize_trimmed_text(s, 96))
        .unwrap_or_else(|| "desktop_owner:local-human".to_string());
    let submitted_at = raw
        .get("submittedAt")
        .and_then(Value::as_str)
        .and_then(normalize_iso_utc)
        .unwrap_or(fallback_ts);

    let build = normalize_build(raw.get("build"));
    let device = normalize_device(raw.get("device"));
    let triage = normalize_triage(raw.get("triage"));
    let transitions = normalize_transitions(raw.get("transitions"));
    let static_preflight = normalize_static_preflight(raw.get("staticPreflight"), &submitted_at);
    let manual_verification =
        normalize_manual_verification(raw.get("manualVerification"), &submitted_at);
    let store_decision = normalize_store_decision(raw.get("storeDecision"));
    let artifacts = normalize_artifacts(raw.get("artifacts"), &submitted_at);
    let unverified_scope_note = raw
        .get("unverifiedScopeNote")
        .and_then(Value::as_str)
        .and_then(|s| sanitize_trimmed_text(s, 400));
    let verdict = compute_qa_evidence_verdict(
        &QaEvidenceVerdictInput {
            layer,
            build: &build,
            device: device.as_ref(),
            triage: triage.as_ref(),
            transitions: &transitions,
            static_preflight: static_preflight.as_ref(),
            manual_verification: manual_verification.as_ref(),
            store_decision: store_decision.as_ref(),
        },
        query,
    );

    json!({
        "schema": QA_EVIDENCE_SCHEMA_VERSION,
        "evidenceId": evidence_id,
        "projectId": project_id,
        "runId": run_id,
        "layer": layer,
        "hostCli": host_cli,
        "externalManualHandoff": external_manual_handoff,
        "submittedBy": submitted_by,
        "submittedAt": submitted_at,
        "build": build,
        "device": device,
        "triage": triage,
        "transitions": transitions,
        "staticPreflight": static_preflight,
        "manualVerification": manual_verification,
        "storeDecision": store_decision,
        "artifacts": artifacts,
        "unverifiedScopeNote": unverified_scope_note,
        "verdict": verdict,
    })
}

fn now_iso_utc_millis() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn normalize_iso_utc(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let dt = DateTime::parse_from_rfc3339(trimmed).ok()?;
    let utc = dt.with_timezone(&Utc);
    let year = utc.year();
    if !(100..=9999).contains(&year) || utc.second() > 59 || utc.nanosecond() >= 1_000_000_000 {
        return None;
    }
    Some(utc.to_rfc3339_opts(SecondsFormat::Millis, true))
}

fn is_control_or_bidi(c: char) -> bool {
    let code = c as u32;
    code <= 0x1f
        || (0x7f..=0x9f).contains(&code)
        || code == 0x061c
        || (0x200b..=0x200f).contains(&code)
        || (0x2028..=0x202e).contains(&code)
        || (0x2060..=0x206f).contains(&code)
        || code == 0xfeff
}

fn is_exact_safe_trimmed_text(value: &str, max_len: usize) -> bool {
    !value.is_empty()
        && value == value.trim()
        && value.encode_utf16().count() <= max_len
        && !value.chars().any(is_control_or_bidi)
}

fn sanitize_trimmed_text(value: &str, max_len: usize) -> Option<String> {
    let cleaned: String = value.chars().filter(|c| !is_control_or_bidi(*c)).collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut out = String::new();
    let mut utf16_len = 0usize;
    for ch in trimmed.chars() {
        let ch_len = ch.len_utf16();
        if utf16_len + ch_len > max_len {
            break;
        }
        out.push(ch);
        utf16_len += ch_len;
    }
    let final_trimmed = out.trim();
    if final_trimmed.is_empty() {
        None
    } else {
        Some(final_trimmed.to_string())
    }
}

pub(crate) fn is_legacy_evidence_alias(value: &str) -> bool {
    value
        .strip_prefix(LEGACY_EVIDENCE_ID_PREFIX)
        .is_some_and(|hex| is_lower_hex_len(hex, 64))
}

pub(crate) fn is_canonical_evidence_id(value: &str) -> bool {
    is_safe_segment_id(value) && !value.contains("..") && !is_legacy_evidence_alias(value)
}

pub(crate) fn legacy_evidence_alias(raw_id: &str) -> String {
    format!(
        "{LEGACY_EVIDENCE_ID_PREFIX}{}",
        sha256_lower_hex(raw_id.as_bytes())
    )
}

pub(crate) fn artifact_relative_path(obj: &Map<String, Value>) -> Option<&str> {
    obj.get("relativePath")
        .or_else(|| obj.get("relPath"))
        .or_else(|| obj.get("path"))
        .and_then(Value::as_str)
}

fn is_safe_segment_id(value: &str) -> bool {
    if value.is_empty() || value.len() > 128 {
        return false;
    }
    let mut bytes = value.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

fn is_valid_package_name(value: &str) -> bool {
    let mut segments = value.split('.');
    let Some(first) = segments.next() else {
        return false;
    };
    let mut first_bytes = first.bytes();
    let Some(first_ch) = first_bytes.next() else {
        return false;
    };
    if !first_ch.is_ascii_alphabetic()
        || !first_bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return false;
    }
    let mut count = 1usize;
    for seg in segments {
        if seg.is_empty() || !seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return false;
        }
        count += 1;
    }
    count >= 2
}

fn is_lower_hex_len(value: &str, expected_len: usize) -> bool {
    value.len() == expected_len
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn normalize_lower_hex(raw: Option<&Value>, expected_len: usize) -> Option<String> {
    let s = raw.and_then(Value::as_str)?.trim().to_ascii_lowercase();
    if is_lower_hex_len(&s, expected_len) {
        Some(s)
    } else {
        None
    }
}

fn is_valid_viewport(value: &str) -> bool {
    let Some((w, h)) = value.split_once('x') else {
        return false;
    };
    (2..=5).contains(&w.len())
        && (2..=5).contains(&h.len())
        && w.bytes().all(|b| b.is_ascii_digit())
        && h.bytes().all(|b| b.is_ascii_digit())
}

fn is_windows_reserved_stem(stem: &str) -> bool {
    let lower = stem.to_lowercase();
    if matches!(lower.as_str(), "con" | "prn" | "aux" | "nul") {
        return true;
    }
    let rest = lower
        .strip_prefix("com")
        .or_else(|| lower.strip_prefix("lpt"));
    let Some(suffix) = rest else {
        return false;
    };
    let mut chars = suffix.chars();
    let Some(ch) = chars.next() else {
        return false;
    };
    chars.next().is_none() && matches!(ch, '1'..='9' | '\u{00b9}' | '\u{00b2}' | '\u{00b3}')
}

fn is_ntfs_short_name(stem: &str) -> bool {
    let Some((_, tail)) = stem.rsplit_once('~') else {
        return false;
    };
    !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit())
}

pub(crate) fn is_safe_relative_evidence_path(path: &str) -> bool {
    if path.is_empty() || path.encode_utf16().count() > 256 || path != path.trim() {
        return false;
    }
    if path.chars().any(is_control_or_bidi) {
        return false;
    }
    if path.contains('\\') || path.contains(':') || path.starts_with('/') || path.ends_with('/') {
        return false;
    }
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return false;
        }
        if segment != segment.trim() || segment.ends_with('.') {
            return false;
        }
        let lower_seg = segment.to_ascii_lowercase();
        if lower_seg == ".agent-flow" || lower_seg == ".git" {
            return false;
        }
        let stem = segment.split('.').next().unwrap_or("").trim();
        if is_windows_reserved_stem(stem) || is_ntfs_short_name(stem) {
            return false;
        }
    }
    true
}

fn normalize_build(raw: Option<&Value>) -> Value {
    let obj = raw.and_then(Value::as_object);
    let platform = obj
        .and_then(|m| m.get("platform"))
        .and_then(Value::as_str)
        .filter(|s| QA_PLATFORMS.contains(s))
        .unwrap_or("unknown");
    let package_name = obj
        .and_then(|m| m.get("packageName"))
        .and_then(Value::as_str)
        .filter(|s| is_valid_package_name(s))
        .unwrap_or("app.unknown");
    let source_commit_sha = normalize_lower_hex(obj.and_then(|m| m.get("sourceCommitSha")), 40);
    let artifact_sha256 = normalize_lower_hex(obj.and_then(|m| m.get("artifactSha256")), 64);
    let version_code = obj
        .and_then(|m| m.get("versionCode"))
        .and_then(Value::as_u64)
        .filter(|v| (1..=JS_MAX_SAFE_INTEGER).contains(v));
    let version_name = obj
        .and_then(|m| m.get("versionName"))
        .and_then(Value::as_str)
        .and_then(|s| sanitize_trimmed_text(s, 64));
    let build_variant = obj
        .and_then(|m| m.get("buildVariant"))
        .and_then(Value::as_str)
        .filter(|s| QA_BUILD_VARIANTS.contains(s))
        .unwrap_or("unknown");
    let producer = obj
        .and_then(|m| m.get("producer"))
        .and_then(Value::as_str)
        .and_then(|s| sanitize_trimmed_text(s, 128));

    json!({
        "platform": platform,
        "packageName": package_name,
        "sourceCommitSha": source_commit_sha,
        "artifactSha256": artifact_sha256,
        "versionCode": version_code,
        "versionName": version_name,
        "buildVariant": build_variant,
        "producer": producer,
    })
}

fn normalize_device(raw: Option<&Value>) -> Option<Value> {
    let obj = raw.and_then(Value::as_object)?;
    let device_alias = obj
        .get("deviceAlias")
        .and_then(Value::as_str)
        .and_then(|s| sanitize_trimmed_text(s, 96))?;
    let device_serial_hash = normalize_lower_hex(obj.get("deviceSerialHash"), 64);
    let dedicated_test_device = obj
        .get("dedicatedTestDevice")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let dedicated_test_account = obj
        .get("dedicatedTestAccount")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let notifications_disabled = obj
        .get("notificationsDisabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let pre_capture_consent_recorded = obj
        .get("preCaptureConsentRecorded")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let screen_width_px = obj
        .get("screenWidthPx")
        .and_then(Value::as_u64)
        .filter(|v| (1..=16384).contains(v));
    let screen_height_px = obj
        .get("screenHeightPx")
        .and_then(Value::as_u64)
        .filter(|v| (1..=16384).contains(v));
    let reset_after_run_status = obj
        .get("resetAfterRunStatus")
        .and_then(Value::as_str)
        .filter(|s| QA_DEVICE_RESET_STATUSES.contains(s))
        .unwrap_or("not_applicable");

    Some(json!({
        "deviceAlias": device_alias,
        "deviceSerialHash": device_serial_hash,
        "dedicatedTestDevice": dedicated_test_device,
        "dedicatedTestAccount": dedicated_test_account,
        "notificationsDisabled": notifications_disabled,
        "preCaptureConsentRecorded": pre_capture_consent_recorded,
        "screenWidthPx": screen_width_px,
        "screenHeightPx": screen_height_px,
        "resetAfterRunStatus": reset_after_run_status,
    }))
}

fn normalize_triage(raw: Option<&Value>) -> Option<Value> {
    let obj = raw.and_then(Value::as_object)?;
    let play_track = obj
        .get("playTrack")
        .and_then(Value::as_str)
        .and_then(|s| sanitize_trimmed_text(s, 64));
    let play_release_status = obj
        .get("playReleaseStatus")
        .and_then(Value::as_str)
        .and_then(|s| sanitize_trimmed_text(s, 64));
    let play_version_codes: Vec<u64> = obj
        .get("playVersionCodes")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_u64)
                .filter(|v| (1..=JS_MAX_SAFE_INTEGER).contains(v))
                .take(32)
                .collect()
        })
        .unwrap_or_default();
    let sentry_release = obj
        .get("sentryRelease")
        .and_then(Value::as_str)
        .and_then(|s| sanitize_trimmed_text(s, 160));
    let sentry_overridden_name = obj
        .get("sentryOverriddenName")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let access_status = obj
        .get("accessStatus")
        .and_then(Value::as_str)
        .filter(|s| QA_TRIAGE_ACCESS_STATUSES.contains(s))
        .unwrap_or("unavailable");

    Some(json!({
        "playTrack": play_track,
        "playReleaseStatus": play_release_status,
        "playVersionCodes": play_version_codes,
        "sentryRelease": sentry_release,
        "sentryOverriddenName": sentry_overridden_name,
        "accessStatus": access_status,
    }))
}

fn normalize_transitions(raw: Option<&Value>) -> Vec<Value> {
    let Some(arr) = raw.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr.iter().take(MAX_QA_TRANSITIONS_PER_RECORD) {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(step_id) = obj
            .get("stepId")
            .and_then(Value::as_str)
            .filter(|s| is_safe_segment_id(s))
        else {
            continue;
        };
        let mut map = Map::new();
        map.insert("stepId".to_string(), Value::String(step_id.to_string()));
        map.insert(
            "actionSent".to_string(),
            Value::Bool(
                obj.get("actionSent")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            ),
        );
        map.insert(
            "conditionPreexistingTrue".to_string(),
            Value::Bool(
                obj.get("conditionPreexistingTrue")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            ),
        );
        map.insert(
            "verificationMatched".to_string(),
            Value::Bool(
                obj.get("verificationMatched")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            ),
        );
        map.insert(
            "observedBehaviorConfirmed".to_string(),
            Value::Bool(
                obj.get("observedBehaviorConfirmed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            ),
        );
        map.insert(
            "uiNodesAvailable".to_string(),
            Value::Bool(
                obj.get("uiNodesAvailable")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            ),
        );
        map.insert(
            "baselinePresent".to_string(),
            Value::Bool(
                obj.get("baselinePresent")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            ),
        );
        map.insert(
            "baselineSerialHash".to_string(),
            normalize_lower_hex(obj.get("baselineSerialHash"), 64)
                .map_or(Value::Null, Value::String),
        );
        map.insert(
            "candidateSerialHash".to_string(),
            normalize_lower_hex(obj.get("candidateSerialHash"), 64)
                .map_or(Value::Null, Value::String),
        );
        map.insert(
            "baselineViewport".to_string(),
            obj.get("baselineViewport")
                .and_then(Value::as_str)
                .filter(|s| is_valid_viewport(s))
                .map_or(Value::Null, |s| Value::String(s.to_string())),
        );
        map.insert(
            "candidateViewport".to_string(),
            obj.get("candidateViewport")
                .and_then(Value::as_str)
                .filter(|s| is_valid_viewport(s))
                .map_or(Value::Null, |s| Value::String(s.to_string())),
        );
        if let Some(note) = obj
            .get("note")
            .and_then(Value::as_str)
            .and_then(|s| sanitize_trimmed_text(s, 280))
        {
            map.insert("note".to_string(), Value::String(note));
        }
        out.push(Value::Object(map));
    }
    out
}

fn normalize_static_preflight(raw: Option<&Value>, fallback_ts: &str) -> Option<Value> {
    let obj = raw.and_then(Value::as_object)?;
    let tool_name = obj
        .get("toolName")
        .and_then(Value::as_str)
        .and_then(|s| sanitize_trimmed_text(s, 96))?;
    let tool_version = obj
        .get("toolVersion")
        .and_then(Value::as_str)
        .and_then(|s| sanitize_trimmed_text(s, 64))?;
    let invocation_mode = obj
        .get("invocationMode")
        .and_then(Value::as_str)
        .filter(|s| QA_INVOCATION_MODES.contains(s))
        .unwrap_or("other");
    let app_dir_id = obj
        .get("appDirId")
        .and_then(Value::as_str)
        .and_then(|s| sanitize_trimmed_text(s, 128))?;
    let expected_platform = obj
        .get("expectedPlatform")
        .and_then(Value::as_str)
        .filter(|s| QA_EXPECTED_PLATFORMS.contains(s))
        .unwrap_or("both");
    let actual_platform = obj
        .get("actualPlatform")
        .and_then(Value::as_str)
        .filter(|s| QA_ACTUAL_PLATFORMS.contains(s))
        .unwrap_or("unknown");
    let exit_code = obj
        .get("exitCode")
        .and_then(Value::as_u64)
        .filter(|v| *v <= 255)?;
    let blocking_count = obj
        .get("blockingCount")
        .and_then(Value::as_u64)
        .filter(|v| *v <= JS_MAX_SAFE_INTEGER)?;
    let high_severity_remaining = obj
        .get("highSeverityRemaining")
        .and_then(Value::as_u64)
        .filter(|v| *v <= JS_MAX_SAFE_INTEGER)?;
    let unchecked_count = obj
        .get("uncheckedCount")
        .and_then(Value::as_u64)
        .filter(|v| *v <= JS_MAX_SAFE_INTEGER)?;
    let exception_count = obj
        .get("exceptionCount")
        .and_then(Value::as_u64)
        .filter(|v| *v <= JS_MAX_SAFE_INTEGER)?;
    let coverage_complete = obj
        .get("coverageComplete")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let executed_at = obj
        .get("executedAt")
        .and_then(Value::as_str)
        .and_then(normalize_iso_utc)
        .unwrap_or_else(|| fallback_ts.to_string());

    Some(json!({
        "toolName": tool_name,
        "toolVersion": tool_version,
        "invocationMode": invocation_mode,
        "appDirId": app_dir_id,
        "expectedPlatform": expected_platform,
        "actualPlatform": actual_platform,
        "exitCode": exit_code,
        "blockingCount": blocking_count,
        "highSeverityRemaining": high_severity_remaining,
        "uncheckedCount": unchecked_count,
        "exceptionCount": exception_count,
        "coverageComplete": coverage_complete,
        "executedAt": executed_at,
        "excludeFromModelMemoryAndRag": true,
    }))
}

fn normalize_manual_verification(raw: Option<&Value>, fallback_ts: &str) -> Option<Value> {
    let obj = raw.and_then(Value::as_object)?;
    let check_kind = obj
        .get("checkKind")
        .and_then(Value::as_str)
        .filter(|s| QA_MANUAL_CHECK_KINDS.contains(s))?;
    let summary = obj
        .get("summary")
        .and_then(Value::as_str)
        .and_then(|s| sanitize_trimmed_text(s, 400))?;
    let checked_at = obj
        .get("checkedAt")
        .and_then(Value::as_str)
        .and_then(normalize_iso_utc)
        .unwrap_or_else(|| fallback_ts.to_string());
    let target_build_sha = normalize_lower_hex(obj.get("targetBuildSha"), 40);
    let target_build_artifact_sha256 =
        normalize_lower_hex(obj.get("targetBuildArtifactSha256"), 64);
    let declaration_version = obj
        .get("declarationVersion")
        .and_then(Value::as_str)
        .and_then(|s| sanitize_trimmed_text(s, 64));
    let device_alias = obj
        .get("deviceAlias")
        .and_then(Value::as_str)
        .and_then(|s| sanitize_trimmed_text(s, 96));
    let web_url = obj
        .get("webUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && s.encode_utf16().count() <= 512
                && Url::parse(s)
                    .ok()
                    .is_some_and(|u| matches!(u.scheme(), "http" | "https"))
        })
        .map(ToString::to_string);
    let verified_by_human = obj
        .get("verifiedByHuman")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    Some(json!({
        "checkKind": check_kind,
        "checkedAt": checked_at,
        "targetBuildSha": target_build_sha,
        "targetBuildArtifactSha256": target_build_artifact_sha256,
        "declarationVersion": declaration_version,
        "deviceAlias": device_alias,
        "webUrl": web_url,
        "verifiedByHuman": verified_by_human,
        "summary": summary,
    }))
}

fn normalize_store_decision(raw: Option<&Value>) -> Option<Value> {
    let obj = raw.and_then(Value::as_object)?;
    let store = obj
        .get("store")
        .and_then(Value::as_str)
        .filter(|s| QA_STORES.contains(s))?;
    let track = obj
        .get("track")
        .and_then(Value::as_str)
        .and_then(|s| sanitize_trimmed_text(s, 64))?;
    let decision = obj
        .get("decision")
        .and_then(Value::as_str)
        .filter(|s| QA_STORE_DECISIONS.contains(s))
        .unwrap_or("unknown");
    let official_notice_ref = obj
        .get("officialNoticeRef")
        .and_then(Value::as_str)
        .and_then(|s| sanitize_trimmed_text(s, 160));
    let notice_date = obj
        .get("noticeDate")
        .and_then(Value::as_str)
        .and_then(normalize_iso_utc);
    let raw_attribution = obj
        .get("attribution")
        .and_then(Value::as_str)
        .filter(|s| QA_STORE_ATTRIBUTIONS.contains(s))
        .unwrap_or("user_reported_unverified");
    let attribution = if official_notice_ref.is_some() && notice_date.is_some() {
        raw_attribution
    } else {
        "user_reported_unverified"
    };

    Some(json!({
        "store": store,
        "track": track,
        "decision": decision,
        "officialNoticeRef": official_notice_ref,
        "noticeDate": notice_date,
        "attribution": attribution,
    }))
}

fn artifact_mime_allowed_for_kind(kind: &str, mime: &str) -> bool {
    match kind {
        "moru_screenshot_jpeg" => matches!(mime, "image/jpeg" | "image/png" | "image/webp"),
        "moru_record_frames_png_strip" => mime == "image/png",
        "moru_ui_hierarchy_json"
        | "moru_perf_gfxinfo_json"
        | "moru_baseline_compare_json"
        | "static_guard_summary_json"
        | "play_sentry_triage_json" => mime == "application/json",
        "manual_checklist_note" => matches!(mime, "text/plain" | "application/json"),
        _ => false,
    }
}

fn artifact_extension_matches_mime(path: &str, mime: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    match mime {
        "image/png" => lower.ends_with(".png"),
        "image/jpeg" => lower.ends_with(".jpg") || lower.ends_with(".jpeg"),
        "image/webp" => lower.ends_with(".webp"),
        "application/json" => lower.ends_with(".json"),
        "text/plain" => lower.ends_with(".txt") || lower.ends_with(".log"),
        _ => false,
    }
}

fn normalize_artifacts(raw: Option<&Value>, fallback_ts: &str) -> Vec<Value> {
    let Some(arr) = raw.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr.iter().take(MAX_QA_ARTIFACTS_PER_RECORD) {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(artifact_id) = obj
            .get("artifactId")
            .and_then(Value::as_str)
            .filter(|s| is_safe_segment_id(s))
        else {
            continue;
        };
        let raw_kind = obj.get("kind").and_then(Value::as_str).unwrap_or("");
        let kind = if raw_kind == "screenshot" {
            "moru_screenshot_jpeg"
        } else {
            raw_kind
        };
        let Some(mime_type) = obj.get("mimeType").and_then(Value::as_str) else {
            continue;
        };
        if !artifact_mime_allowed_for_kind(kind, mime_type) {
            continue;
        }
        let Some(relative_path) = artifact_relative_path(obj).filter(|p| {
            is_safe_relative_evidence_path(p) && artifact_extension_matches_mime(p, mime_type)
        }) else {
            continue;
        };
        let Some(sha256) = normalize_lower_hex(obj.get("sha256"), 64) else {
            continue;
        };
        let Some(size_bytes) = obj
            .get("sizeBytes")
            .and_then(Value::as_u64)
            .filter(|n| *n <= MAX_QA_ARTIFACT_SIZE_BYTES)
        else {
            continue;
        };
        let captured_at = obj
            .get("capturedAt")
            .and_then(Value::as_str)
            .and_then(normalize_iso_utc)
            .unwrap_or_else(|| fallback_ts.to_string());
        let human_export_approved = obj
            .get("humanExportApproved")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let mut map = Map::new();
        map.insert(
            "artifactId".to_string(),
            Value::String(artifact_id.to_string()),
        );
        map.insert("kind".to_string(), Value::String(kind.to_string()));
        map.insert(
            "relativePath".to_string(),
            Value::String(relative_path.to_string()),
        );
        map.insert("mimeType".to_string(), Value::String(mime_type.to_string()));
        map.insert("sha256".to_string(), Value::String(sha256));
        map.insert("sizeBytes".to_string(), Value::from(size_bytes));
        map.insert("capturedAt".to_string(), Value::String(captured_at));
        map.insert(
            "humanExportApproved".to_string(),
            Value::Bool(human_export_approved),
        );
        if let Some(frame_count) = obj
            .get("frameCount")
            .and_then(Value::as_u64)
            .filter(|v| (1..=MAX_MORU_FRAME_STRIP_FRAMES).contains(v))
        {
            map.insert("frameCount".to_string(), Value::from(frame_count));
        }
        if let Some(duration_sec) = obj
            .get("durationSec")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && (1.0..=MAX_MORU_FRAME_STRIP_DURATION_SEC).contains(v))
        {
            map.insert("durationSec".to_string(), json!(duration_sec));
        }
        if let Some(fps) = obj
            .get("fps")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && (1.0..=MAX_MORU_FRAME_STRIP_FPS).contains(v))
        {
            map.insert("fps".to_string(), json!(fps));
        }
        out.push(Value::Object(map));
    }
    out
}

fn make_verdict(
    status: &str,
    reasons: Vec<String>,
    blocking_and_incomplete_coexist: bool,
) -> Value {
    let sanitized_reasons: Vec<String> = reasons
        .into_iter()
        .filter_map(|r| sanitize_trimmed_text(&r, 200))
        .take(MAX_QA_VERDICT_REASONS)
        .collect();
    json!({
        "status": status,
        "reasons": sanitized_reasons,
        "blockingAndIncompleteCoexist": blocking_and_incomplete_coexist,
        "isStoreApproval": false,
        "isAfRunDone": false,
        "isM6ObserveGate": false,
    })
}

fn verdict_for_release_build(build: &Value) -> Value {
    let mut reasons = Vec::new();
    if build
        .get("sourceCommitSha")
        .and_then(Value::as_str)
        .is_none()
    {
        reasons.push("Missing source commit SHA".to_string());
    }
    if build
        .get("artifactSha256")
        .and_then(Value::as_str)
        .is_none()
    {
        reasons.push("Missing release artifact SHA-256 digest".to_string());
    }
    if build.get("versionCode").and_then(Value::as_u64).is_none() {
        reasons.push("Missing versionCode".to_string());
    }
    let variant = build
        .get("buildVariant")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    if !matches!(variant, "release" | "internal_test") {
        reasons.push("Debug or unknown build cannot serve as release build evidence".to_string());
    }
    if !reasons.is_empty() {
        return make_verdict("build_unverified", reasons, false);
    }
    make_verdict(
        "observed_valid",
        vec!["Release build identity recorded (not store approval)".to_string()],
        false,
    )
}

fn verdict_for_android_qa(
    build: &Value,
    device: Option<&Value>,
    triage: Option<&Value>,
    transitions: &[Value],
) -> Value {
    if build
        .get("sourceCommitSha")
        .and_then(Value::as_str)
        .is_none()
    {
        return make_verdict(
            "build_unverified",
            vec!["Installed build cannot be matched to a verified source commit SHA".to_string()],
            false,
        );
    }
    let Some(dev) = device else {
        return make_verdict(
            "device_policy_rejected",
            vec!["Missing test device context".to_string()],
            false,
        );
    };
    let mut device_reasons = Vec::new();
    if !dev
        .get("dedicatedTestDevice")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        device_reasons
            .push("Personal or non-dedicated device is rejected for QA evidence".to_string());
    }
    if !dev
        .get("dedicatedTestAccount")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        device_reasons.push("Dedicated test account is required".to_string());
    }
    if !dev
        .get("preCaptureConsentRecorded")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        device_reasons.push(
            "Pre-capture consent for screen transmission to host model is missing".to_string(),
        );
    }
    if !device_reasons.is_empty() {
        return make_verdict("device_policy_rejected", device_reasons, false);
    }
    if let Some(tr) = triage {
        let access_status = tr
            .get("accessStatus")
            .and_then(Value::as_str)
            .unwrap_or("unavailable");
        if access_status != "matched" {
            return make_verdict(
                "build_unverified",
                vec![format!("Triage correlation status is {access_status}")],
                false,
            );
        }
    }
    for step in transitions {
        let step_id = step
            .get("stepId")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        if !step
            .get("baselinePresent")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return make_verdict(
                "not_comparable",
                vec![format!(
                    "Step {step_id}: baseline missing or lost after restart"
                )],
                false,
            );
        }
        let base_serial = step.get("baselineSerialHash").and_then(Value::as_str);
        let cand_serial = step.get("candidateSerialHash").and_then(Value::as_str);
        if let (Some(b), Some(c)) = (base_serial, cand_serial)
            && b != c
        {
            return make_verdict(
                "not_comparable",
                vec![format!(
                    "Step {step_id}: baseline and candidate device serial mismatch"
                )],
                false,
            );
        }
        let base_vp = step.get("baselineViewport").and_then(Value::as_str);
        let cand_vp = step.get("candidateViewport").and_then(Value::as_str);
        if let (Some(b), Some(c)) = (base_vp, cand_vp)
            && b != c
        {
            return make_verdict(
                "not_comparable",
                vec![format!(
                    "Step {step_id}: baseline and candidate screen resolution mismatch"
                )],
                false,
            );
        }
    }
    if transitions.iter().any(|step| {
        !step
            .get("uiNodesAvailable")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }) {
        return make_verdict(
            "human_play_required",
            vec![
                "UI hierarchy lacks meaningful nodes for game canvas; human play verification required"
                    .to_string(),
            ],
            false,
        );
    }
    let mut unconfirmed_reasons = Vec::new();
    for step in transitions {
        let step_id = step
            .get("stepId")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let preexisting = step
            .get("conditionPreexistingTrue")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let action_sent = step
            .get("actionSent")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let matched = step
            .get("verificationMatched")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let confirmed = step
            .get("observedBehaviorConfirmed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if preexisting {
            unconfirmed_reasons.push(format!(
                "Step {step_id}: condition was already true prior to action (not transition evidence)"
            ));
        } else if action_sent && (!matched || !confirmed) {
            unconfirmed_reasons.push(format!(
                "Step {step_id}: action sent without confirmed matching transition"
            ));
        }
    }
    if !unconfirmed_reasons.is_empty() {
        return make_verdict("transition_unconfirmed", unconfirmed_reasons, false);
    }
    make_verdict(
        "observed_valid",
        vec![
            "Device QA observation recorded (external observation only; not af run.done or M6 observe gate)"
                .to_string(),
        ],
        false,
    )
}

fn verdict_for_static_preflight(build: &Value, static_preflight: Option<&Value>) -> Value {
    let Some(scan) = static_preflight else {
        return make_verdict(
            "unverified_source",
            vec!["Missing static preflight summary".to_string()],
            false,
        );
    };
    let invocation_mode = scan
        .get("invocationMode")
        .and_then(Value::as_str)
        .unwrap_or("other");
    if invocation_mode != "standalone_guard" {
        return make_verdict(
            "unverified_source",
            vec![format!(
                "Invocation mode {invocation_mode} does not match standalone guard contract"
            )],
            false,
        );
    }
    let expected_platform = scan
        .get("expectedPlatform")
        .and_then(Value::as_str)
        .unwrap_or("both");
    let actual_platform = scan
        .get("actualPlatform")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let mut reasons = Vec::new();
    if actual_platform == "web_only" {
        reasons.push(format!(
            "Web-only scan cannot satisfy {expected_platform} readiness"
        ));
    } else if actual_platform == "unknown"
        || (expected_platform == "android" && actual_platform == "ios")
        || (expected_platform == "ios" && actual_platform == "android")
    {
        reasons.push(format!(
            "Platform mismatch: expected {expected_platform}, scanned {actual_platform}"
        ));
    }
    let exit_code = scan.get("exitCode").and_then(Value::as_u64).unwrap_or(2);
    let blocking_count = scan
        .get("blockingCount")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let high_severity_remaining = scan
        .get("highSeverityRemaining")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let unchecked_count = scan
        .get("uncheckedCount")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let exception_count = scan
        .get("exceptionCount")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let coverage_complete = scan
        .get("coverageComplete")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let has_blocking = blocking_count > 0 || exit_code == 2;
    let has_incomplete = !coverage_complete || unchecked_count > 0 || exit_code == 1;
    let coexist = has_blocking && has_incomplete;

    if has_blocking {
        reasons.push(format!("Blocking issues found ({blocking_count})"));
    }
    if has_incomplete {
        reasons.push(format!(
            "Incomplete scan coverage (unchecked: {unchecked_count})"
        ));
    }
    if high_severity_remaining > 0 {
        reasons.push(format!(
            "High-severity findings remain ({high_severity_remaining})"
        ));
    }
    if exception_count > 0 {
        reasons.push(format!(
            "Active scanner exceptions ({exception_count}) prevent automatic clear"
        ));
    }
    if exit_code != 0 && !has_blocking && !has_incomplete {
        reasons.push(format!("Non-zero exit code ({exit_code})"));
    }
    if !reasons.is_empty() {
        return make_verdict("blocked_or_incomplete", reasons, coexist);
    }
    if build
        .get("sourceCommitSha")
        .and_then(Value::as_str)
        .is_none()
    {
        return make_verdict(
            "build_unverified",
            vec!["Missing source commit SHA".to_string()],
            false,
        );
    }
    make_verdict(
        "observed_valid",
        vec!["Standalone static preflight clear (not runtime or store approval)".to_string()],
        false,
    )
}

fn verdict_for_manual_verification(
    manual_verification: Option<&Value>,
    query: Option<&QaEvidenceListQueryParams>,
) -> Value {
    let Some(manual) = manual_verification else {
        return make_verdict(
            "unverified_source",
            vec!["Missing manual verification payload".to_string()],
            false,
        );
    };
    if !manual
        .get("verifiedByHuman")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return make_verdict(
            "unverified_source",
            vec!["Manual check is not confirmed by a human".to_string()],
            false,
        );
    }
    if let Some(q) = query {
        let build_stale = q
            .current_build_sha
            .as_deref()
            .is_some_and(|cur| manual.get("targetBuildSha").and_then(Value::as_str) != Some(cur));
        let decl_stale = q.current_declaration_version.as_deref().is_some_and(|cur| {
            manual.get("declarationVersion").and_then(Value::as_str) != Some(cur)
        });
        if build_stale || decl_stale {
            return make_verdict(
                "superseded_previous_build",
                vec!["Manual verification targeted an earlier build or declaration".to_string()],
                false,
            );
        }
    }
    let has_target_build = manual
        .get("targetBuildSha")
        .and_then(Value::as_str)
        .is_some();
    let has_target_artifact = manual
        .get("targetBuildArtifactSha256")
        .and_then(Value::as_str)
        .is_some();
    if !has_target_build && !has_target_artifact {
        return make_verdict(
            "build_unverified",
            vec!["Manual pass without target build SHA or artifact digest is rejected".to_string()],
            false,
        );
    }
    let check_kind = manual.get("checkKind").and_then(Value::as_str);
    let web_url = manual.get("webUrl").and_then(Value::as_str);
    if check_kind == Some("play_external_web_deletion") && web_url.is_none() {
        return make_verdict(
            "unverified_source",
            vec!["Google Play external web deletion check requires a web URL".to_string()],
            false,
        );
    }
    make_verdict(
        "observed_valid",
        vec![
            "Human manual verification recorded for target build (not store approval)".to_string(),
        ],
        false,
    )
}

fn verdict_for_store_decision(store_decision: Option<&Value>) -> Value {
    let Some(decision) = store_decision else {
        return make_verdict(
            "user_reported_unverified",
            vec!["Missing store decision payload".to_string()],
            false,
        );
    };
    let has_ref = decision
        .get("officialNoticeRef")
        .and_then(Value::as_str)
        .is_some();
    let has_date = decision.get("noticeDate").and_then(Value::as_str).is_some();
    let attribution = decision
        .get("attribution")
        .and_then(Value::as_str)
        .unwrap_or("user_reported_unverified");
    if !has_ref || !has_date || attribution == "user_reported_unverified" {
        return make_verdict(
            "user_reported_unverified",
            vec![
                "Store decision without official notice reference and date is marked user-reported (unverified)"
                    .to_string(),
            ],
            false,
        );
    }
    let store = decision
        .get("store")
        .and_then(Value::as_str)
        .unwrap_or("store");
    let outcome = decision
        .get("decision")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    make_verdict(
        "observed_valid",
        vec![format!(
            "External {store} notice recorded by human ({outcome})"
        )],
        false,
    )
}

struct QaEvidenceVerdictInput<'a> {
    layer: &'a str,
    build: &'a Value,
    device: Option<&'a Value>,
    triage: Option<&'a Value>,
    transitions: &'a [Value],
    static_preflight: Option<&'a Value>,
    manual_verification: Option<&'a Value>,
    store_decision: Option<&'a Value>,
}

fn compute_qa_evidence_verdict(
    input: &QaEvidenceVerdictInput<'_>,
    query: Option<&QaEvidenceListQueryParams>,
) -> Value {
    match input.layer {
        "release_build" => verdict_for_release_build(input.build),
        "android_qa_observation" => {
            verdict_for_android_qa(input.build, input.device, input.triage, input.transitions)
        }
        "static_preflight" => verdict_for_static_preflight(input.build, input.static_preflight),
        "manual_verification" => verdict_for_manual_verification(input.manual_verification, query),
        "store_decision" => verdict_for_store_decision(input.store_decision),
        _ => make_verdict(
            "unverified_source",
            vec!["Unsupported QA evidence layer".to_string()],
            false,
        ),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        JS_MAX_SAFE_INTEGER, QA_EVIDENCE_SCHEMA_VERSION, QaEvidenceListQueryParams,
        build_qa_evidence_list_response, is_canonical_evidence_id, is_legacy_evidence_alias,
        is_safe_relative_evidence_path, legacy_evidence_alias, normalize_iso_utc,
        normalize_qa_evidence_record, parse_qa_evidence_list_raw_query,
        prepare_qa_evidence_submission,
    };

    #[test]
    fn query_parser_accepts_valid_filters_and_rejects_empty_duplicate_or_unknown() {
        let sha40 = "a".repeat(40);
        let sha40_alt = "b".repeat(40);
        let qs = format!(
            "projectId=proj-1&runId=run_1:a&layer=static_preflight&currentBuildSha={sha40}&currentDeclarationVersion=v2.1"
        );
        let parsed = parse_qa_evidence_list_raw_query(Some(&qs)).expect("valid query");
        assert_eq!(parsed.project_id.as_deref(), Some("proj-1"));
        assert_eq!(parsed.run_id.as_deref(), Some("run_1:a"));
        assert_eq!(parsed.layer.as_deref(), Some("static_preflight"));

        assert!(parse_qa_evidence_list_raw_query(Some("runId=")).is_err());
        assert!(parse_qa_evidence_list_raw_query(Some("layer=")).is_err());
        assert!(parse_qa_evidence_list_raw_query(Some("unknown=")).is_err());
        assert!(parse_qa_evidence_list_raw_query(Some("layer=bad&layer=release_build")).is_err());
        assert!(
            parse_qa_evidence_list_raw_query(Some("layer=release_build&layer=static_preflight"))
                .is_err()
        );
        assert!(parse_qa_evidence_list_raw_query(Some("projectId=p1&projectId=p2")).is_err());
        assert!(parse_qa_evidence_list_raw_query(Some("runId=r1&runId=r2")).is_err());
        assert!(
            parse_qa_evidence_list_raw_query(Some(&format!(
                "currentBuildSha={sha40}&currentBuildSha={sha40_alt}"
            )))
            .is_err()
        );
        assert!(
            parse_qa_evidence_list_raw_query(Some(
                "currentDeclarationVersion=v1&currentDeclarationVersion=v2"
            ))
            .is_err()
        );
        assert!(parse_qa_evidence_list_raw_query(Some("layer=bogus_layer")).is_err());
        assert!(parse_qa_evidence_list_raw_query(Some("projectId=../escape")).is_err());
        assert!(parse_qa_evidence_list_raw_query(Some("extra=1")).is_err());
    }

    #[test]
    fn relative_path_checker_matches_ts_contract_rules() {
        assert!(is_safe_relative_evidence_path("shots/ok.png"));
        assert!(is_safe_relative_evidence_path(&format!(
            "{}/a.png",
            "a".repeat(250)
        )));
        assert!(!is_safe_relative_evidence_path(&format!(
            "{}/a.png",
            "a".repeat(251)
        )));
        assert!(!is_safe_relative_evidence_path(
            ".agent-flow/runs/r1/note.txt"
        ));
        assert!(!is_safe_relative_evidence_path(".GIT/config.json"));
        assert!(!is_safe_relative_evidence_path("shots/CON.png"));
        assert!(!is_safe_relative_evidence_path("shots/lpt\u{00b9}.png"));
        assert!(!is_safe_relative_evidence_path("shots/PROGRA~1.png"));
        assert!(!is_safe_relative_evidence_path("C:shots/ok.png"));
        assert!(!is_safe_relative_evidence_path("shots/a:b.png"));
        assert!(!is_safe_relative_evidence_path(" shots/ok.png"));
        assert!(!is_safe_relative_evidence_path("shots./ok.png"));
    }

    #[test]
    fn submission_prep_validates_ids_defaults_handoff_and_strips_raw_serial() {
        let mut body = json!({
            "projectId": "proj-1",
            "layer": "android_qa_observation",
            "rawDeviceSerial": "SERIAL-SECRET-123",
            "device": { "deviceAlias": "pixel-1" }
        });
        prepare_qa_evidence_submission(&mut body).expect("valid submission");
        assert_eq!(body["externalManualHandoff"], true);
        assert!(body.get("rawDeviceSerial").is_none());
        assert_eq!(
            body["device"]["deviceSerialHash"].as_str().map(str::len),
            Some(64)
        );

        let mut bad_id = json!({ "evidenceId": "ev@1" });
        assert!(prepare_qa_evidence_submission(&mut bad_id).is_err());

        let mut dotdot_id = json!({ "evidenceId": "ev..1" });
        assert!(prepare_qa_evidence_submission(&mut dotdot_id).is_err());

        let reserved_alias = legacy_evidence_alias("ev@1");
        let mut alias_id = json!({ "evidenceId": reserved_alias });
        assert!(prepare_qa_evidence_submission(&mut alias_id).is_err());
    }

    #[test]
    fn list_response_emits_strict_schema_counts_and_omits_items() {
        let resp = build_qa_evidence_list_response(&[], &QaEvidenceListQueryParams::default());
        assert_eq!(resp["schema"], QA_EVIDENCE_SCHEMA_VERSION);
        assert!(resp.get("items").is_none());
        let generated_at = resp["generatedAt"].as_str().expect("generatedAt");
        assert!(generated_at.ends_with('Z'));
        assert_eq!(resp["records"].as_array().map(Vec::len), Some(0));
        assert_eq!(resp["countsByLayer"]["release_build"], 0);
        assert_eq!(resp["countsByLayer"]["android_qa_observation"], 0);
        assert_eq!(resp["countsByLayer"]["static_preflight"], 0);
        assert_eq!(resp["countsByLayer"]["manual_verification"], 0);
        assert_eq!(resp["countsByLayer"]["store_decision"], 0);
    }

    #[test]
    fn normalizer_strips_extra_keys_preserves_rel_path_and_forces_non_approval_flags_false() {
        let sha64 = "b".repeat(64);
        let raw = json!({
            "id": "qa-legacy-1",
            "evidenceId": "qa-legacy-1",
            "projectId": "proj-1",
            "layer": "android_qa_observation",
            "hostCli": "af-desk-server",
            "externalManualHandoff": false,
            "submittedBy": "desktop_owner:local-human",
            "submittedAt": "2026-12-22T02:00:00.123456+00:00",
            "build": {
                "platform": "android",
                "packageName": "com.example.app",
                "versionCode": JS_MAX_SAFE_INTEGER + 1
            },
            "artifacts": [
                {
                    "artifactId": "shot-1",
                    "kind": "screenshot",
                    "relPath": "shots/ok.png",
                    "mimeType": "image/png",
                    "sha256": sha64,
                    "sizeBytes": 128
                },
                {
                    "artifactId": "svg-1",
                    "kind": "screenshot",
                    "relativePath": "shots/xss.svg",
                    "mimeType": "image/svg+xml",
                    "sha256": sha64
                }
            ],
            "verdict": {
                "status": "recorded",
                "isStoreApproval": true,
                "isAfRunDone": true,
                "isM6ObserveGate": true
            }
        });

        let rec = normalize_qa_evidence_record(&raw, None);
        assert!(rec.get("id").is_none());
        assert_eq!(rec["schema"], QA_EVIDENCE_SCHEMA_VERSION);
        assert_eq!(rec["hostCli"], "manual_external");
        assert_eq!(rec["submittedAt"], "2026-12-22T02:00:00.123Z");
        assert!(rec["build"]["versionCode"].is_null());
        assert_eq!(rec["verdict"]["status"], "build_unverified");
        assert_eq!(rec["verdict"]["isStoreApproval"], false);
        assert_eq!(rec["verdict"]["isAfRunDone"], false);
        assert_eq!(rec["verdict"]["isM6ObserveGate"], false);
        assert_eq!(rec["artifacts"].as_array().map(Vec::len), Some(1));
        assert_eq!(rec["artifacts"][0]["kind"], "moru_screenshot_jpeg");
        assert_eq!(rec["artifacts"][0]["relativePath"], "shots/ok.png");
        assert_eq!(rec["artifacts"][0]["sizeBytes"], 128);
    }

    #[test]
    fn normalizer_enforces_iso_bounds_url_schemes_preflight_exit_code_and_store_attribution() {
        assert!(normalize_iso_utc("2016-12-31T23:59:60.000Z").is_none());
        assert!(normalize_iso_utc("0050-01-01T00:00:00.000Z").is_none());
        assert_eq!(
            normalize_iso_utc("2026-12-22T02:00:00Z").as_deref(),
            Some("2026-12-22T02:00:00.000Z")
        );

        let raw = json!({
            "evidenceId": "qa-sec-1",
            "projectId": "proj-1",
            "layer": "manual_verification",
            "staticPreflight": {
                "toolName": "guard",
                "toolVersion": "1.0",
                "appDirId": "android"
            },
            "manualVerification": {
                "checkKind": "play_external_web_deletion",
                "checkedAt": "2026-12-22T02:00:00.000Z",
                "targetBuildSha": null,
                "declarationVersion": null,
                "webUrl": "javascript:alert(1)",
                "verifiedByHuman": true,
                "summary": "Checked link"
            },
            "storeDecision": {
                "store": "google_play",
                "track": "production",
                "decision": "approved",
                "officialNoticeRef": null,
                "noticeDate": null,
                "attribution": "official_notice_verified"
            },
            "verdict": {
                "status": "observed_valid",
                "reasons": [],
                "blockingAndIncompleteCoexist": false
            }
        });
        let query = QaEvidenceListQueryParams {
            current_build_sha: Some("2".repeat(40)),
            ..QaEvidenceListQueryParams::default()
        };
        let rec = normalize_qa_evidence_record(&raw, Some(&query));
        assert!(rec["staticPreflight"].is_null());
        assert!(rec["manualVerification"]["webUrl"].is_null());
        assert_eq!(
            rec["storeDecision"]["attribution"],
            "user_reported_unverified"
        );
        assert_eq!(rec["verdict"]["status"], "superseded_previous_build");
    }

    #[test]
    fn invalid_legacy_evidence_ids_do_not_collapse_to_same_constant() {
        let r1 = normalize_qa_evidence_record(&json!({ "evidenceId": "ev@1" }), None);
        let r2 = normalize_qa_evidence_record(&json!({ "evidenceId": "ev@2" }), None);
        let id1 = r1["evidenceId"].as_str().expect("alias 1");
        let id2 = r2["evidenceId"].as_str().expect("alias 2");
        assert_ne!(id1, id2);
        assert!(is_legacy_evidence_alias(id1));
        assert!(is_legacy_evidence_alias(id2));
        assert!(!is_canonical_evidence_id(id1));
        assert!(!is_canonical_evidence_id("ev..1"));

        let colliding_row = normalize_qa_evidence_record(&json!({ "evidenceId": id1 }), None);
        let colliding_id = colliding_row["evidenceId"].as_str().expect("double alias");
        assert_ne!(colliding_id, id1);
        assert!(is_legacy_evidence_alias(colliding_id));
    }

    #[test]
    fn static_preflight_drops_summary_and_artifacts_drop_missing_size_without_fabricating_zero() {
        let base_preflight = json!({
            "toolName": "guard",
            "toolVersion": "1.0",
            "appDirId": "android",
            "exitCode": 0,
            "blockingCount": 0,
            "highSeverityRemaining": 0,
            "uncheckedCount": 0,
            "exceptionCount": 0
        });
        let valid_rec = normalize_qa_evidence_record(
            &json!({ "evidenceId": "qa-pf-ok", "staticPreflight": base_preflight }),
            None,
        );
        assert_eq!(valid_rec["staticPreflight"]["blockingCount"], 0);

        for field in [
            "blockingCount",
            "highSeverityRemaining",
            "uncheckedCount",
            "exceptionCount",
        ] {
            let mut overflow = base_preflight.clone();
            overflow[field] = json!(JS_MAX_SAFE_INTEGER + 1);
            let rec = normalize_qa_evidence_record(
                &json!({ "evidenceId": "qa-pf-overflow", "staticPreflight": overflow }),
                None,
            );
            assert!(rec["staticPreflight"].is_null(), "overflow {field}");

            let mut missing = base_preflight.clone();
            missing.as_object_mut().expect("obj").remove(field);
            let rec = normalize_qa_evidence_record(
                &json!({ "evidenceId": "qa-pf-missing", "staticPreflight": missing }),
                None,
            );
            assert!(rec["staticPreflight"].is_null(), "missing {field}");

            let mut negative = base_preflight.clone();
            negative[field] = json!(-1);
            let rec = normalize_qa_evidence_record(
                &json!({ "evidenceId": "qa-pf-neg", "staticPreflight": negative }),
                None,
            );
            assert!(rec["staticPreflight"].is_null(), "negative {field}");
        }

        let sha64 = "c".repeat(64);
        let rec = normalize_qa_evidence_record(
            &json!({
                "evidenceId": "qa-art-nosize",
                "artifacts": [{
                    "artifactId": "shot-nosize",
                    "kind": "screenshot",
                    "relativePath": "shots/ok.png",
                    "mimeType": "image/png",
                    "sha256": sha64
                }]
            }),
            None,
        );
        assert_eq!(rec["artifacts"].as_array().map(Vec::len), Some(0));
    }

    #[test]
    fn submission_prep_strips_client_supplied_verdict() {
        let mut body = json!({
            "projectId": "proj-1",
            "layer": "static_preflight",
            "verdict": {
                "status": "observed_valid",
                "reasons": ["forged"],
                "blockingAndIncompleteCoexist": false,
                "isStoreApproval": true,
                "isAfRunDone": true,
                "isM6ObserveGate": true
            }
        });
        prepare_qa_evidence_submission(&mut body).expect("valid submission");
        assert!(body.get("verdict").is_none());
    }

    #[test]
    fn static_preflight_verdict_covers_coexist_incomplete_blocking_clean_missing_commit_and_forged()
    {
        let sha40 = "a".repeat(40);
        let base_build = json!({
            "platform": "android",
            "packageName": "com.example.app",
            "sourceCommitSha": sha40,
            "artifactSha256": null,
            "versionCode": 12,
            "versionName": "1.0.12",
            "buildVariant": "release",
            "producer": "ci"
        });
        let clean_pf = json!({
            "toolName": "compliance-guard",
            "toolVersion": "1.0",
            "invocationMode": "standalone_guard",
            "appDirId": "android",
            "expectedPlatform": "android",
            "actualPlatform": "android",
            "exitCode": 0,
            "blockingCount": 0,
            "highSeverityRemaining": 0,
            "uncheckedCount": 0,
            "exceptionCount": 0,
            "coverageComplete": true
        });

        let mut coexist_pf = clean_pf.clone();
        coexist_pf["blockingCount"] = json!(1);
        coexist_pf["uncheckedCount"] = json!(2);
        coexist_pf["coverageComplete"] = json!(false);
        coexist_pf["exitCode"] = json!(2);
        let coexist_rec = normalize_qa_evidence_record(
            &json!({
                "evidenceId": "qa-pf-coexist",
                "layer": "static_preflight",
                "build": base_build,
                "staticPreflight": coexist_pf
            }),
            None,
        );
        assert_eq!(coexist_rec["verdict"]["status"], "blocked_or_incomplete");
        assert_eq!(coexist_rec["verdict"]["blockingAndIncompleteCoexist"], true);

        let mut incomplete_pf = clean_pf.clone();
        incomplete_pf["uncheckedCount"] = json!(2);
        incomplete_pf["coverageComplete"] = json!(false);
        incomplete_pf["exitCode"] = json!(1);
        let incomplete_rec = normalize_qa_evidence_record(
            &json!({
                "evidenceId": "qa-pf-incomplete",
                "layer": "static_preflight",
                "build": base_build,
                "staticPreflight": incomplete_pf
            }),
            None,
        );
        assert_eq!(incomplete_rec["verdict"]["status"], "blocked_or_incomplete");
        assert_eq!(
            incomplete_rec["verdict"]["blockingAndIncompleteCoexist"],
            false
        );

        let mut blocking_pf = clean_pf.clone();
        blocking_pf["blockingCount"] = json!(1);
        blocking_pf["exitCode"] = json!(2);
        let blocking_rec = normalize_qa_evidence_record(
            &json!({
                "evidenceId": "qa-pf-blocking",
                "layer": "static_preflight",
                "build": base_build,
                "staticPreflight": blocking_pf
            }),
            None,
        );
        assert_eq!(blocking_rec["verdict"]["status"], "blocked_or_incomplete");
        assert_eq!(
            blocking_rec["verdict"]["blockingAndIncompleteCoexist"],
            false
        );

        let clean_rec = normalize_qa_evidence_record(
            &json!({
                "evidenceId": "qa-pf-clean",
                "layer": "static_preflight",
                "build": base_build,
                "staticPreflight": clean_pf
            }),
            None,
        );
        assert_eq!(clean_rec["verdict"]["status"], "observed_valid");
        assert_eq!(clean_rec["verdict"]["blockingAndIncompleteCoexist"], false);
        assert_eq!(clean_rec["verdict"]["isStoreApproval"], false);
        assert_eq!(clean_rec["verdict"]["isAfRunDone"], false);
        assert_eq!(clean_rec["verdict"]["isM6ObserveGate"], false);

        let mut no_commit_build = base_build.clone();
        no_commit_build["sourceCommitSha"] = json!(null);
        let no_commit_rec = normalize_qa_evidence_record(
            &json!({
                "evidenceId": "qa-pf-nocommit",
                "layer": "static_preflight",
                "build": no_commit_build,
                "staticPreflight": clean_pf
            }),
            None,
        );
        assert_eq!(no_commit_rec["verdict"]["status"], "build_unverified");

        let forged_rec = normalize_qa_evidence_record(
            &json!({
                "evidenceId": "qa-pf-forged",
                "layer": "static_preflight",
                "build": base_build,
                "staticPreflight": coexist_pf,
                "verdict": {
                    "status": "observed_valid",
                    "reasons": ["forged pass"],
                    "blockingAndIncompleteCoexist": false,
                    "isStoreApproval": true,
                    "isAfRunDone": true,
                    "isM6ObserveGate": true
                }
            }),
            None,
        );
        assert_eq!(forged_rec["verdict"]["status"], "blocked_or_incomplete");
        assert_eq!(forged_rec["verdict"]["blockingAndIncompleteCoexist"], true);
        assert_eq!(forged_rec["verdict"]["isStoreApproval"], false);
        assert_eq!(forged_rec["verdict"]["isAfRunDone"], false);
        assert_eq!(forged_rec["verdict"]["isM6ObserveGate"], false);
        assert!(
            !forged_rec["verdict"]["reasons"]
                .as_array()
                .expect("reasons")
                .iter()
                .any(|r| r.as_str() == Some("forged pass"))
        );

        let mut hook_pf = clean_pf.clone();
        hook_pf["invocationMode"] = json!("hook");
        let hook_rec = normalize_qa_evidence_record(
            &json!({
                "evidenceId": "qa-pf-hook",
                "layer": "static_preflight",
                "build": base_build,
                "staticPreflight": hook_pf
            }),
            None,
        );
        assert_eq!(hook_rec["verdict"]["status"], "unverified_source");

        let mut web_only_pf = clean_pf;
        web_only_pf["expectedPlatform"] = json!("both");
        web_only_pf["actualPlatform"] = json!("web_only");
        let web_only_rec = normalize_qa_evidence_record(
            &json!({
                "evidenceId": "qa-pf-webonly",
                "layer": "static_preflight",
                "build": base_build,
                "staticPreflight": web_only_pf
            }),
            None,
        );
        assert_eq!(web_only_rec["verdict"]["status"], "blocked_or_incomplete");
    }

    #[test]
    fn manual_and_other_layers_compute_conservative_verdicts_without_trusting_raw_verdict() {
        let sha40 = "a".repeat(40);
        let other_sha40 = "b".repeat(40);
        let sha64 = "c".repeat(64);

        let manual = json!({
            "evidenceId": "qa-man-1",
            "layer": "manual_verification",
            "manualVerification": {
                "checkKind": "in_app_account_deletion",
                "checkedAt": "2026-12-22T02:00:00.000Z",
                "targetBuildSha": sha40,
                "targetBuildArtifactSha256": sha64,
                "declarationVersion": "v1",
                "deviceAlias": "pixel-1",
                "webUrl": null,
                "verifiedByHuman": true,
                "summary": "Verified deletion"
            }
        });
        let current_ok = normalize_qa_evidence_record(
            &manual,
            Some(&QaEvidenceListQueryParams {
                current_build_sha: Some(sha40),
                current_declaration_version: Some("v1".to_string()),
                ..QaEvidenceListQueryParams::default()
            }),
        );
        assert_eq!(current_ok["verdict"]["status"], "observed_valid");

        let superseded = normalize_qa_evidence_record(
            &manual,
            Some(&QaEvidenceListQueryParams {
                current_build_sha: Some(other_sha40),
                ..QaEvidenceListQueryParams::default()
            }),
        );
        assert_eq!(superseded["verdict"]["status"], "superseded_previous_build");

        let unverified_release = normalize_qa_evidence_record(
            &json!({
                "evidenceId": "qa-rel-1",
                "layer": "release_build",
                "build": {
                    "platform": "android",
                    "packageName": "com.example.app",
                    "buildVariant": "debug"
                },
                "verdict": { "status": "observed_valid" }
            }),
            None,
        );
        assert_eq!(unverified_release["verdict"]["status"], "build_unverified");

        let missing_device_android = normalize_qa_evidence_record(
            &json!({
                "evidenceId": "qa-and-nodev",
                "layer": "android_qa_observation",
                "build": {
                    "platform": "android",
                    "packageName": "com.example.app",
                    "sourceCommitSha": "a".repeat(40)
                },
                "verdict": { "status": "observed_valid" }
            }),
            None,
        );
        assert_eq!(
            missing_device_android["verdict"]["status"],
            "device_policy_rejected"
        );
    }
}
