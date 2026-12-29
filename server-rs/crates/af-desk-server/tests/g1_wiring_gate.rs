#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_adr_lint::wiring_inventory::{
    ClientGuardInventory, ClientHttpCall, analyze_sources_guard_inventory,
    collect_repo_calls_and_guard_inventory,
};
use af_desk_server::capability::{match_route, rows};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_protocol::capabilities::{
    CAPABILITIES_SCHEMA, CAPABILITY_UNAVAILABLE_CODE, Capabilities, CapabilityId, CapabilityState,
    CapabilityUnavailableErrorBody, CapabilityUnavailableReason,
};
use af_protocol::host_mode::HostStatusResponse;
use futures_util::stream::{self, StreamExt};
use http_body_util::BodyExt;
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "g1-wiring-gate-token-0123456789abcdef";
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const SETUP_STATUS_HEADER_TIMEOUT: Duration = Duration::from_secs(15);
const PENDING_PATH: &str = "tools/g1-wiring-pending.txt";
const GPUI_ORCHESTRATION_PROTOCOL_PATH: &str =
    "experiments/desk-gpui/crates/desk-protocol/src/orchestration.rs";
const WEB_ORCHESTRATION_API_PATH: &str = "app/apps/web/src/lib/api/http-orchestration.ts";
const ANDROID_API_SERVICE_PATH: &str = "mobile/android/core/network/src/main/kotlin/com/agentflow/mobile/core/network/api/AgentFlowApiService.kt";
const ANDROID_DTOS_PATH: &str =
    "mobile/android/core/network/src/main/kotlin/com/agentflow/mobile/core/network/dto/ApiDtos.kt";
const ANDROID_ORCHESTRATION_REPO_PATH: &str = "mobile/android/data/src/main/kotlin/com/agentflow/mobile/data/repository/ReadOnlyRepositoriesImpl.kt";
const IOS_DTOS_PATH: &str =
    "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowData/SurfaceDtos.swift";
const IOS_ORCHESTRATION_REPO_PATH: &str =
    "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowData/RepositoriesImpl.swift";
static SEQ: AtomicU64 = AtomicU64::new(1);

const FAKE_PROVIDER_SH: &str = r#"#!/bin/sh
printf '%s\n' '{"type":"system","subtype":"init","session_id":"g1-fake-1"}'
printf '%s\n' '{"type":"assistant","message":{"id":"g1-m1","content":[{"type":"text","text":"g1 ok"}]}}'
printf '%s\n' '{"type":"result","subtype":"success","session_id":"g1-fake-1","result":"g1 ok"}'
"#;

const FAKE_AF_SH: &str = r#"#!/bin/sh
case "$1" in
  state-root) printf '{"resolved":"%s"}\n' "$(dirname "$0")/af-state" ;;
  host) printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d' ;;
  *) printf '%s\n' '{"ok":true}' ;;
esac
"#;

const FAKE_TAILSCALE_SH: &str = r#"#!/bin/sh
printf '%s\n' '{"BackendState":"Stopped"}'
"#;

fn write_stub(path: &Path, body: &str) {
    fs::write(path, body).expect("write stub");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod stub");
}

struct TempRootGuard(PathBuf);

impl Drop for TempRootGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct GateHarness {
    server: RunningServer,
    guard: TempRootGuard,
}

impl GateHarness {
    async fn start() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "af-g1-wiring-{}-{}-{nanos}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let lock_home = root.join("home");
        let data_dir = root.join("data");
        let discovery_home = root.join("discovery-home");
        let discovery_bin = root.join("discovery-bin");
        fs::create_dir_all(&lock_home).expect("lock home");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(&discovery_home).expect("discovery home");
        fs::create_dir_all(&discovery_bin).expect("discovery bin");
        let fake_af = root.join("af");
        write_stub(&fake_af, FAKE_AF_SH);
        fs::create_dir_all(root.join("af-state")).expect("af state root");
        fs::write(
            data_dir.join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": fake_af.display().to_string() } }).to_string(),
        )
        .expect("write tools.lock.json");
        let fake_tailscale = root.join("tailscale");
        write_stub(&fake_tailscale, FAKE_TAILSCALE_SH);

        let config = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir),
            web_dir: None,
            migrations_dir: Some(
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle"),
            ),
            version: "0.0.0-g1-gate".to_string(),
            instance_id: "g1-wiring-inst".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let server = spawn_server_with_isolated_discovery(
            config,
            discovery_home.clone(),
            discovery_bin.clone(),
            true,
        )
        .await
        .expect("spawn server");
        server.set_test_setup_probe_env(
            Some(
                af_desk_server::setup_status::SetupProbeEnv::for_isolated_path(
                    discovery_bin,
                    discovery_home,
                    PROBE_TIMEOUT,
                ),
            ),
            None,
        );
        server.set_test_tailscale_bin(Some(fake_tailscale));
        server.computer_use().set_dry_run_os_commands(true);
        server
            .computer_use()
            .set_test_helper(Some(root.join("missing-computer-use-helper")));
        Self {
            server,
            guard: TempRootGuard(root),
        }
    }

    fn port(&self) -> u16 {
        self.server.port()
    }

    fn root(&self) -> &Path {
        &self.guard.0
    }

    fn enable_offline_fake_provider(&self) {
        let script_path = self.guard.0.join("fake-provider.sh");
        write_stub(&script_path, FAKE_PROVIDER_SH);
        self.server.set_test_provider_bin(Some(script_path));
    }

    async fn shutdown(self) {
        self.server.shutdown().await;
        drop(self.guard);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HomeProjectCandidateWire {
    project_id: String,
    #[serde(alias = "name")]
    project_name: String,
    target_epoch: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind")]
enum HomeProjectRequestResponseWire {
    #[serde(rename = "delivered", alias = "direct_routed")]
    DirectRouted {
        #[serde(default, rename = "bindingId")]
        binding_id: String,
        #[serde(default, rename = "homeMessageId")]
        home_message_id: String,
        #[serde(rename = "projectId")]
        project_id: String,
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(default)]
        wake: Option<Value>,
        #[serde(default)]
        turn: Option<Value>,
    },
    #[serde(rename = "ambiguous_project_target")]
    AmbiguousProjectTarget {
        #[serde(rename = "bindingId")]
        binding_id: String,
        #[serde(default, rename = "homeMessageId")]
        home_message_id: String,
        #[serde(default)]
        reason: String,
        #[serde(default)]
        candidates: Vec<HomeProjectCandidateWire>,
        #[serde(default)]
        wakes: u32,
        #[serde(default)]
        a2ui: Option<Value>,
    },
}

fn non_empty_trimmed_str<'a>(
    obj: &'a serde_json::Map<String, Value>,
    key: &str,
) -> Option<&'a str> {
    obj.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn decode_home_project_request_response(
    raw: &Value,
) -> Result<HomeProjectRequestResponseWire, String> {
    let obj = raw
        .as_object()
        .ok_or_else(|| "response payload must be a JSON object".to_string())?;
    let kind = non_empty_trimmed_str(obj, "kind")
        .ok_or_else(|| "response payload requires non-empty kind".to_string())?;
    match kind {
        "ambiguous_project_target" => {
            if non_empty_trimmed_str(obj, "bindingId").is_none() {
                return Err("ambiguous response requires non-empty bindingId".to_string());
            }
            let candidates = obj
                .get("candidates")
                .and_then(Value::as_array)
                .ok_or_else(|| "ambiguous response requires candidates array".to_string())?;
            for candidate in candidates {
                let c_obj = candidate
                    .as_object()
                    .ok_or_else(|| "candidate must be an object".to_string())?;
                if non_empty_trimmed_str(c_obj, "projectId").is_none()
                    || (non_empty_trimmed_str(c_obj, "projectName").is_none()
                        && non_empty_trimmed_str(c_obj, "name").is_none())
                    || non_empty_trimmed_str(c_obj, "targetEpoch").is_none()
                {
                    return Err(
                        "candidate requires non-empty projectId, name/projectName, and targetEpoch"
                            .to_string(),
                    );
                }
            }
        }
        "delivered" | "direct_routed" => {
            if non_empty_trimmed_str(obj, "projectId").is_none()
                || non_empty_trimmed_str(obj, "sessionId").is_none()
            {
                return Err(
                    "delivered response requires non-empty projectId and sessionId".to_string(),
                );
            }
        }
        other => {
            return Err(format!(
                "unexpected home project request response kind: {other}"
            ));
        }
    }
    serde_json::from_value::<HomeProjectRequestResponseWire>(raw.clone())
        .map_err(|err| format!("G1 HomeProjectRequestResponseWire mirror decode failed: {err}"))
}

fn strip_rust_cfg_test_section(src: &str) -> &str {
    match src.find("#[cfg(test)]") {
        Some(idx) => &src[..idx],
        None => src,
    }
}

fn find_rust_decl_at_line_start(src: &str, decl_marker: &str) -> Option<usize> {
    let mut offset = 0usize;
    for segment in src.split_inclusive('\n') {
        let trimmed = segment.trim_start();
        if let Some(after) = trimmed.strip_prefix(decl_marker)
            && after
                .as_bytes()
                .first()
                .is_none_or(|b| b.is_ascii_whitespace() || *b == b'{')
        {
            let lead = segment.len() - trimmed.len();
            return Some(offset + lead);
        }
        offset += segment.len();
    }
    None
}

