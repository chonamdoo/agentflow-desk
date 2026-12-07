#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_adr_lint::wiring_inventory::{ClientHttpCall, collect_repo_calls};
use af_desk_server::capability::match_route;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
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
    files: Vec<String>,
    reads_capability_api: bool,
}

impl ClientGuardIndex {
    fn from_dir(dir: &Path) -> Self {
        let mut files = Vec::new();
        collect_client_sources(dir, &mut files);
        let api_needles = [
            "snapshot.capabilities",
            "capabilityState(",
            "capabilities?.items",
            "capabilities.items",
        ];
        let reads_capability_api = files
            .iter()
            .any(|src| api_needles.iter().any(|needle| src.contains(needle)));
        Self {
            files,
            reads_capability_api,
        }
    }

    fn guards_capability(&self, cap_id: &str) -> bool {
        if !self.reads_capability_api {
            return false;
        }
        let quoted = format!("\"{cap_id}\"");
        let single_quoted = format!("'{cap_id}'");
        let variant = capability_enum_variant(cap_id);
        let enum_ref = format!("Capability::{variant}");
        self.files.iter().any(|src| {
            src.contains(&quoted) || src.contains(&single_quoted) || src.contains(&enum_ref)
        })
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

fn collect_client_sources(dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == "mock" || name_str == "generated" {
            continue;
        }
        if path.is_dir() {
            collect_client_sources(&path, out);
        } else if let Some(ext) = path.extension().and_then(|s| s.to_str())
            && matches!(ext, "rs" | "ts" | "tsx")
            && !name_str.contains(".test.")
            && !name_str.contains(".spec.")
            && let Ok(content) = fs::read_to_string(&path)
        {
            out.push(content);
        }
    }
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

async fn send_probe(port: u16, method: &str, path: &str) -> Result<(StatusCode, Value), String> {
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
    let is_sse = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.contains("text/event-stream"));
    if is_sse {
        return Ok((status, Value::Null));
    }

    let collected =
        tokio::time::timeout(Duration::from_millis(800), resp.into_body().collect()).await;
    let body_val = match collected {
        Ok(Ok(body)) => serde_json::from_slice(&body.to_bytes()).unwrap_or(Value::Null),
        _ => Value::Null,
    };
    Ok((status, body_val))
}

fn classify_probe_result(
    call: &ClientHttpCall,
    status: StatusCode,
    body: &Value,
    snapshot_items: &serde_json::Map<String, Value>,
    guards_capability: &dyn Fn(&str) -> bool,
) -> Option<String> {
    let error_code = body
        .get("error")
        .and_then(|e| e.get("code"))
        .and_then(Value::as_str);
    let error_msg = body
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str);
    let cap_id = body
        .get("error")
        .and_then(|e| e.get("capability"))
        .and_then(Value::as_str);

