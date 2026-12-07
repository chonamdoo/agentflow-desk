#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_adr_lint::wiring_inventory::{
    ClientHttpCall, collect_client_capability_guards, collect_repo_calls,
};
use af_desk_server::capability::{match_route, rows};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_protocol::capabilities::{
    CAPABILITIES_SCHEMA, CAPABILITY_UNAVAILABLE_CODE, Capabilities, CapabilityId, CapabilityState,
    CapabilityUnavailableErrorBody,
};
use af_protocol::host_mode::HostStatusResponse;
use http_body_util::BodyExt;
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::Value;
use tokio::net::TcpStream;

const TOKEN: &str = "g1-wiring-gate-token-0123456789abcdef";
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const PENDING_PATH: &str = "tools/g1-wiring-pending.txt";
static SEQ: AtomicU64 = AtomicU64::new(1);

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

    async fn shutdown(self) {
        self.server.shutdown().await;
        drop(self.guard);
    }
}

struct ClientGuardIndex {
    client: &'static str,
    guarded_tokens: BTreeSet<String>,
}

impl ClientGuardIndex {
    fn from_repo(repo_root: &Path, client: &'static str) -> Self {
        let guarded_tokens =
            collect_client_capability_guards(repo_root, client).expect("collect capability guards");
        Self {
            client,
            guarded_tokens,
        }
    }

    fn guards_capability(&self, cap_id: &str) -> bool {
        if self.client == "gpui" {
            let variant = capability_enum_variant(cap_id);
            self.guarded_tokens
                .contains(&format!("CapabilityId::{variant}"))
        } else {
            self.guarded_tokens.contains(cap_id)
        }
    }
}

fn capability_enum_variant(cap_id: &str) -> String {
    cap_id
        .split(['.', '_'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut seg = first.to_ascii_uppercase().to_string();
                    seg.push_str(chars.as_str());
                    seg
                }
                None => String::new(),
            }
        })
        .collect()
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
    let body_bytes = if matches!(hyper_method, Method::GET | Method::HEAD | Method::DELETE) {
        Vec::new()
    } else if hyper_method == Method::POST && concrete == "/api/qa/browser/sessions" {
        br#"{"preset":"invalid"}"#.to_vec()
    } else {
        b"{}".to_vec()
    };
    let req = Request::builder()
        .method(hyper_method)
        .uri(&concrete)
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(http_body_util::Full::new(bytes::Bytes::from(body_bytes)))
        .map_err(|e| format!("build request error: {e}"))?;

    let resp = tokio::time::timeout(PROBE_TIMEOUT, sender.send_request(req))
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
    guards_capability: &dyn Fn(&str) -> bool,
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
            if !guards_capability(&cap_err.capability) {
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
        && !guards_capability(runtime_cap)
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

#[tokio::test]
async fn g1_client_server_wiring_and_capability_gate() {
    let root = repo_root();
    let calls = collect_repo_calls(&root).expect("collect repo HTTP calls");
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
        ("POST", "/api/bots/templates/{param}/preview"),
        ("PUT", "/api/agent-config/file"),
        ("GET", "/api/bots/{param}/computer/stream"),
        ("POST", "/api/af/gc"),
    ] {
        assert!(web_calls.contains(&required), "missing web {required:?}");
    }

    let gpui_guards = ClientGuardIndex::from_repo(&root, "gpui");
    let web_guards = ClientGuardIndex::from_repo(&root, "web");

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
        let guard_index = if call.client == "gpui" {
            &gpui_guards
        } else {
            &web_guards
        };
        if let Some(reason) = classify_probe_result(call, resp, &snapshot_caps, &|cid| {
            guard_index.guards_capability(cid)
        }) {
            observed_failures.insert(
                (call.client.clone(), call.method.clone(), call.path.clone()),
                reason,
            );
        }
    }

    let pending = load_pending_list(&root);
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

    assert!(
        unexpected.is_empty() && stale.is_empty(),
        "G1 wiring gate drift detected.\nUnexpected or changed failures ({}):\n{}\nStale pending entries that now pass or changed ({}):\n{}",
        unexpected.len(),
        unexpected.join("\n"),
        stale.len(),
        stale.join("\n")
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
            reason: af_protocol::capabilities::CapabilityUnavailableReason::NotBuilt,
        },
    );
    items.insert(
        "qa.ios_simulator_input".to_string(),
        CapabilityState::Unavailable {
            reason: af_protocol::capabilities::CapabilityUnavailableReason::NotBuilt,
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
            &|_| true
        ),
        Some("unrouted_404".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &call,
            &make_resp(StatusCode::NOT_FOUND, Err("invalid json".to_string())),
            &snapshot,
            &|_| true
        ),
        Some("non_json_404".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &call,
            &make_resp(StatusCode::METHOD_NOT_ALLOWED, Ok(Value::Null)),
            &snapshot,
            &|_| true
        ),
        Some("method_not_allowed_405".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &call,
            &make_resp(StatusCode::BAD_GATEWAY, Ok(Value::Null)),
            &snapshot,
            &|_| true
        ),
        Some("server_error_502".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &call,
            &make_resp(StatusCode::OK, Err("eof".to_string())),
            &snapshot,
            &|_| true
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
            &|_| false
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
            &|cid| cid == "bots.templates"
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
            &|cid| cid == "qa.ios_simulator_input"
        ),
        None
    );
}