fn find_matching_brace(src: &str, open_brace: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut depth = 0usize;
    let mut i = open_brace;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                quote = None;
            }
        } else if matches!(b, b'"' | b'\'' | b'`') {
            quote = Some(b);
        } else if b == b'{' {
            depth += 1;
        } else if b == b'}' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn extract_rust_decl_attrs_and_body(
    src: &str,
    decl_marker: &str,
) -> Result<(String, String), String> {
    let decl_idx = find_rust_decl_at_line_start(src, decl_marker)
        .ok_or_else(|| format!("missing Rust declaration `{decl_marker}`"))?;
    let line_start = src[..decl_idx].rfind('\n').map_or(0, |p| p + 1);
    let mut attr_lines = Vec::new();
    for line in src[..line_start].lines().rev() {
        let trimmed = line.trim();
        if trimmed.starts_with("#[") {
            attr_lines.push(trimmed);
        } else if trimmed.starts_with("///") || trimmed.is_empty() {
            continue;
        } else {
            break;
        }
    }
    attr_lines.reverse();
    let open_rel = src[decl_idx..]
        .find('{')
        .ok_or_else(|| format!("missing opening brace for `{decl_marker}`"))?;
    let open_idx = decl_idx + open_rel;
    let close_idx = find_matching_brace(src, open_idx)
        .ok_or_else(|| format!("unclosed brace block for `{decl_marker}`"))?;
    Ok((
        attr_lines.join("\n"),
        src[open_idx + 1..close_idx].to_string(),
    ))
}

fn extract_quoted_attr_values(attrs: &str, key: &str) -> Vec<String> {
    let bytes = attrs.as_bytes();
    let kbytes = key.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + kbytes.len() <= bytes.len() {
        let boundary_ok = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
        if boundary_ok && bytes[i..].starts_with(kbytes) {
            let mut cur = i + kbytes.len();
            while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                cur += 1;
            }
            if bytes.get(cur) == Some(&b'=') {
                cur += 1;
                while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                    cur += 1;
                }
                if bytes.get(cur) == Some(&b'"') {
                    cur += 1;
                    let start = cur;
                    while cur < bytes.len() && bytes[cur] != b'"' {
                        cur += 1;
                    }
                    if cur < bytes.len() {
                        out.push(attrs[start..cur].to_string());
                        i = cur + 1;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    out
}

fn snake_to_camel(ident: &str) -> String {
    let mut out = String::with_capacity(ident.len());
    for (idx, part) in ident.split('_').enumerate() {
        if idx == 0 {
            out.push_str(part);
        } else if let Some(first) = part.chars().next() {
            out.push(first.to_ascii_uppercase());
            out.push_str(&part[first.len_utf8()..]);
        }
    }
    out
}

fn reject_unsupported_serde_field_attrs(attrs: &str, field_ident: &str) -> Result<(), String> {
    let mut rest = attrs;
    while let Some(pos) = rest.find("#[serde(") {
        let inner_start = pos + "#[serde(".len();
        let after = &rest[inner_start..];
        let Some(end) = after.find(")]") else {
            return Err(format!(
                "unclosed #[serde(...)] attribute on field `{field_ident}`"
            ));
        };
        let content = &after[..end];
        let bytes = content.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'"' {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i += 1;
                continue;
            }
            if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let token = &content[start..i];
                if matches!(token, "skip" | "skip_deserializing" | "flatten") {
                    return Err(format!(
                        "unsupported #[serde({token})] attribute on wire field `{field_ident}`"
                    ));
                }
                continue;
            }
            i += 1;
        }
        rest = &after[end + 2..];
    }
    Ok(())
}

fn extract_rust_field_wire_keys(
    fields_block: &str,
    camel_case: bool,
) -> Result<BTreeSet<String>, String> {
    let mut keys = BTreeSet::new();
    let mut pending_attrs = String::new();
    for raw_line in fields_block.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if line.starts_with("#[") {
            pending_attrs.push_str(line);
            pending_attrs.push('\n');
            continue;
        }
        if let Some((lhs, _)) = line.split_once(':') {
            let ident = lhs
                .split_whitespace()
                .last()
                .ok_or_else(|| format!("unable to parse Rust field name in `{line}`"))?;
            reject_unsupported_serde_field_attrs(&pending_attrs, ident)?;
            let renames = extract_quoted_attr_values(&pending_attrs, "rename");
            let primary = if let Some(renamed) = renames.first() {
                renamed.clone()
            } else if camel_case {
                snake_to_camel(ident)
            } else {
                ident.to_string()
            };
            keys.insert(primary);
            for alias in extract_quoted_attr_values(&pending_attrs, "alias") {
                keys.insert(alias);
            }
            pending_attrs.clear();
        }
    }
    Ok(keys)
}

#[derive(Debug, PartialEq, Eq)]
struct RustEnumVariantWire {
    tags: BTreeSet<String>,
    field_keys: BTreeSet<String>,
}

fn extract_rust_enum_variants(
    enum_body: &str,
) -> Result<BTreeMap<String, RustEnumVariantWire>, String> {
    let bytes = enum_body.as_bytes();
    let mut variants = BTreeMap::new();
    let mut pending_attrs = String::new();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i..].starts_with(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i..].starts_with(b"#[") {
            let attr_start = i;
            let mut bracket_depth = 0usize;
            while i < bytes.len() {
                if bytes[i] == b'[' {
                    bracket_depth += 1;
                } else if bytes[i] == b']' {
                    bracket_depth = bracket_depth.saturating_sub(1);
                    if bracket_depth == 0 {
                        i += 1;
                        break;
                    }
                }
                i += 1;
            }
            pending_attrs.push_str(&enum_body[attr_start..i]);
            pending_attrs.push('\n');
            continue;
        }
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let name_start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let variant_name = enum_body[name_start..i].to_string();
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if bytes.get(i) != Some(&b'{') {
                return Err(format!(
                    "unsupported non-struct enum variant `{variant_name}` in HomeProjectRequestResponse"
                ));
            }
            let close_brace = find_matching_brace(enum_body, i)
                .ok_or_else(|| format!("unclosed brace block for enum variant `{variant_name}`"))?;
            let variant_body = &enum_body[i + 1..close_brace];
            let mut tags: BTreeSet<String> = extract_quoted_attr_values(&pending_attrs, "rename")
                .into_iter()
                .chain(extract_quoted_attr_values(&pending_attrs, "alias"))
                .collect();
            if tags.is_empty() {
                tags.insert(variant_name.clone());
            }
            let field_keys = extract_rust_field_wire_keys(variant_body, false)?;
            if variants
                .insert(
                    variant_name.clone(),
                    RustEnumVariantWire { tags, field_keys },
                )
                .is_some()
            {
                return Err(format!("duplicate enum variant `{variant_name}`"));
            }
            pending_attrs.clear();
            i = close_brace + 1;
            continue;
        }
        return Err(format!(
            "unexpected token in enum body near `{}`",
            &enum_body[i..enum_body.len().min(i + 24)]
        ));
    }
    if variants.is_empty() {
        return Err("enum body contains zero variants".to_string());
    }
    Ok(variants)
}

#[derive(Debug, PartialEq, Eq)]
struct RustHomeProjectWireContract {
    candidate_keys: BTreeSet<String>,
    tag_field: String,
    variants: BTreeMap<String, RustEnumVariantWire>,
}

fn extract_rust_home_project_wire_contract(
    label: &str,
    src: &str,
    candidate_decl: &str,
    response_decl: &str,
) -> Result<RustHomeProjectWireContract, String> {
    let prod = strip_rust_cfg_test_section(src);
    let (cand_attrs, cand_body) = extract_rust_decl_attrs_and_body(prod, candidate_decl)?;
    let cand_camel = extract_quoted_attr_values(&cand_attrs, "rename_all")
        .iter()
        .any(|v| v == "camelCase");
    if !cand_camel {
        return Err(format!(
            "{label} `{candidate_decl}` missing #[serde(rename_all = \"camelCase\")]"
        ));
    }
    let candidate_keys = extract_rust_field_wire_keys(&cand_body, true)?;

    let (resp_attrs, resp_body) = extract_rust_decl_attrs_and_body(prod, response_decl)?;
    let tag_values = extract_quoted_attr_values(&resp_attrs, "tag");
    if tag_values.len() != 1 {
        return Err(format!(
            "{label} `{response_decl}` must define exactly one #[serde(tag = \"...\")], got {tag_values:?}"
        ));
    }
    let variants = extract_rust_enum_variants(&resp_body)?;
    Ok(RustHomeProjectWireContract {
        candidate_keys,
        tag_field: tag_values[0].clone(),
        variants,
    })
}

fn extract_ts_function_body(src: &str, signature_marker: &str) -> Result<String, String> {
    let start = src
        .find(signature_marker)
        .ok_or_else(|| format!("missing TypeScript function `{signature_marker}`"))?;
    let paren_open = src[start..]
        .find('(')
        .map(|rel| start + rel)
        .ok_or_else(|| format!("missing parameter list for `{signature_marker}`"))?;
    let bytes = src.as_bytes();
    let mut paren_depth = 0usize;
    let mut idx = paren_open;
    while idx < bytes.len() {
        if bytes[idx] == b'(' {
            paren_depth += 1;
        } else if bytes[idx] == b')' {
            paren_depth = paren_depth.saturating_sub(1);
            if paren_depth == 0 {
                idx += 1;
                break;
            }
        }
        idx += 1;
    }
    let open_brace = src[idx..]
        .find('{')
        .map(|rel| idx + rel)
        .ok_or_else(|| format!("missing body opening brace for `{signature_marker}`"))?;
    let close_brace = find_matching_brace(src, open_brace)
        .ok_or_else(|| format!("unclosed body brace for `{signature_marker}`"))?;
    Ok(src[open_brace + 1..close_brace].to_string())
}