    if status == StatusCode::NOT_FOUND
        && error_code == Some("not_found")
        && error_msg == Some("Not found")
    {
        return Some("unrouted_404".to_string());
    }
    if status == StatusCode::METHOD_NOT_ALLOWED {
        return Some("method_not_allowed_405".to_string());
    }
    if status == StatusCode::INTERNAL_SERVER_ERROR {
        return Some("server_error_500".to_string());
    }
    if status == StatusCode::NOT_IMPLEMENTED || status == StatusCode::SERVICE_UNAVAILABLE {
        if error_code == Some("capability_unavailable")
            && let Some(cid) = cap_id
        {
            let concrete = instantiate_probe_path(&call.path);
            let hyper_method = Method::from_bytes(call.method.as_bytes()).ok();
            let row_matches = hyper_method
                .as_ref()
                .and_then(|m| match_route(m, &concrete))
                .is_some_and(|row| row.capability.id() == cid);
            let snapshot_unavailable = snapshot_items
                .get(cid)
                .and_then(|entry| entry.get("state"))
                .and_then(Value::as_str)
                == Some("unavailable");
            if !row_matches || !snapshot_unavailable {
                return Some(format!("capability_contract_mismatch:{cid}"));
            }
            if !guards_capability(cid) {
                return Some(format!("unguarded_capability:{cid}"));
            }
            return None;
        }
        return Some(format!("untracked_status_{}", status.as_u16()));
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
    assert!(
        gpui_calls.contains(&("GET", "/api/snapshot")),
        "missing gpui GET /api/snapshot"
    );
    assert!(
        gpui_calls.contains(&("POST", "/api/projects/{param}/self-improvement/refresh")),
        "missing gpui self-improvement refresh route"
    );
    assert!(
        web_calls.contains(&("GET", "/api/snapshot")),
        "missing web GET /api/snapshot"
    );
    assert!(
        web_calls.contains(&("POST", "/api/bots/templates/{param}/preview")),
        "missing web bot template preview route"
    );
    assert!(
        web_calls.contains(&("PUT", "/api/agent-config/file")),
        "missing web PUT /api/agent-config/file"
    );

    let gpui_guards =
        ClientGuardIndex::from_dir(&root.join("experiments/desk-gpui/crates/desk-gpui/src"));
    let web_guards = ClientGuardIndex::from_dir(&root.join("app/apps/web/src"));

    let harness = GateHarness::start().await;
    let (snap_status, snap_body) = send_probe(harness.port(), "GET", "/api/snapshot")
        .await
        .expect("snapshot probe");
    assert_eq!(snap_status, StatusCode::OK);
    let snapshot_items = snap_body["capabilities"]["items"]
        .as_object()
        .cloned()
        .expect("snapshot capabilities.items object");

    let mut observed_failures: BTreeMap<(String, String, String), String> = BTreeMap::new();
    let mut deferred_shutdown: Vec<ClientHttpCall> = Vec::new();
    for call in &calls {
        if call.path == "/api/shutdown" {
            deferred_shutdown.push(call.clone());
            continue;
        }
        let guard_index = if call.client == "gpui" {
            &gpui_guards
        } else {
            &web_guards
        };
        let (status, body) = send_probe(harness.port(), &call.method, &call.path)
            .await
            .expect("probe request");
        if let Some(reason) = classify_probe_result(call, status, &body, &snapshot_items, &|cid| {
            guard_index.guards_capability(cid)
        }) {
            observed_failures.insert(
                (call.client.clone(), call.method.clone(), call.path.clone()),
                reason,
            );
        }
    }

    for call in &deferred_shutdown {
        let guard_index = if call.client == "gpui" {
            &gpui_guards
        } else {
            &web_guards
        };
        let (status, body) = send_probe(harness.port(), &call.method, &call.path)
            .await
            .expect("shutdown probe request");
        if let Some(reason) = classify_probe_result(call, status, &body, &snapshot_items, &|cid| {
            guard_index.guards_capability(cid)
        }) {
            observed_failures.insert(
                (call.client.clone(), call.method.clone(), call.path.clone()),
                reason,
            );
        }
    }

    harness.shutdown().await;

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
    let mut snapshot = serde_json::Map::new();
    snapshot.insert(
        "bots.templates".to_string(),
        serde_json::json!({ "state": "unavailable", "reason": "not_built" }),
    );

    assert_eq!(
        classify_probe_result(
            &call,
            StatusCode::NOT_FOUND,
            &serde_json::json!({ "error": { "code": "not_found", "message": "Not found" } }),
            &snapshot,
            &|_| true
        ),
        Some("unrouted_404".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &call,
            StatusCode::NOT_FOUND,
            &serde_json::json!({ "error": { "code": "template_not_found", "message": "Missing" } }),
            &snapshot,
            &|_| true
        ),
        None
    );
    assert_eq!(
        classify_probe_result(
            &call,
            StatusCode::METHOD_NOT_ALLOWED,
            &Value::Null,
            &snapshot,
            &|_| true
        ),
        Some("method_not_allowed_405".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &call,
            StatusCode::INTERNAL_SERVER_ERROR,
            &Value::Null,
            &snapshot,
            &|_| true
        ),
        Some("server_error_500".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &call,
            StatusCode::NOT_IMPLEMENTED,
            &serde_json::json!({ "error": { "code": "other" } }),
            &snapshot,
            &|_| true
        ),
        Some("untracked_status_501".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &call,
            StatusCode::NOT_IMPLEMENTED,
            &serde_json::json!({ "error": { "code": "capability_unavailable", "capability": "bots.templates" } }),
            &serde_json::Map::new(),
            &|_| true
        ),
        Some("capability_contract_mismatch:bots.templates".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &call,
            StatusCode::NOT_IMPLEMENTED,
            &serde_json::json!({ "error": { "code": "capability_unavailable", "capability": "bots.templates" } }),
            &snapshot,
            &|_| false
        ),
        Some("unguarded_capability:bots.templates".to_string())
    );
    assert_eq!(
        classify_probe_result(
            &call,
            StatusCode::NOT_IMPLEMENTED,
            &serde_json::json!({ "error": { "code": "capability_unavailable", "capability": "bots.templates" } }),
            &snapshot,
            &|cid| cid == "bots.templates"
        ),
        None
    );
}
