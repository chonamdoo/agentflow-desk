#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_adr_lint::wiring_inventory::{
    ClientGuardInventory, ClientHttpCall, analyze_sources_guard_inventory, collect_all_repo_calls,
    collect_repo_guard_inventory,
};
use af_desk_server::capability::{match_route, rows};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_protocol::capabilities::{
    CAPABILITIES_SCHEMA, CAPABILITY_UNAVAILABLE_CODE, Capabilities, CapabilityId, CapabilityState,
    CapabilityUnavailableErrorBody, CapabilityUnavailableReason,
};
use af_protocol::host_mode::HostStatusResponse;
use http_body_util::BodyExt;
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "g1-wiring-gate-token-0123456789abcdef";
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const PROBE_HEADER_TIMEOUT: Duration = Duration::from_secs(15);
const PENDING_PATH: &str = "tools/g1-wiring-pending.txt";
static SEQ: AtomicU64 = AtomicU64::new(1);

const FAKE_PROVIDER_SH: &str = r#"#!/bin/sh
printf '%s\n' '{"type":"system","subtype":"init","session_id":"g1-fake-1"}'
printf '%s\n' '{"type":"assistant","message":{"id":"g1-m1","content":[{"type":"text","text":"g1 ok"}]}}'
printf '%s\n' '{"type":"result","subtype":"success","session_id":"g1-fake-1","result":"g1 ok"}'
"#;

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
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let server =
            spawn_server_with_isolated_discovery(config, discovery_home, discovery_bin, true)
                .await
                .expect("spawn server");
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
        fs::write(&script_path, FAKE_PROVIDER_SH).expect("write fake provider");
        fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755))
            .expect("chmod fake provider");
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
            if let Some(wake) = obj.get("wake")
                && !wake.is_null()
                && !wake.is_object()
            {
                return Err("delivered response wake must be an object".to_string());
            }
            if let Some(turn) = obj.get("turn")
                && !turn.is_null()
                && !turn.is_object()
            {
                return Err("delivered response turn must be an object".to_string());
            }
        }
        other => {
            return Err(format!(
                "unexpected home project request response kind: {other}"
            ));
        }
    }
    serde_json::from_value::<HomeProjectRequestResponseWire>(raw.clone())
        .map_err(|err| format!("desk_protocol HomeProjectRequestResponse decode failed: {err}"))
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

    let resp = tokio::time::timeout(PROBE_HEADER_TIMEOUT, sender.send_request(req))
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
    inv.audit_endpoint(&call.client, &call.method, &call.path, cap_id)
        .is_guarded()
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
        tokio::time::sleep(Duration::from_millis(25)).await;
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
        } => {
            assert!(!binding_id.trim().is_empty());
            assert!(!home_message_id.trim().is_empty());
            assert_eq!(reason, "multiple_matches");
            assert_eq!(wakes, 0);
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
    let calls = collect_all_repo_calls(&root).expect("collect repo HTTP calls");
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

    let guard_inv = collect_repo_guard_inventory(&root).expect("collect repo guard inventory");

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

    verify_home_project_request_wiring(&snapshot_caps, &guard_inv).await;

    let unique_endpoints: BTreeSet<(String, String)> = calls
        .iter()
        .map(|c| (c.method.clone(), c.path.clone()))
        .collect();
    let mut responses: BTreeMap<(String, String), ProbeResponse> = BTreeMap::new();
    let mut deferred_shutdown: Vec<(String, String)> = Vec::new();
    for (method, path) in unique_endpoints {
        if path == "/api/shutdown" {
            deferred_shutdown.push((method, path));
            continue;
        }
        let resp = send_probe(harness.port(), &method, &path)
            .await
            .expect("probe request");
        responses.insert((method, path), resp);
    }
    for (method, path) in deferred_shutdown {
        let resp = send_probe(harness.port(), &method, &path)
            .await
            .expect("shutdown probe request");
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
    let snapshot = Capabilities {
        schema: CAPABILITIES_SCHEMA,
        items,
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

    harness.shutdown().await;
}