fn extract_ts_raw_property_reads(fn_body: &str) -> BTreeSet<String> {
    let bytes = fn_body.as_bytes();
    let needle = b"raw.";
    let mut keys = BTreeSet::new();
    let mut i = 0usize;
    while i + needle.len() < bytes.len() {
        let boundary_ok = i == 0
            || !(bytes[i - 1].is_ascii_alphanumeric() || matches!(bytes[i - 1], b'_' | b'$'));
        if boundary_ok && bytes[i..].starts_with(needle) {
            let start = i + needle.len();
            let mut end = start;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            if end > start {
                keys.insert(fn_body[start..end].to_string());
                i = end;
                continue;
            }
        }
        i += 1;
    }
    keys
}

fn extract_ts_kind_literals(fn_body: &str) -> BTreeSet<String> {
    let bytes = fn_body.as_bytes();
    let needle = b"kind";
    let mut kinds = BTreeSet::new();
    let mut i = 0usize;
    while i + needle.len() < bytes.len() {
        let boundary_ok = i == 0
            || !(bytes[i - 1].is_ascii_alphanumeric() || matches!(bytes[i - 1], b'_' | b'$'));
        if boundary_ok && bytes[i..].starts_with(needle) {
            let mut cur = i + needle.len();
            while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                cur += 1;
            }
            if bytes[cur..].starts_with(b"===") {
                cur += 3;
                while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                    cur += 1;
                }
                if let Some(&q) = bytes.get(cur)
                    && matches!(q, b'"' | b'\'')
                {
                    cur += 1;
                    let start = cur;
                    while cur < bytes.len() && bytes[cur] != q {
                        cur += 1;
                    }
                    if cur < bytes.len() && cur > start {
                        kinds.insert(fn_body[start..cur].to_string());
                        i = cur + 1;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    kinds
}

fn verify_home_project_request_decoder_parity(
    mirror_src: &str,
    gpui_src: &str,
    web_src: &str,
) -> Result<(), String> {
    let mirror = extract_rust_home_project_wire_contract(
        "G1 mirror",
        mirror_src,
        "struct HomeProjectCandidateWire",
        "enum HomeProjectRequestResponseWire",
    )?;
    let gpui = extract_rust_home_project_wire_contract(
        "GPUI",
        gpui_src,
        "pub struct HomeProjectCandidate",
        "pub enum HomeProjectRequestResponse",
    )?;

    if mirror.candidate_keys != gpui.candidate_keys {
        return Err(format!(
            "HomeProjectCandidate wire keys drifted between G1 mirror ({:?}) and GPUI ({:?})",
            mirror.candidate_keys, gpui.candidate_keys
        ));
    }
    if mirror.tag_field != gpui.tag_field || mirror.tag_field != "kind" {
        return Err(format!(
            "HomeProjectRequestResponse serde tag drifted: mirror=`{}`, gpui=`{}`",
            mirror.tag_field, gpui.tag_field
        ));
    }
    if mirror.variants != gpui.variants {
        return Err(format!(
            "HomeProjectRequestResponse variants drifted between G1 mirror ({:?}) and GPUI ({:?})",
            mirror.variants, gpui.variants
        ));
    }

    let mut rust_all_tags = BTreeSet::new();
    let mut rust_all_response_keys = BTreeSet::new();
    rust_all_response_keys.insert(mirror.tag_field.clone());
    for variant in mirror.variants.values() {
        rust_all_tags.extend(variant.tags.iter().cloned());
        rust_all_response_keys.extend(variant.field_keys.iter().cloned());
    }

    let web_cand_body = extract_ts_function_body(web_src, "function parseHomeProjectCandidate")?;
    let web_candidate_keys = extract_ts_raw_property_reads(&web_cand_body);
    if web_candidate_keys != mirror.candidate_keys {
        return Err(format!(
            "Web parseHomeProjectCandidate wire keys drifted: expected {:?}, got {web_candidate_keys:?}",
            mirror.candidate_keys
        ));
    }

    let web_resp_body =
        extract_ts_function_body(web_src, "function parseHomeProjectRequestResult")?;
    let web_response_keys = extract_ts_raw_property_reads(&web_resp_body);
    if web_response_keys != rust_all_response_keys {
        return Err(format!(
            "Web parseHomeProjectRequestResult wire keys drifted: expected {rust_all_response_keys:?}, got {web_response_keys:?}"
        ));
    }
    let web_kind_tags = extract_ts_kind_literals(&web_resp_body);
    if web_kind_tags != rust_all_tags {
        return Err(format!(
            "Web parseHomeProjectRequestResult kind tags drifted: expected {rust_all_tags:?}, got {web_kind_tags:?}"
        ));
    }

    Ok(())
}

fn extract_struct_or_class_block<'a>(src: &'a str, marker: &str) -> Result<&'a str, String> {
    let start = src
        .find(marker)
        .ok_or_else(|| format!("missing type declaration `{marker}`"))?;
    let tail = &src[start..];
    let mut paren_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut seen_delimiter = false;
    for (idx, ch) in tail.char_indices() {
        match ch {
            '(' => {
                paren_depth += 1;
                seen_delimiter = true;
            }
            ')' => {
                paren_depth = paren_depth.saturating_sub(1);
                if seen_delimiter && paren_depth == 0 && brace_depth == 0 {
                    return Ok(&tail[..=idx]);
                }
            }
            '{' => {
                brace_depth += 1;
                seen_delimiter = true;
            }
            '}' => {
                brace_depth = brace_depth.saturating_sub(1);
                if seen_delimiter && paren_depth == 0 && brace_depth == 0 {
                    return Ok(&tail[..=idx]);
                }
            }
            _ => {}
        }
    }
    Err(format!("unclosed type declaration `{marker}`"))
}

fn verify_mobile_home_project_request_wiring_sources(
    android_api_src: &str,
    android_repo_src: &str,
    android_dtos_src: &str,
    ios_repo_src: &str,
    ios_dtos_src: &str,
) -> Result<(), String> {
    if !android_api_src.contains("@POST(\"/api/orchestration/home/project-request\")") {
        return Err("missing Android @POST /api/orchestration/home/project-request".to_string());
    }
    if !android_api_src
        .contains("@POST(\"/api/orchestration/home/project-request/{bindingId}/confirm\")")
    {
        return Err(
            "missing Android @POST /api/orchestration/home/project-request/{bindingId}/confirm"
                .to_string(),
        );
    }
    if !ios_repo_src.contains("path: \"/api/orchestration/home/project-request\"") {
        return Err("missing iOS POST /api/orchestration/home/project-request".to_string());
    }
    if !ios_repo_src.contains("/api/orchestration/home/project-request/\\(encodedBinding)/confirm")
    {
        return Err(
            "missing iOS POST /api/orchestration/home/project-request/{bindingId}/confirm"
                .to_string(),
        );
    }
    for (name, repo_src) in [("Android", android_repo_src), ("iOS", ios_repo_src)] {
        for needle in ["ambiguous_project_target", "\"delivered\""] {
            if !repo_src.contains(needle) {
                return Err(format!(
                    "{name} HomeProjectRequest decoder missing variant tag `{needle}`"
                ));
            }
        }
    }
    let android_req_block =
        extract_struct_or_class_block(android_dtos_src, "data class HomeProjectRequestDto")?;
    let android_cand_block =
        extract_struct_or_class_block(android_dtos_src, "data class HomeProjectCandidateDto")?;
    let android_resp_block = extract_struct_or_class_block(
        android_dtos_src,
        "data class HomeProjectRequestResponseDto",
    )?;
    for field in [
        "content",
        "targetProjectId",
        "projectName",
        "targetEpoch",
        "requestId",
    ] {
        if !android_req_block.contains(field) {
            return Err(format!("Android HomeProjectRequestDto missing `{field}`"));
        }
    }
    for field in ["projectId", "projectName", "name", "targetEpoch"] {
        if !android_cand_block.contains(field) {
            return Err(format!("Android HomeProjectCandidateDto missing `{field}`"));
        }
    }
    for field in [
        "kind",
        "bindingId",
        "homeMessageId",
        "projectId",
        "sessionId",
        "reason",
        "candidates",
        "wakes",
    ] {
        if !android_resp_block.contains(field) {
            return Err(format!(
                "Android HomeProjectRequestResponseDto missing `{field}`"
            ));
        }
    }

    let ios_req_block =
        extract_struct_or_class_block(ios_dtos_src, "public struct HomeProjectRequestBodyDTO")?;
    let ios_cand_block =
        extract_struct_or_class_block(ios_dtos_src, "public struct HomeProjectCandidateDTO")?;
    let ios_resp_block =
        extract_struct_or_class_block(ios_dtos_src, "public struct HomeProjectRequestResponseDTO")?;
    for field in [
        "content",
        "targetProjectId",
        "projectName",
        "targetEpoch",
        "requestId",
    ] {
        if !ios_req_block.contains(field) {
            return Err(format!("iOS HomeProjectRequestBodyDTO missing `{field}`"));
        }
    }
    for field in ["projectId", "projectName", "name", "targetEpoch"] {
        if !ios_cand_block.contains(field) {
            return Err(format!("iOS HomeProjectCandidateDTO missing `{field}`"));
        }
    }
    for field in [
        "kind",
        "bindingId",
        "homeMessageId",
        "projectId",
        "sessionId",
        "reason",
        "candidates",
        "wakes",
    ] {
        if !ios_resp_block.contains(field) {
            return Err(format!(
                "iOS HomeProjectRequestResponseDTO missing `{field}`"
            ));
        }
    }
    Ok(())
}

fn verify_repo_home_project_request_decoder_parity(repo_root: &Path) -> Result<(), String> {
    let mirror_src = include_str!("g1_wiring_gate.rs");
    let gpui_src = fs::read_to_string(repo_root.join(GPUI_ORCHESTRATION_PROTOCOL_PATH))
        .map_err(|err| format!("read {GPUI_ORCHESTRATION_PROTOCOL_PATH}: {err}"))?;
    let web_src = fs::read_to_string(repo_root.join(WEB_ORCHESTRATION_API_PATH))
        .map_err(|err| format!("read {WEB_ORCHESTRATION_API_PATH}: {err}"))?;
    verify_home_project_request_decoder_parity(mirror_src, &gpui_src, &web_src)?;

    let android_api_src = fs::read_to_string(repo_root.join(ANDROID_API_SERVICE_PATH))
        .map_err(|err| format!("read {ANDROID_API_SERVICE_PATH}: {err}"))?;
    let android_repo_src = fs::read_to_string(repo_root.join(ANDROID_ORCHESTRATION_REPO_PATH))
        .map_err(|err| format!("read {ANDROID_ORCHESTRATION_REPO_PATH}: {err}"))?;
    let android_dtos_src = fs::read_to_string(repo_root.join(ANDROID_DTOS_PATH))
        .map_err(|err| format!("read {ANDROID_DTOS_PATH}: {err}"))?;
    let ios_repo_src = fs::read_to_string(repo_root.join(IOS_ORCHESTRATION_REPO_PATH))
        .map_err(|err| format!("read {IOS_ORCHESTRATION_REPO_PATH}: {err}"))?;
    let ios_dtos_src = fs::read_to_string(repo_root.join(IOS_DTOS_PATH))
        .map_err(|err| format!("read {IOS_DTOS_PATH}: {err}"))?;
    verify_mobile_home_project_request_wiring_sources(
        &android_api_src,
        &android_repo_src,
        &android_dtos_src,
        &ios_repo_src,
        &ios_dtos_src,
    )
}

struct ProbeResponse {
    status: StatusCode,
    content_type: Option<String>,
    body_json: Result<Value, String>,
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .expect("repo root")
        .to_path_buf()
}

fn instantiate_probe_path(pattern: &str) -> String {
    pattern.replace("{param}", "g1-probe-id")
}

async fn send_probe(port: u16, method: &str, path: &str) -> Result<ProbeResponse, String> {
    let concrete = instantiate_probe_path(path);
    let hyper_method = Method::from_bytes(method.as_bytes())
        .map_err(|e| format!("invalid method {method}: {e}"))?;
    let body_bytes = if matches!(hyper_method, Method::GET | Method::HEAD | Method::DELETE) {
        Vec::new()
    } else if hyper_method == Method::POST && concrete == "/api/qa/browser/sessions" {
        br#"{"preset":"invalid"}"#.to_vec()
    } else {
        b"{}".to_vec()
    };
    send_probe_with_body(port, method, &concrete, body_bytes).await
}

async fn send_json_probe(
    port: u16,
    method: &str,
    path: &str,
    body: &Value,
) -> Result<ProbeResponse, String> {
    let body_bytes = serde_json::to_vec(body)
        .map_err(|e| format!("encode JSON body for {method} {path}: {e}"))?;
    send_probe_with_body(port, method, path, body_bytes).await
}

async fn send_probe_with_body(
    port: u16,
    method: &str,
    concrete: &str,
    body_bytes: Vec<u8>,
) -> Result<ProbeResponse, String> {
    let stream = tokio::time::timeout(PROBE_TIMEOUT, TcpStream::connect(("127.0.0.1", port)))
        .await
        .map_err(|_| format!("connect timeout for {method} {concrete}"))?
        .map_err(|e| format!("connect error for {method} {concrete}: {e}"))?;
    let (mut sender, conn) = tokio::time::timeout(
        PROBE_TIMEOUT,
        hyper::client::conn::http1::handshake(TokioIo::new(stream)),
    )
    .await
    .map_err(|_| format!("handshake timeout for {method} {concrete}"))?
    .map_err(|e| format!("handshake error for {method} {concrete}: {e}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let hyper_method = Method::from_bytes(method.as_bytes())
        .map_err(|e| format!("invalid method {method}: {e}"))?;
    let req = Request::builder()
        .method(hyper_method)
        .uri(concrete)
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(http_body_util::Full::new(bytes::Bytes::from(body_bytes)))
        .map_err(|e| format!("build request error: {e}"))?;

    let header_timeout = if method == "GET" && concrete == "/api/setup/status" {
        SETUP_STATUS_HEADER_TIMEOUT
    } else {
        PROBE_TIMEOUT
    };
    let resp = tokio::time::timeout(header_timeout, sender.send_request(req))
        .await
        .map_err(|_| format!("response header timeout for {method} {concrete}"))?
        .map_err(|e| format!("request failed for {method} {concrete}: {e}"))?;
    let status = resp.status();
    let content_type = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_ascii_lowercase());
    let is_sse = content_type
        .as_deref()
        .is_some_and(|ct| ct.contains("text/event-stream"));
    if is_sse {
        return Ok(ProbeResponse {
            status,
            content_type,
            body_json: Ok(Value::Null),
        });
    }

    let collected =
        tokio::time::timeout(Duration::from_millis(800), resp.into_body().collect()).await;
    let body_json = match collected {
        Ok(Ok(body)) => {
            let raw = body.to_bytes();
            if raw.is_empty() {
                Ok(Value::Null)
            } else {
                serde_json::from_slice::<Value>(&raw).map_err(|e| e.to_string())
            }
        }
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("body read timeout".to_string()),
    };
    Ok(ProbeResponse {
        status,
        content_type,
        body_json,
    })
}

fn is_handler_level_capability(cap_id: &str) -> bool {
    rows().any(|row| row.capability.id() == cap_id && row.routes.is_empty())
}

fn runtime_probed_route_capability(path: &str) -> Option<&'static str> {
    if path.starts_with("/api/qa/browser/") {
        Some("qa.headless_browser")
    } else if path.starts_with("/api/qa/mobile/") {
        Some("qa.mobile_tooling")
    } else if path.starts_with("/api/oncall/") {
        Some("oncall.repro")
    } else {
        None
    }
}

fn classify_probe_result(
    call: &ClientHttpCall,
    resp: &ProbeResponse,
    snapshot_caps: &Capabilities,
    guards_endpoint: &dyn Fn(&ClientHttpCall, &str) -> bool,
) -> Option<String> {
    if resp.status == StatusCode::NOT_FOUND {
        let Ok(body) = &resp.body_json else {
            return Some("non_json_404".to_string());
        };
        if *body == Value::Null {
            return Some("non_json_404".to_string());
        }
        let error_code = body
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(Value::as_str);
        let error_msg = body
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(Value::as_str);
        if error_code == Some("not_found") && error_msg == Some("Not found") {
            return Some("unrouted_404".to_string());
        }
    }

    if resp.status == StatusCode::METHOD_NOT_ALLOWED {
        return Some("method_not_allowed_405".to_string());
    }

    if resp.status == StatusCode::NOT_IMPLEMENTED || resp.status == StatusCode::SERVICE_UNAVAILABLE
    {
        if let Ok(body) = &resp.body_json
            && let Some(err_val) = body.get("error")
            && let Ok(cap_err) =
                serde_json::from_value::<CapabilityUnavailableErrorBody>(err_val.clone())
            && cap_err.code == CAPABILITY_UNAVAILABLE_CODE
        {
            let concrete = instantiate_probe_path(&call.path);
            let hyper_method = Method::from_bytes(call.method.as_bytes()).ok();
            let route_matches = hyper_method
                .as_ref()
                .and_then(|m| match_route(m, &concrete))
                .is_some_and(|row| row.capability.id() == cap_err.capability);
            let handler_cap = is_handler_level_capability(&cap_err.capability);
            let snapshot_unavailable = matches!(
                snapshot_caps.items.get(&cap_err.capability),
                Some(CapabilityState::Unavailable { .. })
            );
            if (!route_matches && !handler_cap) || !snapshot_unavailable {
                return Some(format!(
                    "capability_contract_mismatch:{}",
                    cap_err.capability
                ));
            }
            if !guards_endpoint(call, &cap_err.capability) {
                return Some(format!("unguarded_capability:{}", cap_err.capability));
            }
            return None;
        }
        return Some(format!("untracked_status_{}", resp.status.as_u16()));
    }

    if resp.status.is_server_error() {
        return Some(format!("server_error_{}", resp.status.as_u16()));
    }

    if resp.status.is_success()
        && resp
            .content_type
            .as_deref()
            .is_some_and(|ct| ct.contains("application/json"))
        && resp.body_json.is_err()
    {
        return Some("invalid_json_2xx".to_string());
    }

    if let Some(runtime_cap) = runtime_probed_route_capability(&call.path)
        && !guards_endpoint(call, runtime_cap)
    {
        return Some(format!("unguarded_capability:{runtime_cap}"));
    }

    None
}

fn load_pending_list(repo_root: &Path) -> BTreeMap<(String, String, String), String> {
    let path = repo_root.join(PENDING_PATH);
    let content = fs::read_to_string(&path).expect("read tools/g1-wiring-pending.txt");
    let mut map = BTreeMap::new();
    for (idx, line) in content.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((lhs, reason)) = trimmed.split_once(" | ") else {
            panic!(
                "{PENDING_PATH}:{}: expected `<client> <METHOD> <path> | <reason>`",
                idx + 1
            );
        };
        let parts: Vec<&str> = lhs.split_whitespace().collect();
        assert_eq!(
            parts.len(),
            3,
            "{PENDING_PATH}:{}: expected 3 fields before `|`",
            idx + 1
        );
        let key = (
            parts[0].to_string(),
            parts[1].to_string(),
            parts[2].to_string(),
        );
        assert!(
            map.insert(key.clone(), reason.trim().to_string()).is_none(),
            "{PENDING_PATH}:{}: duplicate entry for {key:?}",
            idx + 1
        );
    }
    map
}

fn evaluate_pending_drift(
    observed_failures: &BTreeMap<(String, String, String), String>,
    pending: &BTreeMap<(String, String, String), String>,
) -> Result<(), String> {
    let unexpected: Vec<String> = observed_failures
        .iter()
        .filter(|(k, reason)| pending.get(*k) != Some(*reason))
        .map(|((client, method, path), reason)| format!("{client} {method} {path} | {reason}"))
        .collect();
    let stale: Vec<String> = pending
        .iter()
        .filter(|(k, reason)| observed_failures.get(*k) != Some(*reason))
        .map(|((client, method, path), reason)| format!("{client} {method} {path} | {reason}"))
        .collect();
    if unexpected.is_empty() && stale.is_empty() {
        return Ok(());
    }
    Err(format!(
        "G1 wiring gate drift detected.\nUnexpected or changed failures ({}):\n{}\nStale pending entries that now pass or changed ({}):\n{}",
        unexpected.len(),
        unexpected.join("\n"),
        stale.len(),
        stale.join("\n")
    ))
}

fn endpoint_guarded(inv: &ClientGuardInventory, call: &ClientHttpCall, cap_id: &str) -> bool {
    inv.endpoint_is_guarded(&call.client, &call.method, &call.path, cap_id)
}

async fn create_fixture_project(port: u16, root: &Path, name: &str) -> (String, String) {
    let dir = root.join(format!("repo-{}", SEQ.fetch_add(1, Ordering::Relaxed)));
    fs::create_dir_all(&dir).expect("create fixture project repo");
    let resp = send_json_probe(
        port,
        "POST",
        "/api/projects",
        &json!({ "name": name, "path": dir.display().to_string() }),
    )
    .await
    .expect("create fixture project probe");
    assert_eq!(resp.status, StatusCode::CREATED);
    let body = resp.body_json.expect("valid create project JSON");
    let id = body["project"]["id"]
        .as_str()
        .expect("project.id")
        .to_string();
    let epoch = body["project"]["createdAt"]
        .as_str()
        .expect("project.createdAt")
        .to_string();
    (id, epoch)
}

async fn wait_session_idle(port: u16, session_id: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let path = format!("/api/sessions/{session_id}");
    loop {
        let resp = send_probe(port, "GET", &path)
            .await
            .expect("session detail probe");
        assert_eq!(resp.status, StatusCode::OK);
        let body = resp.body_json.expect("valid session detail JSON");
        if body["session"]["status"] == "idle" {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for session {session_id} to settle: {body}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn assert_clients_classify_ok(
    route_pattern: &str,
    resp: &ProbeResponse,
    snapshot_caps: &Capabilities,
    guard_inv: &ClientGuardInventory,
) {
    for client in ["web", "gpui"] {
        let call = ClientHttpCall {
            client: client.to_string(),
            method: "POST".to_string(),
            path: route_pattern.to_string(),
            source_file: format!("g1-fixture-{client}"),
            line: 1,
        };
        assert_eq!(
            classify_probe_result(&call, resp, snapshot_caps, &|c, cid| {
                endpoint_guarded(guard_inv, c, cid)
            }),
            None,
            "{client} POST {route_pattern} failed G1 classification"
        );
    }
}

async fn verify_home_project_request_wiring(
    snapshot_caps: &Capabilities,
    guard_inv: &ClientGuardInventory,
) {
    let harness = GateHarness::start().await;
    harness.enable_offline_fake_provider();
    let port = harness.port();

    let (alpha_id, alpha_epoch) = create_fixture_project(port, harness.root(), "G1 Alpha").await;
    let (dup_a_id, _) = create_fixture_project(port, harness.root(), "G1 Dup").await;
    let (dup_b_id, _) = create_fixture_project(port, harness.root(), "G1 Dup").await;

    let direct_resp = send_json_probe(
        port,
        "POST",
        "/api/orchestration/home/project-request",
        &json!({
            "content": "G1 direct project request",
            "targetProjectId": alpha_id,
            "targetEpoch": alpha_epoch,
        }),
    )
    .await
    .expect("direct home project-request probe");
    assert_eq!(direct_resp.status, StatusCode::OK);
    assert_clients_classify_ok(
        "/api/orchestration/home/project-request",
        &direct_resp,
        snapshot_caps,
        guard_inv,
    );
    let direct_body = direct_resp
        .body_json
        .expect("valid direct home project-request JSON");
    let direct_decoded = decode_home_project_request_response(&direct_body)
        .expect("decode direct home project-request response");
    match direct_decoded {
        HomeProjectRequestResponseWire::DirectRouted {
            binding_id,
            home_message_id,
            project_id,
            session_id,
            wake,
            turn,
        } => {
            assert!(!binding_id.trim().is_empty());
            assert!(!home_message_id.trim().is_empty());
            assert_eq!(project_id, alpha_id);
            assert!(!session_id.trim().is_empty());
            assert!(wake.is_some());
            assert!(turn.is_some());
            wait_session_idle(port, &session_id).await;
        }
        other => panic!("expected DirectRouted from direct probe, got {other:?}"),
    }

    let ambiguous_content = "G1 ambiguous project request";
    let ambig_resp = send_json_probe(
        port,
        "POST",
        "/api/orchestration/home/project-request",
        &json!({
            "content": ambiguous_content,
            "projectName": "G1 Dup",
        }),
    )
    .await
    .expect("ambiguous home project-request probe");
    assert_eq!(ambig_resp.status, StatusCode::OK);
    assert_clients_classify_ok(
        "/api/orchestration/home/project-request",
        &ambig_resp,
        snapshot_caps,
        guard_inv,
    );
    let ambig_body = ambig_resp
        .body_json
        .expect("valid ambiguous home project-request JSON");
    let ambig_decoded = decode_home_project_request_response(&ambig_body)
        .expect("decode ambiguous home project-request response");
    let (pending_binding_id, chosen_candidate) = match ambig_decoded {
        HomeProjectRequestResponseWire::AmbiguousProjectTarget {
            binding_id,
            home_message_id,
            reason,
            candidates,
            wakes,
            a2ui,
        } => {
            assert!(!binding_id.trim().is_empty());
            assert!(!home_message_id.trim().is_empty());
            assert_eq!(reason, "multiple_matches");
            assert_eq!(wakes, 0);
            assert!(
                a2ui.is_some_and(|surface| surface["components"].is_array()),
                "ambiguous response must carry the choice surface the web decoder reads"
            );
            assert_eq!(candidates.len(), 2);
            let chosen = candidates
                .iter()
                .find(|c| c.project_id == dup_a_id)
                .cloned()
                .expect("dup_a candidate present");
            assert!(candidates.iter().any(|c| c.project_id == dup_b_id));
            (binding_id, chosen)
        }
        other => panic!("expected AmbiguousProjectTarget from ambiguous probe, got {other:?}"),
    };

    let confirm_path =
        format!("/api/orchestration/home/project-request/{pending_binding_id}/confirm");
    let confirm_resp = send_json_probe(
        port,
        "POST",
        &confirm_path,
        &json!({
            "content": ambiguous_content,
            "targetProjectId": chosen_candidate.project_id,
            "targetEpoch": chosen_candidate.target_epoch,
        }),
    )
    .await
    .expect("confirm home project-request probe");
    assert_eq!(confirm_resp.status, StatusCode::OK);
    assert_clients_classify_ok(
        "/api/orchestration/home/project-request/{param}/confirm",
        &confirm_resp,
        snapshot_caps,
        guard_inv,
    );
    let confirm_body = confirm_resp
        .body_json
        .expect("valid confirm home project-request JSON");
    let confirm_decoded = decode_home_project_request_response(&confirm_body)
        .expect("decode confirm home project-request response");
    match confirm_decoded {
        HomeProjectRequestResponseWire::DirectRouted {
            binding_id,
            home_message_id,
            project_id,
            session_id,
            wake,
            turn,
        } => {
            assert_eq!(binding_id, pending_binding_id);
            assert!(!home_message_id.trim().is_empty());
            assert_eq!(project_id, chosen_candidate.project_id);
            assert!(!session_id.trim().is_empty());
            assert!(wake.is_some());
            assert!(turn.is_some());
            wait_session_idle(port, &session_id).await;
        }
        other => panic!("expected DirectRouted from confirm probe, got {other:?}"),
    }

    harness.shutdown().await;
}

#[tokio::test]
async fn g1_client_server_wiring_and_capability_gate() {
    let root = repo_root();
    let (raw_calls, guard_inv) = collect_repo_calls_and_guard_inventory(&root)
        .expect("collect repo HTTP calls and guard inventory");
    let calls: Vec<_> = raw_calls
        .into_iter()
        .flat_map(|call| {
            let batch_path = "/api/projects/{param}/swarm/batches/{param}";
            if call.method == "POST" && call.path.strip_suffix("/{param}") == Some(batch_path) {
                return ["approve", "reject"]
                    .map(|action| ClientHttpCall {
                        path: format!("{batch_path}/{action}"),
                        ..call.clone()
                    })
                    .to_vec();
            }
            vec![call]
        })
        .collect();
    assert!(
        !calls.is_empty(),
        "extractor returned zero client HTTP calls"
    );

    let gpui_calls: BTreeSet<(&str, &str)> = calls
        .iter()
        .filter(|c| c.client == "gpui")
        .map(|c| (c.method.as_str(), c.path.as_str()))
        .collect();
    let web_calls: BTreeSet<(&str, &str)> = calls
        .iter()
        .filter(|c| c.client == "web")
        .map(|c| (c.method.as_str(), c.path.as_str()))
        .collect();
    for required in [
        ("GET", "/api/snapshot"),
        ("GET", "/api/health"),
        ("POST", "/api/auth/device/exchange"),
        ("GET", "/api/network"),
        ("GET", "/api/sessions/{param}/work-items"),
        ("POST", "/api/projects/{param}/self-improvement/refresh"),
        ("GET", "/api/qa/browser/sessions"),
        ("GET", "/api/qa/browser/sessions/{param}/screenshot"),
        ("GET", "/api/qa/mobile/devices/{param}/{param}/screenshot"),
        ("GET", "/api/bots/{param}/computer/stream"),
        ("GET", "/api/bots/{param}/pages"),
        ("GET", "/api/bots/{param}/pages/{param}/bundle"),
        ("POST", "/api/bots/rooms/{param}/delivery-status"),
        ("POST", "/api/bots/rooms/{param}/resume-delivery"),
        ("POST", "/api/orchestration/home/project-request"),
        (
            "POST",
            "/api/orchestration/home/project-request/{param}/confirm",
        ),
    ] {
        assert!(gpui_calls.contains(&required), "missing gpui {required:?}");
    }
    for required in [
        ("GET", "/api/snapshot"),
        (
            "POST",
            "/api/projects/{param}/swarm/batches/{param}/approve",
        ),
        ("POST", "/api/projects/{param}/swarm/batches/{param}/reject"),
        ("GET", "/api/bots/packs"),
        ("GET", "/api/studios"),
        ("GET", "/api/bots/health-summary"),
        ("GET", "/api/auth/status"),
        ("POST", "/api/connectors/{param}/test"),
        ("POST", "/api/channels/connectors/{param}/test"),
        ("POST", "/api/orchestration/orchestrator/messages"),
        ("POST", "/api/orchestration/home/project-request"),
        (
            "POST",
            "/api/orchestration/home/project-request/{param}/confirm",
        ),
        ("POST", "/api/bots/templates/{param}/preview"),
        ("PUT", "/api/agent-config/file"),
        ("GET", "/api/bots/{param}/computer/stream"),
    ] {
        assert!(web_calls.contains(&required), "missing web {required:?}");
    }

    let harness = GateHarness::start().await;
    let snap_resp = send_probe(harness.port(), "GET", "/api/snapshot")
        .await
        .expect("snapshot probe");
    assert_eq!(snap_resp.status, StatusCode::OK);
    let snap_body = snap_resp.body_json.expect("valid snapshot JSON");
    let snapshot_caps: Capabilities = serde_json::from_value(snap_body["capabilities"].clone())
        .expect("decode af_protocol::Capabilities from /api/snapshot");
    assert_eq!(snapshot_caps.schema, CAPABILITIES_SCHEMA);
    for cap_id in CapabilityId::ALL {
        assert!(
            snapshot_caps.items.contains_key(cap_id.id()),
            "snapshot missing CapabilityId {}",
            cap_id.id()
        );
    }

    let host_resp = send_probe(harness.port(), "GET", "/api/host/status")
        .await
        .expect("host status probe");
    assert_eq!(host_resp.status, StatusCode::OK);
    let host_body = host_resp.body_json.expect("valid host status JSON");
    let _: HostStatusResponse =
        serde_json::from_value(host_body).expect("decode af_protocol::HostStatusResponse");

    verify_repo_home_project_request_decoder_parity(&root)
        .expect("GPUI/Web HomeProjectRequestResponse wire contract parity");
    verify_home_project_request_wiring(&snapshot_caps, &guard_inv).await;

    let unique_endpoints: BTreeSet<(String, String)> = calls
        .iter()
        .map(|c| (c.method.clone(), c.path.clone()))
        .collect();
    let mut responses: BTreeMap<(String, String), ProbeResponse> = BTreeMap::new();
    let mut parallel_endpoints: Vec<(String, String)> = Vec::new();
    let mut deferred_estop: Vec<(String, String)> = Vec::new();
    let mut deferred_shutdown: Vec<(String, String)> = Vec::new();
    for (method, path) in unique_endpoints {
        if path == "/api/shutdown" {
            deferred_shutdown.push((method, path));
        } else if path == "/api/bots/estop" {
            deferred_estop.push((method, path));
        } else {
            parallel_endpoints.push((method, path));
        }
    }
    let port = harness.port();
    let parallel_responses: Vec<_> = stream::iter(parallel_endpoints)
        .map(|(method, path)| async move {
            let resp = send_probe(port, &method, &path)
                .await
                .unwrap_or_else(|e| panic!("probe request failed for {method} {path}: {e}"));
            ((method, path), resp)
        })
        .buffer_unordered(6)
        .collect()
        .await;
    responses.extend(parallel_responses);
    for (method, path) in deferred_estop.into_iter().chain(deferred_shutdown) {
        let resp = send_probe(port, &method, &path)
            .await
            .unwrap_or_else(|e| panic!("probe request failed for {method} {path}: {e}"));
        responses.insert((method, path), resp);
    }

    harness.shutdown().await;

    let mut observed_failures: BTreeMap<(String, String, String), String> = BTreeMap::new();
    for call in &calls {
        let resp = responses
            .get(&(call.method.clone(), call.path.clone()))
            .expect("probe response present");
        if let Some(reason) = classify_probe_result(call, resp, &snapshot_caps, &|c, cid| {
            endpoint_guarded(&guard_inv, c, cid)
        }) {
            observed_failures.insert(
                (call.client.clone(), call.method.clone(), call.path.clone()),
                reason,
            );
        }
    }

    let pending = load_pending_list(&root);
    if let Err(msg) = evaluate_pending_drift(&observed_failures, &pending) {
        panic!("{msg}");
    }
}

#[test]
fn gpui_optional_and_conditional_paths_keep_unknown_ids_and_broken_routes() {
    let src = r#"
        impl Client {
            fn send(&self, page: Option<&str>, room: &str, token: Option<&str>) {
                let id = "outer";
                let tail = page.map(|id| format!("items/{id}/missing"))
                    .unwrap_or_else(|| "items".to_owned());
                let url = self.bot_scoped_url(id, Some(&tail))?;
                self.authorized_request(Method::GET, url)?;
                let action = if let Some(t) = token { use_token(t); "retry" } else { "status" };
                let url = self.build_room_url("api/rooms", Some(room), &[action, room, id])?;
                self.authorized_request(Method::POST, url)?;
            }
        }
    "#;
    let calls = af_adr_lint::wiring_inventory::extract_rust_calls(src, "client.rs").unwrap();
    let routes: BTreeSet<_> = calls
        .iter()
        .map(|c| (c.method.as_str(), c.path.as_str()))
        .collect();
    assert_eq!(
        routes,
        BTreeSet::from([
            ("GET", "/api/bots/{param}/items"),
            ("GET", "/api/bots/{param}/items/{param}/missing"),
            ("POST", "/api/rooms/{param}/retry/{param}/outer"),
            ("POST", "/api/rooms/{param}/status/{param}/outer"),
        ])
    );
}

#[test]
fn classify_probe_result_detects_all_failure_modes_and_guarded_pass() {
    let call = ClientHttpCall {
        client: "web".to_string(),
        method: "POST".to_string(),
        path: "/api/bots/templates/{param}/preview".to_string(),
        source_file: "test.ts".to_string(),
        line: 1,
    };
    let mut items = BTreeMap::new();
    items.insert(
        "bots.templates".to_string(),
        CapabilityState::Unavailable {
            reason: CapabilityUnavailableReason::NotBuilt,
        },
    );
    items.insert(
        "qa.ios_simulator_input".to_string(),
        CapabilityState::Unavailable {
            reason: CapabilityUnavailableReason::NotBuilt,
        },
    );
    items.insert(
        "remote.encrypted".to_string(),
        CapabilityState::Unavailable {
            reason: CapabilityUnavailableReason::Disabled,
        },
    );
    let snapshot = Capabilities {
        schema: CAPABILITIES_SCHEMA,
        items,
        os: None,
        arch: None,
        ssh_attach_enabled: None,
    };

    let make_resp = |status: StatusCode, body: Result<Value, String>| ProbeResponse {
        status,
        content_type: Some("application/json".to_string()),
        body_json: body,
    };

    assert_eq!(
        classify_probe_result(
            &call,
            &make_resp(
                StatusCode::NOT_FOUND,
                Ok(serde_json::json!({ "error": { "code": "not_found", "message": "Not found" } }))
            ),
            &snapshot,
            &|_, _| true
        ),
        Some("unrouted_404".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &call,
            &make_resp(StatusCode::NOT_FOUND, Err("not json".to_string())),
            &snapshot,
            &|_, _| true
        ),
        Some("non_json_404".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &call,
            &make_resp(StatusCode::METHOD_NOT_ALLOWED, Ok(Value::Null)),
            &snapshot,
            &|_, _| true
        ),
        Some("method_not_allowed_405".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &call,
            &make_resp(StatusCode::NOT_IMPLEMENTED, Ok(serde_json::json!({}))),
            &snapshot,
            &|_, _| true
        ),
        Some("untracked_status_501".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &call,
            &make_resp(StatusCode::SERVICE_UNAVAILABLE, Ok(serde_json::json!({}))),
            &snapshot,
            &|_, _| true
        ),
        Some("untracked_status_503".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &call,
            &make_resp(StatusCode::INTERNAL_SERVER_ERROR, Ok(Value::Null)),
            &snapshot,
            &|_, _| true
        ),
        Some("server_error_500".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &call,
            &make_resp(StatusCode::OK, Err("invalid json".to_string())),
            &snapshot,
            &|_, _| true
        ),
        Some("invalid_json_2xx".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &call,
            &make_resp(
                StatusCode::NOT_IMPLEMENTED,
                Ok(serde_json::json!({
                    "error": {
                        "code": "capability_unavailable",
                        "message": "Not built",
                        "capability": "bots.templates",
                        "reason": "not_built"
                    }
                }))
            ),
            &snapshot,
            &|_, _| false
        ),
        Some("unguarded_capability:bots.templates".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &call,
            &make_resp(
                StatusCode::NOT_IMPLEMENTED,
                Ok(serde_json::json!({
                    "error": {
                        "code": "capability_unavailable",
                        "message": "Not built",
                        "capability": "bots.templates",
                        "reason": "not_built"
                    }
                }))
            ),
            &snapshot,
            &|_, cid| cid == "bots.templates"
        ),
        None
    );

    let qa_call = ClientHttpCall {
        client: "gpui".to_string(),
        method: "POST".to_string(),
        path: "/api/qa/mobile/devices/{param}/{param}/input".to_string(),
        source_file: "qa_browser.rs".to_string(),
        line: 1,
    };
    assert_eq!(
        classify_probe_result(
            &qa_call,
            &make_resp(
                StatusCode::NOT_IMPLEMENTED,
                Ok(serde_json::json!({
                    "error": {
                        "code": "capability_unavailable",
                        "message": "Not built",
                        "capability": "qa.ios_simulator_input",
                        "reason": "not_built"
                    }
                }))
            ),
            &snapshot,
            &|_, cid| cid == "qa.ios_simulator_input"
        ),
        None
    );

    let remote_call = ClientHttpCall {
        client: "web".to_string(),
        method: "GET".to_string(),
        path: "/api/remote-work/status".to_string(),
        source_file: "remote-work-api.ts".to_string(),
        line: 1,
    };
    assert_eq!(
        classify_probe_result(
            &remote_call,
            &make_resp(
                StatusCode::SERVICE_UNAVAILABLE,
                Ok(serde_json::json!({
                    "error": {
                        "code": "encrypted_remote_disabled",
                        "message": "Encrypted remote ingress is disabled."
                    }
                }))
            ),
            &snapshot,
            &|_, _| true
        ),
        Some("untracked_status_503".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &remote_call,
            &make_resp(
                StatusCode::SERVICE_UNAVAILABLE,
                Ok(serde_json::json!({
                    "error": {
                        "code": "capability_unavailable",
                        "message": "Encrypted remote ingress is disabled.",
                        "capability": "remote.encrypted",
                        "reason": "disabled"
                    }
                }))
            ),
            &snapshot,
            &|_, _| false
        ),
        Some("unguarded_capability:remote.encrypted".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &remote_call,
            &make_resp(
                StatusCode::SERVICE_UNAVAILABLE,
                Ok(serde_json::json!({
                    "error": {
                        "code": "capability_unavailable",
                        "message": "Encrypted remote ingress is disabled.",
                        "capability": "remote.encrypted",
                        "reason": "disabled"
                    }
                }))
            ),
            &snapshot,
            &|_, cid| cid == "remote.encrypted"
        ),
        None
    );
}

#[tokio::test]
async fn g1_gate_disable_to_fail_mutation_proofs() {
    let harness = GateHarness::start().await;
    let snap_resp = send_probe(harness.port(), "GET", "/api/snapshot")
        .await
        .expect("snapshot probe");
    let snap_body = snap_resp.body_json.expect("snapshot json");
    let snapshot_caps: Capabilities =
        serde_json::from_value(snap_body["capabilities"].clone()).expect("decode capabilities");

    let broken_call = ClientHttpCall {
        client: "web".to_string(),
        method: "POST".to_string(),
        path: "/api/g1-mutation-broken-route".to_string(),
        source_file: "app/apps/web/src/api/broken.ts".to_string(),
        line: 1,
    };
    let broken_resp = send_probe(harness.port(), &broken_call.method, &broken_call.path)
        .await
        .expect("broken route probe");
    let broken_reason =
        classify_probe_result(&broken_call, &broken_resp, &snapshot_caps, &|_, _| true);
    assert_eq!(broken_reason.as_deref(), Some("unrouted_404"));
    let mut broken_observed = BTreeMap::new();
    broken_observed.insert(
        (
            broken_call.client.clone(),
            broken_call.method.clone(),
            broken_call.path.clone(),
        ),
        broken_reason.expect("unrouted reason"),
    );
    let empty_pending = BTreeMap::new();
    let broken_err = evaluate_pending_drift(&broken_observed, &empty_pending)
        .expect_err("broken route must fail G1 gate");
    assert!(
        broken_err.contains("web POST /api/g1-mutation-broken-route | unrouted_404"),
        "err={broken_err}"
    );

    let cap_call = ClientHttpCall {
        client: "web".to_string(),
        method: "POST".to_string(),
        path: "/api/updates/install".to_string(),
        source_file: "app/apps/web/src/api/updates.ts".to_string(),
        line: 1,
    };
    let cap_resp = send_probe(harness.port(), &cap_call.method, &cap_call.path)
        .await
        .expect("capability route probe");
    assert_eq!(cap_resp.status, StatusCode::SERVICE_UNAVAILABLE);

    let mut guarded_files = BTreeMap::new();
    guarded_files.insert(
        "app/apps/web/src/api/updates.ts".to_string(),
        r#"
export function installAppUpdate() {
    return fetch(`/api/updates/install`, { method: "POST" });
}
"#
        .to_string(),
    );
    guarded_files.insert(
        "app/apps/web/src/components/Updates.tsx".to_string(),
        r#"
import { installAppUpdate } from "../api/updates";

export function Updates({ caps }: Props) {
    const ok = capabilityState(caps, "app.self_update").state === "available";
    return <div>{ok && <button onClick={() => installAppUpdate()} />}</div>;
}
"#
        .to_string(),
    );
    let guarded_inv = analyze_sources_guard_inventory(&guarded_files).expect("guarded inventory");
    assert_eq!(
        classify_probe_result(&cap_call, &cap_resp, &snapshot_caps, &|c, cid| {
            endpoint_guarded(&guarded_inv, c, cid)
        }),
        None
    );

    let mut unguarded_files = guarded_files.clone();
    unguarded_files.insert(
        "app/apps/web/src/components/Updates.tsx".to_string(),
        r#"
import { installAppUpdate } from "../api/updates";

export function Updates() {
    return <button onClick={() => installAppUpdate()} />;
}
"#
        .to_string(),
    );
    let unguarded_inv =
        analyze_sources_guard_inventory(&unguarded_files).expect("unguarded inventory");
    assert_eq!(
        classify_probe_result(&cap_call, &cap_resp, &snapshot_caps, &|c, cid| {
            endpoint_guarded(&unguarded_inv, c, cid)
        }),
        Some("unguarded_capability:app.self_update".to_string())
    );

    let mut stale_pending = BTreeMap::new();
    stale_pending.insert(
        (
            "web".to_string(),
            "GET".to_string(),
            "/api/snapshot".to_string(),
        ),
        "unrouted_404".to_string(),
    );
    let stale_err = evaluate_pending_drift(&BTreeMap::new(), &stale_pending)
        .expect_err("stale pending entry must fail G1 gate");
    assert!(
        stale_err.contains("web GET /api/snapshot | unrouted_404"),
        "err={stale_err}"
    );

    let root = repo_root();
    let mirror_src = include_str!("g1_wiring_gate.rs");
    let gpui_src = fs::read_to_string(root.join(GPUI_ORCHESTRATION_PROTOCOL_PATH))
        .expect("read GPUI orchestration protocol");
    let web_src = fs::read_to_string(root.join(WEB_ORCHESTRATION_API_PATH))
        .expect("read Web orchestration api");
    verify_home_project_request_decoder_parity(mirror_src, &gpui_src, &web_src)
        .expect("clean mirror/GPUI/Web decoder parity must pass");

    let android_api_src =
        fs::read_to_string(root.join(ANDROID_API_SERVICE_PATH)).expect("read Android API service");
    let android_repo_src = fs::read_to_string(root.join(ANDROID_ORCHESTRATION_REPO_PATH))
        .expect("read Android orchestration repo");
    let android_dtos_src =
        fs::read_to_string(root.join(ANDROID_DTOS_PATH)).expect("read Android DTOs");
    let ios_repo_src = fs::read_to_string(root.join(IOS_ORCHESTRATION_REPO_PATH))
        .expect("read iOS orchestration repo");
    let ios_dtos_src = fs::read_to_string(root.join(IOS_DTOS_PATH)).expect("read iOS DTOs");
    verify_mobile_home_project_request_wiring_sources(
        &android_api_src,
        &android_repo_src,
        &android_dtos_src,
        &ios_repo_src,
        &ios_dtos_src,
    )
    .expect("clean Android/iOS home project-request wiring must pass");
    let broken_android = android_api_src.replacen(
        "@POST(\"/api/orchestration/home/project-request\")",
        "@POST(\"/api/orchestration/home/broken-route\")",
        1,
    );
    assert!(
        verify_mobile_home_project_request_wiring_sources(
            &broken_android,
            &android_repo_src,
            &android_dtos_src,
            &ios_repo_src,
            &ios_dtos_src,
        )
        .is_err(),
        "mutated Android route must fail G1 wiring check"
    );
    let broken_android_dto = android_dtos_src.replacen("val targetEpoch:", "val epoch:", 1);
    assert!(
        verify_mobile_home_project_request_wiring_sources(
            &android_api_src,
            &android_repo_src,
            &broken_android_dto,
            &ios_repo_src,
            &ios_dtos_src,
        )
        .is_err(),
        "mutated Android DTO field must fail G1 wiring check"
    );
    let broken_ios = ios_repo_src.replacen("ambiguous_project_target", "ambiguous_target", 1);
    assert!(
        verify_mobile_home_project_request_wiring_sources(
            &android_api_src,
            &android_repo_src,
            &android_dtos_src,
            &broken_ios,
            &ios_dtos_src,
        )
        .is_err(),
        "mutated iOS decoder tag must fail G1 wiring check"
    );
    let broken_ios_dto = ios_dtos_src.replacen("let wakes:", "let wakeCount:", 1);
    assert!(
        verify_mobile_home_project_request_wiring_sources(
            &android_api_src,
            &android_repo_src,
            &android_dtos_src,
            &ios_repo_src,
            &broken_ios_dto,
        )
        .is_err(),
        "mutated iOS DTO field must fail G1 wiring check"
    );

    let mutated_mirror_field =
        mirror_src.replacen("rename = \"sessionId\"", "rename = \"pmSessionId\"", 1);
    assert_ne!(mutated_mirror_field, mirror_src);
    let mirror_err =
        verify_home_project_request_decoder_parity(&mutated_mirror_field, &gpui_src, &web_src)
            .expect_err("G1 mirror field rename drift must fail G1 parity");
    assert!(
        mirror_err.contains("HomeProjectRequestResponse variants drifted"),
        "err={mirror_err}"
    );

    let mutated_gpui_field =
        gpui_src.replacen("rename = \"sessionId\"", "rename = \"pmSessionId\"", 1);
    assert_ne!(mutated_gpui_field, gpui_src);
    let gpui_field_err =
        verify_home_project_request_decoder_parity(mirror_src, &mutated_gpui_field, &web_src)
            .expect_err("GPUI field rename drift must fail G1 parity");
    assert!(
        gpui_field_err.contains("HomeProjectRequestResponse variants drifted"),
        "err={gpui_field_err}"
    );

    let mutated_gpui_extra_variant = gpui_src.replacen(
        "    #[serde(rename = \"ambiguous_project_target\")]",
        "    #[serde(rename = \"extra_variant\")]\n    ExtraVariant {\n        extra: String,\n    },\n    #[serde(rename = \"ambiguous_project_target\")]",
        1,
    );
    assert_ne!(mutated_gpui_extra_variant, gpui_src);
    let extra_variant_err = verify_home_project_request_decoder_parity(
        mirror_src,
        &mutated_gpui_extra_variant,
        &web_src,
    )
    .expect_err("extra GPUI enum variant must fail G1 parity");
    assert!(
        extra_variant_err.contains("HomeProjectRequestResponse variants drifted"),
        "err={extra_variant_err}"
    );

    let mutated_gpui_candidate =
        gpui_src.replace("pub target_epoch: String,", "pub project_epoch: String,");
    assert_ne!(mutated_gpui_candidate, gpui_src);
    let gpui_cand_err =
        verify_home_project_request_decoder_parity(mirror_src, &mutated_gpui_candidate, &web_src)
            .expect_err("GPUI candidate field rename drift must fail G1 parity");
    assert!(
        gpui_cand_err.contains("HomeProjectCandidate wire keys drifted"),
        "err={gpui_cand_err}"
    );

    let mutated_gpui_skip = gpui_src.replacen(
        "        #[serde(default)]\n        wakes: u32,",
        "        #[serde(default, skip)]\n        wakes: u32,",
        1,
    );
    assert_ne!(mutated_gpui_skip, gpui_src);
    let gpui_skip_err =
        verify_home_project_request_decoder_parity(mirror_src, &mutated_gpui_skip, &web_src)
            .expect_err("unsupported #[serde(skip)] on wire field must fail closed");
    assert!(
        gpui_skip_err.contains("unsupported #[serde(skip)]"),
        "err={gpui_skip_err}"
    );

    let mutated_gpui_doc_spoof = gpui_src.replacen(
        "#[serde(tag = \"kind\")]",
        "/// #[serde(tag = \"kind\")]",
        1,
    );
    assert_ne!(mutated_gpui_doc_spoof, gpui_src);
    let gpui_doc_err =
        verify_home_project_request_decoder_parity(mirror_src, &mutated_gpui_doc_spoof, &web_src)
            .expect_err("doc comment must not satisfy #[serde(tag = \"kind\")]");
    assert!(
        gpui_doc_err.contains("must define exactly one #[serde(tag = \"...\")]"),
        "err={gpui_doc_err}"
    );

    let mutated_web_field = web_src.replacen("raw.sessionId", "raw.pmSessionId", 1);
    assert_ne!(mutated_web_field, web_src);
    let web_field_err =
        verify_home_project_request_decoder_parity(mirror_src, &gpui_src, &mutated_web_field)
            .expect_err("Web field rename drift must fail G1 parity");
    assert!(
        web_field_err.contains("Web parseHomeProjectRequestResult wire keys drifted"),
        "err={web_field_err}"
    );

    let mutated_web_tag = web_src.replacen(
        "kind === \"ambiguous_project_target\"",
        "kind === \"ambiguous_target\"",
        1,
    );
    assert_ne!(mutated_web_tag, web_src);
    let web_tag_err =
        verify_home_project_request_decoder_parity(mirror_src, &gpui_src, &mutated_web_tag)
            .expect_err("Web kind tag drift must fail G1 parity");
    assert!(
        web_tag_err.contains("Web parseHomeProjectRequestResult kind tags drifted"),
        "err={web_tag_err}"
    );

    assert!(
        decode_home_project_request_response(&json!({
            "kind": "delivered",
            "bindingId": "hb-1",
            "projectId": "p-1",
            "sessionId": "s-1",
        }))
        .is_ok()
    );
    assert!(
        decode_home_project_request_response(&json!({
            "kind": "delivered",
            "bindingId": "hb-1",
            "projectId": "p-1",
        }))
        .is_err()
    );
    assert!(
        decode_home_project_request_response(&json!({
            "kind": "ambiguous_project_target",
            "bindingId": "hb-2",
            "reason": "multiple_matches",
            "candidates": [
                { "projectId": "p-1", "name": "Alpha" }
            ],
            "wakes": 0,
        }))
        .is_err()
    );
    assert!(
        decode_home_project_request_response(&json!({
            "kind": "unexpected_variant",
            "bindingId": "hb-3",
        }))
        .is_err()
    );

    for web_only_invalid in [
        json!({
            "kind": "delivered",
            "bindingId": "hb-w1",
            "projectId": "p-1",
            "sessionId": "   ",
        }),
        json!({
            "kind": "delivered",
            "bindingId": "hb-w2",
            "projectId": "",
            "sessionId": "s-1",
        }),
        json!({
            "kind": "ambiguous_project_target",
            "bindingId": "hb-w5",
            "reason": "no_match",
            "wakes": 0,
        }),
        json!({
            "kind": "ambiguous_project_target",
            "bindingId": "   ",
            "reason": "no_match",
            "candidates": [],
            "wakes": 0,
        }),
        json!({
            "kind": "ambiguous_project_target",
            "bindingId": "hb-w6",
            "reason": "multiple_matches",
            "candidates": [
                { "projectId": "p-1", "name": "Alpha", "targetEpoch": "   " }
            ],
            "wakes": 0,
        }),
    ] {
        assert!(
            serde_json::from_value::<HomeProjectRequestResponseWire>(web_only_invalid.clone())
                .is_ok(),
            "expected raw serde to accept {web_only_invalid}"
        );
        assert!(
            decode_home_project_request_response(&web_only_invalid).is_err(),
            "expected Web validation layer to reject {web_only_invalid}"
        );
    }

    harness.shutdown().await;
}
