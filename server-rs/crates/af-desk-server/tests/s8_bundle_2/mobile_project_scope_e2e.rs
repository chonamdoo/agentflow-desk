#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_adr_lint::wiring_inventory::{
    ClientHttpCall, collect_rust_repo_calls, collect_web_repo_calls,
};
use af_desk_db::write::sha256_lower_hex;
use af_desk_server::auth::{is_cds_denied_path, is_cds_denied_path_with_flags};
use af_desk_server::capability::{Verb, rows as capability_rows};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::mobile_project_scope::{
    MOBILE_READ_ROUTE_POLICIES, MobileReadScopePolicy, REALTIME_EVENT_POLICIES,
    REALTIME_EVENT_PREFIX_POLICIES, classify_mobile_read_route, realtime_event_policy,
    realtime_frame_policy,
};
use af_desk_server::mobile_project_writes::{
    MOBILE_WRITE_ROUTE_POLICIES, MobileWriteScopePolicy, classify_mobile_write_route,
    is_denied_when_project_scoped,
};
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use futures_util::{SinkExt, StreamExt, future::join_all};
use http::{HeaderMap, Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, Semaphore};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const VALID_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01";

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("repo root")
}

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-2616-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

const PHONES: [(&str, &str, &[&str]); 5] = [
    ("cds_2616_alpha_std", "mobile:standard", &["proj-alpha"]),
    ("cds_2616_alpha_ro", "mobile:readonly", &["proj-alpha"]),
    ("cds_2616_pub_alpha_std", "mobile:standard", &["pub-alpha"]),
    ("cds_2616_pub_alpha_ro", "mobile:readonly", &["pub-alpha"]),
    ("cds_2616_unrestricted", "mobile:standard", &[]),
];

fn write_phones(data_dir: &Path, port: u16) {
    let devices: Vec<Value> = PHONES
        .iter()
        .chain([&MULTI_PHONE, &NEIGHBOUR_PHONE])
        .map(|(token, scope, projects)| {
            json!({
                "id": format!("dev-{token}"),
                "tokenHash": sha256_lower_hex(token.as_bytes()),
                "label": format!("Phone {token}"),
                "scope": scope,
                "boundHost": format!("127.0.0.1:{port}"),
                "expiresAt": "2099-01-01T00:00:00Z",
                "projectIds": projects
            })
        })
        .collect();
    fs::write(
        data_dir.join("remote-access.json"),
        json!({ "devices": devices }).to_string(),
    )
    .expect("write remote-access");
}

fn test_config(label: &str, port: u16, lock_dir: PathBuf, data_dir: PathBuf) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.9.0-2616".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: format!("inst-2616-{label}"),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
    }
}

async fn start_test_server(
    label: &str,
) -> (
    u16,
    PathBuf,
    PathBuf,
    Arc<ServerState>,
    tokio::task::JoinHandle<()>,
) {
    start_test_server_prepared(label, |_, _| {}).await
}

async fn start_test_server_prepared(
    label: &str,
    prepare: impl FnOnce(&Path, &Path),
) -> (
    u16,
    PathBuf,
    PathBuf,
    Arc<ServerState>,
    tokio::task::JoinHandle<()>,
) {
    let root = temp_dir(label);
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    prepare(&root, &data_dir);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    write_phones(&data_dir, port);
    let cfg = test_config(label, port, lock_dir, data_dir.clone());
    let state = Arc::new(
        ServerState::from_config(cfg, port, None)
            .await
            .expect("from_config"),
    );
    let signals = ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state);
    let srv_task = tokio::spawn(async move {
        let _ = serve_with_signals(listener, srv_state, signals).await;
    });
    (port, root, data_dir, state, srv_task)
}

struct HttpPool {
    port: u16,
    idle: Mutex<Vec<hyper::client::conn::http1::SendRequest<Full<bytes::Bytes>>>>,
}

impl HttpPool {
    fn new(port: u16) -> Self {
        Self {
            port,
            idle: Mutex::new(Vec::new()),
        }
    }

    async fn send_raw(
        &self,
        bearer: Option<&str>,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> (StatusCode, Vec<u8>) {
        let mut sender = loop {
            let cached = self.idle.lock().await.pop();
            if let Some(mut s) = cached {
                if s.ready().await.is_ok() {
                    break s;
                }
                continue;
            }
            let stream = TcpStream::connect(("127.0.0.1", self.port))
                .await
                .expect("connect");
            let io = TokioIo::new(stream);
            let (s, conn) = hyper::client::conn::http1::handshake(io)
                .await
                .expect("handshake");
            tokio::spawn(async move {
                let _ = conn.await;
            });
            break s;
        };
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.port));
        if let Some(token) = bearer {
            builder = builder.header("authorization", format!("Bearer {token}"));
        }
        let bytes = match body {
            Some(v) => {
                builder = builder.header("content-type", "application/json");
                serde_json::to_vec(v).expect("encode json")
            }
            None => Vec::new(),
        };
        let req = builder
            .body(Full::new(bytes::Bytes::from(bytes)))
            .expect("build req");
        let resp = sender.send_request(req).await.expect("send req");
        let status = resp.status();
        let close = resp
            .headers()
            .get(http::header::CONNECTION)
            .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"close"));
        let collected = resp
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes()
            .to_vec();
        if !close && body.is_none() {
            self.idle.lock().await.push(sender);
        }
        (status, collected)
    }

    async fn send_json(
        &self,
        bearer: &str,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> (StatusCode, Value, String) {
        let (status, bytes) = self.send_raw(Some(bearer), method, path, body).await;
        let raw = String::from_utf8_lossy(&bytes).into_owned();
        let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, parsed, raw)
    }
}

fn cached_all_repo_calls() -> &'static [ClientHttpCall] {
    static CALLS: OnceLock<Vec<ClientHttpCall>> = OnceLock::new();
    CALLS
        .get_or_init(|| {
            let root = repo_root();
            let (rust_calls, web_calls) = std::thread::scope(|s| {
                let rust_job = s.spawn(|| collect_rust_repo_calls(&root));
                let web_calls = collect_web_repo_calls(&root).expect("collect web calls");
                let rust_calls = rust_job
                    .join()
                    .expect("rust scan thread")
                    .expect("collect rust calls");
                (rust_calls, web_calls)
            });
            let mut seen: BTreeMap<(String, String, String), ClientHttpCall> = BTreeMap::new();
            for call in rust_calls.into_iter().chain(web_calls) {
                let key = (call.client.clone(), call.method.clone(), call.path.clone());
                seen.entry(key)
                    .and_modify(|existing| {
                        if (&call.source_file, call.line) < (&existing.source_file, existing.line) {
                            *existing = call.clone();
                        }
                    })
                    .or_insert(call);
            }
            seen.into_values().collect()
        })
        .as_slice()
}

fn scan_server_route_reads_file(file: &Path) -> Vec<(String, String)> {
    let source = strip_cfg_test_items(&fs::read_to_string(file).expect("read source"));
    let file_name = file.to_string_lossy().into_owned();
    let mut found = Vec::new();
    for marker in ["path == \"/", "trimmed == \"/"] {
        for (at, _) in source.match_indices(marker) {
            let literal = source[at + marker.len() - 1..]
                .split('"')
                .next()
                .expect("route literal");
            let before = source[..at].rsplit([';', '{', '}']).next().unwrap_or("");
            let after = source[at..].split(['{', ';']).next().unwrap_or("");
            let mentions = |verb: &str| {
                let token = format!("Method::{verb}");
                before.contains(&token) || after.contains(&token)
            };
            if ["POST", "PUT", "PATCH", "DELETE"].into_iter().any(mentions)
                && !["GET", "HEAD"].into_iter().any(mentions)
            {
                continue;
            }
            let is_absolute = source[..at].ends_with("decoded_");
            let route = if is_absolute || literal == "/api" || literal.starts_with("/api/") {
                literal.to_string()
            } else {
                format!("/api{literal}")
            };
            if literal == "/" || !route.starts_with("/api/") {
                continue;
            }
            found.push((route, file_name.clone()));
        }
    }
    found
}

fn cached_server_route_reads() -> &'static BTreeMap<String, String> {
    static READS: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    READS.get_or_init(|| {
        let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        collect_server_route_reads(&src_dir)
    })
}

async fn send_raw(
    port: u16,
    bearer: Option<&str>,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> (StatusCode, Vec<u8>) {
    let (status, _, bytes) = send_with_tags(port, bearer, method, path, body, &[]).await;
    (status, bytes)
}

async fn send_with_tags(
    port: u16,
    bearer: Option<&str>,
    method: &str,
    path: &str,
    body: Option<&Value>,
    if_none_match: &[&str],
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"));
    if let Some(token) = bearer {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    for tag in if_none_match {
        builder = builder.header("if-none-match", *tag);
    }
    let bytes = match body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            serde_json::to_vec(v).expect("encode json")
        }
        None => Vec::new(),
    };
    let req = builder
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build req");
    let resp = sender.send_request(req).await.expect("send req");
    let status = resp.status();
    let headers = resp.headers().clone();
    let collected = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes()
        .to_vec();
    (status, headers, collected)
}

async fn send_json(
    port: u16,
    bearer: &str,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> (StatusCode, Value, String) {
    let (status, bytes) = send_raw(port, Some(bearer), method, path, body).await;
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed, raw)
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "tests") {
                continue;
            }
            collect_rs_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !name.ends_with("_tests.rs") && name != "test_support.rs" {
                out.push(path);
            }
        }
    }
}

fn skip_source_token(source: &str, at: usize) -> usize {
    let rest = &source[at..];
    if rest.starts_with("//") {
        return rest.find('\n').map_or(source.len(), |end| at + end);
    }
    if rest.starts_with("/*") {
        return rest.find("*/").map_or(source.len(), |end| at + end + 2);
    }
    let bytes = source.as_bytes();
    let in_word = at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_');
    let prefix = usize::from(bytes[at] == b'b');
    let raw = bytes.get(at + prefix) == Some(&b'r');
    let hashes = if raw {
        rest[prefix + 1..]
            .bytes()
            .take_while(|b| *b == b'#')
            .count()
    } else {
        0
    };
    let quote = at + prefix + usize::from(raw) + hashes;
    if bytes.get(quote) == Some(&b'"') && (quote == at || !in_word) {
        if raw {
            let close = format!("\"{}", "#".repeat(hashes));
            return source[quote + 1..]
                .find(&close)
                .map_or(source.len(), |end| quote + 1 + end + close.len());
        }
        let mut end = quote + 1;
        while end < bytes.len() && bytes[end] != b'"' {
            end += if bytes[end] == b'\\' { 2 } else { 1 };
        }
        return (end + 1).min(source.len());
    }
    let width = rest.chars().next().map_or(1, char::len_utf8);
    if bytes[at] == b'\'' {
        if bytes.get(at + 1) == Some(&b'\\') {
            return source[(at + 3).min(source.len())..]
                .find('\'')
                .map_or(source.len(), |end| at + 3 + end + 1);
        }
        let inner = rest[1..].chars().next().map_or(1, char::len_utf8);
        if bytes.get(at + 1 + inner) == Some(&b'\'') {
            return at + inner + 2;
        }
    }
    at + width
}

fn source_item_end(source: &str, from: usize) -> usize {
    let bytes = source.as_bytes();
    let mut depth = 0usize;
    let mut at = from;
    while at < bytes.len() {
        match bytes[at] {
            b'{' | b'(' | b'[' => depth += 1,
            b'}' | b')' | b']' if depth == 0 => return at,
            b'}' | b')' | b']' => {
                depth -= 1;
                if depth == 0 && bytes[at] == b'}' {
                    return at + 1;
                }
            }
            b';' | b',' if depth == 0 => return at + 1,
            _ => {}
        }
        at = skip_source_token(source, at);
    }
    source.len()
}

fn strip_cfg_test_items(source: &str) -> String {
    const ATTRIBUTE: &str = "#[cfg(test)]";
    let mut kept = String::with_capacity(source.len());
    let mut from = 0;
    let mut search = 0;
    while let Some(found) = source[search..].find(ATTRIBUTE) {
        let start = search + found;
        search = start + ATTRIBUTE.len();
        let line = source[..start].rfind('\n').map_or(0, |at| at + 1);
        if start < from || !source[line..start].trim().is_empty() {
            continue;
        }
        kept.push_str(&source[from..start]);
        let mut item = search;
        loop {
            let blank = source[item..].len() - source[item..].trim_start().len();
            if !source[item + blank..].starts_with("#[") {
                break;
            }
            let mut depth = 0usize;
            item += blank + 1;
            loop {
                match source.as_bytes()[item] {
                    b'[' => depth += 1,
                    b']' => depth -= 1,
                    _ => {}
                }
                item = skip_source_token(source, item);
                if depth == 0 {
                    break;
                }
            }
        }
        from = source_item_end(source, item);
        search = from;
    }
    kept.push_str(&source[from..]);
    kept
}

#[test]
fn cfg_test_stripping_drops_only_the_annotated_item() {
    let source = r##"
fn before() { emit("a.before"); }
#[cfg(test)]
use one::{Two, Three};
#[cfg(test)]
#[derive(Debug, Clone)]
struct Only<'a> { text: &'a str }
fn middle<'a>(value: &'a str) { emit("a.middle"); }
impl Thing {
    #[cfg(test)]
    fn probe() {
        let _ = ("}", r#""}"#, b"}", '}', '\'', '"', '\u{7d}'); /* } */ // }
        emit("a.in_probe");
    }
    fn real() { emit("a.real"); }
}
#[cfg(test)]
mod tests { fn t() { emit("a.in_tests"); } }
fn after() { emit("a.after"); }
"##;
    assert_eq!(
        extract_quoted_dot_tokens(&strip_cfg_test_items(source)),
        ["a.before", "a.middle", "a.real", "a.after"]
    );
}

fn extract_quoted_dot_tokens(snippet: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = snippet.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let start = i + 1;
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                i += 1;
            }
            if i < bytes.len() {
                let candidate = &snippet[start..i];
                if candidate.contains('.')
                    && !candidate.starts_with('.')
                    && !candidate.ends_with('.')
                    && candidate.bytes().all(|b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.'
                    })
                {
                    out.push(candidate.to_string());
                }
            }
        }
        i += 1;
    }
    out
}

fn extract_frame_type(snippet: &str) -> Option<String> {
    let idx = snippet.find("\"type\"")?;
    let rest = &snippet[idx + 6..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    let after = after.strip_prefix('"')?;
    let end = after.find('"')?;
    let val = &after[..end];
    if !val.is_empty()
        && val
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        Some(val.to_string())
    } else {
        None
    }
}

const EVENT_WRITERS: [(&str, usize); 5] = [
    ("append_event", 1),
    ("append_event_on_conn", 2),
    ("append_serialized_event_on_conn", 2),
    ("publish_ephemeral_event", 0),
    ("publish_event", 1),
];

const DYNAMIC_EVENT_SITES: &[(&str, &str)] = &[
    ("af-desk-db-bots/src/bot_browser_db.rs", "event_type"),
    ("af-desk-db-bots/src/bot_capability_switches.rs", "event"),
    ("af-desk-db-bots/src/bot_workflows.rs", "ev_n"),
    ("af-desk-db-access/src/channel_tickets.rs", "event_type"),
    ("af-desk-db-access/src/connectors.rs", "event_kind"),
    (
        "af-desk-db-access/src/personal_connections/actions.rs",
        "&format!(\"personal_action.{}\", entry.event_kind)",
    ),
    ("af-desk-db-access/src/remote_trust.rs", "event_type"),
    ("af-desk-db-core/src/handle.rs", "event_type"),
    ("af-desk-db-core/src/handle.rs", "event_type"),
    (
        "af-desk-db-bots/src/workflow_routine_webhook.rs",
        "event_name",
    ),
    ("af-desk-db/src/write.rs", "&etype"),
    ("af-desk-db/src/write.rs", "ev"),
    ("af-desk-db-bots/src/write_bots.rs", "bot_event_type"),
    ("af-desk-db-bots/src/write_bots.rs", "bot_event_type"),
    ("af-desk-db-bots/src/write_bots.rs", "wf_event"),
    (
        "af-desk-db-sessions/src/secret_requests.rs",
        "SECRET_REQUEST_EVENT_UPDATED",
    ),
    (
        "af-desk-db-sessions/src/secret_requests.rs",
        "SECRET_REQUEST_EVENT_UPDATED",
    ),
    (
        "af-desk-db-sessions/src/secret_requests.rs",
        "SECRET_REQUEST_EVENT_UPDATED",
    ),
    (
        "af-desk-db-sessions/src/secret_requests.rs",
        "SECRET_REQUEST_EVENT_UPDATED",
    ),
    (
        "af-desk-db-sessions/src/secret_requests.rs",
        "SECRET_REQUEST_EVENT_UPDATED",
    ),
    (
        "af-desk-db-sessions/src/secret_requests.rs",
        "SECRET_REQUEST_EVENT_UPDATED",
    ),
    (
        "af-desk-db-sessions/src/secret_requests.rs",
        "SECRET_REQUEST_EVENT_UPDATED",
    ),
    (
        "af-desk-db-sessions/src/secret_requests.rs",
        "SECRET_REQUEST_EVENT_UPDATED",
    ),
    (
        "af-desk-db-sessions/src/secret_requests.rs",
        "SECRET_REQUEST_EVENT_UPDATED",
    ),
    (
        "af-desk-db-sessions/src/session_flow.rs",
        "SESSION_FLOW_EVENT_UPDATED",
    ),
    ("af-desk-db-base/src/write_realtime.rs", "input.event_type"),
    ("af-desk-server/src/event_hub.rs", "&ev.event_type"),
    (
        "af-desk-server/src/policy_shadow.rs",
        "POLICY_SHADOW_MISMATCH_EVENT_TYPE",
    ),
    (
        "af-desk-server/src/policy_shadow.rs",
        "POLICY_SHADOW_MISMATCH_EVENT_TYPE",
    ),
    ("af-desk-server/src/session_runner.rs", "event_type"),
    ("af-desk-server/src/session_runner.rs", "event_type"),
    (
        "af-desk-server/src/session_runner/live_tool_calls.rs",
        "&format!(\"agent.{phase}\")",
    ),
];

const DYNAMIC_FRAME_SITES: &[(&str, &str)] = &[
    ("af-desk-server/src/features/browser_live/mod.rs", "frame"),
    ("af-desk-server/src/features/browser_live/mod.rs", "frame"),
    (
        "af-desk-server/src/features/live_surface_bridges/mod.rs",
        "headerframe.payload",
    ),
    (
        "af-desk-server/src/orchestration/pm_work.rs",
        "updated_frame(snapshot, revision, now)",
    ),
    ("af-desk-server/src/server.rs", "frame"),
];

fn unlisted_sites(found: Vec<(String, String)>, listed: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut listed = listed.to_vec();
    found
        .into_iter()
        .filter(|(file, name)| {
            let known = listed
                .iter()
                .position(|site| *site == (file.as_str(), name.as_str()));
            known.map(|at| listed.swap_remove(at)).is_none()
        })
        .collect()
}

const NAMES_THAT_ARE_NOT_EVENTS: &[&str] = &[
    "af.attach",
    "af.delegate",
    "af.lsp.install_proposal",
    "af.personal_effect.v1",
    "af.progress",
    "af.secret.request",
    "automation.lock",
    "bot.document_draft.created",
    "bot.genui_submission",
    "bot.genui_submitted",
    "bots.bot_id",
    "bots.kind",
    "bots.slug",
    "connector.ops.read",
    "deliverable.invalid",
    "github.com",
    "github.token",
    "host.reviewer_auth",
    "host.reviewers",
    "issue.invalid",
    "personal_assist.access_revoked",
    "personal_assist.connector_read",
    "personal_assist.persisted_credentials",
    "personal_assist.scheduled_reads",
    "personal_assist.style_changed",
    "personal_assist.web_handoff",
    "personal_assist.web_read",
    "policy.max_plan_revs",
    "policy.review_rounds_max",
    "project.read",
    "provider.token",
    "providers.allowlist",
    "providers.default",
    "providers.disabled",
    "providers.fallbacks",
    "providers.projects",
    "qa.read",
    "remote.encrypted",
    "remote.origin.url",
    "session.end",
    "session.finished",
    "session.idle",
];

fn call_args(source: &str, open: usize) -> Vec<&str> {
    let bytes = source.as_bytes();
    let mut args = Vec::new();
    let mut depth = 0usize;
    let mut from = open + 1;
    let mut at = open;
    while at < bytes.len() {
        match bytes[at] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    args.push(source[from..at].trim());
                    break;
                }
            }
            b',' if depth == 1 => {
                args.push(source[from..at].trim());
                from = at + 1;
            }
            _ => {}
        }
        at = skip_source_token(source, at);
    }
    args
}

fn event_name_expressions(source: &str) -> Vec<String> {
    let mut names = Vec::new();
    for (writer, name_at) in EVENT_WRITERS {
        let call = format!("{writer}(");
        for (at, _) in source.match_indices(&call) {
            let before = &source[..at];
            let is_other_name = before.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
            if is_other_name || before.ends_with("fn ") {
                continue;
            }
            let args = call_args(source, at + call.len() - 1);
            names.push(args.get(name_at).copied().unwrap_or_default().to_string());
        }
    }
    for (at, _) in source.match_indices("INTO events") {
        let sql_end = at + source[at..].find('"').expect("end of the insert");
        let sql = source[at..sql_end].replace('\'', "\"");
        if !extract_quoted_dot_tokens(&sql).is_empty() {
            names.push(sql);
            continue;
        }
        let params = sql_end + source[sql_end..].find("params![").expect("insert params");
        let args = call_args(source, params + "params!".len());
        names.push(args.get(1).copied().unwrap_or_default().to_string());
    }
    names
}

#[test]
fn event_names_are_read_from_every_kind_of_writer_call() {
    let source = r#"
fn append_event(a: u8, name: &str) {}
fn writes() {
    db.append_event(Some("a.not_a_name"), "a.one", &json!({"type": "a.nested"}));
    append_serialized_event_on_conn(tx, None, if sent { "b.sent" } else { "b.deleted" }, &body)?;
    append_event_on_conn(tx, None, later, &body)?;
    hub.publish_ephemeral_event("c.live", None, None, body);
    tx.execute("INSERT INTO events (type, ts) VALUES ('d.raw', ?1)", params![now])?;
    tx.execute("INSERT INTO events (session_id, type) VALUES (?1, ?2)", params![sid, kind])?;
}
"#;
    let names = event_name_expressions(source);
    let found: Vec<String> = names
        .iter()
        .flat_map(|name| extract_quoted_dot_tokens(name))
        .collect();
    assert_eq!(found, ["a.one", "b.sent", "b.deleted", "c.live", "d.raw"]);
    let dynamic: Vec<&String> = names
        .iter()
        .filter(|name| extract_quoted_dot_tokens(name).is_empty())
        .collect();
    assert_eq!(dynamic, ["later", "kind"]);
}

#[test]
fn exhaustive_realtime_events_and_frames_declare_project_scope_policy() {
    let crates = repo_root().join("server-rs/crates");
    let mut files = Vec::new();
    collect_rs_files(&crates.join("af-desk-db/src"), &mut files);
    if let Ok(entries) = fs::read_dir(&crates) {
        let mut sibling_dirs: Vec<_> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with("af-desk-db-") {
                    let src = entry.path().join("src");
                    if src.is_dir() {
                        return Some(src);
                    }
                }
                None
            })
            .collect();
        sibling_dirs.sort();
        for dir in sibling_dirs {
            collect_rs_files(&dir, &mut files);
        }
    }
    collect_rs_files(&crates.join("af-desk-server/src"), &mut files);
    files.retain(|file| !file.ends_with("tests.rs"));
    files.sort();

    let mut discovered_events = BTreeSet::new();
    let mut discovered_frames = BTreeSet::new();
    let mut dynamic_sites = Vec::new();
    let mut dynamic_frames = Vec::new();
    let mut direct_senders = BTreeSet::new();
    let mut literals = BTreeMap::new();

    for file in &files {
        let content = fs::read_to_string(file).expect("read rs");
        let prod = strip_cfg_test_items(&content);
        let rel = file
            .strip_prefix(&crates)
            .expect("rel path")
            .to_string_lossy()
            .replace('\\', "/");

        for name in event_name_expressions(&prod) {
            let tokens = extract_quoted_dot_tokens(&name);
            if tokens.is_empty() {
                dynamic_sites.push((rel.clone(), name));
            }
            discovered_events.extend(tokens);
        }
        for (at, call) in prod.match_indices("publish_frame(") {
            if prod[..at].ends_with("fn ") {
                continue;
            }
            let frame = call_args(&prod, at + call.len() - 1).concat();
            match extract_frame_type(&frame) {
                Some(frame_type) => {
                    discovered_frames.insert(frame_type);
                }
                None => dynamic_frames.push((rel.clone(), frame)),
            }
        }
        for sender in ["events_tx.send(", "ephemeral_tx.send(", "frame_tx.send("] {
            if prod.contains(sender) {
                direct_senders.insert(rel.clone());
            }
        }
        for literal in extract_quoted_dot_tokens(&prod.replace('\'', "\"")) {
            literals.entry(literal).or_insert_with(|| rel.clone());
        }
    }

    assert!(
        discovered_events.len() >= 100,
        "expected >= 100 discovered events, got {}",
        discovered_events.len()
    );
    assert!(
        discovered_events.contains("qa.evidence.submitted"),
        "scanner must discover qa.evidence.submitted"
    );
    for known in ["room.policy_stopped", "agent.thread.started"] {
        assert!(
            discovered_events.contains(known),
            "scanner must read past test-only items and raw inserts to {known}"
        );
    }

    let missing_events: Vec<String> = discovered_events
        .iter()
        .filter(|ev| realtime_event_policy(ev).is_none())
        .cloned()
        .collect();
    assert!(
        missing_events.is_empty(),
        "realtime events missing project-scope policy in MOBILE/REALTIME_EVENT_POLICIES: {missing_events:?}"
    );

    let missing_frames: Vec<String> = discovered_frames
        .iter()
        .filter(|ft| realtime_frame_policy(ft).is_none())
        .cloned()
        .collect();
    assert!(
        missing_frames.is_empty(),
        "realtime WS frames missing project-scope policy in REALTIME_FRAME_POLICIES: {missing_frames:?}"
    );

    let unlisted_events = unlisted_sites(dynamic_sites, DYNAMIC_EVENT_SITES);
    assert!(
        unlisted_events.is_empty(),
        "audit every event written under a variable name, then list it in DYNAMIC_EVENT_SITES: {unlisted_events:?}"
    );
    let unlisted_frames = unlisted_sites(dynamic_frames, DYNAMIC_FRAME_SITES);
    assert!(
        unlisted_frames.is_empty(),
        "audit every frame sent without a literal type, then list it in DYNAMIC_FRAME_SITES: {unlisted_frames:?}"
    );
    assert_eq!(
        direct_senders,
        BTreeSet::from(["af-desk-server/src/event_hub.rs".to_string()]),
        "realtime messages must go through the audited publishers"
    );
    let families: BTreeSet<&str> = REALTIME_EVENT_POLICIES
        .iter()
        .chain(REALTIME_EVENT_PREFIX_POLICIES)
        .filter_map(|entry| entry.event_type.split('.').next())
        .collect();
    let undecided: Vec<(&String, &String)> = literals
        .iter()
        .filter(|(name, _)| {
            let is_file = ["json", "jsonl", "toml", "kts", "gradle", "sock", "md"]
                .iter()
                .any(|suffix| name.ends_with(&format!(".{suffix}")));
            let family = name.split('.').next().unwrap_or_default();
            !is_file
                && families.contains(family)
                && realtime_event_policy(name).is_none()
                && !NAMES_THAT_ARE_NOT_EVENTS.contains(&name.as_str())
        })
        .collect();
    assert!(
        undecided.is_empty(),
        "give each event a policy in REALTIME_EVENT_POLICIES, or list a name that is never sent in NAMES_THAT_ARE_NOT_EVENTS: {undecided:?}"
    );

    for dynamic_event in [
        "policy.shadow.mismatch",
        "personal_action.proposed",
        "personal_action.executed",
        "bot.run.completed",
        "bot.run.failed",
        "bot.run.cancelled",
        "bot.chat.progress",
        "agent.turn.progress",
        "agent.item.started",
        "agent.item.updated",
        "agent.item.completed",
        "room.progress",
        "workflow.definition.created",
        "workflow.definition.updated",
        "workflow.step.completed",
        "workflow.step.failed",
        "automation.run.completed",
        "automation.run.failed",
        "automation.run.cancelled",
        "connector.created",
        "connector.updated",
        "channel_ticket.delivery_completed",
        "channel_ticket.delivery_failed",
        "remote.work_lease.result",
        "remote.work_lease.expired",
        "remote.work_lease.unknown",
    ] {
        assert!(
            realtime_event_policy(dynamic_event).is_some(),
            "dynamic event {dynamic_event} must have an explicit policy"
        );
    }
}

fn materialize_route_pattern(pattern: &str) -> String {
    pattern
        .replace("{param}", "sample-id")
        .replace("**", "sample/sub")
        .replace('*', "sample-id")
}

fn collect_server_route_reads(src_dir: &Path) -> BTreeMap<String, String> {
    let mut files = Vec::new();
    collect_rs_files(src_dir, &mut files);
    files.sort();
    let chunk_size = files.len().div_ceil(4).max(1);
    let partials: Vec<Vec<(String, String)>> = std::thread::scope(|s| {
        let mut handles = Vec::new();
        let mut chunks = files.chunks(chunk_size);
        let first = chunks.next();
        for chunk in chunks {
            handles.push(s.spawn(move || {
                chunk
                    .iter()
                    .flat_map(|file| scan_server_route_reads_file(file))
                    .collect::<Vec<_>>()
            }));
        }
        let mut all = Vec::new();
        if let Some(chunk) = first {
            all.push(
                chunk
                    .iter()
                    .flat_map(|file| scan_server_route_reads_file(file))
                    .collect::<Vec<_>>(),
            );
        }
        for handle in handles {
            all.push(handle.join().expect("server route scan thread"));
        }
        all
    });
    let mut out = BTreeMap::new();
    for part in partials {
        for (route, file_name) in part {
            out.entry(route).or_insert(file_name);
        }
    }
    out
}

#[test]
fn exhaustive_mobile_read_routes_declare_project_scope_policy() {
    let (calls, server_reads) = std::thread::scope(|s| {
        let calls_job = s.spawn(cached_all_repo_calls);
        let server_reads = cached_server_route_reads();
        let calls = calls_job.join().expect("repo calls scan thread");
        (calls, server_reads)
    });

    let mut seen_patterns = BTreeSet::new();
    for entry in MOBILE_READ_ROUTE_POLICIES {
        assert!(
            seen_patterns.insert(entry.pattern),
            "duplicate pattern in MOBILE_READ_ROUTE_POLICIES: {}",
            entry.pattern
        );
        match entry.policy {
            MobileReadScopePolicy::DeniedForMobile => {
                for scope in ["mobile:standard", "mobile:readonly"] {
                    assert!(
                        is_cds_denied_path(&Method::GET, entry.sample_path, scope),
                        "DeniedForMobile route {} (sample {}) must be denied by is_cds_denied_path for {scope}",
                        entry.pattern,
                        entry.sample_path
                    );
                }
            }
            MobileReadScopePolicy::DeniedWhenProjectScoped => {
                for scope in ["mobile:standard", "mobile:readonly"] {
                    assert!(
                        !is_cds_denied_path(&Method::GET, entry.sample_path, scope),
                        "{} must stay open to a {scope} session without a project limit",
                        entry.pattern
                    );
                }
            }
            MobileReadScopePolicy::OwnerOnlyInHandler
            | MobileReadScopePolicy::ProjectScopedFilter
            | MobileReadScopePolicy::ProjectScopedResource
            | MobileReadScopePolicy::GlobalSafeNoProjectData => {}
        }
    }

    assert!(!calls.is_empty());
    let mut unclassified_client_reads = BTreeSet::new();
    for call in calls {
        if !matches!(call.method.as_str(), "GET" | "HEAD") {
            continue;
        }
        let concrete = materialize_route_pattern(&call.path);
        if !concrete.starts_with("/api/")
            && concrete != "/readyz"
            && !concrete.starts_with("/.well-known/")
        {
            continue;
        }
        if classify_mobile_read_route(&concrete).is_none() {
            unclassified_client_reads
                .insert(format!("{} {} ({})", call.client, call.path, concrete));
        }
    }
    assert!(
        unclassified_client_reads.is_empty(),
        "client GET/HEAD routes missing MOBILE_READ_ROUTE_POLICIES entry: {unclassified_client_reads:?}"
    );

    let cap_any_non_get_or_wildcard_parents: BTreeSet<&str> = [
        "/api/browser/**",
        "/api/channels/connectors/*/send",
        "/api/channels/connectors/*/test",
        "/api/channels/connectors/*/webhook",
        "/api/channels/inbound",
        "/api/channels/inbound/**",
        "/api/channels/tickets/**",
        "/api/mobile/push-token",
        "/api/oncall/**",
        "/api/stt",
        "/api/tts",
        "/api/webhooks*/**",
    ]
    .into_iter()
    .collect();
    let mut unclassified_cap_reads = BTreeSet::new();
    for row in capability_rows() {
        for route in row.routes {
            if !matches!(route.verb, Verb::Get | Verb::Any) {
                continue;
            }
            if route.verb == Verb::Any
                && cap_any_non_get_or_wildcard_parents.contains(route.pattern)
            {
                continue;
            }
            let concrete = materialize_route_pattern(route.pattern);
            if !concrete.starts_with("/api/") {
                continue;
            }
            if classify_mobile_read_route(&concrete).is_none() {
                unclassified_cap_reads.insert(format!("{} -> {}", route.pattern, concrete));
            }
        }
    }
    assert!(
        unclassified_cap_reads.is_empty(),
        "capability GET/Any routes missing MOBILE_READ_ROUTE_POLICIES entry: {unclassified_cap_reads:?}"
    );

    let server_paths_without_a_mobile_read = [
        "/api/af",
        "/api/af/review",
        "/api/auth/device/exchange",
        "/api/auth/device/issue",
        "/api/host/resume",
        "/api/mobile/push-token",
        "/api/oncall",
        "/api/runner",
        "/api/schedules/parse",
        "/api/schedules/preview",
        "/api/stt",
        "/api/tts",
        "/api/utility/speech-summary",
        "/api/v1/messages",
        "/api/v1/responses",
        "/api/voice",
        "/api/ws/browser",
        "/api/ws/live-surface",
    ];
    for known in ["/api/activity", "/api/snapshot", "/api/settings"] {
        assert!(
            server_reads.contains_key(known),
            "server route scan must see {known}: {server_reads:?}"
        );
    }
    let unclassified_server_reads: BTreeMap<_, _> = server_reads
        .iter()
        .filter(|(route, _)| !server_paths_without_a_mobile_read.contains(&route.as_str()))
        .filter(|(route, _)| classify_mobile_read_route(route).is_none())
        .collect();
    assert!(
        unclassified_server_reads.is_empty(),
        "server read routes missing MOBILE_READ_ROUTE_POLICIES entry: {unclassified_server_reads:?}"
    );
}

#[test]
fn exhaustive_mobile_write_routes_declare_project_scope_policy() {
    let calls = cached_all_repo_calls();
    let mut seen_patterns = BTreeSet::new();
    for entry in MOBILE_WRITE_ROUTE_POLICIES {
        assert!(
            seen_patterns.insert(entry.pattern),
            "duplicate pattern in MOBILE_WRITE_ROUTE_POLICIES: {}",
            entry.pattern
        );
        match entry.policy {
            MobileWriteScopePolicy::DeniedForMobile => {
                for scope in ["mobile:standard", "mobile:readonly"] {
                    assert!(
                        is_cds_denied_path(&Method::POST, entry.sample_path, scope),
                        "DeniedForMobile write route {} (sample {}) must be denied by is_cds_denied_path for {scope}",
                        entry.pattern,
                        entry.sample_path
                    );
                }
            }
            MobileWriteScopePolicy::DeniedByDefaultMobileOptIn => {
                for scope in ["mobile:standard", "mobile:readonly"] {
                    assert!(
                        is_cds_denied_path_with_flags(
                            &Method::POST,
                            entry.sample_path,
                            scope,
                            false
                        ),
                        "DeniedByDefaultMobileOptIn write route {} must be denied by default for {scope}",
                        entry.pattern
                    );
                }
                assert!(
                    !is_cds_denied_path_with_flags(
                        &Method::POST,
                        entry.sample_path,
                        "mobile:standard",
                        true
                    ),
                    "DeniedByDefaultMobileOptIn write route {} must allow mobile:standard when opted in",
                    entry.pattern
                );
                assert!(
                    is_cds_denied_path_with_flags(
                        &Method::POST,
                        entry.sample_path,
                        "mobile:readonly",
                        true
                    ),
                    "DeniedByDefaultMobileOptIn write route {} must deny mobile:readonly even when opted in",
                    entry.pattern
                );
            }
            MobileWriteScopePolicy::DeniedWhenProjectScoped => {
                assert!(
                    !is_cds_denied_path(&Method::POST, entry.sample_path, "mobile:standard"),
                    "{} must stay open to unrestricted mobile:standard",
                    entry.pattern
                );
                assert!(
                    is_denied_when_project_scoped(&Method::POST, entry.sample_path),
                    "{} must be denied when project-scoped",
                    entry.pattern
                );
            }
            MobileWriteScopePolicy::OwnerOnlyInHandler => {
                assert_eq!(
                    entry.pattern, "/api/conflicts/**",
                    "unexpected OwnerOnlyInHandler pattern {}; verify handler owner check and direct server test",
                    entry.pattern
                );
            }
            MobileWriteScopePolicy::ProjectScopedGuard => {
                assert!(
                    !is_cds_denied_path(&Method::POST, entry.sample_path, "mobile:standard"),
                    "ProjectScopedGuard write route {} must reach guard for mobile:standard",
                    entry.pattern
                );
                assert!(
                    !is_denied_when_project_scoped(&Method::POST, entry.sample_path),
                    "ProjectScopedGuard write route {} must not be blanket-denied when project-scoped",
                    entry.pattern
                );
            }
            MobileWriteScopePolicy::GlobalSafeNoProjectData => {
                assert!(
                    !is_cds_denied_path(&Method::POST, entry.sample_path, "mobile:standard"),
                    "GlobalSafeNoProjectData write route {} must stay open to mobile:standard",
                    entry.pattern
                );
                assert!(
                    !is_denied_when_project_scoped(&Method::POST, entry.sample_path),
                    "GlobalSafeNoProjectData write route {} must not be denied when project-scoped",
                    entry.pattern
                );
            }
        }
    }

    let mut unclassified_client_writes = BTreeSet::new();
    for call in calls {
        if !matches!(call.method.as_str(), "POST" | "PUT" | "PATCH" | "DELETE") {
            continue;
        }
        let concrete = materialize_route_pattern(&call.path);
        if !concrete.starts_with("/api/") {
            continue;
        }
        if classify_mobile_write_route(&concrete).is_none() {
            unclassified_client_writes
                .insert(format!("{} {} ({})", call.client, call.path, concrete));
        }
    }
    assert!(
        unclassified_client_writes.is_empty(),
        "client write routes missing MOBILE_WRITE_ROUTE_POLICIES entry: {unclassified_client_writes:?}"
    );

    let mut unclassified_cap_writes = BTreeSet::new();
    for row in capability_rows() {
        for route in row.routes {
            if matches!(route.verb, Verb::Get) {
                continue;
            }
            let concrete = materialize_route_pattern(route.pattern);
            if !concrete.starts_with("/api/") {
                continue;
            }
            if classify_mobile_write_route(&concrete).is_none() {
                unclassified_cap_writes.insert(format!("{} -> {}", route.pattern, concrete));
            }
        }
    }
    assert!(
        unclassified_cap_writes.is_empty(),
        "capability write routes missing MOBILE_WRITE_ROUTE_POLICIES entry: {unclassified_cap_writes:?}"
    );
}

#[tokio::test]
async fn issue_2777_approval_deny_ticket_dispatch_and_kill_switch_scope_guards() {
    let mut fx = start_scope_fixture("2777-guards").await;
    seed_scoped_rows(&fx);
    seed_child_rows(&mut fx);
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let foreign_approval = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT approval_id FROM bot_approvals WHERE bot_id = 'bot-bravosecret'",
                [],
                |row| row.get::<_, String>(0),
            )?)
        })
        .expect("foreign approval");

    let (mismatch_st, mismatch_body, mismatch_raw) = send_json(
        fx.port,
        TEST_TOKEN,
        "POST",
        &format!("/api/bots/bot-alpha/approvals/{foreign_approval}/deny"),
        Some(&json!({})),
    )
    .await;
    let (missing_st, _, missing_raw) = send_json(
        fx.port,
        TEST_TOKEN,
        "POST",
        "/api/bots/bot-alpha/approvals/nonexistent-2777/deny",
        Some(&json!({})),
    )
    .await;
    assert_eq!(mismatch_st, StatusCode::NOT_FOUND, "{mismatch_raw}");
    assert_eq!(mismatch_st, missing_st, "{mismatch_raw} / {missing_raw}");
    assert_eq!(mismatch_body["error"]["code"], "approval_not_found");
    assert_eq!(
        mismatch_raw, missing_raw,
        "deny must not leak approval existence"
    );

    for (token, _, _) in PHONES {
        let steps = json!([
            {"kind":"ask_owner","stepName":"approve","outputKey":"approval","question":"send?"},
            {"kind":"effect_send","stepName":"send","effectKind":"mail.send","targetRef":"private@example.com","connectionId":"private-connection","contentStateKey":"body","approvalStateKey":"approval","outputKey":"sent"}
        ]);
        let branch = |key: &str| json!({"steps":[{"kind":"extract","stepName":key,"outputKey":key,"sourceStateKey":"source","pointer":"/name","valueType":"string"}]});
        let parallel =
            json!([{"kind":"parallel","stepName":"join","branches":[branch("one"),branch("two")]}]);
        for (path, body) in [
            (
                "workflows",
                json!({"name":"parallel","trigger":{"type":"manual"},"steps":parallel,"denyLinkSteps":false}),
            ),
            (
                "workflow-trials",
                json!({"source":{"kind":"definition","steps":parallel}}),
            ),
            (
                "workflows",
                json!({"name":"send","trigger":{"type":"manual"},"steps":steps}),
            ),
            (
                "workflow-trials",
                json!({"source":{"kind":"definition","steps":steps}}),
            ),
        ] {
            let (st, _, raw) = send_json(
                fx.port,
                token,
                "POST",
                &format!("/api/bots/bot-alpha/{path}"),
                Some(&body),
            )
            .await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{path} {raw}");
            assert!(!raw.contains("private@example.com"));
        }
    }

    for token in STANDARD_PHONES {
        for (bot, expected) in [
            ("bot-alpha", StatusCode::FORBIDDEN),
            ("bot-bravosecret", StatusCode::NOT_FOUND),
        ] {
            let (status, _, raw) = send_json(
                fx.port,
                token,
                "POST",
                &format!("/api/bots/{bot}/workflow-trials"),
                Some(&json!({"assist":{"mode":"draft","intent":"secret-marker"}})),
            )
            .await;
            assert_eq!(status, expected, "{raw}");
            assert!(!raw.contains("secret-marker"));
        }
        let (sc_mismatch_st, _, sc_mismatch_raw) = send_json(
            fx.port,
            token,
            "POST",
            &format!("/api/bots/bot-alpha/approvals/{foreign_approval}/deny"),
            Some(&json!({})),
        )
        .await;
        let (sc_missing_st, _, sc_missing_raw) = send_json(
            fx.port,
            token,
            "POST",
            "/api/bots/bot-alpha/approvals/nonexistent-2777/deny",
            Some(&json!({})),
        )
        .await;
        assert_eq!(
            sc_mismatch_st,
            StatusCode::NOT_FOUND,
            "{token}: {sc_mismatch_raw}"
        );
        assert_eq!(sc_mismatch_st, sc_missing_st);
        assert_eq!(sc_mismatch_raw, sc_missing_raw, "{token}");

        for (method, path, body) in [
            (
                "POST",
                "/api/factory/kill-switch",
                json!({ "active": true }),
            ),
            ("POST", "/api/host/resume", json!({})),
            ("POST", "/api/studios", json!({ "name": "blocked" })),
            (
                "PATCH",
                "/api/providers/sample-provider",
                json!({ "enabled": false }),
            ),
            (
                "POST",
                "/api/providers/sample-provider/refresh-models",
                json!({}),
            ),
            ("POST", "/api/setup/claude-sdk/install", json!({})),
            ("POST", "/api/setup/complete", json!({})),
            ("POST", "/api/computer/permissions/reset", json!({})),
            ("POST", "/api/skills/sync/run", json!({})),
        ] {
            let (st, reply, raw) = send_json(fx.port, token, method, path, Some(&body)).await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{token} {method} {path}: {raw}");
            assert_eq!(
                reply["error"]["code"], "forbidden",
                "{token} {method} {path}: {raw}"
            );
        }

        let (conf_st, conf_body, conf_raw) = send_json(
            fx.port,
            token,
            "POST",
            "/api/conflicts/sample-id/resolve",
            Some(&json!({})),
        )
        .await;
        assert_eq!(conf_st, StatusCode::FORBIDDEN, "{token}: {conf_raw}");
        assert_eq!(
            conf_body["error"]["code"], "owner_required",
            "{token}: {conf_raw}"
        );
    }

    let (unrest_conf_st, unrest_conf_body, unrest_conf_raw) = send_json(
        fx.port,
        UNRESTRICTED_PHONE,
        "POST",
        "/api/conflicts/sample-id/resolve",
        Some(&json!({})),
    )
    .await;
    assert_eq!(unrest_conf_st, StatusCode::FORBIDDEN, "{unrest_conf_raw}");
    assert_eq!(unrest_conf_body["error"]["code"], "owner_required");

    for (path, body) in [
        ("/api/setup/complete", json!({})),
        ("/api/setup/login/claude", json!({})),
        ("/api/setup/login/grok", json!({})),
        ("/api/setup/claude-sdk/install", json!({})),
    ] {
        let (st, reply, raw) =
            send_json(fx.port, UNRESTRICTED_PHONE, "POST", path, Some(&body)).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "unrestricted POST {path}: {raw}");
        assert_eq!(
            reply["error"]["code"], "forbidden",
            "unrestricted POST {path}: {raw}"
        );
    }
    for patch_body in [
        json!({ "setupCompleted": true }),
        json!({ "setup": { "completed": true } }),
    ] {
        let (st, reply, raw) = send_json(
            fx.port,
            UNRESTRICTED_PHONE,
            "PATCH",
            "/api/settings",
            Some(&patch_body),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "unrestricted PATCH /api/settings {patch_body}: {raw}"
        );
        assert_eq!(
            reply["error"]["code"], "owner_required",
            "unrestricted PATCH /api/settings {patch_body}: {raw}"
        );
    }

    let (unrest_ks_st, unrest_ks_body, unrest_ks_raw) = send_json(
        fx.port,
        UNRESTRICTED_PHONE,
        "POST",
        "/api/factory/kill-switch",
        Some(&json!({ "active": true })),
    )
    .await;
    assert_eq!(unrest_ks_st, StatusCode::OK, "{unrest_ks_raw}");
    let rev = unrest_ks_body["revision"].as_u64().expect("revision");
    let (resume_st, _, resume_raw) = send_json(
        fx.port,
        UNRESTRICTED_PHONE,
        "POST",
        "/api/factory/kill-switch",
        Some(&json!({ "active": false, "expectedRevision": rev })),
    )
    .await;
    assert_eq!(resume_st, StatusCode::OK, "{resume_raw}");

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, \
             authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
             VALUES ('run-2777', 'bot-bravosecret', 'custom', 'run-2777', 'owner', 0, 1, 1, \
             'NEEDS_YOU', 1000, 1, 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, \
             authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
             VALUES ('run-alpha-2777', 'bot-alpha', 'custom', 'run-alpha-2777', 'owner', 0, 1, 1, \
             'NEEDS_YOU', 1000, 1, 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_pending_actions (action_id, approval_id, bot_id, run_id, tool_name, \
             action_class, target_kind, target_value, args_json, payload_sha256, policy_epoch, \
             status, created_at, updated_at) \
             VALUES ('act-2777', ?1, 'bot-bravosecret', 'run-2777', 'ask', 'resume_run', \
             'bot', 'bot-bravosecret', '{\"questionOptions\":[\"secret_opt\"]}', \
             'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 1, 'waiting', 1, 1)",
            [&foreign_approval],
        )?;
        conn.execute(
            "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, \
             reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at) \
             VALUES ('approval-alpha-2777', 'bot-alpha', 'run-alpha-2777', 'act-alpha-2777', \
             'resume_run', 0, 1, 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb', \
             1, 'pending', 1, 9999999999999)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, \
             reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at) \
             VALUES ('approval-skill-bravo-2777', 'bot-bravosecret', 'run-2777', \
             'skill_script:secret', 'write_external', 0, 1, \
             'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', \
             1, 'pending', 1, 9999999999999)",
            [],
        )?;
        conn.execute(
            "INSERT INTO action_tickets (ticket_id, card_id, approval_id, action, payload_sha256, \
             bot_id, policy_epoch, channel, device_binding, exp, nonce, mac, status) \
             VALUES ('tkt-bravo-2777', 'card-2777', ?1, 'approve', \
             'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', \
             'bot-bravosecret', 1, 'mobile', 'mobile:standard', 9999999999999, 'nonce-2777', \
             'dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd', 'pending')",
            [&foreign_approval],
        )?;
        Ok(())
    })
    .expect("seed 2777 regression rows");

    for (route, body, expected_status, expected_code) in [
        (
            "deny",
            json!({}),
            StatusCode::NOT_FOUND,
            "approval_not_found",
        ),
        (
            "approve",
            json!({}),
            StatusCode::NOT_FOUND,
            "approval_not_found",
        ),
        (
            "execute",
            json!({}),
            StatusCode::NOT_FOUND,
            "approval_not_found",
        ),
        (
            "answer",
            json!({ "runId": "run-alpha-2777", "selectedOption": "continue" }),
            StatusCode::CONFLICT,
            "resume_approval_not_found",
        ),
    ] {
        let (sk_foreign_st, sk_foreign_body, sk_foreign_raw) = send_json(
            fx.port,
            STANDARD_PHONES[0],
            "POST",
            &format!("/api/bots/bot-alpha/approvals/approval-skill-bravo-2777/{route}"),
            Some(&body),
        )
        .await;
        let (sk_missing_st, _, sk_missing_raw) = send_json(
            fx.port,
            STANDARD_PHONES[0],
            "POST",
            &format!("/api/bots/bot-alpha/approvals/nonexistent-skill-2777/{route}"),
            Some(&body),
        )
        .await;
        assert_eq!(sk_foreign_st, expected_status, "{route}: {sk_foreign_raw}");
        assert_eq!(sk_foreign_st, sk_missing_st, "{route}");
        assert_eq!(sk_foreign_body["error"]["code"], expected_code, "{route}");
        assert_eq!(sk_foreign_raw, sk_missing_raw, "{route}");
    }

    db.create_bot_with_actor(
        &json!({
            "botId": "bot-free-2777",
            "slug": "bot-free-2777",
            "displayName": "bot-free-2777"
        }),
        "desktop_owner:local-human",
    )
    .expect("create projectless bot");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, \
             authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
             VALUES ('run-alpha-no-approval-2777', 'bot-alpha', 'custom', \
             'run-alpha-no-approval-2777', 'owner', 0, 1, 1, 'NEEDS_YOU', 1000, 1, 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, \
             authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
             VALUES ('run-free-2777', 'bot-free-2777', 'custom', 'run-free-2777', 'owner', 0, 1, 1, \
             'WAITING_APPROVAL', 1000, 1, 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, \
             reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at) \
             VALUES ('approval-skill-free-2777', 'bot-free-2777', 'run-free-2777', \
             'skill_script:free', 'write_external', 0, 1, \
             'eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee', \
             1, 'pending', 1, 9999999999999)",
            [],
        )?;
        Ok(())
    })
    .expect("seed no-approval run and projectless skill approval");

    let (syn_mm_st, syn_mm_body, syn_mm_raw) = send_json(
        fx.port,
        TEST_TOKEN,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(&json!({
            "kind": "answer",
            "botId": "bot-alpha",
            "runId": "run-alpha-no-approval-2777",
            "approvalId": "needs_you:run-other-2777",
            "selectedOption": "cancel"
        })),
    )
    .await;
    assert_eq!(syn_mm_st, StatusCode::NOT_FOUND, "{syn_mm_raw}");
    assert_eq!(syn_mm_body["error"]["code"], "needs_you_run_not_found");

    let (syn_ok_st, syn_ok_body, syn_ok_raw) = send_json(
        fx.port,
        TEST_TOKEN,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(&json!({
            "kind": "answer",
            "botId": "bot-alpha",
            "runId": "run-alpha-no-approval-2777",
            "approvalId": "needs_you:run-alpha-no-approval-2777",
            "selectedOption": "cancel"
        })),
    )
    .await;
    assert_eq!(syn_ok_st, StatusCode::OK, "{syn_ok_raw}");
    assert_eq!(syn_ok_body["status"], "CANCELLED", "{syn_ok_raw}");

    let (pad_st, pad_body, pad_raw) = send_json(
        fx.port,
        STANDARD_PHONES[0],
        "POST",
        "/api/bots/bot-free-2777%20/approvals/approval-skill-free-2777/deny",
        Some(&json!({})),
    )
    .await;
    assert_eq!(pad_st, StatusCode::FORBIDDEN, "{pad_raw}");
    assert_eq!(pad_body["error"]["code"], "project_forbidden", "{pad_raw}");

    let (bio_foreign_st, bio_foreign_body, bio_foreign_raw) = send_json(
        fx.port,
        STANDARD_PHONES[0],
        "POST",
        "/api/bots/tickets/biometric-challenge",
        Some(&json!({ "ticketId": "tkt-bravo-2777" })),
    )
    .await;
    let (bio_missing_st, _, bio_missing_raw) = send_json(
        fx.port,
        STANDARD_PHONES[0],
        "POST",
        "/api/bots/tickets/biometric-challenge",
        Some(&json!({ "ticketId": "tkt-missing-2777" })),
    )
    .await;
    assert_eq!(bio_foreign_st, StatusCode::NOT_FOUND, "{bio_foreign_raw}");
    assert_eq!(bio_foreign_st, bio_missing_st);
    assert_eq!(
        bio_foreign_body["error"]["code"],
        "approval_ticket_not_found"
    );
    assert_eq!(bio_foreign_raw, bio_missing_raw);

    for token in [TEST_TOKEN, STANDARD_PHONES[0]] {
        for option in ["continue", "cancel", "secret_opt"] {
            for run_id in ["run-alpha-2777", "run-missing-2777"] {
                let (disp_f_st, disp_f_body, disp_f_raw) = send_json(
                    fx.port,
                    token,
                    "POST",
                    "/api/bots/tickets/dispatch",
                    Some(&json!({
                        "kind": "answer",
                        "botId": "bot-alpha",
                        "runId": run_id,
                        "approvalId": foreign_approval,
                        "selectedOption": option
                    })),
                )
                .await;
                let (disp_m_st, _, disp_m_raw) = send_json(
                    fx.port,
                    token,
                    "POST",
                    "/api/bots/tickets/dispatch",
                    Some(&json!({
                        "kind": "answer",
                        "botId": "bot-alpha",
                        "runId": run_id,
                        "approvalId": "nonexistent-2777",
                        "selectedOption": option
                    })),
                )
                .await;
                assert_eq!(
                    disp_f_st,
                    StatusCode::CONFLICT,
                    "dispatch {token} {option} {run_id}: {disp_f_raw}"
                );
                assert_eq!(disp_f_st, disp_m_st);
                assert_eq!(
                    disp_f_body["error"]["code"], "resume_approval_not_found",
                    "dispatch {token} {option} {run_id}: {disp_f_raw}"
                );
                assert_eq!(
                    disp_f_raw, disp_m_raw,
                    "dispatch oracle {token} {option} {run_id}"
                );

                let (ans_f_st, ans_f_body, ans_f_raw) = send_json(
                    fx.port,
                    token,
                    "POST",
                    &format!("/api/bots/bot-alpha/approvals/{foreign_approval}/answer"),
                    Some(&json!({
                        "runId": run_id,
                        "selectedOption": option
                    })),
                )
                .await;
                let (ans_m_st, _, ans_m_raw) = send_json(
                    fx.port,
                    token,
                    "POST",
                    "/api/bots/bot-alpha/approvals/nonexistent-2777/answer",
                    Some(&json!({
                        "runId": run_id,
                        "selectedOption": option
                    })),
                )
                .await;
                assert_eq!(
                    ans_f_st,
                    StatusCode::CONFLICT,
                    "answer {token} {option} {run_id}: {ans_f_raw}"
                );
                assert_eq!(ans_f_st, ans_m_st);
                assert_eq!(
                    ans_f_body["error"]["code"], "resume_approval_not_found",
                    "answer {token} {option} {run_id}: {ans_f_raw}"
                );
                assert_eq!(
                    ans_f_raw, ans_m_raw,
                    "answer oracle {token} {option} {run_id}"
                );
            }

            let (omit_f_st, omit_f_body, omit_f_raw) = send_json(
                fx.port,
                token,
                "POST",
                &format!("/api/bots/bot-alpha/approvals/{foreign_approval}/answer"),
                Some(&json!({ "selectedOption": option })),
            )
            .await;
            let (omit_m_st, _, omit_m_raw) = send_json(
                fx.port,
                token,
                "POST",
                "/api/bots/bot-alpha/approvals/nonexistent-2777/answer",
                Some(&json!({ "selectedOption": option })),
            )
            .await;
            assert_eq!(
                omit_f_st,
                StatusCode::CONFLICT,
                "answer-no-run {token} {option}: {omit_f_raw}"
            );
            assert_eq!(omit_f_st, omit_m_st);
            assert_eq!(omit_f_body["error"]["code"], "resume_approval_not_found");
            assert_eq!(omit_f_raw, omit_m_raw, "answer-no-run {token} {option}");
        }
    }

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, \
             authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
             VALUES ('run-alpha-other-2777', 'bot-alpha', 'custom', 'run-alpha-other-2777', \
             'owner', 0, 1, 1, 'NEEDS_YOU', 1000, 1, 1)",
            [],
        )?;
        Ok(())
    })
    .expect("seed second alpha run");
    let (same_bot_mm_st, same_bot_mm_body, same_bot_mm_raw) = send_json(
        fx.port,
        TEST_TOKEN,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(&json!({
            "kind": "answer",
            "botId": "bot-alpha",
            "runId": "run-alpha-other-2777",
            "approvalId": "approval-alpha-2777",
            "selectedOption": "continue"
        })),
    )
    .await;
    assert_eq!(same_bot_mm_st, StatusCode::CONFLICT, "{same_bot_mm_raw}");
    assert_eq!(
        same_bot_mm_body["error"]["code"],
        "resume_approval_mismatch"
    );

    fx.stop().await;
}

#[tokio::test]
async fn project_scoped_mobile_cannot_leak_projects_snapshot_transcripts_prs_qa_or_bots_across_aliases()
 {
    let (port, root, data_dir, state, srv_task) = start_test_server("http-scope").await;
    let db = state.db.as_ref().expect("db");

    let alpha_dir = root.join("work-alpha");
    let bravo_dir = root.join("work-bravo");
    fs::create_dir_all(&alpha_dir).expect("mkdir alpha");
    fs::create_dir_all(&bravo_dir).expect("mkdir bravo");

    db.create_project(&json!({
        "id": "proj-alpha",
        "name": "Alpha Visible",
        "path": alpha_dir.to_string_lossy(),
        "githubRepo": "acme/alpha"
    }))
    .expect("create alpha");
    db.create_project(&json!({
        "id": "proj-bravosecret",
        "name": "Bravo Secret Project",
        "path": bravo_dir.to_string_lossy(),
        "githubRepo": "acme/bravosecret"
    }))
    .expect("create bravo");

    let applied = af_desk_db::ProjectionWriter::for_data_dir(&data_dir)
        .apply_snapshot_value(&json!({
            "schema": "af-board/1",
            "projects": [
                {"id": "pub-alpha", "path": alpha_dir.to_string_lossy(), "board": {"runs": []}},
                {"id": "pub-bravosecret", "path": bravo_dir.to_string_lossy(), "board": {"runs": []}}
            ]
        }))
        .expect("apply af projection");
    assert!(applied.is_complete());

    let (sess_alpha, _) = db
        .create_session(
            &json!({
                "provider": "claude",
                "projectId": "proj-alpha",
                "cwd": alpha_dir.to_string_lossy(),
                "title": "Alpha Session"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create sess_alpha");
    let (sess_alpha_pub, _) = db
        .create_session(
            &json!({
                "provider": "claude",
                "projectId": "pub-alpha",
                "cwd": alpha_dir.to_string_lossy(),
                "title": "Alpha Public-ID Session"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create sess_alpha_pub");
    let (sess_bravo, _) = db
        .create_session(
            &json!({
                "provider": "claude",
                "projectId": "proj-bravosecret",
                "cwd": bravo_dir.to_string_lossy(),
                "title": "Bravo Secret Session"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create sess_bravo");

    db.append_session_turn_message(
        &sess_alpha.id,
        "messages",
        &json!({ "text": "SHARED_NEEDLE_2616 ALPHA_STORED_BODY" }),
        af_desk_db::write_sessions::TurnOrigin::Host,
    )
    .expect("alpha msg");
    db.append_session_turn_message(
        &sess_alpha_pub.id,
        "messages",
        &json!({ "text": "SHARED_NEEDLE_2616 ALPHA_PUBLIC_BODY" }),
        af_desk_db::write_sessions::TurnOrigin::Host,
    )
    .expect("alpha pub msg");
    for n in 0..25 {
        db.append_session_turn_message(
            &sess_bravo.id,
            "messages",
            &json!({ "text": format!("SHARED_NEEDLE_2616 BRAVO_SECRET_BODY_{n}") }),
            af_desk_db::write_sessions::TurnOrigin::Host,
        )
        .expect("bravo msg");
    }

    let inbox_alpha_id = "inb-alpha-2616";
    let inbox_bravo_id = "inb-bravo-2616";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, project_id, session_id, created_at, updated_at) \
             VALUES (?1, 'info', 'open', 'normal', 'needs_you', 'Alpha Inbox Notice', 'proj-alpha', ?2, '2026-12-22T00:00:00Z', '2026-12-22T00:00:00Z')",
            [inbox_alpha_id, sess_alpha.id.as_str()],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, project_id, session_id, created_at, updated_at) \
             VALUES (?1, 'info', 'open', 'normal', 'needs_you', 'Bravo Secret Inbox', 'proj-bravosecret', ?2, '2026-12-22T00:00:00Z', '2026-12-22T00:00:00Z')",
            [inbox_bravo_id, sess_bravo.id.as_str()],
        )?;
        Ok(())
    })
    .expect("seed inbox items");

    db.sync_github_cache(
        "proj-alpha",
        &[],
        &[json!({
            "number": 7,
            "title": "Alpha PR 7",
            "state": "open",
            "url": "https://github.com/acme/alpha/pull/7",
            "headBranch": "feat/alpha",
            "baseBranch": "main",
            "sessionId": sess_alpha.id
        })],
    )
    .expect("sync alpha pr");
    db.sync_github_cache(
        "proj-bravosecret",
        &[],
        &[
            json!({
                "number": 7,
                "title": "Bravo Secret PR 7",
                "state": "open",
                "url": "https://github.com/acme/bravosecret/pull/7",
                "headBranch": "feat/bravo7",
                "baseBranch": "main",
                "sessionId": sess_bravo.id
            }),
            json!({
                "number": 99,
                "title": "Bravo Secret PR 99",
                "state": "open",
                "url": "https://github.com/acme/bravosecret/pull/99",
                "headBranch": "feat/bravo99",
                "baseBranch": "main"
            }),
        ],
    )
    .expect("sync bravo prs");

    let bot_alpha = db
        .create_bot_with_actor(
            &json!({ "name": "Alpha Bot", "slug": "alpha-bot", "projectId": "proj-alpha" }),
            "desktop_owner:local-human",
        )
        .expect("bot alpha");
    let bot_bravo = db
        .create_bot_with_actor(
            &json!({ "name": "Bravo Secret Bot", "slug": "bravo-bot", "projectId": "proj-bravosecret" }),
            "desktop_owner:local-human",
        )
        .expect("bot bravo");
    let bot_global = db
        .create_bot_with_actor(
            &json!({ "name": "Global Unbound Bot", "slug": "global-bot" }),
            "desktop_owner:local-human",
        )
        .expect("bot global");
    let bot_alpha_id = bot_alpha["botId"].as_str().expect("bot_alpha id");
    let bot_bravo_id = bot_bravo["botId"].as_str().expect("bot_bravo id");
    let bot_global_id = bot_global["botId"].as_str().expect("bot_global id");

    let pool = HttpPool::new(port);
    let qa_paths = [
        ("/api/qa/browser/sessions", false),
        ("/api/qa/browser/sessions/nonexistent/screenshot", false),
        ("/api/qa/mobile/devices", false),
        ("/api/qa/mobile/devices/android/emu-1/screenshot", true),
    ];
    let mut owner_qa_statuses = BTreeMap::new();
    for (qa_path, shows_a_whole_screen) in qa_paths {
        if !shows_a_whole_screen {
            let (st_owner, _, _) = pool.send_json(TEST_TOKEN, "GET", qa_path, None).await;
            owner_qa_statuses.insert(qa_path, st_owner);
        }
    }
    let owner_qa_statuses = &owner_qa_statuses;

    join_all(PHONES.into_iter().map(|(token, scope_label, projects)| {
        let pool = &pool;
        let sess_alpha_id = sess_alpha.id.as_str();
        let sess_alpha_pub_id = sess_alpha_pub.id.as_str();
        let sess_bravo_id = sess_bravo.id.as_str();
        async move {
            let limited = !projects.is_empty();
            let label = format!("{scope_label} {projects:?}");

            let (st, projects_json, projects_raw) =
                pool.send_json(token, "GET", "/api/projects", None).await;
            assert_eq!(st, StatusCode::OK, "{label}");
            assert!(
                projects_raw.contains("pub-alpha"),
                "{label}: {projects_raw}"
            );
            assert_eq!(
                projects_raw.contains("bravosecret"),
                !limited,
                "{label}: /api/projects leaked bravosecret: {projects_json}"
            );

            for allowed_pid in ["proj-alpha", "pub-alpha"] {
                let (st, proj, _) = pool
                    .send_json(token, "GET", &format!("/api/projects/{allowed_pid}"), None)
                    .await;
                assert_eq!(st, StatusCode::OK, "{label} {allowed_pid}");
                assert_eq!(proj["id"], "pub-alpha", "{label} {allowed_pid}");
            }
            let (miss_st, _, miss_raw) = pool
                .send_json(token, "GET", "/api/projects/proj-nonexistent", None)
                .await;
            assert_eq!(miss_st, StatusCode::NOT_FOUND, "{label}");
            for foreign_pid in ["proj-bravosecret", "pub-bravosecret"] {
                let (st, _, raw) = pool
                    .send_json(token, "GET", &format!("/api/projects/{foreign_pid}"), None)
                    .await;
                if limited {
                    assert_eq!(st, StatusCode::NOT_FOUND, "{label} {foreign_pid}: {raw}");
                    assert_eq!(
                        raw,
                        miss_raw.replace("proj-nonexistent", foreign_pid),
                        "{label} {foreign_pid} existence oracle"
                    );
                } else {
                    assert_eq!(st, StatusCode::OK, "{label} {foreign_pid}");
                }
            }

            let (st, snap, snap_raw) = pool.send_json(token, "GET", "/api/snapshot", None).await;
            assert_eq!(st, StatusCode::OK, "{label}");
            assert!(snap_raw.contains("pub-alpha"), "{label}");
            assert_eq!(
                snap_raw.contains("bravosecret") || snap_raw.contains("Bravo Secret"),
                !limited,
                "{label}: /api/snapshot leaked bravosecret: {snap}"
            );

            let (st, _, af_raw) = pool.send_json(token, "GET", "/api/af/state", None).await;
            assert_eq!(st, StatusCode::OK, "{label}");
            assert!(af_raw.contains("pub-alpha"), "{label}");
            assert_eq!(
                af_raw.contains("bravosecret"),
                !limited,
                "{label}: /api/af/state leaked bravosecret: {af_raw}"
            );

            let (st, _, sess_list_raw) = pool.send_json(token, "GET", "/api/sessions", None).await;
            assert_eq!(st, StatusCode::OK, "{label}");
            assert!(sess_list_raw.contains(sess_alpha_id), "{label}");
            assert!(sess_list_raw.contains(sess_alpha_pub_id), "{label}");
            assert_eq!(
                sess_list_raw.contains(sess_bravo_id),
                !limited,
                "{label}: /api/sessions leaked bravo"
            );
            let (miss_sess_st, _, miss_sess_raw) = pool
                .send_json(token, "GET", "/api/sessions/sess-nonexistent", None)
                .await;
            let (bravo_sess_st, _, bravo_sess_raw) = pool
                .send_json(token, "GET", &format!("/api/sessions/{sess_bravo_id}"), None)
                .await;
            if limited {
                assert_eq!(bravo_sess_st, StatusCode::NOT_FOUND, "{label}");
                assert_eq!(bravo_sess_st, miss_sess_st);
                assert_eq!(
                    bravo_sess_raw,
                    miss_sess_raw.replace("sess-nonexistent", sess_bravo_id),
                    "{label} session existence oracle"
                );
            } else {
                assert_eq!(bravo_sess_st, StatusCode::OK, "{label}");
            }

            let (st, _, inbox_raw) = pool.send_json(token, "GET", "/api/inbox", None).await;
            assert_eq!(st, StatusCode::OK, "{label}");
            assert!(inbox_raw.contains(inbox_alpha_id), "{label}");
            assert_eq!(
                inbox_raw.contains(inbox_bravo_id),
                !limited,
                "{label}: /api/inbox leaked bravo"
            );
            let (st, inbox_counts, _) =
                pool.send_json(token, "GET", "/api/inbox/counts", None).await;
            assert_eq!(st, StatusCode::OK, "{label}");
            assert_eq!(inbox_counts["open"], if limited { 1 } else { 2 }, "{label}");

            let (st, search, search_raw) = pool
                .send_json(
                    token,
                    "GET",
                    "/api/search/transcripts?q=SHARED_NEEDLE_2616&limit=10",
                    None,
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{label}: {search}");
            if limited {
                assert_eq!(
                    search["hits"].as_array().expect("hits").len(),
                    2,
                    "{label}: both stored-id and public-id alpha hits must survive 25 newer bravo rows: {search}"
                );
                assert!(search_raw.contains("ALPHA_STORED_BODY"), "{label}");
                assert!(search_raw.contains("ALPHA_PUBLIC_BODY"), "{label}");
                assert!(!search_raw.contains("BRAVO_SECRET_BODY"), "{label}");
                assert!(
                    search["nextCursor"].is_null(),
                    "{label}: no bravo cursor leak"
                );

                let (st_b, body_b, _) = pool
                    .send_json(
                        token,
                        "GET",
                        "/api/search/transcripts?q=SHARED_NEEDLE_2616&projectId=proj-bravosecret",
                        None,
                    )
                    .await;
                let (st_u, body_u, _) = pool
                    .send_json(
                        token,
                        "GET",
                        "/api/search/transcripts?q=SHARED_NEEDLE_2616&projectId=proj-nonexistent",
                        None,
                    )
                    .await;
                assert_eq!(st_b, StatusCode::OK);
                assert_eq!(st_b, st_u);
                assert_eq!(
                    body_b, body_u,
                    "{label}: foreign vs nonexistent projectId oracle"
                );

                let (st_sb, body_sb, _) = pool
                    .send_json(
                        token,
                        "GET",
                        &format!(
                            "/api/search/transcripts?q=SHARED_NEEDLE_2616&sessionId={sess_bravo_id}"
                        ),
                        None,
                    )
                    .await;
                let (st_su, body_su, _) = pool
                    .send_json(
                        token,
                        "GET",
                        "/api/search/transcripts?q=SHARED_NEEDLE_2616&sessionId=sess-nonexistent",
                        None,
                    )
                    .await;
                assert_eq!(st_sb, StatusCode::OK);
                assert_eq!(st_sb, st_su);
                assert_eq!(
                    body_sb, body_su,
                    "{label}: foreign vs nonexistent sessionId oracle"
                );

                for allowed_q in ["proj-alpha", "pub-alpha"] {
                    let (st_a, body_a, _) = pool
                        .send_json(
                            token,
                            "GET",
                            &format!(
                                "/api/search/transcripts?q=SHARED_NEEDLE_2616&projectId={allowed_q}"
                            ),
                            None,
                        )
                        .await;
                    assert_eq!(st_a, StatusCode::OK, "{label} {allowed_q}");
                    assert_eq!(
                        body_a["hits"].as_array().expect("hits").len(),
                        2,
                        "{label} {allowed_q}: {body_a}"
                    );
                }
            } else {
                assert!(search_raw.contains("BRAVO_SECRET_BODY"), "{label}");
            }

            let (st_pr7, pr7, _) = pool.send_json(token, "GET", "/api/prs/7", None).await;
            if limited {
                assert_eq!(
                    st_pr7,
                    StatusCode::OK,
                    "{label}: bare /api/prs/7 must resolve to alpha PR without 409 oracle: {pr7}"
                );
                assert_eq!(pr7["title"], "Alpha PR 7", "{label}");
                for allowed_ref in ["proj-alpha:7", "pub-alpha:7"] {
                    let (st_a, pr_a, _) = pool
                        .send_json(token, "GET", &format!("/api/prs/{allowed_ref}"), None)
                        .await;
                    assert_eq!(st_a, StatusCode::OK, "{label} {allowed_ref}: {pr_a}");
                    assert_eq!(pr_a["title"], "Alpha PR 7", "{label} {allowed_ref}");
                }
                let (miss_pr_st, miss_pr, _) = pool
                    .send_json(token, "GET", "/api/prs/proj-nonexistent:99", None)
                    .await;
                assert_eq!(miss_pr_st, StatusCode::NOT_FOUND, "{label}");
                for foreign_ref in [
                    "/api/prs/99",
                    "/api/prs/proj-bravosecret:99",
                    "/api/prs/pub-bravosecret:99",
                    "/api/prs/acme/bravosecret/99",
                    "/api/prs/99?projectId=proj-bravosecret",
                ] {
                    let (st_f, body_f, _) = pool.send_json(token, "GET", foreign_ref, None).await;
                    assert_eq!(
                        st_f,
                        StatusCode::NOT_FOUND,
                        "{label} {foreign_ref}: {body_f}"
                    );
                    assert_eq!(body_f, miss_pr, "{label} {foreign_ref} PR existence oracle");
                }
                if scope_label == "mobile:standard" {
                    let (st_m, body_m, _) = pool
                        .send_json(
                            token,
                            "POST",
                            "/api/prs/proj-bravosecret:99/merge",
                            Some(&json!({})),
                        )
                        .await;
                    let (st_mu, body_mu, _) = pool
                        .send_json(
                            token,
                            "POST",
                            "/api/prs/proj-nonexistent:99/merge",
                            Some(&json!({})),
                        )
                        .await;
                    assert_eq!(st_m, StatusCode::FORBIDDEN, "{label}: {body_m}");
                    assert_eq!(
                        body_m["error"]["code"], "project_forbidden",
                        "{label}: {body_m}"
                    );
                    assert_eq!(st_m, st_mu);
                    assert_eq!(body_m, body_mu, "{label}: merge existence oracle");
                }
            } else {
                assert_eq!(
                    st_pr7,
                    StatusCode::CONFLICT,
                    "{label}: unrestricted sees ambiguity"
                );
                let (st_b99, pr_b99, _) = pool.send_json(token, "GET", "/api/prs/99", None).await;
                assert_eq!(st_b99, StatusCode::OK, "{label}");
                assert_eq!(pr_b99["title"], "Bravo Secret PR 99", "{label}");
            }

            for (qa_path, shows_a_whole_screen) in qa_paths {
                let (st_qa, body_qa, _) = pool.send_json(token, "GET", qa_path, None).await;
                if limited && shows_a_whole_screen {
                    assert_eq!(
                        st_qa,
                        StatusCode::FORBIDDEN,
                        "{label} {qa_path} must be denied for a limited phone: {body_qa}"
                    );
                    assert_eq!(body_qa["error"]["code"], "forbidden");
                } else {
                    let st_owner = match owner_qa_statuses.get(qa_path) {
                        Some(st) => *st,
                        None => pool.send_json(TEST_TOKEN, "GET", qa_path, None).await.0,
                    };
                    assert_eq!(st_qa, st_owner, "{label} {qa_path}: {body_qa}");
                }
            }

            let (st_bots, _, bots_raw) = pool.send_json(token, "GET", "/api/bots", None).await;
            assert_eq!(st_bots, StatusCode::OK, "{label}");
            assert!(bots_raw.contains(bot_alpha_id), "{label}");
            assert_eq!(bots_raw.contains(bot_bravo_id), !limited, "{label}");
            assert!(bots_raw.contains(bot_global_id), "{label}");

            if limited {
                let (st_unreg, body_unreg, _) = pool
                    .send_json(
                        token,
                        "GET",
                        "/api/unclassified-read-route-probe-2616",
                        None,
                    )
                    .await;
                assert_eq!(
                    st_unreg,
                    StatusCode::FORBIDDEN,
                    "{label}: unclassified /api/* read route must fail closed: {body_unreg}"
                );

                for foreign_comp_q in ["proj-bravosecret", "pub-bravosecret"] {
                    let (st_comp, body_comp, raw_comp) = pool
                        .send_json(
                            token,
                            "GET",
                            &format!("/api/af/compositions/sample-comp?project={foreign_comp_q}"),
                            None,
                        )
                        .await;
                    assert_eq!(
                        st_comp,
                        StatusCode::NOT_FOUND,
                        "{label}: foreign composition must return 404: {raw_comp}"
                    );
                    assert_eq!(
                        body_comp["error"]["code"].as_str(),
                        Some("composition_not_found"),
                        "{label}: foreign composition must match nonexistent error code: {raw_comp}"
                    );
                }
            }
        }
    }))
    .await;

    let (st_owner_proj, _, owner_proj_raw) = pool
        .send_json(TEST_TOKEN, "GET", "/api/projects", None)
        .await;
    assert_eq!(st_owner_proj, StatusCode::OK);
    assert!(owner_proj_raw.contains("pub-alpha"));
    assert!(owner_proj_raw.contains("pub-bravosecret"));

    let (st_owner_qa_browser, _, _) = pool
        .send_json(TEST_TOKEN, "GET", "/api/qa/browser/sessions", None)
        .await;
    assert_ne!(
        st_owner_qa_browser,
        StatusCode::FORBIDDEN,
        "owner must still access /api/qa/browser/sessions"
    );

    let (st_owner_qa_mobile, _, _) = pool
        .send_json(TEST_TOKEN, "GET", "/api/qa/mobile/devices", None)
        .await;
    assert_ne!(
        st_owner_qa_mobile,
        StatusCode::FORBIDDEN,
        "owner must still access /api/qa/mobile/devices"
    );

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

async fn connect_ws(
    url: &str,
    bearer: Option<&str>,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>> {
    let mut req = url.into_client_request().expect("ws req");
    if let Some(tok) = bearer {
        req.headers_mut().insert(
            "Authorization",
            format!("Bearer {tok}").parse().expect("auth header"),
        );
    }
    let (ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("ws connect");
    ws
}

async fn collect_ws_texts(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    window: Duration,
) -> Vec<String> {
    let mut frames = Vec::new();
    let deadline = tokio::time::Instant::now() + window;
    loop {
        let remain = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remain.is_zero() {
            break;
        }
        match tokio::time::timeout(remain, ws.next()).await {
            Ok(Some(Ok(Message::Text(txt)))) => frames.push(txt.to_string()),
            Ok(Some(Ok(_))) => continue,
            _ => break,
        }
    }
    frames
}

#[tokio::test]
async fn project_scoped_mobile_ws_drops_foreign_events_and_frames_across_aliases_live_and_replay() {
    let (port, root, data_dir, state, srv_task) = start_test_server("ws-scope").await;
    let db = state.db.as_ref().expect("db");

    fs::create_dir_all(data_dir.join("qa-evidence/shots")).expect("mkdir shots");
    fs::write(data_dir.join("qa-evidence/shots/ok.png"), VALID_PNG).expect("write png");

    let alpha_dir = root.join("work-alpha");
    let bravo_dir = root.join("work-bravo");
    fs::create_dir_all(&alpha_dir).expect("mkdir alpha");
    fs::create_dir_all(&bravo_dir).expect("mkdir bravo");

    db.create_project(&json!({
        "id": "proj-alpha",
        "name": "Alpha",
        "path": alpha_dir.to_string_lossy()
    }))
    .expect("create alpha");
    db.create_project(&json!({
        "id": "proj-bravosecret",
        "name": "Bravo Secret",
        "path": bravo_dir.to_string_lossy()
    }))
    .expect("create bravo");

    let applied = af_desk_db::ProjectionWriter::for_data_dir(&data_dir)
        .apply_snapshot_value(&json!({
            "schema": "af-board/1",
            "projects": [
                {"id": "pub-alpha", "path": alpha_dir.to_string_lossy(), "board": {"runs": []}},
                {"id": "pub-bravosecret", "path": bravo_dir.to_string_lossy(), "board": {"runs": []}}
            ]
        }))
        .expect("apply af projection");
    assert!(applied.is_complete());

    let (sess_alpha, _) = db
        .create_session(
            &json!({ "provider": "claude", "projectId": "proj-alpha", "cwd": alpha_dir.to_string_lossy() }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("sess alpha");
    let (sess_bravo, _) = db
        .create_session(
            &json!({ "provider": "claude", "projectId": "proj-bravosecret", "cwd": bravo_dir.to_string_lossy() }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("sess bravo");

    let (st_tkt, tkt_body, _) = send_json(
        port,
        "cds_2616_pub_alpha_ro",
        "POST",
        "/api/auth/ws-ticket",
        Some(&json!({})),
    )
    .await;
    assert_eq!(st_tkt, StatusCode::OK, "ws-ticket: {tkt_body}");
    let ro_ticket = tkt_body["ticket"].as_str().expect("ticket");

    let mut ws_owner = connect_ws(&format!("ws://127.0.0.1:{port}/ws"), Some(TEST_TOKEN)).await;
    let mut ws_alpha_bearer = connect_ws(
        &format!("ws://127.0.0.1:{port}/ws"),
        Some("cds_2616_alpha_std"),
    )
    .await;
    let mut ws_pub_alpha_ticket = connect_ws(
        &format!("ws://127.0.0.1:{port}/ws?ticket={ro_ticket}"),
        None,
    )
    .await;

    for ws in [
        &mut ws_owner,
        &mut ws_alpha_bearer,
        &mut ws_pub_alpha_ticket,
    ] {
        let hello = ws.next().await.expect("hello").expect("hello ok");
        let parsed: Value = serde_json::from_str(hello.to_text().expect("txt")).expect("json");
        assert_eq!(parsed["type"], "hello");
    }

    db.create_qa_evidence(
        &json!({
            "evidenceId": "qa-ev-bravo-secret",
            "projectId": "proj-bravosecret",
            "layer": "release_build",
            "artifacts": [{
                "artifactId": "shot-1",
                "mimeType": "image/png",
                "relativePath": "shots/ok.png",
                "sha256": sha256_lower_hex(VALID_PNG)
            }]
        }),
        "desktop_owner:local-human",
    )
    .expect("qa ev bravo");
    db.create_qa_evidence(
        &json!({
            "evidenceId": "qa-ev-alpha-stored",
            "projectId": "proj-alpha",
            "layer": "release_build",
            "artifacts": [{
                "artifactId": "shot-1",
                "mimeType": "image/png",
                "relativePath": "shots/ok.png",
                "sha256": sha256_lower_hex(VALID_PNG)
            }]
        }),
        "desktop_owner:local-human",
    )
    .expect("qa ev alpha stored");
    db.create_qa_evidence(
        &json!({
            "evidenceId": "qa-ev-alpha-public",
            "projectId": "pub-alpha",
            "layer": "release_build",
            "artifacts": [{
                "artifactId": "shot-1",
                "mimeType": "image/png",
                "relativePath": "shots/ok.png",
                "sha256": sha256_lower_hex(VALID_PNG)
            }]
        }),
        "desktop_owner:local-human",
    )
    .expect("qa ev alpha public");

    db.append_event(
        None,
        "projects.reordered",
        &json!({ "projectIds": ["proj-bravosecret", "proj-alpha"] }),
    )
    .expect("reordered");
    db.append_event(
        None,
        "future.unclassified.secret_event",
        &json!({ "secret": "UNCLASSIFIED_LEAK_2616" }),
    )
    .expect("unclassified");
    state.batch4_state.notify_db_changed();

    state.batch4_state.publish_ephemeral_event(
        "agent.turn.progress",
        None,
        Some(sess_bravo.id.clone()),
        json!({ "sessionId": sess_bravo.id, "turnId": "t-bravo", "label": "BRAVO_PROGRESS" }),
    );
    state.batch4_state.publish_ephemeral_event(
        "agent.turn.progress",
        None,
        Some(sess_alpha.id.clone()),
        json!({ "sessionId": sess_alpha.id, "turnId": "t-alpha", "label": "ALPHA_PROGRESS" }),
    );
    state.batch4_state.publish_frame(json!({
        "type": "swarm_batch",
        "action": "proposed",
        "projectId": "pub-bravosecret",
        "batchId": "batch-bravo-secret"
    }));
    state.batch4_state.publish_frame(json!({
        "type": "swarm_batch",
        "action": "proposed",
        "projectId": "pub-alpha",
        "batchId": "batch-alpha-ok"
    }));
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, created_at, updated_at) \
             VALUES ('inbox-free', 'info', 'open', 'normal', 'needs_you', 'FREE_DB_INBOX', ?1, ?1)",
            [SEED_NOW],
        )?;
        Ok(())
    })
    .expect("seed projectless inbox item");
    state.batch4_state.publish_frame(json!({
        "type": "inbox",
        "items": [
            { "id": "af:bravo", "projectId": "proj-bravosecret", "title": "BRAVO_AF_INBOX" },
            { "id": "af:alpha", "projectId": "proj-alpha", "title": "ALPHA_AF_INBOX" }
        ],
        "afInboxVersion": { "serverId": "s", "revision": 2 }
    }));

    let (owner_live, bearer_live, ticket_live) = tokio::join!(
        collect_ws_texts(&mut ws_owner, Duration::from_millis(600)),
        collect_ws_texts(&mut ws_alpha_bearer, Duration::from_millis(600)),
        collect_ws_texts(&mut ws_pub_alpha_ticket, Duration::from_millis(600)),
    );
    let owner_live = owner_live.join("\n");
    let bearer_live = bearer_live.join("\n");
    let ticket_live = ticket_live.join("\n");

    assert!(
        owner_live.contains("qa-ev-bravo-secret"),
        "owner must see bravo qa: {owner_live}"
    );
    assert!(
        owner_live.contains("qa-ev-alpha-stored"),
        "owner must see alpha qa: {owner_live}"
    );
    assert!(
        owner_live.contains("BRAVO_PROGRESS"),
        "owner must see bravo progress"
    );
    assert!(
        owner_live.contains("batch-bravo-secret"),
        "owner must see bravo swarm_batch"
    );
    assert!(
        owner_live.contains("BRAVO_AF_INBOX"),
        "owner must see bravo inbox frame"
    );
    assert!(
        owner_live.contains("UNCLASSIFIED_LEAK_2616"),
        "owner sees unclassified event"
    );

    for (name, live) in [
        ("bearer(proj-alpha)", &bearer_live),
        ("ticket(pub-alpha,readonly)", &ticket_live),
    ] {
        assert!(
            live.contains("qa-ev-alpha-stored"),
            "{name} missing stored-id alpha qa: {live}"
        );
        assert!(
            live.contains("qa-ev-alpha-public"),
            "{name} missing public-id alpha qa: {live}"
        );
        assert!(
            live.contains("ALPHA_PROGRESS"),
            "{name} missing alpha progress: {live}"
        );
        assert!(
            live.contains("batch-alpha-ok"),
            "{name} missing alpha swarm_batch: {live}"
        );
        assert!(
            live.contains("ALPHA_AF_INBOX"),
            "{name} missing alpha inbox frame: {live}"
        );
        assert!(
            !live.contains("FREE_DB_INBOX"),
            "{name} leaked projectless inbox item: {live}"
        );
        assert!(
            !live.contains("qa-ev-bravo-secret"),
            "{name} leaked bravo qa: {live}"
        );
        assert!(
            !live.contains("bravosecret"),
            "{name} leaked bravosecret: {live}"
        );
        assert!(
            !live.contains("BRAVO_PROGRESS"),
            "{name} leaked bravo progress: {live}"
        );
        assert!(
            !live.contains("batch-bravo-secret"),
            "{name} leaked bravo swarm_batch: {live}"
        );
        assert!(
            !live.contains("BRAVO_AF_INBOX"),
            "{name} leaked bravo inbox frame: {live}"
        );
        assert!(
            !live.contains("UNCLASSIFIED_LEAK_2616"),
            "{name} leaked unclassified event: {live}"
        );
    }

    for ws in [&mut ws_alpha_bearer, &mut ws_pub_alpha_ticket] {
        ws.send(Message::Text(
            json!({ "type": "subscribe", "fromSeq": 0 })
                .to_string()
                .into(),
        ))
        .await
        .expect("send replay subscribe");
    }
    let (bearer_replay, ticket_replay) = tokio::join!(
        collect_ws_texts(&mut ws_alpha_bearer, Duration::from_millis(500)),
        collect_ws_texts(&mut ws_pub_alpha_ticket, Duration::from_millis(500)),
    );
    for (name, replay) in [
        ("bearer(proj-alpha)", bearer_replay.join("\n")),
        ("ticket(pub-alpha,readonly)", ticket_replay.join("\n")),
    ] {
        assert!(
            replay.contains("qa-ev-alpha-stored"),
            "{name} replay missing alpha stored: {replay}"
        );
        assert!(
            replay.contains("qa-ev-alpha-public"),
            "{name} replay missing alpha public: {replay}"
        );
        assert!(
            !replay.contains("qa-ev-bravo-secret"),
            "{name} replay leaked bravo qa: {replay}"
        );
        assert!(
            !replay.contains("bravosecret"),
            "{name} replay leaked bravosecret: {replay}"
        );
        assert!(
            !replay.contains("UNCLASSIFIED_LEAK_2616"),
            "{name} replay leaked unclassified: {replay}"
        );
    }

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

const MULTI_PHONE: (&str, &str, &[&str]) = (
    "cds_2616_alpha_charlie",
    "mobile:standard",
    &["pub-alpha", "proj-charlie"],
);
const NEIGHBOUR_PHONE: (&str, &str, &[&str]) = (
    "cds_2616_neighbour_std",
    "mobile:standard",
    &["proj-bravosecret"],
);
const UNRESTRICTED_PHONE: &str = "cds_2616_unrestricted";
const FAKE_HOST_ID: &str = "0190a1b2-c3d4-7e5f-8a9b-00000000f00d";
const ALPHA_RUN: &str = "0190a1b2-c3d4-7e5f-8a9b-0000000000a1";
const BRAVO_RUN: &str = "0190a1b2-c3d4-7e5f-8a9b-0000000000b2";

const FAKE_BOARD_AF: &str = r#"#!/bin/sh
here="$(cd "$(dirname "$0")" && pwd)"
printf '%s\n' "$*" >> "$here/calls.log"
cmd="${1:-}"
[ $# -gt 0 ] && shift
case "$cmd" in
  state-root) printf '{"resolved":"%s"}\n' "$here/state" ;;
  host) printf '0190a1b2-c3d4-7e5f-8a9b-00000000f00d\n' ;;
  status)
    case " $* " in
      *" --all "*) cat "$here/board.json" ;;
      *) printf '{"schema":"af-board/1","runs":[],"cards":[]}\n' ;;
    esac ;;
  scope)
    run=""; status_file=""
    while [ $# -gt 0 ]; do
      case "$1" in
        --) break ;;
        --run) run="$2"; shift 2 ;;
        --status-file) status_file="$2"; shift 2 ;;
        *) shift ;;
      esac
    done
    printf '{"scope":"admitted","run":"%s","leaf":"worker-1","pid":%s}\n' "$run" "$$" > "$status_file.tmp"
    mv -f "$status_file.tmp" "$status_file"
    exec sleep 120 ;;
  *) exit 2 ;;
esac
"#;

struct ScopeFixture {
    port: u16,
    root: PathBuf,
    state: Arc<ServerState>,
    server: tokio::task::JoinHandle<()>,
    http_pool: HttpPool,
    alpha_session: String,
    alpha_public_session: String,
    bravo_session: String,
    foreign_ids: Vec<(&'static str, String)>,
    allowed_ids: Vec<(&'static str, String)>,
}

impl ScopeFixture {
    async fn owner(&self, method: &str, path: &str, body: Value) -> Value {
        let (status, parsed, raw) = self
            .http_pool
            .send_json(TEST_TOKEN, method, path, Some(&body))
            .await;
        assert!(status.is_success(), "{method} {path}: {status} {raw}");
        parsed
    }

    async fn get(&self, token: &str, path: &str) -> (StatusCode, Value, String) {
        self.http_pool.send_json(token, "GET", path, None).await
    }

    async fn send_json(
        &self,
        token: &str,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> (StatusCode, Value, String) {
        self.http_pool.send_json(token, method, path, body).await
    }

    fn foreign_markers(&self) -> Vec<String> {
        let mut markers = vec![
            "bravosecret".to_string(),
            "Bravo Secret".to_string(),
            BRAVO_RUN.to_string(),
        ];
        markers.extend(self.foreign_ids.iter().map(|(_, id)| id.clone()));
        markers.sort();
        markers.dedup();
        markers
    }

    fn assert_no_foreign_data(&self, context: &str, raw: &str) {
        for marker in self.foreign_markers() {
            assert!(!raw.contains(&marker), "{context} leaked {marker}: {raw}");
        }
    }

    async fn stop(self) {
        if let Some(attach) = &self.state.af_attach {
            attach.shutdown().await;
        }
        self.server.abort();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn restricted_phones() -> Vec<(&'static str, &'static str, &'static [&'static str])> {
    PHONES
        .into_iter()
        .chain([MULTI_PHONE])
        .filter(|(_, _, projects)| !projects.is_empty())
        .collect()
}

fn install_fake_board_af(root: &Path, data_dir: &Path) {
    use std::os::unix::fs::PermissionsExt;

    let bin = root.join("bin");
    fs::create_dir_all(bin.join("state")).expect("mkdir fake af");
    let mut projects = Vec::new();
    for (name, public, run) in [
        ("work-alpha", "pub-alpha", ALPHA_RUN),
        ("work-bravo", "pub-bravosecret", BRAVO_RUN),
    ] {
        let repo = root.join(name);
        let worktree = root.join(format!("wt-{public}"));
        fs::create_dir_all(&repo).expect("mkdir repo");
        fs::create_dir_all(&worktree).expect("mkdir worktree");
        let card = format!("card:{public}");
        projects.push(json!({
            "id": public,
            "path": repo.display().to_string(),
            "kit": {"version": "1.0.0"},
            "board": {
                "schema": "af-board/1",
                "runs": [{
                    "run": run,
                    "origin": card,
                    "host": FAKE_HOST_ID,
                    "provider": "claude",
                    "desired": "live",
                    "card_state": "IDLE",
                    "attempt": {"task": "t1", "n": 1},
                    "turns": 0,
                    "worktree": worktree.display().to_string(),
                    "branch": format!("af/{run}"),
                    "exec_args": ["--permission-mode", "auto"]
                }],
                "cards": [{
                    "key": card,
                    "origin": card,
                    "title": format!("Card {public}"),
                    "provider": "claude",
                    "card_state": "IDLE",
                    "host": FAKE_HOST_ID,
                    "run": run
                }]
            }
        }));
    }
    fs::write(
        bin.join("board.json"),
        json!({
            "schema": "af-board/1",
            "projects": projects,
            "global": {
                "unregistered_scopes": [
                    {"path": root.join("bravosecret-unregistered").display().to_string()}
                ]
            }
        })
        .to_string(),
    )
    .expect("write board");
    for (name, body) in [("af", FAKE_BOARD_AF), ("claude", "#!/bin/sh\nexit 0\n")] {
        let path = bin.join(name);
        fs::write(&path, body).expect("write fake bin");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod fake bin");
    }
    fs::write(
        data_dir.join("tools.lock.json"),
        json!({
            "schema": 1,
            "af": {"path": bin.join("af").display().to_string()},
            "providers": {"claude": {"path": bin.join("claude").display().to_string()}}
        })
        .to_string(),
    )
    .expect("write tools lock");
    fs::write(
        data_dir.join("af-incidents.json"),
        json!({
            "drafts": {
                "inc-bravosecret": {
                    "status": "draft",
                    "contract_id": "desk_projection_parity",
                    "owner_repo": "desk",
                    "data": {
                        "projectId": "proj-bravosecret",
                        "symptom": "bravosecret symptom",
                        "summary": "bravosecret summary"
                    }
                }
            }
        })
        .to_string(),
    )
    .expect("write incidents");
    fs::write(
        data_dir.join("af-incidents-tracking.json"),
        json!({"inc-bravosecret": {"status": "open", "summary": "bravosecret tracking"}})
            .to_string(),
    )
    .expect("write incident tracking");
}

async fn start_scope_fixture(label: &str) -> ScopeFixture {
    let (port, root, data_dir, state, server) =
        start_test_server_prepared(label, install_fake_board_af).await;
    *state
        .batch3_state
        .env
        .test_provider_bin
        .lock()
        .expect("test provider bin") = Some(root.join("bin").join("claude"));
    let db = Arc::clone(state.db.as_ref().expect("db"));
    let charlie_dir = root.join("work-charlie");
    fs::create_dir_all(&charlie_dir).expect("mkdir charlie");
    for (id, name, dir) in [
        ("proj-alpha", "Alpha Visible", root.join("work-alpha")),
        (
            "proj-bravosecret",
            "Bravo Secret Project",
            root.join("work-bravo"),
        ),
        ("proj-charlie", "Charlie Visible", charlie_dir),
    ] {
        db.create_project(&json!({"id": id, "name": name, "path": dir.to_string_lossy()}))
            .expect("create project");
    }
    let board: Value =
        serde_json::from_slice(&fs::read(root.join("bin/board.json")).expect("read board"))
            .expect("parse board");
    assert!(
        af_desk_db::ProjectionWriter::for_data_dir(&data_dir)
            .apply_snapshot_value(&board)
            .expect("apply projection")
            .is_complete()
    );
    let session = |project: &str, title: &str, dir: &str| {
        db.create_session(
            &json!({
                "provider": "claude",
                "projectId": project,
                "cwd": root.join(dir).to_string_lossy(),
                "title": title
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session")
        .0
        .id
    };
    let alpha_session = session("proj-alpha", "Alpha Session", "work-alpha");
    let alpha_public_session = session("pub-alpha", "Alpha Public Session", "work-alpha");
    let bravo_session = session("proj-bravosecret", "Bravo Secret Session", "work-bravo");
    let charlie_session = session("proj-charlie", "Charlie Session", "work-charlie");

    for (bot, project) in [
        ("bot-alpha", "proj-alpha"),
        ("bot-bravosecret", "proj-bravosecret"),
    ] {
        db.create_bot_with_actor(
            &json!({"botId": bot, "slug": bot, "displayName": bot, "projectId": project}),
            "desktop_owner:local-human",
        )
        .expect("create bot");
    }
    let now = "2026-12-22T00:00:00Z";
    let ledger_rows = [
        (&alpha_session, "proj-alpha", 100),
        (&alpha_public_session, "pub-alpha", 20),
        (&charlie_session, "proj-charlie", 3),
        (&bravo_session, "proj-bravosecret", 5000),
    ];
    db.with_conn(|conn| {
        for (sid, project, tokens) in ledger_rows {
            conn.execute(
                "INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, model, role, source, input_tokens, ts, updated_at) \
                 VALUES (?1, 'turn-1', 'thread-1', ?2, 'claude', 'sample-model', 'coding', 'chat', ?3, ?4, ?4)",
                af_desk_db::rusqlite::params![sid, project, tokens, now],
            )?;
        }
        for (sid, project, tag) in [
            (&alpha_session, "proj-alpha", "alpha"),
            (&bravo_session, "proj-bravosecret", "bravosecret"),
        ] {
            conn.execute(
                "INSERT INTO runners (id, backend, is_home, runner_id, project_id, session_id, state, created_at, last_error) \
                 VALUES (?1, 'local', 0, ?1, ?2, ?3, 'connected', ?4, ?1)",
                [format!("runner-{tag}").as_str(), project, sid.as_str(), now],
            )?;
            conn.execute(
                "INSERT INTO inbox_items (id, kind, status, priority, notify, title, project_id, session_id, created_at, updated_at) \
                 VALUES (?1, 'info', 'open', 'normal', 'needs_you', ?1, ?2, ?3, ?4, ?4)",
                [format!("inbox-{tag}").as_str(), project, sid.as_str(), now],
            )?;
            conn.execute(
                "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, project_id, session_id, created_at) \
                 VALUES (?1, 'file', ?1, 'text/plain', ?1, 1, ?2, ?3, ?4)",
                [format!("artifact-{tag}").as_str(), project, sid.as_str(), now],
            )?;
            conn.execute(
                "INSERT INTO channel_action_tickets (action_id, record_id, provider, channel_id, project, run, action_key, op, created_at, expires_at) \
                 VALUES (?1, ?1, 'slack', ?1, ?2, ?1, ?1, 'approve', ?3, '2099-01-01T00:00:00Z')",
                [format!("ticket-{tag}").as_str(), project, now],
            )?;
            conn.execute(
                "INSERT INTO channel_pairings (id, pairing_id, provider, sender_id, display_name, provenance, scopes_json, allowed_projects_json, token_hash, created_at, expires_at) \
                 VALUES (?1, ?1, 'slack', ?1, ?1, 'local', '[]', ?2, ?3, ?4, '2099-01-01T00:00:00Z')",
                [
                    format!("pairing-{tag}").as_str(),
                    json!([project]).to_string().as_str(),
                    sha256_lower_hex(tag.as_bytes()).as_str(),
                    now,
                ],
            )?;
            conn.execute(
                "INSERT INTO session_tool_approvals (approval_id, session_id, turn_id, provider, request_id, tool_name, tool_input_json, risk_level, action_hash, created_at, expires_at) \
                 VALUES (?1, ?2, 'turn-1', 'claude', ?1, ?1, '{}', 'low', ?3, ?4, '2099-01-01T00:00:00Z')",
                [
                    format!("approval-{tag}").as_str(),
                    sid.as_str(),
                    sha256_lower_hex(tag.as_bytes()).as_str(),
                    now,
                ],
            )?;
        }
        conn.execute(
            "INSERT INTO mcp_marketplace_installs (install_id, catalog_id, name, title_ko, publisher, trust_tier, category, transport, risk_tier, pinned_version, spec_without_secrets_json, target_bot_ids_json, installed_at, updated_at) \
             VALUES ('install-shared', 'sample', 'sample', 'sample', 'sample', 'verified_official', 'dev_code', 'stdio', 'read_only', '1.0.0', '{\"type\":\"stdio\",\"command\":\"true\",\"args\":[]}', '[\"bot-alpha\",\"bot-bravosecret\"]', 1, 1)",
            [],
        )?;
        Ok(())
    })
    .expect("seed rows");

    let mut fixture = ScopeFixture {
        port,
        root,
        state,
        server,
        http_pool: HttpPool::new(port),
        allowed_ids: vec![
            ("projects", "proj-alpha".to_string()),
            ("sessions", alpha_session.clone()),
            ("bots", "bot-alpha".to_string()),
            ("rooms", "room-alpha".to_string()),
        ],
        alpha_session,
        alpha_public_session,
        bravo_session: bravo_session.clone(),
        foreign_ids: vec![
            ("projects", "proj-bravosecret".to_string()),
            ("projects", "pub-bravosecret".to_string()),
            ("sessions", bravo_session),
            ("bots", "bot-bravosecret".to_string()),
            ("rooms", "room-bravosecret".to_string()),
            ("harness-progress", BRAVO_RUN.to_string()),
            ("inbox", "inbox-bravosecret".to_string()),
            ("artifacts", "artifact-bravosecret".to_string()),
            ("drafts", "inc-bravosecret".to_string()),
        ],
    };

    fixture
        .owner(
            "PATCH",
            "/api/settings",
            json!({
                "projects": {
                    "proj-alpha": {"autonomy": "read_only"},
                    "proj-bravosecret": {"autonomy": "full"}
                },
                "providers": {"projects": {
                    "proj-alpha": {"orchestrator": {"provider": "claude"}},
                    "pub-bravosecret": {"orchestrator": {"provider": "claude"}}
                }},
                "imageGeneration": {"projects": {
                    "pub-alpha": {"dailyCap": 3},
                    "proj-bravosecret": {"dailyCap": 4}
                }},
                "tokenSaver": {"projects": {
                    "proj-alpha": {"level": "lite"},
                    "proj-bravosecret": {"level": "full"}
                }}
            }),
        )
        .await;
    fixture
        .owner(
            "PUT",
            "/api/usage/settings",
            json!({"budgets": [
                {"id": "budget-alpha", "projectId": "proj-alpha", "period": "daily", "limitUsd": 5.0},
                {"id": "budget-bravosecret", "projectId": "proj-bravosecret", "period": "daily", "limitUsd": 6.0}
            ]}),
        )
        .await;
    fixture
        .owner(
            "POST",
            "/api/af/diagnostics/render",
            json!({"projectId": "proj-bravosecret", "note": "bravosecret trace"}),
        )
        .await;
    for (tag, project) in [("alpha", "proj-alpha"), ("bravosecret", "proj-bravosecret")] {
        fixture
            .owner(
                "POST",
                &format!("/api/bots/bot-{tag}/routines"),
                json!({
                    "routineId": format!("routine-{tag}"),
                    "name": format!("Routine {tag}"),
                    "prompt": format!("prompt {tag}"),
                    "scheduleType": "interval",
                    "intervalSeconds": 3600
                }),
            )
            .await;
        fixture
            .owner(
                "POST",
                "/api/bots/rooms",
                json!({
                    "roomId": format!("room-{tag}"),
                    "name": format!("Room {tag}"),
                    "mode": "coordinator",
                    "members": [format!("bot-{tag}")],
                    "autoRun": false
                }),
            )
            .await;
        let automation = fixture
            .owner(
                "POST",
                "/api/automations",
                json!({
                    "name": format!("Automation {tag}"),
                    "trigger": {},
                    "action": {},
                    "target": {"projectId": project}
                }),
            )
            .await;
        let request = db
            .create_qa_request(&json!({
                "projectId": project,
                "commitSha": "deadbeef",
                "afRun": if tag == "alpha" { ALPHA_RUN } else { BRAVO_RUN },
                "cardKey": format!("card-{tag}")
            }))
            .expect("seed qa request");
        if tag == "bravosecret" {
            for (segment, value) in [
                ("automations", &automation["id"]),
                ("requests", &request["requestId"]),
            ] {
                fixture
                    .foreign_ids
                    .push((segment, value.as_str().expect("seeded id").to_string()));
            }
        }
    }
    fixture
}

#[tokio::test]
async fn scoped_phone_af_state_keeps_allowed_runs_and_drops_foreign_attach_runs() {
    let fx = start_scope_fixture("af-state").await;
    let attach = Arc::clone(fx.state.af_attach.as_ref().expect("attach supervisor"));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while attach.attach_status().active_runs.len() < 2 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "both runs must attach: {:?}",
            attach.attach_status()
        );
        let _ = attach.tick_once().await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    for (token, scope, projects) in restricted_phones() {
        for path in ["/api/af/state", "/api/snapshot"] {
            let context = format!("{scope} {projects:?} {path}");
            let (status, body, raw) = fx.get(token, path).await;
            assert_eq!(status, StatusCode::OK, "{context}: {raw}");
            fx.assert_no_foreign_data(&context, &raw);
            let af = if path == "/api/snapshot" {
                &body["af"]
            } else {
                &body
            };
            assert_eq!(af["attach"]["active_runs"], json!([ALPHA_RUN]), "{context}");
            assert_eq!(af["runs"].as_array().map(Vec::len), Some(1), "{context}");
            assert_eq!(af["runs"][0]["run"], ALPHA_RUN, "{context}");
            assert_eq!(af["cards"].as_array().map(Vec::len), Some(1), "{context}");
            assert_eq!(af["cards"][0]["run"], ALPHA_RUN, "{context}");
            assert_eq!(af["projects"][0]["id"], "pub-alpha", "{context}");
        }
    }

    let (status, body, _) = fx.get(UNRESTRICTED_PHONE, "/api/af/state").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["attach"]["active_runs"].as_array().map(Vec::len),
        Some(2)
    );
    assert_eq!(body["runs"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        body["unregistered_scopes"].as_array().map(Vec::len),
        Some(1)
    );
    fx.stop().await;
}

#[tokio::test]
async fn scoped_phone_settings_and_runners_hide_foreign_projects() {
    let fx = start_scope_fixture("settings").await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    db.with_conn(|conn| {
        for (runner, project, session) in [
            ("runner-free", None, None),
            ("runner-own", Some(""), Some(fx.alpha_session.as_str())),
            ("runner-blank", Some(""), Some(fx.bravo_session.as_str())),
            ("runner-lost", Some(""), Some("missing-2616")),
        ] {
            conn.execute(
                "INSERT INTO runners (id, backend, is_home, runner_id, project_id, session_id, state, created_at) \
                 VALUES (?1, 'local', 0, ?1, ?2, ?3, 'connected', ?4)",
                af_desk_db::rusqlite::params![runner, project, session, SEED_NOW],
            )?;
        }
        Ok(())
    })
    .expect("seed runners");
    let runner_ids = |body: &Value| -> BTreeSet<String> {
        body["runners"]
            .as_array()
            .expect("runners")
            .iter()
            .filter_map(|runner| runner["id"].as_str().map(str::to_string))
            .collect()
    };
    let own_runners = ["runner-alpha", "runner-free", "runner-own"].map(str::to_string);
    for (token, scope, projects) in restricted_phones() {
        for path in ["/api/settings", "/api/snapshot"] {
            let context = format!("{scope} {projects:?} {path}");
            let (status, body, raw) = fx.get(token, path).await;
            assert_eq!(status, StatusCode::OK, "{context}: {raw}");
            fx.assert_no_foreign_data(&context, &raw);
            let settings = if path == "/api/snapshot" {
                assert_eq!(
                    runner_ids(&body),
                    BTreeSet::from(own_runners.clone()),
                    "{context}"
                );
                &body["settings"]
            } else {
                &body
            };
            assert_eq!(
                settings["projects"]["proj-alpha"]["autonomy"], "read_only",
                "{context}"
            );
            assert_eq!(
                settings["imageGeneration"]["projects"]["pub-alpha"]["dailyCap"], 3,
                "{context}"
            );
            assert_eq!(
                settings["tokenSaver"]["projects"]["proj-alpha"]["level"], "lite",
                "{context}"
            );
            assert!(
                settings["providers"]["projects"]["proj-alpha"].is_object(),
                "{context}"
            );
        }
    }
    let (_, snapshot, raw) = fx.get(UNRESTRICTED_PHONE, "/api/snapshot").await;
    let everyone = runner_ids(&snapshot);
    for runner in ["runner-bravosecret", "runner-blank", "runner-lost"] {
        assert!(everyone.contains(runner), "{runner}: {raw}");
    }
    let (_, unrestricted, _) = fx.get(UNRESTRICTED_PHONE, "/api/settings").await;
    let (_, owner, _) = fx.get(TEST_TOKEN, "/api/settings").await;
    assert_eq!(unrestricted, owner);
    assert_eq!(
        unrestricted["projects"]["proj-bravosecret"]["autonomy"],
        "full"
    );
    fx.stop().await;
}

fn foreign_paths(fx: &ScopeFixture, template: &str) -> Vec<(String, Option<(String, String)>)> {
    const MISSING: &str = "missing-2616";
    let parts: Vec<&str> = template.split('/').collect();
    let kinds: Vec<&str> = parts
        .windows(2)
        .filter(|pair| pair[1] == "{param}")
        .map(|pair| pair[0])
        .collect();
    let render = |values: &[String]| {
        let mut values = values.iter();
        parts
            .iter()
            .map(|part| match *part {
                "{param}" => values.next().expect("slot value").as_str(),
                other => other,
            })
            .collect::<Vec<_>>()
            .join("/")
    };
    let of_kind = |ids: &[(&'static str, String)], kind: &str| -> Vec<String> {
        ids.iter()
            .filter(|(known, _)| *known == kind)
            .map(|(_, id)| id.clone())
            .collect()
    };
    let foreign: Vec<Vec<String>> = kinds
        .iter()
        .map(|kind| of_kind(&fx.foreign_ids, kind))
        .collect();
    let mut base: Vec<String> = foreign
        .iter()
        .map(|ids| {
            ids.first()
                .cloned()
                .unwrap_or_else(|| "sample-id".to_string())
        })
        .collect();
    let mut paths = Vec::new();
    for (slot, ids) in foreign.iter().enumerate() {
        let parents = if slot == 0 {
            vec![String::new()]
        } else {
            of_kind(&fx.allowed_ids, kinds[0])
        };
        for parent in &parents {
            for id in ids {
                let mut values = base.clone();
                if slot > 0 {
                    values[0].clone_from(parent);
                }
                values[slot].clone_from(id);
                let mut absent = values.clone();
                absent[slot] = MISSING.to_string();
                paths.push((render(&values), Some((id.clone(), render(&absent)))));
            }
        }
    }
    if paths.is_empty() {
        base.iter_mut()
            .for_each(|value| *value = "sample-id".to_string());
        paths.push((render(&base), None));
    }
    paths
}

const SERVER_ONLY_READS: &[&str] = &[
    "/api/ag-ui/bots/{param}/stream",
    "/api/artifacts/{param}",
    "/api/artifacts/{param}/meta",
    "/api/automations/runs/{param}",
    "/api/automations/{param}",
    "/api/automations/{param}/export",
    "/api/bots/approvals?botId=bot-bravosecret",
    "/api/bots/approvals?status=all",
    "/api/bots/rooms/{param}",
    "/api/bots/rooms/{param}/chains/{param}/reply-progress",
    "/api/bots/watches?botId=bot-bravosecret",
    "/api/bots/workflows?botId=bot-bravosecret",
    "/api/bots/workflows/{param}/steps",
    "/api/bots/{param}",
    "/api/bots/{param}/approvals",
    "/api/bots/{param}/capabilities",
    "/api/bots/{param}/chat-models",
    "/api/bots/{param}/computer/stream",
    "/api/bots/{param}/dashboard",
    "/api/bots/{param}/dashboard/diagnostics",
    "/api/bots/{param}/direct-api-budget",
    "/api/bots/{param}/integrations",
    "/api/bots/{param}/library",
    "/api/bots/{param}/memory",
    "/api/bots/{param}/memory/pack",
    "/api/bots/{param}/messages",
    "/api/bots/{param}/pages",
    "/api/bots/{param}/pages/{param}/bundle",
    "/api/bots/{param}/playbooks",
    "/api/bots/{param}/result-checklists/{param}",
    "/api/bots/{param}/route-steps",
    "/api/bots/{param}/routines",
    "/api/bots/{param}/runs",
    "/api/bots/{param}/runs/{param}/events/verify",
    "/api/bots/{param}/skills",
    "/api/bots/{param}/tone",
    "/api/bots/{param}/tools/intents",
    "/api/bots/{param}/tools/receipts/{param}",
    "/api/bots/{param}/turns/contexts",
    "/api/bots/{param}/workflows",
    "/api/bots/{param}/workflows/{param}",
    "/api/bots/{param}/worktrees",
    "/api/connectors/bots/{param}/bindings",
    "/api/factory",
    "/api/factory/status",
    "/api/harness-progress/{param}",
    "/api/inbox/{param}",
    "/api/live-surfaces/{param}",
    "/api/orchestration/projects/{param}/pm",
    "/api/orchestration/projects/{param}/status",
    "/api/projects/{param}",
    "/api/projects/{param}/factory",
    "/api/projects/{param}/materials/{param}",
    "/api/projects/{param}/review-outcomes",
    "/api/projects/{param}/self-improvement",
    "/api/projects/{param}/sessions/archived",
    "/api/projects/{param}/skill-evaluation",
    "/api/projects/{param}/swarm/batches",
    "/api/projects/{param}/swarm/batches/{param}",
    "/api/projects/{param}/vision",
    "/api/prs/{param}",
    "/api/qa-evidence/{param}",
    "/api/qa-evidence/{param}/image",
    "/api/qa/requests/{param}",
    "/api/qa/requests/{param}/jobs/{param}/{param}/artifacts/{param}",
    "/api/recall/audit",
    "/api/recall/memories/{param}",
    "/api/rooms/{param}/messages",
    "/api/sessions/resumable",
    "/api/sessions/{param}/browser/tabs",
    "/api/sessions/{param}/checkpoints",
    "/api/sessions/{param}/commands",
    "/api/sessions/{param}/diff",
    "/api/sessions/{param}/export",
    "/api/sessions/{param}/git/status",
    "/api/sessions/{param}/github",
    "/api/sessions/{param}/items/{param}/output",
    "/api/sessions/{param}/items/{param}/source",
    "/api/sessions/{param}/live-surfaces",
    "/api/sessions/{param}/queue",
    "/api/sessions/{param}/snapshot",
    "/api/sessions/{param}/threads/{param}",
    "/api/sessions/{param}/tool-approvals",
    "/api/tool-approvals?status=all",
];

#[tokio::test]
async fn scoped_phone_client_reads_never_return_foreign_data_or_reveal_existence() {
    let mut fx = start_scope_fixture("sweep").await;
    seed_scoped_rows(&fx);
    seed_child_rows(&mut fx);
    let mut templates: BTreeSet<String> = cached_all_repo_calls()
        .iter()
        .filter(|call| matches!(call.method.as_str(), "GET" | "HEAD"))
        .map(|call| call.path.clone())
        .filter(|path| path.starts_with("/api/") && !path.ends_with("/stream"))
        .collect();
    templates.extend(
        MOBILE_READ_ROUTE_POLICIES
            .iter()
            .filter(|entry| !entry.pattern.contains('*'))
            .map(|entry| entry.pattern.to_string()),
    );
    templates.extend(
        [
            "/api/usage/projects/{param}",
            "/api/usage/sessions/{param}",
            "/api/usage/sessions/bot:bot-bravosecret",
            "/api/usage/sessions/room:room-bravosecret",
            "/api/af/review/status?projectId=proj-bravosecret",
            "/api/af/incidents/drafts/{param}",
            "/api/af/retro/proposals?project=proj-bravosecret",
            "/api/usage/report?from=2026-12-01&to=2026-12-31",
            "/api/usage/breakdown?from=2026-12-01&to=2026-12-31",
            "/api/usage/export.csv?from=2026-12-01&to=2026-12-31",
            "/api/schedules/calendar?start=1797897600000&end=1798502400000",
            "/api/providers/claude/history",
            "/api/providers/codex/history/hide",
            "/api/orchestration/orchestrator/messages",
        ]
        .map(str::to_string),
    );
    templates.extend(SERVER_ONLY_READS.iter().map(|path| (*path).to_string()));
    let phones = restricted_phones();
    let selected_phones = [phones[0], phones[3], phones[4]];
    let mut swept = BTreeSet::new();
    let mut sweep_items = Vec::new();
    let mut missing_keys = BTreeSet::new();
    for template in &templates {
        for (path, compare) in foreign_paths(&fx, template) {
            let route = path.split('?').next().expect("route");
            swept.extend(classify_mobile_read_route(route).map(|entry| entry.pattern));
            for phone in selected_phones {
                if let Some((_, missing_path)) = &compare {
                    missing_keys.insert((phone.0, missing_path.clone()));
                }
                sweep_items.push((path.clone(), compare.clone(), phone));
            }
        }
    }
    let sem = Arc::new(Semaphore::new(6));
    let missing_cache: BTreeMap<(&str, String), (StatusCode, String)> =
        join_all(missing_keys.into_iter().map(|(token, missing_path)| {
            let fx = &fx;
            let sem = Arc::clone(&sem);
            async move {
                let _permit = sem.acquire().await.expect("semaphore");
                let (status, _, raw) = fx.get(token, &missing_path).await;
                ((token, missing_path), (status, raw))
            }
        }))
        .await
        .into_iter()
        .collect();
    let foreign_markers = fx.foreign_markers();
    let mut problems: Vec<String> = join_all(sweep_items.into_iter().map(
        |(path, compare, (token, scope, projects))| {
            let fx = &fx;
            let sem = Arc::clone(&sem);
            let missing_cache = &missing_cache;
            let foreign_markers = &foreign_markers;
            async move {
                let _permit = sem.acquire().await.expect("semaphore");
                let context = format!("{scope} {projects:?} GET {path}");
                let (status, _, raw) = fx.get(token, &path).await;
                if let Some((id, missing_path)) = &compare {
                    let (missing_status, missing_raw) = missing_cache
                        .get(&(token, missing_path.clone()))
                        .expect("cached missing response");
                    if status.is_success()
                        || status != *missing_status
                        || raw.replace(id.as_str(), "") != missing_raw.replace("missing-2616", "")
                    {
                        return Some(format!(
                            "{context}: {status} {raw:.200} != missing {missing_status} {missing_raw:.200}"
                        ));
                    }
                    return None;
                }
                let body = if status.is_success() {
                    raw
                } else {
                    raw.replace("bot-bravosecret", "")
                        .replace("room-bravosecret", "")
                        .replace("proj-bravosecret", "")
                };
                for marker in foreign_markers {
                    if body.contains(marker) {
                        return Some(format!("{context}: {status} leaked {marker}: {body:.300}"));
                    }
                }
                None
            }
        },
    ))
    .await
    .into_iter()
    .flatten()
    .collect();
    problems.dedup();
    assert!(
        problems.is_empty(),
        "{} scoped reads leak or reveal foreign data:\n{}",
        problems.len(),
        problems.join("\n")
    );
    let unswept: Vec<_> = MOBILE_READ_ROUTE_POLICIES
        .iter()
        .filter(|entry| {
            matches!(
                entry.policy,
                MobileReadScopePolicy::ProjectScopedFilter
                    | MobileReadScopePolicy::ProjectScopedResource
            ) && !swept.contains(entry.pattern)
        })
        .map(|entry| entry.pattern)
        .collect();
    assert!(
        unswept.is_empty(),
        "scoped policies without a swept request: {unswept:?}"
    );

    let child_templates = [
        "/api/bots/bot-alpha/tools/receipts/call-{tag}",
        "/api/bots/bot-alpha/runs/botrun-{tag}/events/verify",
        "/api/bots/workflows/workflow-{tag}/steps",
        "/api/automations/runs/autorun-{tag}",
        "/api/harness-progress/botrun-{tag}",
        "/api/bots/bot-{tag}/approvals",
        "/api/bots/rooms/room-{tag}/chains/chain-{tag}/reply-progress",
        "/api/artifacts/artifact-loose-{tag}",
        "/api/artifacts/artifact-loose-{tag}/meta",
        "/api/sessions/{session}/items/mate-{tag}/output",
    ];
    let phones = restricted_phones();
    join_all(child_templates.into_iter().map(|template| {
        let fx = &fx;
        let phones = &phones;
        let sem = Arc::clone(&sem);
        async move {
            let _permit = sem.acquire().await.expect("semaphore");
            let allowed = template
                .replace("{tag}", "alpha")
                .replace("{session}", &fx.alpha_session);
            let foreign = template
                .replace("{tag}", "bravosecret")
                .replace("{session}", &fx.bravo_session);
            for (token, scope, projects) in phones {
                let (status, _, raw) = fx.get(token, &allowed).await;
                assert_eq!(
                    status,
                    StatusCode::OK,
                    "{scope} {projects:?} {allowed}: {raw}"
                );
                let (status, _, raw) = fx.get(token, &foreign).await;
                assert_eq!(
                    status,
                    StatusCode::NOT_FOUND,
                    "{scope} {projects:?} {foreign}: {raw}"
                );
            }
            for token in [TEST_TOKEN, UNRESTRICTED_PHONE] {
                let (status, _, raw) = fx.get(token, &foreign).await;
                assert_eq!(status, StatusCode::OK, "{token} {foreign}: {raw}");
                assert!(!foreign.ends_with("/output") || raw.contains("answer-bravosecret"));
            }
        }
    }))
    .await;
    join_all(phones.iter().map(|(token, scope, projects)| {
        let fx = &fx;
        async move {
            let (_, _, raw) = fx.get(token, "/api/artifacts").await;
            assert!(
                raw.contains("artifact-loose-alpha"),
                "{scope} {projects:?}: {raw}"
            );
        }
    }))
    .await;

    let own_scope = r#"{"projectId":"proj-alpha"}"#;
    let stored = [
        ("fs.read", own_scope),
        (
            "notes.read",
            r#"{"projectIds":["proj-alpha"],"rules":[{"projectId":"proj-bravosecret"},{"projectId":"proj-alpha"}]}"#,
        ),
        (
            "project.read",
            r#"{"projectIds":["proj-alpha","proj-bravosecret"]}"#,
        ),
        ("qa.read", r#"{"projectId":"proj-bravosecret"}"#),
        ("session.read", r#"{"projectId":"proj-bravosecret""#),
    ];
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    db.with_conn(|conn| {
        conn.execute_batch("PRAGMA ignore_check_constraints = ON")?;
        for (capability, scope_json) in stored {
            conn.execute(
                "INSERT INTO bot_capabilities (bot_id, capability, scope_json) VALUES ('bot-alpha', ?1, ?2)",
                [capability, scope_json],
            )?;
        }
        conn.execute_batch("PRAGMA ignore_check_constraints = OFF")?;
        Ok(())
    })
    .expect("seed bot capabilities");
    join_all(phones.iter().map(|(token, scope, projects)| {
        let fx = &fx;
        async move {
            let context = format!("{scope} {projects:?}");
            let (status, detail, raw) = fx.get(token, "/api/bots/bot-alpha").await;
            assert_eq!(status, StatusCode::OK, "{context}: {raw}");
            fx.assert_no_foreign_data(&context, &raw);
            let shown = detail["capabilities"].as_array().expect("capabilities");
            let names: Vec<_> = shown.iter().map(|row| row["capability"].clone()).collect();
            assert_eq!(names, ["fs.read", "notes.read"], "{context}: {raw}");
            assert_eq!(shown[0]["scopeJson"], own_scope, "{context}: {raw}");
            let notes: Value =
                serde_json::from_str(shown[1]["scopeJson"].as_str().expect("scopeJson"))
                    .expect("parse scopeJson");
            assert_eq!(
                notes,
                json!({"projectIds": ["proj-alpha"], "rules": [{"projectId": "proj-alpha"}]}),
                "{context}: {raw}"
            );
            let (status, listed, raw) = fx.get(token, "/api/bots/bot-alpha/capabilities").await;
            assert_eq!(status, StatusCode::OK, "{context}: {raw}");
            fx.assert_no_foreign_data(&context, &raw);
            assert_eq!(
                listed["capabilities"][1]["scope"], notes,
                "{context}: {raw}"
            );
        }
    }))
    .await;
    let unchanged: Vec<Value> = stored
        .iter()
        .map(|(capability, scope_json)| json!({"capability": capability, "scopeJson": scope_json}))
        .collect();
    for token in [TEST_TOKEN, UNRESTRICTED_PHONE] {
        let (status, detail, raw) = fx.get(token, "/api/bots/bot-alpha").await;
        assert_eq!(status, StatusCode::OK, "{token}: {raw}");
        assert_eq!(detail["capabilities"], json!(unchanged), "{token}: {raw}");
    }
    fx.stop().await;
}

#[tokio::test]
async fn scoped_phone_usage_adds_every_allowed_project_and_id_form() {
    let fx = start_scope_fixture("usage").await;
    let range = "from=2026-12-01&to=2026-12-31";
    for (token, _, projects) in restricted_phones() {
        let expected = if projects.len() == 2 { 123 } else { 120 };
        let (status, report, raw) = fx.get(token, &format!("/api/usage/report?{range}")).await;
        assert_eq!(status, StatusCode::OK, "{projects:?}: {raw}");
        assert_eq!(
            report["totals"]["inputTokens"], expected,
            "{projects:?}: {raw}"
        );
        let (status, _, csv) = fx
            .get(token, &format!("/api/usage/export.csv?{range}"))
            .await;
        assert_eq!(status, StatusCode::OK, "{projects:?}");
        assert!(csv.contains(&fx.alpha_session), "{projects:?}: {csv}");
        assert!(
            csv.contains(&fx.alpha_public_session),
            "{projects:?}: {csv}"
        );
        assert!(!csv.contains(&fx.bravo_session), "{projects:?}: {csv}");
        for requested in ["proj-alpha", "pub-alpha"] {
            let (status, report, raw) = fx
                .get(
                    token,
                    &format!("/api/usage/report?{range}&projectId={requested}"),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{projects:?} {requested}: {raw}");
            assert_eq!(
                report["totals"]["inputTokens"], 120,
                "{projects:?} {requested}"
            );
        }
        for requested in ["proj-alpha", "pub-alpha"] {
            let (status, summary, raw) = fx
                .get(token, &format!("/api/usage/projects/{requested}"))
                .await;
            assert_eq!(status, StatusCode::OK, "{projects:?} {requested}: {raw}");
            assert_eq!(
                summary["totals"]["inputTokens"], 120,
                "{projects:?} {requested}: {raw}"
            );
        }
        let (_, budgets, raw) = fx.get(token, "/api/usage/budgets").await;
        assert_eq!(
            budgets["budgets"].as_array().map(Vec::len),
            Some(1),
            "{projects:?}: {raw}"
        );
    }
    let (_, report, _) = fx
        .get(UNRESTRICTED_PHONE, &format!("/api/usage/report?{range}"))
        .await;
    assert_eq!(report["totals"]["inputTokens"], 5123);
    let (_, exact, _) = fx
        .get(
            UNRESTRICTED_PHONE,
            &format!("/api/usage/report?{range}&projectId=proj-alpha"),
        )
        .await;
    assert_eq!(exact["totals"]["inputTokens"], 100);
    fx.stop().await;
}

#[tokio::test]
async fn unrestricted_phone_keeps_qa_and_provider_history_reads() {
    let fx = start_scope_fixture("unrestricted").await;
    let reopened = [
        "/api/qa/browser/sessions",
        "/api/qa/mobile/devices",
        "/api/providers/claude/history",
        "/api/af/diagnostics",
        "/api/decision-metrics/summary",
        "/api/af/incidents",
        "/api/mobile/devices",
    ];
    let sem = Arc::new(Semaphore::new(6));
    let owner_statuses: BTreeMap<&str, StatusCode> = join_all(reopened.into_iter().map(|path| {
        let fx = &fx;
        let sem = Arc::clone(&sem);
        async move {
            let _permit = sem.acquire().await.expect("semaphore");
            let (owner_status, _, _) = fx.get(TEST_TOKEN, path).await;
            (path, owner_status)
        }
    }))
    .await
    .into_iter()
    .collect();
    let denied_when_scoped: Vec<&str> = MOBILE_READ_ROUTE_POLICIES
        .iter()
        .filter(|entry| entry.policy == MobileReadScopePolicy::DeniedWhenProjectScoped)
        .map(|entry| entry.sample_path)
        .collect();
    let unrestricted_check = async {
        for path in reopened {
            let owner_status = owner_statuses[path];
            let (status, _, raw) = fx.get(UNRESTRICTED_PHONE, path).await;
            assert_eq!(status, owner_status, "{path}: {raw}");
            assert_ne!(status, StatusCode::FORBIDDEN, "{path}: {raw}");
        }
    };
    let phones = restricted_phones();
    let restricted_checks = join_all(phones.iter().map(|(token, scope, projects)| {
        let fx = &fx;
        let owner_statuses = &owner_statuses;
        let denied_when_scoped = &denied_when_scoped;
        async move {
            for path in reopened {
                let owner_status = owner_statuses[path];
                let (status, _, raw) = fx.get(token, path).await;
                assert_eq!(status, owner_status, "{scope} {projects:?} {path}: {raw}");
                fx.assert_no_foreign_data(&format!("{scope} {projects:?} {path}"), &raw);
            }
            for path in denied_when_scoped.iter().copied() {
                let (status, body, raw) = fx.get(token, path).await;
                assert_eq!(
                    status,
                    StatusCode::FORBIDDEN,
                    "{scope} {projects:?} {path}: {raw}"
                );
                assert_eq!(body["error"]["code"], "forbidden", "{path}: {raw}");
            }
        }
    }));
    tokio::join!(unrestricted_check, restricted_checks);
    fx.stop().await;
}

async fn get_with_nbsp_bearer(port: u16, token: &str, path: &str) -> (StatusCode, String) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let mut value = format!("Bearer {token}").into_bytes();
    value.push(0xA0);
    let req = Request::builder()
        .method("GET")
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header(
            "authorization",
            http::HeaderValue::from_bytes(&value).expect("header"),
        )
        .body(Full::new(bytes::Bytes::new()))
        .expect("request");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let body = resp
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes()
        .to_vec();
    (status, String::from_utf8_lossy(&body).into_owned())
}

#[tokio::test]
async fn nonstandard_bearer_bytes_cannot_drop_the_project_limit() {
    let fx = start_scope_fixture("bearer-bytes").await;
    for (token, scope, projects) in restricted_phones() {
        for path in [
            "/api/projects",
            "/api/sessions",
            "/api/settings",
            "/api/snapshot",
            "/api/af/diagnostics",
            "/api/af/incidents",
            "/api/qa/mobile/devices",
            "/api/unclassified-read-route-probe-2616",
            "/api/usage/budgets",
        ] {
            let context = format!("{scope} {projects:?} {path} with 0xA0");
            let (status, raw) = get_with_nbsp_bearer(fx.port, token, path).await;
            fx.assert_no_foreign_data(&context, &raw);
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{context}: {raw}");
        }
    }
    for path in ["/api/projects", "/api/sessions", "/api/snapshot"] {
        let (status, raw) = get_with_nbsp_bearer(fx.port, UNRESTRICTED_PHONE, path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {raw}");
        assert!(raw.contains("Bravo Secret"), "{path}: {raw}");
    }
    fx.stop().await;
}

#[tokio::test]
async fn session_lookup_by_ids_returns_only_asked_sessions_inside_the_phone_project_limit() {
    let fx = start_scope_fixture("session-ids").await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    db.set_session_archived(&fx.alpha_session, true)
        .expect("archive alpha");
    let alpha = fx.alpha_session.as_str();
    let bravo = fx.bravo_session.as_str();
    let path = format!("/api/sessions?ids={alpha},{bravo},missing-3140");
    let dup_path = format!("/api/sessions?ids={alpha},{alpha},{bravo}");
    let answered = |body: &Value| -> BTreeSet<String> {
        body.as_array()
            .expect("session list")
            .iter()
            .map(|session| session["id"].as_str().expect("session id").to_string())
            .collect()
    };

    let (status, body, raw) = fx.get(TEST_TOKEN, "/api/sessions").await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    assert!(!answered(&body).contains(alpha), "{raw}");
    assert!(answered(&body).contains(bravo), "{raw}");

    let (status, body, raw) = fx.get(TEST_TOKEN, &path).await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    assert_eq!(
        answered(&body),
        BTreeSet::from([alpha.to_string(), bravo.to_string()]),
        "{raw}"
    );

    let (status, body, raw) = fx.get(TEST_TOKEN, &dup_path).await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    assert_eq!(body.as_array().expect("session list").len(), 2, "{raw}");
    assert_eq!(
        answered(&body),
        BTreeSet::from([alpha.to_string(), bravo.to_string()]),
        "{raw}"
    );

    let (status, body, raw) = fx.get(NEIGHBOUR_PHONE.0, &path).await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    assert_eq!(
        answered(&body),
        BTreeSet::from([bravo.to_string()]),
        "{raw}"
    );

    for (token, scope, projects) in restricted_phones() {
        let context = format!("{scope} {projects:?} {path}");
        let (status, body, raw) = fx.get(token, &path).await;
        assert_eq!(status, StatusCode::OK, "{context}: {raw}");
        fx.assert_no_foreign_data(&context, &raw);
        assert_eq!(
            answered(&body),
            BTreeSet::from([alpha.to_string()]),
            "{context}: {raw}"
        );
        assert_eq!(body[0]["projectId"], "pub-alpha", "{context}: {raw}");

        let cross_project = format!("{path}&projectId=pub-bravosecret");
        let (status, body, raw) = fx.get(token, &cross_project).await;
        assert_eq!(status, StatusCode::OK, "{context} cross: {raw}");
        fx.assert_no_foreign_data(&context, &raw);
        assert!(answered(&body).is_empty(), "{context} cross: {raw}");
    }

    db.set_session_archived(&fx.bravo_session, true)
        .expect("archive bravo");
    let (status, body, raw) = fx.get(TEST_TOKEN, "/api/sessions").await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    assert!(!answered(&body).contains(alpha), "{raw}");
    assert!(!answered(&body).contains(bravo), "{raw}");
    let (status, body, raw) = fx.get(TEST_TOKEN, &path).await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    assert_eq!(
        answered(&body),
        BTreeSet::from([alpha.to_string(), bravo.to_string()]),
        "{raw}"
    );
    for (token, scope, projects) in restricted_phones() {
        let context = format!("{scope} {projects:?} archived {path}");
        let (status, body, raw) = fx.get(token, &path).await;
        assert_eq!(status, StatusCode::OK, "{context}: {raw}");
        fx.assert_no_foreign_data(&context, &raw);
        assert_eq!(
            answered(&body),
            BTreeSet::from([alpha.to_string()]),
            "{context}: {raw}"
        );
    }

    for ids in [
        String::new(),
        format!("{alpha},"),
        format!("{alpha},,{bravo}"),
        "%20".to_string(),
        vec![alpha; 101].join(","),
        "a".repeat(201),
    ] {
        let (status, body, raw) = fx
            .get(TEST_TOKEN, &format!("/api/sessions?ids={ids}"))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{ids}: {raw}");
        assert_eq!(body["error"]["code"], "invalid_query", "{ids}: {raw}");
    }

    for ids in ["a".repeat(200), format!("{alpha}'%20OR%201=1%20--")] {
        let (status, body, raw) = fx
            .get(TEST_TOKEN, &format!("/api/sessions?ids={ids}"))
            .await;
        assert_eq!(status, StatusCode::OK, "{ids}: {raw}");
        assert!(answered(&body).is_empty(), "{ids}: {raw}");
    }
    fx.stop().await;
}

#[tokio::test]
async fn scoped_phone_writes_and_encoded_ids_cannot_reach_foreign_resources() {
    let fx = start_scope_fixture("writes").await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let bravo = fx.bravo_session.clone();
    for (token, scope, projects) in [restricted_phones()[0], restricted_phones()[4]] {
        for (method, foreign, missing, body) in [
            (
                "PATCH",
                format!("/api/sessions/{bravo}"),
                "/api/sessions/missing-2616".to_string(),
                json!({"title": "taken over"}),
            ),
            (
                "POST",
                format!("/api/sessions/{bravo}/archive"),
                "/api/sessions/missing-2616/archive".to_string(),
                json!({}),
            ),
            (
                "POST",
                format!("/api/sessions/{bravo}/messages"),
                "/api/sessions/missing-2616/messages".to_string(),
                json!({"input": {"text": "taken over"}}),
            ),
            (
                "PATCH",
                "/api/bots/bot-bravosecret".to_string(),
                "/api/bots/missing-2616".to_string(),
                json!({"displayName": "taken over"}),
            ),
            (
                "PATCH",
                "/api/projects/pub-bravosecret".to_string(),
                "/api/projects/missing-2616".to_string(),
                json!({"name": "taken over"}),
            ),
        ] {
            let context = format!("{scope} {projects:?} {method} {foreign}");
            let (status, _, raw) = send_json(fx.port, token, method, &foreign, Some(&body)).await;
            let (missing_status, _, missing_raw) =
                send_json(fx.port, token, method, &missing, Some(&body)).await;
            assert!(!status.is_success(), "{context}: {raw}");
            assert_eq!(status, missing_status, "{context}: {raw} / {missing_raw}");
        }
        for encoded in [
            "/api/projects/proj%2Dbravosecret",
            "/api/projects/proj%252Dbravosecret",
            "/api/bots/bot%2Dbravosecret",
            "/api/bots/bot%252Dbravosecret",
        ] {
            let (status, _, raw) = fx.get(token, encoded).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{scope} {encoded}: {raw}");
        }
    }
    let decision =
        |tag: &str| json!({"decision": "deny", "actionHash": sha256_lower_hex(tag.as_bytes())});
    for (token, scope, projects) in [restricted_phones()[0], restricted_phones()[4]] {
        let path = format!("/api/sessions/{bravo}/tool-approvals/approval-bravosecret/decision");
        let (status, body, raw) = send_json(
            fx.port,
            token,
            "POST",
            &path,
            Some(&decision("bravosecret")),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{scope} {projects:?}: {raw}");
        assert_eq!(body["error"]["code"], "session_not_found", "{raw}");
    }
    let approval = db
        .get_session_tool_approval("approval-bravosecret")
        .expect("read approval")
        .expect("approval row");
    assert_eq!(approval.status, "pending");
    let (status, _, raw) = send_json(
        fx.port,
        restricted_phones()[0].0,
        "POST",
        &format!(
            "/api/sessions/{}/tool-approvals/approval-alpha/decision",
            fx.alpha_session
        ),
        Some(&decision("alpha")),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "allowed approval: {raw}");
    for tag in ["alpha", "bravosecret"] {
        fx.owner(
            "POST",
            "/api/bots/rooms",
            json!({
                "roomId": format!("room:{tag}"),
                "name": format!("Colon room {tag}"),
                "mode": "coordinator",
                "members": [format!("bot-{tag}")],
                "autoRun": false
            }),
        )
        .await;
    }
    for (token, scope, projects) in [restricted_phones()[0], restricted_phones()[4]] {
        let (status, _, raw) = fx.get(token, "/api/bots/rooms/room%3Aalpha/summary").await;
        assert_eq!(status, StatusCode::OK, "{scope} {projects:?}: {raw}");
        let (status, body, raw) = send_json(
            fx.port,
            token,
            "POST",
            "/api/bots/rooms/room%3Abravosecret/chains",
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{scope} {projects:?}: {raw}");
        assert_eq!(body["error"]["code"], "room_not_found", "{raw}");
    }
    let untouched = db.get_session(&bravo).expect("bravo session");
    assert_eq!(untouched.title.as_deref(), Some("Bravo Secret Session"));
    let (_, bot, _) = fx.get(TEST_TOKEN, "/api/bots/bot-bravosecret").await;
    assert!(!bot.to_string().contains("taken over"), "{bot}");

    let (token, scope, projects) = restricted_phones()[0];
    let (status, _, raw) = send_json(
        fx.port,
        token,
        "PATCH",
        &format!("/api/sessions/{}", fx.alpha_session),
        Some(&json!({"title": "Alpha Renamed"})),
    )
    .await;
    assert!(status.is_success(), "{scope} {projects:?}: {status} {raw}");
    let (status, _, raw) = send_json(
        fx.port,
        token,
        "PATCH",
        "/api/settings",
        Some(&json!({"tokenSaver": {"projects": {"proj-alpha": {"level": "full"}}}})),
    )
    .await;
    if status.is_success() {
        fx.assert_no_foreign_data("PATCH /api/settings", &raw);
    }
    fx.stop().await;
}

fn json_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[tokio::test]
async fn scoped_snapshot_keeps_the_shape_the_mobile_apps_decode() {
    let fx = start_scope_fixture("snapshot-shape").await;
    let (_, owner, _) = fx.get(TEST_TOKEN, "/api/snapshot").await;
    let fixture: Value = serde_json::from_slice(
        &fs::read(repo_root().join("design/fixtures/mobile-scope/scoped-snapshot.json"))
            .expect("read app fixture"),
    )
    .expect("parse app fixture");
    for (token, scope, projects) in restricted_phones() {
        let context = format!("{scope} {projects:?}");
        let (status, scoped, raw) = fx.get(token, "/api/snapshot").await;
        assert_eq!(status, StatusCode::OK, "{context}: {raw}");
        for (section, expected, actual, sample) in [
            ("", &owner, &scoped, &fixture),
            ("/af", &owner["af"], &scoped["af"], &fixture["af"]),
        ] {
            for (key, value) in expected.as_object().expect("owner section") {
                assert_eq!(
                    json_kind(&actual[key]),
                    json_kind(value),
                    "{context} {section}/{key}"
                );
                assert_eq!(
                    json_kind(&sample[key]),
                    json_kind(value),
                    "app fixture {section}/{key}"
                );
            }
        }
    }
    fx.stop().await;
}

fn seed_swarm_batch(db: &af_desk_db::DeskDb, project: &str, tag: &str) -> (String, String) {
    let plan_id = format!("batch-{tag}");
    let refs = ["first", "second"];
    let body = json!({
        "baseOid": "0123456789abcdef0123456789abcdef01234567",
        "slices": refs.map(|slice| json!({
            "ref": slice,
            "task": format!("Plan step {slice} for {tag}"),
            "ownedPaths": [format!("src/{tag}/{slice}.rs")],
            "acceptanceCommand": format!("check {tag} {slice}"),
            "provider": "claude",
            "model": "sample-model",
            "effort": null
        }))
    })
    .to_string();
    let plan_sha = sha256_lower_hex(body.as_bytes());
    let slices = refs
        .iter()
        .map(|slice| af_desk_db::NewPmSwarmSlice {
            slice_id: format!("slice-{tag}-{slice}"),
            project_id: project.to_string(),
            mode: af_desk_db::SliceMode::Plan,
            provenance: af_desk_db::SliceProvenance::User,
            declared_owned_paths_json: json!([format!("src/{tag}/{slice}.rs")]).to_string(),
            plan_id: Some(plan_id.clone()),
            plan_sha: Some(plan_sha.clone()),
            authorized_estop_epoch: 0,
            request_id: af_desk_db::plan_slice_request_id(&plan_id, slice, 0),
            pinned_provider: "claude".to_string(),
            pinned_model: "sample-model".to_string(),
            pinned_effort: None,
        })
        .collect();
    db.create_pm_plan_with_scoped_slices(project, &plan_id, &plan_sha, &body, slices)
        .expect("seed swarm batch");
    (plan_id, plan_sha)
}

#[tokio::test]
async fn scoped_phone_swarm_batches_stay_inside_the_allowed_project() {
    let fx = start_scope_fixture("swarm").await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let (alpha_batch, _) = seed_swarm_batch(&db, "proj-alpha", "alpha");
    let (bravo_batch, bravo_sha) = seed_swarm_batch(&db, "proj-bravosecret", "bravosecret");
    let before = db.get_pm_plan(&bravo_batch).expect("read plan");
    let lists = ["", "?state=proposed", "?state=all"];
    let plan_text = |tag: &str| {
        [
            format!("Plan step first for {tag}"),
            format!("Plan step second for {tag}"),
            format!("src/{tag}/first.rs"),
        ]
    };

    let allowed: &[(&str, &str)] = &[("proj-alpha", "alpha"), ("pub-alpha", "alpha")];
    let everything: &[(&str, &str)] = &[
        ("proj-alpha", "alpha"),
        ("pub-alpha", "alpha"),
        ("proj-bravosecret", "bravosecret"),
        ("pub-bravosecret", "bravosecret"),
    ];
    let readers = [(TEST_TOKEN, everything), (UNRESTRICTED_PHONE, everything)]
        .into_iter()
        .chain(
            restricted_phones()
                .into_iter()
                .map(|(token, _, _)| (token, allowed)),
        );
    let mut read_jobs = Vec::new();
    for (token, projects) in readers {
        for (project, tag) in projects {
            let batches = format!("/api/projects/{project}/swarm/batches");
            for query in lists {
                read_jobs.push((token, *tag, format!("{batches}{query}")));
            }
            read_jobs.push((token, *tag, format!("{batches}/batch-{tag}")));
        }
    }
    let sem = Arc::new(Semaphore::new(6));
    join_all(read_jobs.into_iter().map(|(token, tag, path)| {
        let fx = &fx;
        let sem = Arc::clone(&sem);
        async move {
            let _permit = sem.acquire().await.expect("semaphore");
            let (status, _, raw) = fx.get(token, &path).await;
            assert_eq!(status, StatusCode::OK, "{token} {path}: {raw}");
            assert!(raw.contains(&format!("batch-{tag}")), "{token} {path}");
            for text in plan_text(tag) {
                assert!(raw.contains(&text), "{token} {path} lost {text}: {raw}");
            }
            if tag == "alpha" {
                fx.assert_no_foreign_data(&format!("{token} {path}"), &raw);
            }
        }
    }))
    .await;

    let taken_over = ["first", "second"].map(|slice| {
        json!({
            "ref": slice,
            "task": "taken over",
            "ownedPaths": [format!("src/{slice}.rs")],
            "acceptanceCommand": "true",
            "provider": "claude",
            "model": "sample-model"
        })
    });
    let revised = json!({"planSha": bravo_sha, "slices": taken_over});
    let decision = json!({"planSha": bravo_sha});
    let phones = restricted_phones();
    join_all(phones.iter().map(|(token, scope, _)| {
        let fx = &fx;
        let bravo_batch = &bravo_batch;
        let revised = &revised;
        let decision = &decision;
        async move {
            let missing_batches = "/api/projects/missing-2616/swarm/batches";
            let mut missing_get_cache: BTreeMap<String, (StatusCode, String)> = BTreeMap::new();
            for query in lists {
                let path = format!("{missing_batches}{query}");
                let (status, _, raw) = fx.get(token, &path).await;
                missing_get_cache.insert(path, (status, raw));
            }
            for suffix in [bravo_batch.as_str(), "missing-batch"] {
                let path = format!("{missing_batches}/{suffix}");
                let (status, _, raw) = fx.get(token, &path).await;
                missing_get_cache.insert(path, (status, raw));
            }
            for foreign in ["proj-bravosecret", "pub-bravosecret"] {
                let batches = format!("/api/projects/{foreign}/swarm/batches");
                for (path, missing) in lists
                    .iter()
                    .map(|query| {
                        (
                            format!("{batches}{query}"),
                            format!("{missing_batches}{query}"),
                        )
                    })
                    .chain([
                        (
                            format!("{batches}/{bravo_batch}"),
                            format!("{missing_batches}/{bravo_batch}"),
                        ),
                        (
                            format!("{batches}/missing-batch"),
                            format!("{missing_batches}/missing-batch"),
                        ),
                    ])
                {
                    let context = format!("{token} GET {path}");
                    let (status, body, raw) = fx.get(token, &path).await;
                    let (missing_status, missing_raw) =
                        missing_get_cache.get(&missing).expect("cached missing");
                    assert_eq!(status, StatusCode::NOT_FOUND, "{context}: {raw}");
                    assert_eq!(body["error"]["code"], "project_not_found", "{context}");
                    assert_eq!(*missing_status, status, "{context}: {missing_raw}");
                    assert_eq!(
                        raw.replace(foreign, ""),
                        missing_raw.replace("missing-2616", ""),
                        "{context}"
                    );
                    fx.assert_no_foreign_data(&context, &raw.replace(foreign, ""));
                }
                let (_, _, existing) = fx.get(token, &format!("{batches}/{bravo_batch}")).await;
                let (_, _, absent) = fx.get(token, &format!("{batches}/missing-batch")).await;
                assert_eq!(existing, absent, "{token} {foreign}");
            }
            for allowed in ["proj-alpha", "pub-alpha"] {
                let batches = format!("/api/projects/{allowed}/swarm/batches");
                let context = format!("{token} GET {batches}/{bravo_batch}");
                let (status, _, raw) = fx.get(token, &format!("{batches}/{bravo_batch}")).await;
                let (missing_status, _, missing_raw) =
                    fx.get(token, &format!("{batches}/missing-batch")).await;
                assert_eq!(status, StatusCode::NOT_FOUND, "{context}: {raw}");
                assert_eq!((status, &raw), (missing_status, &missing_raw), "{context}");
            }
            for project in [
                "proj-bravosecret",
                "pub-bravosecret",
                "proj-alpha",
                "pub-alpha",
            ] {
                for (method, action, body) in [
                    ("PATCH", "", revised),
                    ("POST", "/retry", decision),
                    ("POST", "/approve", decision),
                    ("POST", "/reject", decision),
                ] {
                    let batches = format!("/api/projects/{project}/swarm/batches");
                    let path = format!("{batches}/{bravo_batch}{action}");
                    let context = format!("{token} {method} {path}");
                    let (status, _, raw) = fx.send_json(token, method, &path, Some(body)).await;
                    let missing = format!("{batches}/missing-batch{action}");
                    let (missing_status, _, missing_raw) =
                        fx.send_json(token, method, &missing, Some(body)).await;
                    let expected = if *scope == "mobile:standard" {
                        StatusCode::NOT_FOUND
                    } else {
                        StatusCode::FORBIDDEN
                    };
                    assert_eq!(status, expected, "{context}: {raw}");
                    assert_eq!((status, &raw), (missing_status, &missing_raw), "{context}");
                    fx.assert_no_foreign_data(&context, &raw.replace(project, ""));
                    if project.ends_with("-alpha") {
                        continue;
                    }
                    let absent = path.replace(project, "missing-2616");
                    for body in [body, &json!({})] {
                        let (foreign_status, _, foreign_raw) =
                            fx.send_json(token, method, &path, Some(body)).await;
                        let (absent_status, _, absent_raw) =
                            fx.send_json(token, method, &absent, Some(body)).await;
                        assert_eq!(foreign_status, expected, "{context} {body}: {foreign_raw}");
                        assert_eq!(absent_status, expected, "{context} {body}: {absent_raw}");
                        assert_eq!(
                            foreign_raw.replace(project, ""),
                            absent_raw.replace("missing-2616", ""),
                            "{context} {body}"
                        );
                    }
                }
            }
        }
    }))
    .await;
    assert_eq!(db.get_pm_plan(&bravo_batch).expect("read plan"), before);
    let slices = db
        .list_pm_plan_slices("proj-bravosecret", &bravo_batch)
        .expect("read slices");
    assert_eq!(slices.len(), 2);
    assert!(
        slices
            .iter()
            .all(|slice| slice.state == af_desk_db::SliceState::Scoped)
    );
    let (status, _, raw) = fx
        .get(
            TEST_TOKEN,
            &format!("/api/projects/proj-bravosecret/swarm/batches/{alpha_batch}"),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "owner cross project: {raw}");
    fx.stop().await;
}

const ORCHESTRATOR_TITLE: &str = "Desk Orchestrator";

fn seed_scoped_rows(fx: &ScopeFixture) -> String {
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let orchestrator = db
        .create_session(
            &json!({
                "provider": "claude",
                "projectId": "proj-charlie",
                "cwd": fx.root.join("work-charlie").to_string_lossy(),
                "title": ORCHESTRATOR_TITLE
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create orchestrator session")
        .0
        .id;
    let now = "2026-12-22T00:00:00Z";
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET role = 'orchestrator', project_id = NULL WHERE id = ?1",
            [orchestrator.as_str()],
        )?;
        conn.execute(
            "INSERT INTO external_connectors (id, kind, label, transport_mode, state, created_at, updated_at) \
             VALUES ('connector-shared', 'telegram', 'Shared', 'polling', 'connected', 1, 1)",
            [],
        )?;
        for (tag, project, session, dir) in [
            ("alpha", "proj-alpha", &fx.alpha_session, "work-alpha"),
            ("bravosecret", "proj-bravosecret", &fx.bravo_session, "work-bravo"),
        ] {
            let bot = format!("bot-{tag}");
            let sha = sha256_lower_hex(tag.as_bytes());
            conn.execute(
                "UPDATE sessions SET status = 'running' WHERE id = ?1",
                [session.as_str()],
            )?;
            conn.execute(
                "INSERT INTO notices (id, type, target, project_id, session_id, notice, created_at) \
                 VALUES (?1, 'info', 'pm', ?2, ?3, '{}', ?4)",
                [format!("notice-{tag}").as_str(), project, session.as_str(), now],
            )?;
            conn.execute(
                "INSERT INTO automation_runs (id, automation_id, project_id, status, triggered_by, started_by, purpose, work_key, scope, session_id, started_at) \
                 VALUES (?1, ?1, ?2, 'completed', 'manual', 'owner', ?1, ?1, '{}', ?3, ?4)",
                [format!("autorun-{tag}").as_str(), project, session.as_str(), now],
            )?;
            conn.execute(
                "INSERT INTO bot_playbooks (playbook_id, bot_id, name, status, parameters_json, steps_json, playbook_sha256, created_at, updated_at) \
                 VALUES (?1, ?2, ?1, 'draft', '{}', '[]', ?3, 1, 1)",
                [format!("playbook-{tag}").as_str(), bot.as_str(), sha.as_str()],
            )?;
            conn.execute(
                "INSERT INTO workflow_runs (workflow_run_id, workflow_id, definition_sha256, bot_id, status, step_count, state_json, state_sha256, created_at, updated_at) \
                 VALUES (?1, ?1, ?3, ?2, 'PENDING', 1, '{}', ?3, 1, 1)",
                [format!("workflow-{tag}").as_str(), bot.as_str(), sha.as_str()],
            )?;
            conn.execute(
                "INSERT INTO bot_connections (bot_id, connector_id, tool_manifest_sha256) VALUES (?1, ?2, ?3)",
                [bot.as_str(), format!("mcp-{tag}").as_str(), sha.as_str()],
            )?;
            conn.execute(
                "INSERT INTO bot_channel_bindings (bot_id, connector_id, created_at, updated_at) VALUES (?1, 'connector-shared', 1, 1)",
                [bot.as_str()],
            )?;
            let work = fx.root.join(dir);
            let compositions = work.join(".agent-flow/compositions");
            fs::create_dir_all(&compositions).expect("mkdir compositions");
            fs::write(
                compositions.join(format!("flow-{tag}.yaml")),
                format!("name: flow-{tag}\n"),
            )
            .expect("write composition");
            fs::write(
                work.join(".mcp.json"),
                json!({"mcpServers": {format!("server-{tag}"): {"command": "true"}}}).to_string(),
            )
            .expect("write mcp config");
        }
        Ok(())
    })
    .expect("seed scoped rows");
    for (tag, project) in [("alpha", "proj-alpha"), ("bravosecret", "proj-bravosecret")] {
        db.create_bot_approval(
            &format!("bot-{tag}"),
            &format!("run-{tag}"),
            &format!("action-{tag}"),
            "send",
            None,
        )
        .expect("seed bot approval");
        db.register_qa_node(&json!({
            "nodeId": format!("node-{tag}"),
            "label": format!("Node {tag}"),
            "projectIds": [project]
        }))
        .expect("seed qa node");
        db.create_automation(&json!({
            "name": format!("Cron {tag}"),
            "enabled": true,
            "trigger": {"type": "cron", "expression": "17 11 * * *"},
            "action": {"type": "start_session", "prompt": format!("cron {tag}")},
            "target": {"type": "project", "projectId": project}
        }))
        .expect("seed cron automation");
    }
    orchestrator
}

#[tokio::test]
async fn scoped_phone_lists_keep_allowed_rows_and_drop_foreign_rows() {
    let fx = start_scope_fixture("rows").await;
    let orchestrator = seed_scoped_rows(&fx);
    let lists = [
        ("/api/automations/upcoming?limit=100", "Cron "),
        ("/api/automations/runs", "autorun-"),
        ("/api/qa/nodes", "node-"),
        ("/api/bots/board", "action-"),
        ("/api/bots/library", "playbook-"),
        ("/api/bots/workflows", "workflow-"),
        ("/api/connectors", "mcp-"),
        ("/api/orchestration/notices", "notice-"),
    ];
    let orchestrator_paths = [
        "/api/orchestration/overview",
        "/api/orchestration/roles",
        "/api/snapshot",
    ];
    let range = "from=2026-12-01&to=2026-12-31";
    let counts = |export: &Value, status: &Value, activity: &Value, connectors: &Value| {
        [
            export["count"].as_i64(),
            status["botCount"].as_i64(),
            activity["running"].as_i64(),
            activity["active"].as_i64(),
            connectors["connectors"][0]["boundBotCount"].as_i64(),
        ]
    };
    let mut seen = Vec::new();
    for (token, projects) in [(TEST_TOKEN, 0), (UNRESTRICTED_PHONE, 0)]
        .into_iter()
        .chain(
            restricted_phones()
                .into_iter()
                .map(|(token, _, projects)| (token, projects.len())),
        )
    {
        let restricted = projects > 0;
        for (path, prefix) in lists {
            let (status, _, raw) = fx.get(token, path).await;
            assert_eq!(status, StatusCode::OK, "{token} {path}: {raw}");
            assert!(
                raw.contains(&format!("{prefix}alpha")),
                "{token} {path}: {raw}"
            );
            assert_eq!(
                raw.contains(&format!("{prefix}bravosecret")),
                !restricted,
                "{token} {path}: {raw}"
            );
            if restricted {
                fx.assert_no_foreign_data(&format!("{token} {path}"), &raw);
            }
        }
        for path in orchestrator_paths {
            let (status, _, raw) = fx.get(token, path).await;
            assert_eq!(status, StatusCode::OK, "{token} {path}: {raw}");
            assert!(raw.contains(&orchestrator), "{token} {path}: {raw}");
            if restricted {
                fx.assert_no_foreign_data(&format!("{token} {path}"), &raw);
            }
        }
        let (_, export, raw) = fx.get(token, "/api/automations/export").await;
        let (_, status, _) = fx.get(token, "/api/bots/status").await;
        let (_, activity, _) = fx.get(token, "/api/activity").await;
        let (_, connectors, _) = fx.get(token, "/api/connectors").await;
        if restricted {
            fx.assert_no_foreign_data(&format!("{token} automations export"), &raw);
        }
        seen.push((restricted, counts(&export, &status, &activity, &connectors)));
        let (_, usage, raw) = fx
            .get(token, &format!("/api/usage/breakdown?{range}"))
            .await;
        let expected = match projects {
            0 => 5123,
            1 => 120,
            _ => 123,
        };
        assert_eq!(usage["totals"]["inputTokens"], expected, "{token}: {raw}");
        let (_, devices, raw) = fx.get(token, "/api/mobile/devices").await;
        let ids: Vec<&str> = devices["devices"]
            .as_array()
            .expect("devices")
            .iter()
            .filter_map(|device| device["id"].as_str())
            .collect();
        let paired = PHONES.len() + [MULTI_PHONE, NEIGHBOUR_PHONE].len();
        assert_eq!(ids.len(), paired, "{token}: {raw}");
    }
    assert_eq!(seen[0], seen[1], "an unlimited phone must match the owner");
    for (restricted, row) in &seen {
        let bots = if *restricted { 1 } else { 2 };
        assert_eq!(row[1..], [Some(bots); 4], "{seen:?}");
        assert_eq!(row[0], Some(2 * bots), "{seen:?}");
    }
    fx.stop().await;
}

#[tokio::test]
async fn scoped_phone_project_filters_answer_foreign_like_missing() {
    let fx = start_scope_fixture("filters").await;
    seed_scoped_rows(&fx);
    let range = "from=2026-12-01&to=2026-12-31";
    let templates = [
        ("/api/commands?projectId={project}".to_string(), None),
        (
            "/api/mcp/preview?projectId={project}".to_string(),
            Some("server-alpha"),
        ),
        (
            "/api/af/compositions?project={project}".to_string(),
            Some("flow-alpha"),
        ),
        (
            "/api/af/compositions/flow-{tag}?project={project}".to_string(),
            Some("flow-alpha"),
        ),
        (
            "/api/orchestration/notices?projectId={project}".to_string(),
            Some("notice-alpha"),
        ),
        (
            "/api/automations/upcoming?projectId={project}".to_string(),
            Some("Cron alpha"),
        ),
        (
            "/api/automations/runs?projectId={project}".to_string(),
            Some("autorun-alpha"),
        ),
        (
            format!("/api/usage/breakdown?{range}&projectId={{project}}"),
            Some("\"inputTokens\":120"),
        ),
        (
            "/api/bots/workflows/workflow-{tag}/steps".to_string(),
            Some("workflow-alpha"),
        ),
        (
            "/api/automations?projectId={project}".to_string(),
            Some("Cron alpha"),
        ),
        (
            "/api/automations?format=list&projectId={project}".to_string(),
            Some("Cron alpha"),
        ),
        (
            "/api/artifacts?projectId={project}".to_string(),
            Some("artifact-alpha"),
        ),
        ("/api/mcp/preview?botId=bot-{tag}".to_string(), None),
        (
            "/api/usage/limits?headroom=new_task&projectId={project}".to_string(),
            None,
        ),
    ];
    let fill = |template: &str, project: &str, tag: &str| {
        template.replace("{project}", project).replace("{tag}", tag)
    };
    let phones = restricted_phones();
    join_all(phones.iter().map(|(token, scope, projects)| {
        let fx = &fx;
        let templates = &templates;
        async move {
            let (read, limits, _) = fx.get(token, "/api/usage/limits").await;
            assert_eq!(read, StatusCode::OK, "{scope}");
            assert!(limits["windows"].is_array());
            let (denied, _, raw) = fx
                .send_json(
                    token,
                    "POST",
                    "/api/provider-accounts/default:grok/probe?refresh=manual",
                    Some(&json!({})),
                )
                .await;
            assert_eq!(denied, StatusCode::FORBIDDEN, "{scope} {raw}");
            for (template, marker) in templates {
                let missing_path = fill(template, "missing-2616", "missing");
                let (missing_status, _, missing) = fx.get(token, &missing_path).await;
                let normalized_missing =
                    missing.replace("missing-2616", "").replace("-missing", "");
                for foreign in ["proj-bravosecret", "pub-bravosecret"] {
                    let path = fill(template, foreign, "bravosecret");
                    let context = format!("{scope} {projects:?} {path}");
                    let (status, _, raw) = fx.get(token, &path).await;
                    let plain = raw.replace(foreign, "").replace("-bravosecret", "");
                    assert_eq!(status, missing_status, "{context}: {raw} / {missing}");
                    assert_eq!(plain, normalized_missing, "{context}");
                    fx.assert_no_foreign_data(&context, &plain);
                }
                for allowed in ["proj-alpha", "pub-alpha"] {
                    let path = fill(template, allowed, "alpha");
                    let (status, _, raw) = fx.get(token, &path).await;
                    assert_eq!(status, StatusCode::OK, "{scope} {projects:?} {path}: {raw}");
                    if let Some(marker) = marker {
                        assert!(raw.contains(marker), "{scope} {projects:?} {path}: {raw}");
                    }
                }
            }
        }
    }))
    .await;
    let sem = Arc::new(Semaphore::new(6));
    join_all(templates.iter().map(|(template, _)| {
        let fx = &fx;
        let sem = Arc::clone(&sem);
        async move {
            let _permit = sem.acquire().await.expect("semaphore");
            let path = fill(template, "proj-bravosecret", "bravosecret");
            let (owner_status, _, owner_raw) = fx.get(TEST_TOKEN, &path).await;
            let (status, _, raw) = fx.get(UNRESTRICTED_PHONE, &path).await;
            assert_eq!(owner_status, StatusCode::OK, "{path}: {owner_raw}");
            assert_eq!(status, owner_status, "{path}: {raw}");
        }
    }))
    .await;
    fx.stop().await;
}

#[tokio::test]
async fn scoped_phone_delete_leaves_a_foreign_project_and_its_ledgers_untouched() {
    let fx = start_scope_fixture("delete").await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let calls = fx.root.join("bin/calls.log");
    let board = fx.root.join("bin/board.json");
    let removal_events = || {
        db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT count(*) FROM events WHERE type IN ('project.archived', 'project.removed')",
                [],
                |row| row.get::<_, i64>(0),
            )?)
        })
        .expect("count removal events")
    };
    let project = || {
        serde_json::to_value(db.get_project("proj-bravosecret").expect("bravo project"))
            .expect("project json")
    };
    let (project_before, board_before) = (project(), fs::read(&board).expect("board"));

    for (token, scope, projects) in restricted_phones() {
        for foreign in [
            "proj-bravosecret",
            "pub-bravosecret",
            "proj%2Dbravosecret",
            "proj%252Dbravosecret",
        ] {
            let context = format!("{scope} {projects:?} DELETE {foreign}");
            let path = format!("/api/projects/{foreign}");
            let (status, body, raw) = send_json(fx.port, token, "DELETE", &path, None).await;
            let (missing_status, missing, _) =
                send_json(fx.port, token, "DELETE", "/api/projects/missing-2616", None).await;
            let expected = if scope == "mobile:standard" {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::FORBIDDEN
            };
            assert_eq!(status, expected, "{context}: {raw}");
            assert_eq!(status, missing_status, "{context}: {raw}");
            assert_eq!(body["error"]["code"], missing["error"]["code"], "{context}");
            assert!(!raw.contains("Bravo Secret"), "{context}: {raw}");
        }
    }
    assert_eq!(project(), project_before);
    assert_eq!(removal_events(), 0);
    assert_eq!(fs::read(&board).expect("board"), board_before);
    let log = fs::read_to_string(&calls).expect("af calls");
    assert!(
        !log.lines().any(|line| line.starts_with("project")),
        "a denied delete must not reach af: {log}"
    );
    let (status, body, raw) = fx.get(TEST_TOKEN, "/api/projects/proj-bravosecret").await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    assert_eq!(body["name"], "Bravo Secret Project", "{raw}");

    let (status, _, raw) = send_json(
        fx.port,
        UNRESTRICTED_PHONE,
        "DELETE",
        "/api/projects/pub-bravosecret",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    assert_ne!(project(), project_before);
    assert_eq!(removal_events(), 2);
    fx.stop().await;
}

fn folder_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("read folder")
        .map(|entry| {
            entry
                .expect("folder entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn only_an_unrestricted_connection_can_make_a_new_project() {
    let fx = start_scope_fixture("new-project").await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let source = fx.root.join("clone-source");
    let status = af_desk_server::git_env::git_std_command()
        .args(["init", "-q"])
        .arg(&source)
        .status()
        .expect("run git init");
    assert!(status.success());
    let clones = fx.root.join("clones");
    fs::create_dir_all(&clones).expect("mkdir clones");
    let rows = || {
        db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT (SELECT count(*) FROM projects), \
                 (SELECT count(*) FROM events WHERE type LIKE 'project.%')",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
            )?)
        })
        .expect("count projects")
    };
    let clone_body = |name: &str| {
        json!({
            "url": format!("file://{}", source.display()),
            "parentDir": clones.join(name).to_string_lossy(),
        })
    };
    let before = rows();

    for (token, scope, projects) in restricted_phones() {
        let context = format!("{scope} {projects:?}");
        let (_, add, _) = send_json(
            fx.port,
            token,
            "POST",
            "/api/af/project-add",
            Some(&json!({ "path": source.to_string_lossy() })),
        )
        .await;
        let code = if scope == "mobile:standard" {
            "project_add_restricted"
        } else {
            "forbidden"
        };
        assert_eq!(add["error"]["code"], code, "{context}: {add}");
        for (path, body) in [
            ("/api/projects/clone", clone_body("refused")),
            ("/api/projects/empty", json!({ "name": "refused" })),
            ("/api/projects", json!({ "path": source.to_string_lossy() })),
            (
                "/api/projects",
                json!({ "path": fx.root.join("work-bravo").to_string_lossy() }),
            ),
            (
                "/api/projects",
                json!({ "path": fx.root.join("work-alpha").to_string_lossy() }),
            ),
            (
                "/api/projects",
                json!({ "path": fx.root.join("no-such-folder").to_string_lossy() }),
            ),
            (
                "/api/projects",
                json!({ "path": source.to_string_lossy(), "projectId": "proj-bravosecret" }),
            ),
            (
                "/api/projects",
                json!({ "path": source.to_string_lossy(), "projectId": "proj-missing" }),
            ),
            (
                "/api/projects/clone",
                json!({
                    "url": format!("file://{}", source.display()),
                    "parentDir": fx.root.join("work-bravo").to_string_lossy(),
                }),
            ),
        ] {
            let (status, answer, raw) = send_json(fx.port, token, "POST", path, Some(&body)).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{context} {path}: {raw}");
            assert_eq!(answer["error"], add["error"], "{context} {path}");
            fx.assert_no_foreign_data(&format!("{context} {path}"), &raw);
        }
    }
    assert_eq!(rows(), before);
    assert_eq!(folder_names(&clones), Vec::<String>::new());
    assert_eq!(folder_names(&source), [".git"]);

    for (name, token) in [("phone", UNRESTRICTED_PHONE), ("owner", TEST_TOKEN)] {
        let (status, cloned, raw) = send_json(
            fx.port,
            token,
            "POST",
            "/api/projects/clone",
            Some(&clone_body(name)),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{name}: {raw}");
        let (status, made, raw) = send_json(
            fx.port,
            token,
            "POST",
            "/api/projects",
            Some(&json!({ "path": cloned["path"] })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{name}: {raw}");
        assert_eq!(made["created"], true, "{name}: {raw}");
    }
    assert_eq!(rows().0, before.0 + 2);
    assert_eq!(folder_names(&clones), ["owner", "phone"]);
    fx.stop().await;
}

#[tokio::test]
async fn a_binding_preview_names_only_bots_from_the_phone_projects() {
    async fn ask(
        port: u16,
        token: &str,
        method: &str,
        binding: &str,
    ) -> (StatusCode, Value, String) {
        let suffix = if method == "POST" { "/preview" } else { "" };
        let path = format!("/api/bots/provider-bindings/{binding}{suffix}");
        let change = json!({"harness": "codex", "model": "model-after"});
        send_json(port, token, method, &path, Some(&change)).await
    }
    let fx = start_scope_fixture("binding-preview").await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    for binding in ["bind-shared", "bind-routed", "bind-archived", "bind-own"] {
        db.upsert_provider_binding(
            binding,
            &json!({"harness": "codex", "model": "model-before"}),
        )
        .expect("create binding");
    }
    let bots = [
        ("bot-preview-alpha", "proj-alpha", "bind-shared"),
        ("bot-preview-bravosecret", "proj-bravosecret", "bind-shared"),
        (
            "bot-archived-bravosecret",
            "proj-bravosecret",
            "bind-archived",
        ),
        ("bot-own-alpha", "proj-alpha", "bind-own"),
    ];
    for (bot, project, binding) in bots {
        db.create_bot_with_actor(
            &json!({"botId": bot, "slug": bot, "displayName": bot, "projectId": project, "bindingId": binding}),
            "desktop_owner:local-human",
        )
        .expect("create bot");
    }
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bots SET state = 'archived' WHERE bot_id = 'bot-archived-bravosecret'",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_route_steps (bot_id, seq, step_key, slot, binding_id, created_at, updated_at) \
             VALUES ('bot-preview-bravosecret', 1, 'turn', 'bot_turn', 'bind-routed', 1, 1)",
            [],
        )?;
        Ok(())
    })
    .expect("seed archived bot and route step");
    let stored = || {
        (
            db.list_provider_bindings().expect("bindings"),
            bots.map(|(bot, _, _)| db.get_bot(bot).expect("bot")),
        )
    };
    let named = |rows: &Value| -> Vec<String> {
        rows.as_array()
            .expect("answer changes")
            .iter()
            .filter_map(|row| row["botId"].as_str().map(str::to_string))
            .collect()
    };

    let before = stored();
    for binding in [
        "bind-shared",
        "bind-shared%20",
        "bind-routed",
        "bind-archived",
    ] {
        for method in ["PUT", "POST"] {
            let (status, answer, raw) = ask(fx.port, "cds_2616_alpha_std", method, binding).await;
            let context = format!("{method} {binding}: {raw}");
            assert_eq!(status, StatusCode::FORBIDDEN, "{context}");
            assert_eq!(answer["error"]["code"], "project_forbidden", "{context}");
            assert!(
                !raw.contains("bravosecret") && !raw.contains("bot-"),
                "{context}"
            );
        }
    }
    assert_eq!(stored(), before);

    let (status, answer, raw) = ask(fx.port, "cds_2616_unrestricted", "POST", "bind-shared").await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    assert_eq!(
        named(&answer["answerChanges"]),
        ["bot-preview-alpha", "bot-preview-bravosecret"],
        "{raw}"
    );

    for (binding, bots_on_it) in [("bind-own", vec!["bot-own-alpha"]), ("bind-new", vec![])] {
        let (status, answer, raw) = ask(fx.port, "cds_2616_alpha_std", "POST", binding).await;
        assert_eq!(status, StatusCode::OK, "{raw}");
        assert_eq!(named(&answer["answerChanges"]), bots_on_it, "{raw}");
        let (status, answer, raw) = ask(fx.port, "cds_2616_alpha_std", "PUT", binding).await;
        assert_eq!(status, StatusCode::OK, "{raw}");
        assert_eq!(answer["model"], "model-after", "{raw}");
        assert_eq!(answer["affectedBots"], json!(bots_on_it), "{raw}");
    }
    fx.stop().await;
}

#[tokio::test]
async fn binding_save_refusal_hides_foreign_bot_identifiers_from_restricted_phone() {
    let fx = start_scope_fixture("binding-refusal-scope").await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    db.upsert_provider_binding(
        "bind-shared-open",
        &json!({"harness": "codex", "model": "model-before", "authMode": "host_cli_login"}),
    )
    .expect("create binding");
    for (bot, project) in [
        ("bot-save-alpha", "proj-alpha"),
        ("bot-save-bravosecret", "proj-bravosecret"),
    ] {
        db.create_bot_with_actor(
            &json!({
                "botId": bot,
                "slug": bot,
                "displayName": bot,
                "projectId": project,
                "agentHarness": "codex",
                "bindingId": "bind-shared-open"
            }),
            "desktop_owner:local-human",
        )
        .expect("create bot");
    }
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO external_connectors (id, kind, label, transport_mode, state, created_at, updated_at) \
             VALUES ('conn-open', 'telegram', 'Open', 'polling', 'connected', 1, 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_channel_bindings (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
             VALUES ('bot-save-bravosecret', 'conn-open', 'read_only', 0, '{\"ownerOnlyChat\":false}', 1, 1)",
            [],
        )?;
        Ok(())
    })
    .expect("seed open channel binding");

    let payload = json!({"harness": "codex", "model": "model-after", "authMode": "host_cli_login"});
    let path = "/api/bots/provider-bindings/bind-shared-open";
    let (status, answer, raw) =
        send_json(fx.port, "cds_2616_alpha_std", "PUT", path, Some(&payload)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{raw}");
    assert_eq!(answer["error"]["code"], "project_forbidden", "{raw}");
    assert!(
        !raw.contains("bot-save-bravosecret") && !raw.contains("bravosecret"),
        "restricted phone must not see foreign bot id in refusal: {raw}"
    );

    let (status, answer, raw) = send_json(
        fx.port,
        "cds_2616_unrestricted",
        "PUT",
        path,
        Some(&payload),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{raw}");
    assert_eq!(answer["error"]["botId"], "bot-save-bravosecret", "{raw}");
    assert!(raw.contains("bot-save-bravosecret"), "{raw}");

    let (status, answer, raw) = send_json(fx.port, TEST_TOKEN, "PUT", path, Some(&payload)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{raw}");
    assert_eq!(answer["error"]["botId"], "bot-save-bravosecret", "{raw}");
    assert!(raw.contains("bot-save-bravosecret"), "{raw}");
    fx.stop().await;
}

async fn assert_a_project_named_like_the_path_word_keeps_the_refusal(
    word: &str,
    body: impl Fn(&Path) -> Value,
) {
    let fx = start_scope_fixture(&format!("{word}-word")).await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let route = format!("/api/projects/{word}");
    let body = body(&fx.root);
    for named_project_exists in [false, true] {
        if named_project_exists {
            let dir = fx.root.join(format!("work-{word}"));
            fs::create_dir_all(&dir).expect("mkdir named project");
            db.create_project(
                &json!({"id": word, "name": "Word Hidden", "path": dir.to_string_lossy()}),
            )
            .expect("create project");
        }
        for (token, scope, projects) in restricted_phones() {
            let context = format!("{word} {scope} {projects:?} exists={named_project_exists}");
            let (status, answer, raw) =
                send_json(fx.port, token, "POST", &route, Some(&body)).await;
            let code = if scope == "mobile:standard" {
                "project_add_restricted"
            } else {
                "forbidden"
            };
            assert_eq!(status, StatusCode::FORBIDDEN, "{context}: {raw}");
            assert_eq!(answer["error"]["code"], code, "{context}: {raw}");
        }
    }
    fx.stop().await;
}

#[tokio::test]
async fn a_project_named_like_the_clone_path_does_not_change_the_refusal() {
    assert_a_project_named_like_the_path_word_keeps_the_refusal("clone", |root| {
        json!({
            "url": format!("file://{}", root.join("clone-source").display()),
            "parentDir": root.join("clones").to_string_lossy(),
        })
    })
    .await;
}

#[tokio::test]
async fn a_project_named_like_the_empty_path_does_not_change_the_refusal() {
    assert_a_project_named_like_the_path_word_keeps_the_refusal(
        "empty",
        |_| json!({ "name": "refused" }),
    )
    .await;
}

const PROJECT_ADD_AF: &str = r#"#!/bin/sh
here="$(cd "$(dirname "$0")" && pwd)"
if [ "${1:-}" = "project" ] && [ "${2:-}" = "add" ]; then
  printf '%s\n' "$*" >> "$here/calls.log"
  case "$3" in
    */work-alpha) id=proj-alpha ;;
    *) id=proj-added ;;
  esac
  printf '{"project":{"id":"%s","path":"%s"}}\n' "$id" "$3"
  exit 0
fi
exec "$here/af-board" "$@"
"#;

fn answer_project_add(root: &Path) {
    use std::os::unix::fs::PermissionsExt;

    let bin = root.join("bin");
    fs::rename(bin.join("af"), bin.join("af-board")).expect("keep the board af");
    fs::write(bin.join("af"), PROJECT_ADD_AF).expect("write fake af");
    fs::set_permissions(bin.join("af"), fs::Permissions::from_mode(0o755)).expect("chmod fake af");
}

fn project_add_calls(root: &Path) -> Vec<String> {
    fs::read_to_string(root.join("bin/calls.log"))
        .unwrap_or_default()
        .lines()
        .filter(|line| line.starts_with("project add"))
        .map(ToString::to_string)
        .collect()
}

#[tokio::test]
async fn a_restricted_phone_cannot_register_a_new_project_by_promoting_a_session() {
    let fx = start_scope_fixture("promote-register").await;
    answer_project_add(&fx.root);
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let alpha = fx.root.join("work-alpha");
    let session = everyday_session(&db);
    let new_folder = fx.root.join("new-repo");
    let inside_allowed = alpha.join("nested");
    fs::create_dir_all(&new_folder).expect("mkdir new folder");
    fs::create_dir_all(&inside_allowed).expect("mkdir nested folder");
    let missing_folder = fx.root.join("no-such-folder");
    let written = fx.root.join("data/everyday-workspace");
    let rows = || {
        db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT (SELECT count(*) FROM projects), \
                 (SELECT count(*) FROM events WHERE type LIKE 'project.%')",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
            )?)
        })
        .expect("count projects")
    };
    let promote = |token: &'static str, body: Value| {
        let port = fx.port;
        let path = format!("/api/sessions/{session}/promote");
        async move { send_json(port, token, "POST", &path, Some(&body)).await }
    };
    let refusal_for = |token: &'static str| {
        let port = fx.port;
        let body = json!({ "path": new_folder.to_string_lossy() });
        async move {
            send_json(port, token, "POST", "/api/af/project-add", Some(&body))
                .await
                .1["error"]
                .clone()
        }
    };
    let before = rows();

    for (token, scope, projects) in restricted_phones() {
        let refusal = refusal_for(token).await;
        let body = json!({ "target": "project", "path": fx.root.join("work-bravo") });
        let (status, answer, raw) = promote(token, body).await;
        let code = if scope == "mobile:standard" {
            "project_not_found"
        } else {
            "forbidden"
        };
        assert_eq!(
            answer["error"]["code"], code,
            "{scope} {projects:?}: {status} {raw}"
        );
        fx.assert_no_foreign_data(&format!("{scope} {projects:?} other project"), &raw);
        for path in [&new_folder, &inside_allowed, &missing_folder] {
            let context = format!("{scope} {projects:?} {}", path.display());
            let body = json!({ "target": "project", "path": path, "filename": "kept.md" });
            let (status, answer, raw) = promote(token, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{context}: {raw}");
            assert_eq!(answer["error"], refusal, "{context}: {raw}");
            fx.assert_no_foreign_data(&context, &raw);
        }
    }
    assert_eq!(rows(), before);
    assert_eq!(project_add_calls(&fx.root), Vec::<String>::new());
    assert!(!written.exists(), "a refused promote wrote a file");

    let standard_phones = restricted_phones()
        .into_iter()
        .filter(|(_, scope, _)| *scope == "mobile:standard")
        .collect::<Vec<_>>();
    for (token, _, projects) in &standard_phones {
        for body in [
            json!({ "target": "note" }),
            json!({ "target": "prd" }),
            json!({ "target": "project", "projectId": "proj-alpha" }),
            json!({ "target": "project", "path": alpha }),
        ] {
            let context = format!("{projects:?} {body}");
            let target = body["target"].clone();
            let (status, answer, raw) = promote(token, body).await;
            assert_eq!(status, StatusCode::OK, "{context}: {raw}");
            assert_eq!(answer["target"], target, "{context}: {raw}");
            if target == "project" {
                assert_eq!(answer["action"], "registered_project", "{context}: {raw}");
            }
        }
    }
    assert_eq!(rows(), before);
    assert_eq!(
        project_add_calls(&fx.root),
        vec![format!("project add {}", alpha.display()); standard_phones.len()]
    );

    db.archive_project("proj-charlie").expect("archive charlie");
    let (token, _, _) = MULTI_PHONE;
    let body = json!({ "target": "project", "path": fx.root.join("work-charlie") });
    let (_, answer, raw) = promote(token, body).await;
    assert_eq!(answer["error"]["code"], "project_add_restricted", "{raw}");

    for token in [UNRESTRICTED_PHONE, TEST_TOKEN] {
        let body = json!({ "target": "project", "path": new_folder });
        let (status, answer, raw) = promote(token, body).await;
        assert_eq!(status, StatusCode::OK, "{raw}");
        assert_eq!(answer["projectId"], "proj-added", "{raw}");
    }
    assert_eq!(rows().0, before.0 + 1);
    fx.stop().await;
}

fn everyday_session(db: &af_desk_db::DeskDb) -> String {
    db.create_session(
        &json!({
            "provider": "claude",
            "sessionMode": "ideation",
            "title": "Everyday Idea"
        }),
        af_desk_db::UsageInitiatorKind::Unknown,
    )
    .expect("create everyday session")
    .0
    .id
}

async fn promote_folder(
    fx: &ScopeFixture,
    session: &str,
    token: &str,
    folder: &Path,
) -> (StatusCode, Value, String) {
    let route = format!("/api/sessions/{session}/promote");
    let body = json!({ "target": "project", "path": folder });
    send_json(fx.port, token, "POST", &route, Some(&body)).await
}

fn standard_restricted_tokens() -> Vec<&'static str> {
    restricted_phones()
        .into_iter()
        .filter(|(_, scope, _)| *scope == "mobile:standard")
        .map(|(token, _, _)| token)
        .collect()
}

#[tokio::test]
async fn a_restricted_phone_reaches_its_project_under_any_spelling_of_the_folder() {
    use std::os::unix::fs::symlink;

    let fx = start_scope_fixture("promote-spelling").await;
    answer_project_add(&fx.root);
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let session = everyday_session(&db);
    let alpha = fx.root.join("work-alpha");
    let link = fx.root.join("link-to-alpha");
    symlink(&alpha, &link).expect("link alpha");
    let resolved = fs::canonicalize(&alpha).expect("resolve alpha");

    let tokens = standard_restricted_tokens();
    for token in &tokens {
        for folder in [&link, &resolved] {
            let (status, answer, raw) = promote_folder(&fx, &session, token, folder).await;
            assert_eq!(
                status,
                StatusCode::OK,
                "{token} {}: {raw}",
                folder.display()
            );
            assert_eq!(answer["action"], "registered_project", "{raw}");
            assert_eq!(answer["projectId"], "proj-alpha", "{raw}");
        }
    }
    assert_eq!(
        project_add_calls(&fx.root),
        vec![format!("project add {}", alpha.display()); tokens.len() * 2]
    );

    for token in [UNRESTRICTED_PHONE, TEST_TOKEN] {
        fs::remove_file(fx.root.join("bin/calls.log")).expect("reset calls");
        let (status, answer, raw) = promote_folder(&fx, &session, token, &link).await;
        assert_eq!(status, StatusCode::OK, "{raw}");
        assert_eq!(answer["action"], "registered_project", "{raw}");
        assert_eq!(
            project_add_calls(&fx.root),
            [format!("project add {}", link.display())]
        );
    }
    fx.stop().await;
}

#[tokio::test]
async fn a_restricted_phone_cannot_use_another_projects_registration_of_a_folder() {
    use std::os::unix::fs::symlink;

    let fx = start_scope_fixture("promote-owner-of-folder").await;
    answer_project_add(&fx.root);
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let session = everyday_session(&db);
    let (token, _, _) = MULTI_PHONE;
    let move_charlie = |folder: &Path| {
        let folder = folder.to_string_lossy().into_owned();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE projects SET path = ?1 WHERE id = 'proj-charlie'",
                [&folder],
            )?;
            Ok(())
        })
        .expect("move charlie");
    };
    let own = fx.root.join("work-charlie/deep/er");
    let inside_own = own.join("inside");
    let elsewhere = fx.root.join("elsewhere");
    fs::create_dir_all(&inside_own).expect("mkdir inside");
    fs::create_dir_all(&elsewhere).expect("mkdir elsewhere");
    move_charlie(&own);

    let short = fx.root.join("short");
    symlink(&inside_own, &short).expect("link into charlie");
    db.create_project(&json!({"id": "proj-hidden", "path": short.to_string_lossy()}))
        .expect("create hidden project");
    let shared = fx.root.join("shared");
    symlink(&elsewhere, &shared).expect("link elsewhere");
    db.create_project(&json!({"id": "proj-shared", "path": shared.to_string_lossy()}))
        .expect("create shared project");

    let (status, _, raw) = promote_folder(&fx, &session, token, &own).await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    fs::remove_file(fx.root.join("bin/calls.log")).expect("reset calls");

    let refused = |folder: PathBuf| {
        let fx = &fx;
        let session = &session;
        async move {
            let (status, answer, raw) = promote_folder(fx, session, token, &folder).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{}: {raw}", folder.display());
            assert_eq!(answer["error"]["code"], "project_add_restricted", "{raw}");
        }
    };
    refused(short).await;
    fs::remove_file(&shared).expect("unlink shared");
    symlink(&own, &shared).expect("point shared at charlie");
    refused(own.clone()).await;
    move_charlie(&std::env::current_dir().expect("current dir"));
    refused(PathBuf::from(".")).await;
    assert_eq!(project_add_calls(&fx.root), Vec::<String>::new());
    fx.stop().await;
}

const SEED_NOW: &str = "2026-12-22T00:00:00Z";
const FLOOD: usize = 600;

fn seed_child_rows(fx: &mut ScopeFixture) {
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let (_, _) = seed_swarm_batch(&db, "proj-alpha", "alpha");
    let (batch, _) = seed_swarm_batch(&db, "proj-bravosecret", "bravosecret");
    let sha = sha256_lower_hex(b"2616");
    let genesis = "0".repeat(64);
    for (tag, session) in [
        ("alpha", &fx.alpha_session),
        ("bravosecret", &fx.bravo_session),
    ] {
        let bot = format!("bot-{tag}");
        let id = |kind: &str| format!("{kind}-{tag}");
        let artifact = format!("artifacts/{tag}.txt");
        let file = fx.root.join("data").join(&artifact);
        fs::create_dir_all(file.parent().expect("artifact dir")).expect("mkdir artifacts");
        fs::write(&file, &artifact).expect("write artifact");
        let answers = fx
            .root
            .join("data")
            .join(id("team"))
            .join("agent-host/projects/work/agent-transcripts/lead/subagents");
        fs::create_dir_all(&answers).expect("mkdir teammate record");
        let answer = format!(
            "{}\n",
            json!({"role": "assistant", "message": {"content": [{"type": "text", "text": id("answer")}]}})
        );
        fs::write(answers.join(format!("{}.jsonl", id("mate"))), &answer)
            .expect("write teammate record");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, routine_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at, finished_at) \
                 VALUES (?1, ?2, 'custom', ?1, ?3, 'owner', 0, 1, 1, 'DONE', 1000, 1000, 1000, 1000)",
                [id("botrun").as_str(), bot.as_str(), id("routine").as_str()],
            )?;
            conn.execute(
                "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, session_id, created_at) \
                 VALUES (?1, 'file', ?1, 'text/plain', ?4, 1, ?2, ?3)",
                [id("artifact-loose").as_str(), session.as_str(), SEED_NOW, artifact.as_str()],
            )?;
            conn.execute(
                "INSERT INTO bot_run_events (run_id, seq, type, payload_json, prev_sha256, sha256, at) \
                 VALUES (?1, 1, 'bot.note', '{}', ?2, ?3, 1)",
                [id("botrun").as_str(), genesis.as_str(), sha.as_str()],
            )?;
            conn.execute(
                "INSERT INTO bot_tool_intents (call_id, bot_id, turn_key, slot, tool_name, action_class, route, schema_sha256, payload_sha256, policy_epoch, binding_generation, created_at) \
                 VALUES (?1, ?2, ?1, 0, ?1, 'read_local', 'host', ?3, ?3, 1, 1, 1)",
                [id("call").as_str(), bot.as_str(), sha.as_str()],
            )?;
            conn.execute(
                "INSERT INTO bot_tool_receipts (call_id, outcome, result_sha256, recorded_at) VALUES (?1, 'succeeded', ?2, 1)",
                [id("call").as_str(), sha.as_str()],
            )?;
            conn.execute(
                "INSERT INTO bot_watch_cursors (watch_id, bot_id, routine_id, baseline_recorded, watermark_json, updated_at) \
                 VALUES (?1, ?2, ?1, 0, '{}', 1)",
                [id("watch").as_str(), bot.as_str()],
            )?;
            conn.execute(
                "INSERT INTO p4_room_chains (chain_id, room_id, root_principal, taint, authority_ceiling, hop, tokens_used, status, created_at, max_hops, token_budget, bot_visit_counts_json, seen_edges_json, seen_briefs_json) \
                 VALUES (?1, ?2, 'owner', 0, 1, 0, 0, 'COMPLETED', 1, 8, 1000, '{}', '[]', '[]')",
                [id("chain").as_str(), id("room").as_str()],
            )?;
            conn.execute(
                "INSERT INTO bot_pages (page_id, bot_id, owner_id, title, source_kind, current_version, bundle_path, compiled_sha256, source_sha256, data_snapshot_sha256, assets_sha256, style_sha256, compiler_version, created_at, updated_at) \
                 VALUES (?1, ?2, 'owner', ?1, 'html_subset', 1, ?1, ?3, ?3, ?3, ?3, ?3, '1', 1, 1)",
                [id("page").as_str(), bot.as_str(), sha.as_str()],
            )?;
            conn.execute(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                 VALUES (?1, ?2, 'thread-1', 'turn-1', 0, 'user_message', 'completed', ?3, ?4, ?4)",
                [
                    session.as_str(),
                    id("item").as_str(),
                    json!({"id": id("item"), "text": id("text")}).to_string().as_str(),
                    SEED_NOW,
                ],
            )?;
            let record = json!({"provider": "grok", "base": "data", "dir": id("team"), "lead": "lead", "member": id("mate"), "start": 0, "end": answer.len()});
            conn.execute(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                 VALUES (?1, ?2, 'thread-1', 'turn-1', 1, 'subagent', 'completed', ?3, ?4, ?4)",
                [
                    session.as_str(),
                    id("mate").as_str(),
                    json!({"id": id("mate"), "kind": "subagent", "status": "completed", "childThreadId": id("mate"), "result": record}).to_string().as_str(),
                    SEED_NOW,
                ],
            )?;
            Ok(())
        })
        .expect("seed child rows");
    }
    let bravo_surface = fx
        .state
        .batch3_state
        .live_surfaces
        .create_surface(
            &fx.bravo_session,
            af_protocol::live_surface::CreateLiveSurfaceRequest {
                kind: af_protocol::live_surface::LiveSurfaceKind::Chrome,
                target_id: None,
                viewer_mode: Some(af_protocol::live_surface::LiveSurfaceViewerMode::Pip),
                max_fps: Some(10),
                url: None,
            },
            true,
        )
        .expect("seed bravo live surface");
    fx.foreign_ids.extend([
        ("runs", "botrun-bravosecret".to_string()),
        ("runs", "autorun-bravosecret".to_string()),
        ("harness-progress", "botrun-bravosecret".to_string()),
        ("artifacts", "artifact-loose-bravosecret".to_string()),
        ("receipts", "call-bravosecret".to_string()),
        ("workflows", "workflow-bravosecret".to_string()),
        ("chains", "chain-bravosecret".to_string()),
        ("pages", "page-bravosecret".to_string()),
        ("items", "item-bravosecret".to_string()),
        ("items", "mate-bravosecret".to_string()),
        ("live-surfaces", bravo_surface.surface_id),
        ("batches", batch),
    ]);
}

fn seed_flood(fx: &ScopeFixture) {
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let sha = sha256_lower_hex(b"2616");
    let later = "2026-12-23T00:00:00Z";
    let series = format!(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {FLOOD})"
    );
    let columns =
        "role, started_by, purpose, scope, provider, autonomy, cwd, project_id, created_at";
    db.with_conn(|conn| {
        conn.execute_batch(&format!(
            "UPDATE sessions SET status = 'interrupted', af_run = 'afrun-alpha', updated_at = '{SEED_NOW}' WHERE id = '{alpha}';
             UPDATE sessions SET status = 'idle', archived_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-1 hour') WHERE id = '{archived}';
             {series} INSERT INTO sessions (id, status, work_key, af_run, updated_at, {columns})
               SELECT 'flood-bravosecret-' || i, 'interrupted', 'flood-' || i, 'afrun-bravosecret-' || i, '{later}', {columns} FROM sessions, n WHERE id = '{bravo}';
             {series} INSERT INTO sessions (id, status, work_key, archived_at, updated_at, {columns})
               SELECT 'archived-bravosecret-' || i, 'idle', 'archived-' || i, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), '{later}', {columns} FROM sessions, n WHERE id = '{bravo}';
             {series} INSERT INTO inbox_items (id, kind, status, priority, notify, title, project_id, created_at, updated_at)
               SELECT 'inbox-bravosecret-' || i, 'info', 'open', 'normal', 'needs_you', 'flood', 'proj-bravosecret', '{later}', '{later}' FROM n;
             {series} INSERT INTO notices (id, type, target, project_id, notice, created_at)
               SELECT 'notice-bravosecret-' || i, 'info', 'pm', 'proj-bravosecret', '{{}}', '{later}' FROM n;
             {series} INSERT INTO automation_runs (id, automation_id, project_id, status, triggered_by, started_by, purpose, work_key, scope, started_at)
               SELECT 'autorun-bravosecret-' || i, 'flood', 'proj-bravosecret', 'completed', 'manual', 'owner', 'flood', 'flood', '{{}}', '{later}' FROM n;
             {series} INSERT INTO workflow_runs (workflow_run_id, workflow_id, definition_sha256, bot_id, status, step_count, state_json, state_sha256, created_at, updated_at)
               SELECT 'workflow-bravosecret-' || i, 'flood', '{sha}', 'bot-bravosecret', 'PENDING', 1, '{{}}', '{sha}', 9, 9 FROM n;
             {series} INSERT INTO bot_watch_cursors (watch_id, bot_id, routine_id, baseline_recorded, watermark_json, updated_at)
               SELECT 'watch-bravosecret-' || i, 'bot-bravosecret', 'watch-' || i, 0, '{{}}', 9 FROM n;
             {series} INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, payload_sha256, policy_epoch, status, created_at, expires_at)
               SELECT 'approval-bravosecret-' || i, 'bot-bravosecret', 'flood', 'flood-' || i, 'send', '{sha}', 1, 'pending', 9000000000000, 9100000000000 FROM n;
             {series} INSERT INTO session_tool_approvals (approval_id, session_id, turn_id, provider, request_id, tool_name, tool_input_json, risk_level, action_hash, created_at, expires_at)
               SELECT 'tool-bravosecret-' || i, '{bravo}', 'turn-1', 'claude', 'request-' || i, 'flood', '{{}}', 'low', '{sha}', '{later}', '2099-01-01T00:00:00Z' FROM n;
             {series} INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, routine_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at, finished_at)
               SELECT 'done-bravosecret-' || i, 'bot-bravosecret', 'custom', 'flood', 'routine-bravosecret', 'owner', 0, 1, 1, 'DONE', 1000, 2000, 2000, 2000 FROM n;
             {series} INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at)
               SELECT 'needs-bravosecret-' || i, 'bot-bravosecret', 'custom', 'flood', 'owner', 0, 1, 1, 'NEEDS_YOU', 1000, 2000, 2000 FROM n;
             {series} INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, routine_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at)
               SELECT 'active-bravosecret-' || i, 'bot-bravosecret', 'custom', 'flood', 'routine-bravosecret', 'owner', 0, 1, 1, 'WAITING_APPROVAL', 1000, 100, 2000 FROM n;
             INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, routine_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) VALUES
               ('needs-alpha', 'bot-alpha', 'custom', 'flood', NULL, 'owner', 0, 1, 1, 'NEEDS_YOU', 1000, 1000, 1000),
               ('active-alpha', 'bot-alpha', 'custom', 'flood', 'routine-alpha', 'owner', 0, 1, 1, 'WAITING_APPROVAL', 1000, 5000, 1000);",
            alpha = fx.alpha_session,
            archived = fx.alpha_public_session,
            bravo = fx.bravo_session,
        ))?;
        Ok(())
    })
    .expect("seed flood");
    let mut entry = af_desk_db::conversation_recall::RecallAuditEntry::new(
        "desktop_owner",
        "quote",
        "allow",
        None,
    );
    entry.target_session_id = Some(fx.alpha_session.clone());
    entry.at = SEED_NOW.to_string();
    db.record_recall_audit(&entry).expect("allowed audit");
    db.with_write_tx(|tx| {
        for _ in 0..60 {
            let mut entry = af_desk_db::conversation_recall::RecallAuditEntry::new(
                "desktop_owner",
                "quote",
                "allow",
                None,
            );
            entry.target_session_id = Some(fx.bravo_session.clone());
            entry.at = later.to_string();
            tx.execute(
                "INSERT INTO conversation_recall_audit \
                    (audit_id, actor, action, source_session_id, source_item_id, memory_id, \
                     target_session_id, client_message_id, at, decision, reason_code) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                af_desk_db::rusqlite::params![
                    entry.audit_id,
                    entry.actor,
                    entry.action,
                    entry.source_session_id,
                    entry.source_item_id,
                    entry.memory_id,
                    entry.target_session_id,
                    entry.client_message_id,
                    entry.at,
                    entry.decision,
                    entry.reason_code,
                ],
            )?;
        }
        Ok(())
    })
    .expect("foreign audit");
    for (name, target) in [
        (
            "Every minute bravosecret",
            json!({"type": "project", "projectId": "proj-bravosecret"}),
        ),
        ("Every minute shared", json!({})),
    ] {
        db.create_automation(&json!({
            "name": name,
            "enabled": true,
            "trigger": {"type": "cron", "expression": "* * * * *"},
            "action": {"type": "start_session", "prompt": name},
            "target": target
        }))
        .expect("seed frequent automation");
    }
}

#[tokio::test]
async fn scoped_phone_list_limits_count_only_allowed_rows() {
    let mut fx = start_scope_fixture("limits").await;
    seed_scoped_rows(&fx);
    seed_child_rows(&mut fx);
    seed_flood(&fx);
    fx.owner(
        "PATCH",
        "/api/settings",
        json!({"automations": {"enabled": true}, "sessions": {"conversationQuote": true}}),
    )
    .await;
    let alpha = fx.alpha_session.clone();
    let archived = fx.alpha_public_session.clone();
    let cases: Vec<(&str, String)> = [
        ("/api/inbox", "\"inbox-alpha\""),
        ("/api/inbox?status=open&limit=3", "\"inbox-alpha\""),
        ("/api/snapshot", "\"inbox-alpha\""),
        ("/api/automations/runs", "\"autorun-alpha\""),
        ("/api/automations/runs?limit=1", "\"autorun-alpha\""),
        ("/api/orchestration/notices", "\"notice-alpha\""),
        ("/api/orchestration/overview", "\"notice-alpha\""),
        ("/api/bots/approvals", "\"action-alpha\""),
        ("/api/bots/approvals", "needs_you:needs-alpha"),
        ("/api/bots/board", "\"action-alpha\""),
        ("/api/bots/workflows", "\"workflow-alpha\""),
        ("/api/bots/watches", "\"watch-alpha\""),
        ("/api/harness-progress", "\"afrun-alpha\""),
        ("/api/harness-progress", "\"botrun-alpha\""),
        (
            "/api/harness-progress?projectId=proj-alpha",
            "\"afrun-alpha\"",
        ),
        (
            "/api/harness-progress?projectId=pub-alpha",
            "\"afrun-alpha\"",
        ),
        ("/api/tool-approvals", "\"approval-alpha\""),
        (
            "/api/schedules/calendar?startMs=0&endMs=10000",
            "run:botrun-alpha",
        ),
    ]
    .into_iter()
    .map(|(path, marker)| (path, marker.to_string()))
    .chain([
        ("/api/snapshot", format!("\"{archived}\"")),
        ("/api/sessions/resumable", format!("\"{alpha}\"")),
        ("/api/recall/audit", format!("\"{alpha}\"")),
    ])
    .collect();
    let callers: Vec<(&str, bool)> = [(TEST_TOKEN, false), (UNRESTRICTED_PHONE, false)]
        .into_iter()
        .chain(
            restricted_phones()
                .into_iter()
                .map(|(token, _, _)| (token, true)),
        )
        .collect();
    let sem = Arc::new(Semaphore::new(6));
    let problems: Vec<String> = join_all(callers.into_iter().map(|(token, restricted)| {
        let fx = &fx;
        let cases = &cases;
        let sem = Arc::clone(&sem);
        async move {
            let _permit = sem.acquire().await.expect("semaphore");
            let mut token_problems = Vec::new();
            for (path, marker) in cases {
                let (status, _, raw) = fx.get(token, path).await;
                assert_eq!(status, StatusCode::OK, "{token} {path}: {raw:.400}");
                if raw.contains(marker) != restricted {
                    token_problems.push(format!(
                        "{token} {path}: {marker} must be {}",
                        if restricted {
                            "listed"
                        } else {
                            "past the limit"
                        }
                    ));
                }
                if restricted && raw.contains("bravosecret") {
                    token_problems.push(format!("{token} {path}: leaked a foreign row"));
                }
            }
            let (_, counts, raw) = fx.get(token, "/api/inbox/counts").await;
            let expected = if restricted { 1 } else { 2 + FLOOD };
            for key in ["open", "total"] {
                if counts[key] != json!(expected) {
                    token_problems.push(format!("{token} /api/inbox/counts {key}: {raw}"));
                }
            }
            let (_, upcoming, raw) = fx.get(token, "/api/automations/upcoming?limit=1").await;
            let project = upcoming[0]["projectId"].as_str().unwrap_or_default();
            if restricted && !matches!(project, "pub-alpha" | "proj-charlie") {
                token_problems.push(format!("{token} upcoming: {raw}"));
            }
            let path = "/api/schedules/calendar?startMs=0&endMs=10000&upcomingLimit=100";
            let (_, calendar, raw) = fx.get(token, path).await;
            let running = calendar["upcoming"]
                .as_array()
                .expect("upcoming")
                .iter()
                .any(|row| row["botId"] == "bot-alpha" && row["status"] == "running");
            if running != restricted || (restricted && raw.contains("bravosecret")) {
                token_problems.push(format!("{token} calendar upcoming: {raw:.400}"));
            }
            let (_, snapshot, _) = fx.get(token, "/api/snapshot").await;
            let shared: BTreeSet<&str> = snapshot["scheduled"]
                .as_array()
                .expect("scheduled")
                .iter()
                .filter(|row| row["name"] == "Every minute shared")
                .filter_map(|row| row["projectId"].as_str())
                .collect();
            if !shared.contains("pub-alpha") || shared.contains("pub-bravosecret") == restricted {
                token_problems.push(format!("{token} snapshot scheduled: {shared:?}"));
            }
            for (path, visible) in [
                ("/api/harness-progress/afrun-alpha", restricted),
                ("/api/harness-progress/botrun-alpha", restricted),
            ] {
                let (status, _, raw) = fx.get(token, path).await;
                if status.is_success() != visible {
                    token_problems.push(format!("{token} {path}: {status} {raw}"));
                }
            }
            token_problems
        }
    }))
    .await
    .into_iter()
    .flatten()
    .collect();
    assert!(problems.is_empty(), "{}", problems.join("\n"));

    let mut phone = connect_ws(
        &format!("ws://127.0.0.1:{}/ws", fx.port),
        Some(restricted_phones()[0].0),
    )
    .await;
    let hello = phone.next().await.expect("hello").expect("hello frame");
    assert!(hello.to_text().expect("text").contains("hello"));
    fx.state.batch4_state.publish_frame(json!({
        "type": "inbox",
        "items": [
            {"id": "inbox-bravosecret-1", "projectId": "pub-bravosecret"},
            {"id": "af:pub-bravosecret:card:approval", "projectId": "pub-bravosecret"},
            {"id": "af:pub-alpha:card:approval", "projectId": "pub-alpha"}
        ],
        "afInboxVersion": {"serverId": "s", "revision": 7}
    }));
    let frame = read_ws_until(&mut phone, "\"type\":\"inbox\"").await;
    let frame: Value = serde_json::from_str(frame.last().expect("frame")).expect("json");
    let ids: Vec<&str> = frame["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|item| item["id"].as_str())
        .collect();
    assert_eq!(
        ids,
        ["inbox-alpha", "af:pub-alpha:card:approval"],
        "{frame}"
    );
    fx.stop().await;
}

async fn read_ws_until(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    needle: &str,
) -> Vec<String> {
    let mut seen = Vec::new();
    let read = async {
        while let Some(Ok(message)) = ws.next().await {
            if let Message::Text(text) = message {
                let done = text.contains(needle);
                seen.push(text.to_string());
                if done {
                    return;
                }
            }
        }
    };
    let arrived = tokio::time::timeout(Duration::from_secs(20), read).await;
    assert!(arrived.is_ok(), "{needle} never arrived: {seen:?}");
    seen
}

async fn seed_unbound_rows(fx: &ScopeFixture) -> String {
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let session = db
        .create_session(
            &json!({
                "provider": "claude",
                "projectId": "proj-charlie",
                "cwd": fx.root.join("work-charlie").to_string_lossy(),
                "title": "Free Session"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create free session")
        .0
        .id;
    db.create_bot_with_actor(
        &json!({"botId": "bot-free", "slug": "bot-free", "displayName": "bot-free"}),
        "desktop_owner:local-human",
    )
    .expect("create free bot");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET project_id = NULL WHERE id = ?1",
            [session.as_str()],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, created_at, updated_at) \
             VALUES ('inbox-free', 'info', 'open', 'normal', 'needs_you', 'free', ?1, ?1)",
            [SEED_NOW],
        )?;
        Ok(())
    })
    .expect("seed unbound rows");
    for (room, members) in [
        ("room-free", json!(["bot-free"])),
        ("room-partly", json!(["bot-alpha", "bot-free"])),
        ("room-mixed", json!(["bot-alpha", "bot-bravosecret"])),
    ] {
        fx.owner(
            "POST",
            "/api/bots/rooms",
            json!({
                "roomId": room,
                "name": room,
                "mode": "coordinator",
                "members": members,
                "autoRun": false
            }),
        )
        .await;
    }
    session
}

#[tokio::test]
async fn scoped_phone_events_and_runs_follow_every_named_owner() {
    let fx = start_scope_fixture("owners").await;
    seed_scoped_rows(&fx);
    let free_session = seed_unbound_rows(&fx).await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let automation = |name: &str, target: Value| {
        db.create_automation(&json!({
            "name": name,
            "trigger": {},
            "action": {},
            "target": target
        }))
        .expect("create automation")
        .id
    };
    let shared = automation("Shared", json!({}));
    let shared_foreign = automation("Shared names bravo", json!({"botId": "bot-bravosecret"}));
    let bound = automation("Bound alpha", json!({"projectId": "proj-alpha"}));
    db.with_conn(|conn| {
        for (run, owner, project) in [
            ("autorun-only-alpha", &shared, "proj-alpha"),
            ("autorun-only-bravo", &shared, "proj-bravosecret"),
            ("autorun-split", &bound, "proj-bravosecret"),
            ("autorun-none", &shared, ""),
        ] {
            conn.execute(
                "INSERT INTO automation_runs (id, automation_id, project_id, status, triggered_by, started_by, purpose, work_key, scope, started_at) \
                 VALUES (?1, ?2, NULLIF(?3, ''), 'completed', 'manual', 'owner', ?1, ?1, '{}', ?4)",
                [run, owner.as_str(), project, SEED_NOW],
            )?;
        }
        for (runner, project, session) in [
            ("runner-loose-project", Some("proj-bravosecret"), None),
            ("runner-loose-session", None, Some(fx.bravo_session.as_str())),
            ("runner-free", None, None),
        ] {
            conn.execute(
                "INSERT INTO runners (id, backend, is_home, runner_id, project_id, session_id, state, created_at) \
                 VALUES (?1, 'local', 0, ?1, ?2, ?3, 'connected', ?4)",
                af_desk_db::rusqlite::params![runner, project, session, SEED_NOW],
            )?;
        }
        Ok(())
    })
    .expect("seed runs");
    let mut problems = Vec::new();
    let (_, _, all) = fx.get(TEST_TOKEN, "/api/automations").await;
    assert!(all.contains(&shared_foreign), "{all}");
    for (token, scope, projects) in restricted_phones() {
        let (_, _, automations) = fx.get(token, "/api/automations").await;
        if !automations.contains(&shared) || automations.contains(&shared_foreign) {
            problems.push(format!(
                "{scope} {projects:?} automations: {automations:.300}"
            ));
        }
        let (_, _, list) = fx.get(token, "/api/automations/runs").await;
        for (run, visible) in [
            ("autorun-only-alpha", true),
            ("autorun-only-bravo", false),
            ("autorun-split", false),
            ("autorun-none", true),
        ] {
            let context = format!("{scope} {projects:?} {run}");
            if list.contains(&format!("\"{run}\"")) != visible {
                problems.push(format!("{context}: list {list:.300}"));
            }
            let (status, _, raw) = fx.get(token, &format!("/api/automations/runs/{run}")).await;
            let expected = if visible {
                StatusCode::OK
            } else {
                StatusCode::NOT_FOUND
            };
            if status != expected {
                problems.push(format!("{context}: detail {status} {raw:.300}"));
            }
        }
    }

    let alpha = fx.alpha_session.as_str();
    let bravo = fx.bravo_session.as_str();
    let events: Vec<(&str, Option<&str>, Value, bool)> = vec![
        (
            "room.message",
            None,
            json!({"roomId": "room-mixed", "botId": "bot-alpha"}),
            false,
        ),
        ("room.message", None, json!({"roomId": "room-mixed"}), false),
        (
            "room.message",
            None,
            json!({"roomId": "room-partly", "botId": "bot-alpha"}),
            true,
        ),
        (
            "room.message",
            None,
            json!({"roomId": "room-alpha", "botId": "bot-alpha"}),
            true,
        ),
        (
            "room.updated",
            None,
            json!({"roomId": "room-bravosecret", "projectId": "proj-alpha"}),
            false,
        ),
        (
            "room.policy_stopped",
            None,
            json!({"roomId": "room-alpha", "chainId": null}),
            true,
        ),
        (
            "room.policy_stopped",
            None,
            json!({"roomId": "room-bravosecret", "chainId": null}),
            false,
        ),
        (
            "agent.thread.started",
            Some(alpha),
            json!({"sessionId": alpha}),
            true,
        ),
        (
            "agent.thread.started",
            Some(bravo),
            json!({"sessionId": bravo}),
            false,
        ),
        (
            "agent.item.updated",
            Some(alpha),
            json!({"sessionId": alpha}),
            true,
        ),
        (
            "agent.item.updated",
            Some(bravo),
            json!({"sessionId": bravo}),
            false,
        ),
        (
            "bot.chat.message",
            None,
            json!({"botId": "bot-alpha", "sessionId": bravo}),
            false,
        ),
        (
            "bot.chat.message",
            None,
            json!({"botId": "bot-alpha", "sessionId": free_session}),
            true,
        ),
        (
            "bot.chat.message",
            None,
            json!({"botId": "bot-free", "sessionId": alpha}),
            true,
        ),
        (
            "bot.chat.message",
            None,
            json!({"botId": "bot-free", "projectId": "pub-alpha"}),
            true,
        ),
        (
            "workflow.run.needs_you",
            None,
            json!({"botId": "bot-alpha", "workflowRunId": "workflow-bravosecret"}),
            false,
        ),
        (
            "workflow.run.needs_you",
            None,
            json!({"workflowRunId": "workflow-alpha"}),
            true,
        ),
        (
            "automation.run.updated",
            None,
            json!({"runId": "autorun-only-alpha"}),
            true,
        ),
        (
            "automation.run.updated",
            None,
            json!({"runId": "autorun-only-bravo"}),
            false,
        ),
        (
            "automation.run.updated",
            None,
            json!({"runId": "autorun-only-bravo", "projectId": "proj-alpha"}),
            false,
        ),
        (
            "automation.run.updated",
            None,
            json!({"runId": "autorun-split"}),
            false,
        ),
        (
            "automation.run.updated",
            None,
            json!({"runId": "autorun-none"}),
            true,
        ),
        (
            "automation.run.started",
            None,
            json!({"runId": "autorun-only-alpha", "automationId": shared}),
            true,
        ),
        (
            "automation.run.started",
            Some(bravo),
            json!({"automationId": bound, "sessionId": bravo}),
            false,
        ),
        (
            "automation.guard.denied",
            None,
            json!({"automationId": shared, "skippedRunId": "autorun-only-alpha"}),
            true,
        ),
        (
            "automation.guard.decision",
            None,
            json!({"automationId": shared}),
            true,
        ),
        (
            "automation.guard.decision",
            None,
            json!({"automationId": bound}),
            true,
        ),
    ];
    let mut events = events;
    db.with_conn(|conn| {
        for (id, project) in [
            ("conflict-alpha", Some("proj-alpha")),
            ("conflict-bravosecret", Some("proj-bravosecret")),
        ] {
            conn.execute(
                "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1, ?2, '{}', ?3)",
                af_desk_db::rusqlite::params![id, project, SEED_NOW],
            )?;
        }
        Ok(())
    })
    .expect("seed conflicts");
    let free = free_session.as_str();
    let create_todo_session = |project: &str, dir: &str, title: &str| {
        db.create_session(
            &json!({
                "provider": "claude",
                "role": "worker",
                "projectId": project,
                "cwd": fx.root.join(dir).to_string_lossy(),
                "title": title
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create todo session")
        .0
        .id
    };
    let alpha_todo = create_todo_session("proj-alpha", "work-alpha", "Alpha Todo Session");
    let bravo_todo = create_todo_session("proj-bravosecret", "work-bravo", "Bravo Todo Session");
    let alpha_todo = alpha_todo.as_str();
    let bravo_todo = bravo_todo.as_str();
    events.extend([
        (
            "connector.created",
            None,
            json!({"connectorId": "connector-shared", "kind": "telegram"}),
            true,
        ),
        ("inbox.updated", None, json!({"id": "inbox-free"}), false),
        (
            "inbox.updated",
            None,
            json!({"item": {"projectId": "proj-alpha", "sessionId": bravo}}),
            false,
        ),
        (
            "inbox.updated",
            Some(bravo),
            json!({"projectId": "pub-alpha"}),
            false,
        ),
        (
            "inbox.updated",
            Some(alpha),
            json!({"item": {"projectId": "proj-alpha", "sessionId": bravo}}),
            false,
        ),
        (
            "inbox.updated",
            Some(bravo),
            json!({"item": {"projectId": "proj-alpha", "sessionId": alpha}}),
            false,
        ),
        (
            "inbox.updated",
            Some(alpha),
            json!({"sessionId": bravo}),
            false,
        ),
        (
            "session.updated",
            Some(free),
            json!({"sessionId": free}),
            true,
        ),
        (
            "session.updated",
            Some(free),
            json!({"sessionId": free, "projectId": "proj-bravosecret"}),
            false,
        ),
        (
            "bot.chat.message",
            None,
            json!({"botId": "bot-free", "linkedProjectId": "proj-bravosecret"}),
            false,
        ),
        ("bot.chat.message", None, json!({"botId": "bot-free"}), true),
        (
            "bot.chat.message",
            None,
            json!({"botId": "bot-alpha", "projectId": "proj-bravosecret"}),
            false,
        ),
        (
            "session.updated",
            Some(free),
            json!({"sessionId": free, "linkedProjectId": "proj-bravosecret"}),
            false,
        ),
        (
            "automation.guard.denied",
            None,
            json!({"automationId": shared, "skippedRunId": "autorun-only-bravo"}),
            false,
        ),
        (
            "automation.guard.decision",
            None,
            json!({"automationId": shared_foreign}),
            false,
        ),
        (
            "runner.connected",
            None,
            json!({"id": "runner-loose-project"}),
            false,
        ),
        (
            "runner.connected",
            None,
            json!({"id": "runner-loose-session"}),
            false,
        ),
        ("runner.connected", None, json!({"id": "runner-free"}), true),
        (
            "settings.updated",
            None,
            json!({"settings": {"projects": {
                "pub-alpha": {"label": "own-setting"},
                "proj-bravosecret": {"label": "foreign-setting"}
            }}}),
            true,
        ),
        ("settings.updated", None, json!({"changed": true}), false),
        (
            "session.queue.deleted",
            Some(alpha),
            json!({"sessionId": alpha}),
            true,
        ),
        (
            "session.queue.deleted",
            Some(bravo),
            json!({"sessionId": bravo}),
            false,
        ),
        (
            "session.todo_plan.changed",
            Some(alpha_todo),
            json!({
                "sessionId": alpha_todo,
                "planId": "plan-alpha",
                "planRevision": 1,
                "semantics": "replace_complete",
                "active": true,
                "activeCount": 1,
                "trackingMode": "native_structured_plan_tool",
                "source": "native_tool",
                "turnId": "turn-alpha",
                "correlationId": "corr-alpha",
            }),
            true,
        ),
        (
            "session.todo_plan.changed",
            Some(bravo_todo),
            json!({
                "sessionId": bravo_todo,
                "planId": "plan-bravo",
                "planRevision": 1,
                "semantics": "replace_complete",
                "active": true,
                "activeCount": 1,
                "trackingMode": "native_structured_plan_tool",
                "source": "native_tool",
                "turnId": "turn-bravo",
                "correlationId": "corr-bravo",
            }),
            false,
        ),
    ]);
    for connector_event in [
        "connector.synced",
        "connector.sync_failed",
        "connector.tested",
        "connector.test_failed",
    ] {
        events.push((
            connector_event,
            None,
            json!({"connectorId": "connector-shared"}),
            true,
        ));
    }
    for (tag, visible) in [("alpha", true), ("bravosecret", false)] {
        events.extend([
            (
                "bot.run.estopped",
                None,
                json!({"botId": format!("bot-{tag}")}),
                visible,
            ),
            (
                "bot.run.needs_you",
                None,
                json!({"botId": format!("bot-{tag}")}),
                visible,
            ),
            (
                "workflow.model_handoff.failed",
                None,
                json!({"workflowRunId": format!("workflow-{tag}")}),
                visible,
            ),
            (
                "personal_action.proposed",
                None,
                json!({"botId": format!("bot-{tag}")}),
                visible,
            ),
            (
                "runner.connected",
                None,
                json!({"id": format!("runner-{tag}"), "runnerId": null}),
                visible,
            ),
            (
                "channel_ticket.delivery_completed",
                None,
                json!({"actionId": format!("ticket-{tag}")}),
                visible,
            ),
            (
                "conflict.resolved",
                None,
                json!({"conflictId": format!("conflict-{tag}")}),
                visible,
            ),
        ]);
    }
    let foreign_automation = automation("Bound bravo", json!({"projectId": "proj-bravosecret"}));
    events.extend([
        (
            "automation.imported",
            None,
            json!({"ids": [bound, shared, foreign_automation], "count": 3}),
            true,
        ),
        (
            "automation.imported",
            None,
            json!({"ids": [foreign_automation], "count": 1}),
            false,
        ),
    ]);
    events.extend([
        (
            "automation.run.updated",
            None,
            json!({"runId": "autorun-only-alpha", "projectId": "proj-bravosecret"}),
            false,
        ),
        (
            "project.updated",
            None,
            json!({"projectId": "pub-alpha"}),
            true,
        ),
        (
            "project.updated",
            None,
            json!({"projectId": "proj-bravosecret"}),
            false,
        ),
    ]);
    for (tag, session, visible) in [("alpha", alpha, true), ("bravosecret", bravo, false)] {
        let project = format!("proj-{tag}");
        let evidence = format!("evidence-{tag}");
        let request = db
            .create_qa_request(
                &json!({"projectId": project, "commitSha": "deadbeef", "afRun": tag, "cardKey": tag}),
            )
            .expect("create qa request");
        db.create_qa_evidence(
            &json!({
                "evidenceId": evidence,
                "projectId": project,
                "layer": "release_build",
                "artifacts": []
            }),
            "desktop_owner:local-human",
        )
        .expect("create qa evidence");
        events.extend([
            (
                "inbox.updated",
                None,
                json!({"item": {"projectId": project}}),
                visible,
            ),
            (
                "inbox.updated",
                None,
                json!({"item": {"sessionId": session}}),
                visible,
            ),
            (
                "inbox.updated",
                None,
                json!({"id": format!("inbox-{tag}")}),
                visible,
            ),
            (
                "qa.result",
                None,
                json!({"requestId": request["requestId"]}),
                visible,
            ),
            (
                "qa.evidence.submitted",
                None,
                json!({"evidenceId": evidence}),
                visible,
            ),
        ]);
    }
    let mut sockets = Vec::new();
    for token in [TEST_TOKEN, "cds_2616_alpha_std", "cds_2616_pub_alpha_std"] {
        let mut ws = connect_ws(&format!("ws://127.0.0.1:{}/ws", fx.port), Some(token)).await;
        let hello = ws.next().await.expect("hello").expect("hello frame");
        assert!(hello.to_text().expect("text").contains("hello"));
        sockets.push((token, ws));
    }
    for (at, (event_type, session, payload, _)) in events.iter().enumerate() {
        let mut stored = payload.clone();
        stored["note"] = json!(format!("STORED<{at}>"));
        db.append_event(*session, event_type, &stored)
            .expect("append event");
        let mut live = payload.clone();
        live["note"] = json!(format!("LIVE<{at}>"));
        fx.state.batch4_state.publish_ephemeral_event(
            event_type,
            payload["botId"].as_str().map(str::to_string),
            session.map(str::to_string),
            live,
        );
    }
    db.append_event(
        Some(alpha),
        "session.updated",
        &json!({"sessionId": alpha, "note": "STORED<end>"}),
    )
    .expect("append end");
    fx.state.batch4_state.notify_db_changed();
    fx.state.batch4_state.publish_ephemeral_event(
        "agent.turn.progress",
        None,
        Some(alpha.to_string()),
        json!({"sessionId": alpha, "turnId": "end", "note": "LIVE<end>"}),
    );
    for (token, ws) in &mut sockets {
        let mut seen = read_ws_until(ws, "STORED<end>").await.join("\n");
        if !seen.contains("LIVE<end>") {
            seen.push_str(&read_ws_until(ws, "LIVE<end>").await.join("\n"));
        }
        if seen.contains(&foreign_automation) != (*token == TEST_TOKEN) {
            problems.push(format!(
                "{token}: automation.imported named a foreign automation"
            ));
        }
        if !seen.contains("own-setting")
            || seen.contains("foreign-setting") != (*token == TEST_TOKEN)
        {
            problems.push(format!(
                "{token}: settings.updated must keep only its own projects"
            ));
        }
        for (at, (event_type, _, payload, visible)) in events.iter().enumerate() {
            for kind in ["STORED", "LIVE"] {
                let is_filtered_list =
                    matches!(*event_type, "automation.imported" | "settings.updated");
                let sent = *visible && !(kind == "LIVE" && is_filtered_list);
                let expected = *token == TEST_TOKEN || sent;
                if seen.contains(&format!("{kind}<{at}>")) != expected {
                    problems.push(format!(
                        "{token} {kind} {event_type} {payload}: expected {expected}"
                    ));
                }
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    fx.stop().await;
}

#[tokio::test]
async fn scoped_phone_project_filter_accepts_stored_and_public_ids_alike() {
    let fx = start_scope_fixture("id-forms").await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let data_dir = fx.root.join("data");
    fs::create_dir_all(data_dir.join("qa-evidence/shots")).expect("mkdir shots");
    fs::write(data_dir.join("qa-evidence/shots/ok.png"), VALID_PNG).expect("write png");
    for (evidence, project) in [
        ("evidence-alpha-stored", "proj-alpha"),
        ("evidence-alpha-public", "pub-alpha"),
        ("evidence-bravosecret", "proj-bravosecret"),
    ] {
        db.create_qa_evidence(
            &json!({
                "evidenceId": evidence,
                "projectId": project,
                "layer": "release_build",
                "artifacts": [{
                    "artifactId": "shot-1",
                    "mimeType": "image/png",
                    "relativePath": "shots/ok.png",
                    "sha256": sha256_lower_hex(VALID_PNG)
                }]
            }),
            "desktop_owner:local-human",
        )
        .expect("seed evidence");
    }
    let board = fx.root.join("bin/board.json");
    let mut value: Value =
        serde_json::from_slice(&fs::read(&board).expect("read board")).expect("parse board");
    for project in value["projects"].as_array_mut().expect("projects") {
        let label = format!("Approve {}", project["id"].as_str().expect("id"));
        let run = &mut project["board"]["runs"][0];
        run["card_state"] = json!("NEEDS_YOU");
        run["waiting"] = json!({"kind": "human", "since": SEED_NOW});
        run["actions"] =
            json!([{"op": "approve", "label": label, "approval_id": "a", "argv": ["continue"]}]);
        project["board"]["cards"][0]["card_state"] = json!("NEEDS_YOU");
    }
    fs::write(&board, value.to_string()).expect("write board");
    assert!(
        af_desk_db::ProjectionWriter::for_data_dir(&data_dir)
            .apply_snapshot_value(&value)
            .expect("apply projection")
            .is_complete()
    );
    let rows = |body: &Value| -> Vec<Value> {
        body.as_array()
            .or_else(|| body["records"].as_array())
            .expect("rows")
            .clone()
    };
    let ids = |body: &Value, key: &str| -> BTreeSet<String> {
        rows(body)
            .iter()
            .filter_map(|row| row[key].as_str().map(str::to_string))
            .collect()
    };
    for (path, expected) in [
        ("/api/inbox?projectId=proj-alpha", 1),
        ("/api/inbox?projectId=pub-alpha", 2),
        ("/api/qa-evidence?projectId=proj-alpha", 1),
        ("/api/qa-evidence?projectId=pub-alpha", 1),
    ] {
        let (_, owner, _) = fx.get(TEST_TOKEN, path).await;
        let (_, phone, raw) = fx.get(UNRESTRICTED_PHONE, path).await;
        assert_eq!(rows(&phone), rows(&owner), "{path}: {raw}");
        assert_eq!(rows(&owner).len(), expected, "{path}: {owner}");
    }
    for (token, scope, projects) in restricted_phones() {
        for requested in ["proj-alpha", "pub-alpha"] {
            let context = format!("{scope} {projects:?} {requested}");
            let (status, inbox, raw) = fx
                .get(token, &format!("/api/inbox?projectId={requested}"))
                .await;
            assert_eq!(status, StatusCode::OK, "{context}: {raw}");
            let found = ids(&inbox, "id");
            assert!(found.contains("inbox-alpha"), "{context}: {raw}");
            assert!(
                found.iter().any(|id| id.starts_with("af:pub-alpha:")),
                "{context}: {raw}"
            );
            fx.assert_no_foreign_data(&context, &raw);
            let listed = rows(&inbox).len();
            let (_, counts, raw) = fx.get(token, "/api/inbox/counts").await;
            let (_, everything, _) = fx.get(token, "/api/inbox").await;
            assert_eq!(counts["open"], rows(&everything).len(), "{context}: {raw}");
            assert_eq!(listed, 2, "{context}");
            let (_, snapshot, raw) = fx.get(token, "/api/snapshot").await;
            assert_eq!(
                ids(&snapshot["inbox"], "id"),
                ids(&everything, "id"),
                "{context}: {raw}"
            );
            let (status, evidence, raw) = fx
                .get(token, &format!("/api/qa-evidence?projectId={requested}"))
                .await;
            assert_eq!(status, StatusCode::OK, "{context}: {raw}");
            assert_eq!(
                ids(&evidence, "evidenceId"),
                BTreeSet::from([
                    "evidence-alpha-public".to_string(),
                    "evidence-alpha-stored".to_string()
                ]),
                "{context}: {raw}"
            );
        }
        for path in [
            "/api/inbox?projectId=proj-bravosecret",
            "/api/inbox?projectId=pub-bravosecret",
            "/api/qa-evidence?projectId=proj-bravosecret",
            "/api/qa-evidence?projectId=pub-bravosecret",
        ] {
            let (status, body, raw) = fx.get(token, path).await;
            assert_eq!(status, StatusCode::OK, "{scope} {projects:?} {path}: {raw}");
            assert!(rows(&body).is_empty(), "{scope} {projects:?} {path}: {raw}");
        }
        for (id, expected) in [
            ("af:pub-alpha:card:pub-alpha:approval:0", StatusCode::OK),
            (
                "af:pub-bravosecret:card:pub-bravosecret:approval:0",
                StatusCode::NOT_FOUND,
            ),
        ] {
            let path = format!("/api/inbox/{}", id.replace(':', "%3A"));
            let (status, _, raw) = fx.get(token, &path).await;
            assert_eq!(status, expected, "{scope} {projects:?} {path}: {raw}");
            let (status, _, _) = fx.get(UNRESTRICTED_PHONE, &path).await;
            assert_eq!(status, StatusCode::OK, "{path}");
        }
    }
    fx.stop().await;
}

fn seed_projectless_items(fx: &ScopeFixture) {
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, session_id, created_at, updated_at) \
             VALUES ('inbox-loose-bravosecret', 'info', 'open', 'normal', 'needs_you', 'loose', ?1, ?2, ?2)",
            [fx.bravo_session.as_str(), SEED_NOW],
        )?;
        conn.execute(
            "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at) \
             VALUES ('conv-free', 'bot-free', 'free', 1, 1), ('conv-alpha', 'bot-alpha', 'alpha', 1, 1)",
            [],
        )?;
        for (seq, bot, id, project) in [
            (1, "free", "msg-free", None),
            (2, "free", "msg-alpha", Some("proj-alpha")),
            (3, "free", "msg-bravosecret", Some("proj-bravosecret")),
            (1, "alpha", "msg-own-alpha", None),
            (2, "alpha", "msg-own-bravosecret", Some("proj-bravosecret")),
        ] {
            conn.execute(
                "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, linked_project_id, created_at) \
                 VALUES (?1, 'conv-' || ?4, 'bot-' || ?4, ?2, 'assistant', ?1, ?3, ?2)",
                af_desk_db::rusqlite::params![id, seq, project, bot],
            )?;
        }
        Ok(())
    })
    .expect("seed projectless items");
}

fn seed_projectless_work(fx: &ScopeFixture, session: &str) {
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let sha = sha256_lower_hex(b"free");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET af_run = 'run-free', status = 'interrupted' WHERE id = ?1",
            [session],
        )?;
        conn.execute(
            "INSERT INTO usage_ledger (session_id, turn_id, thread_id, provider, model, role, source, input_tokens, ts, updated_at) \
             VALUES (?1, 'turn-1', 'thread-1', 'claude', 'model-free', 'coding', 'chat', 7, ?2, ?2)",
            [session, SEED_NOW],
        )?;
        conn.execute(
            "INSERT INTO notices (id, type, target, notice, created_at) VALUES ('notice-free', 'info', 'pm', '{}', ?1)",
            [SEED_NOW],
        )?;
        conn.execute(
            "INSERT INTO workflow_runs (workflow_run_id, workflow_id, definition_sha256, bot_id, status, step_count, state_json, state_sha256, created_at, updated_at) \
             VALUES ('workflow-free', 'workflow-free', ?1, 'bot-free', 'PENDING', 1, '{}', ?1, 1, 1)",
            [sha.as_str()],
        )?;
        conn.execute(
            "INSERT INTO bot_watch_cursors (watch_id, bot_id, routine_id, baseline_recorded, watermark_json, updated_at) \
             VALUES ('watch-free', 'bot-free', 'watch-free', 0, '{}', 1)",
            [],
        )?;
        Ok(())
    })
    .expect("seed projectless work");
    db.create_bot_approval("bot-free", "run-free", "action-free", "send", None)
        .expect("seed projectless approval");
}

#[tokio::test]
async fn scoped_phone_uses_projectless_resources_and_loses_only_their_foreign_items() {
    let fx = start_scope_fixture("unbound").await;
    let free = seed_unbound_rows(&fx).await;
    seed_projectless_items(&fx);
    seed_projectless_work(&fx, &free);
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let usage = "/api/usage/breakdown?from=2026-12-01&to=2026-12-31&groupBy=model";
    let reads = [
        ("/api/bots/board".to_string(), "\"action-free\""),
        ("/api/bots/workflows".to_string(), "\"workflow-free\""),
        ("/api/bots/watches".to_string(), "\"watch-free\""),
        ("/api/orchestration/notices".to_string(), "\"notice-free\""),
        ("/api/harness-progress".to_string(), "\"run-free\""),
        ("/api/sessions/resumable".to_string(), free.as_str()),
        (usage.to_string(), "model-free"),
        ("/api/bots".to_string(), "\"bot-free\""),
        ("/api/bots/bot-free".to_string(), "\"bot-free\""),
        ("/api/bots/bot-free/messages".to_string(), "\"msg-free\""),
        ("/api/bots/bot-free/messages".to_string(), "\"msg-alpha\""),
        (
            "/api/bots/bot-alpha/messages?conversationId=conv-alpha".to_string(),
            "\"msg-own-alpha\"",
        ),
        ("/api/bots/rooms".to_string(), "\"room-free\""),
        ("/api/bots/rooms".to_string(), "\"room-partly\""),
        ("/api/bots/rooms/room-free".to_string(), "\"room-free\""),
        ("/api/bots/rooms/room-partly".to_string(), "\"room-partly\""),
        ("/api/sessions".to_string(), free.as_str()),
        (format!("/api/sessions/{free}"), free.as_str()),
        ("/api/snapshot".to_string(), free.as_str()),
    ];
    let read_tokens: Vec<&str> = restricted_phones()
        .into_iter()
        .map(|(token, _, _)| token)
        .chain([UNRESTRICTED_PHONE])
        .collect();
    let mut problems: Vec<String> = join_all(read_tokens.into_iter().map(|token| {
        let fx = &fx;
        let reads = &reads;
        async move {
            let mut token_problems = Vec::new();
            let restricted = token != UNRESTRICTED_PHONE;
            for (path, marker) in reads {
                let (status, _, raw) = fx.get(token, path).await;
                if status != StatusCode::OK || !raw.contains(marker) {
                    token_problems.push(format!(
                        "{token} {path} must show {marker}: {status} {raw:.300}"
                    ));
                }
                if restricted && (raw.contains("bravosecret") || raw.contains("room-mixed")) {
                    token_problems.push(format!("{token} {path} leaked: {raw:.300}"));
                }
            }
            for (hidden, missing) in [
                ("/api/bots/rooms/room-mixed", "/api/bots/rooms/missing-2616"),
                (
                    "/api/inbox/inbox-loose-bravosecret",
                    "/api/inbox/missing-2616",
                ),
                ("/api/inbox/inbox-free", "/api/inbox/missing-2616"),
            ] {
                let (status, _, raw) = fx.get(token, hidden).await;
                let (missing_status, _, missing_raw) = fx.get(token, missing).await;
                let id = hidden.rsplit('/').next().expect("id");
                let same = status == missing_status
                    && raw.replace(id, "") == missing_raw.replace("missing-2616", "");
                if same != restricted {
                    token_problems.push(format!("{token} {hidden}: {status} {raw:.300}"));
                }
            }
            let (_, snap_raw_val, snap_raw) = fx.get(token, "/api/snapshot").await;
            let (_, inbox_val, inbox_raw) = fx.get(token, "/api/inbox").await;
            if snap_raw.contains("\"inbox-free\"") == restricted
                || inbox_raw.contains("\"inbox-free\"") == restricted
            {
                token_problems.push(format!(
                    "{token} inbox-free visibility mismatch: {snap_raw_val} {inbox_val}"
                ));
            }
            let (_, counts, raw) = fx.get(token, "/api/inbox/counts").await;
            let (_, activity, _) = fx.get(token, "/api/activity").await;
            let expected = if restricted { 1 } else { 4 };
            if counts["open"] != expected || activity["inbox"] != expected {
                token_problems.push(format!("{token} inbox counts: {raw} {activity}"));
            }
            token_problems
        }
    }))
    .await
    .into_iter()
    .flatten()
    .collect();

    let writes = [
        (
            format!("/api/sessions/{free}"),
            "/api/sessions/missing-2616",
            "title",
        ),
        (
            "/api/bots/bot-free".to_string(),
            "/api/bots/missing-2616",
            "displayName",
        ),
        (
            "/api/bots/rooms/room-free".to_string(),
            "/api/bots/rooms/missing-2616",
            "name",
        ),
        (
            "/api/bots/rooms/room-partly".to_string(),
            "/api/bots/rooms/missing-2616",
            "name",
        ),
    ];
    for (token, scope, projects) in restricted_phones() {
        let body = |field: &str| json!({field: format!("renamed by {token}")});
        for (path, missing, field) in &writes {
            let context = format!("{scope} {projects:?} PATCH {path}");
            let body = body(field);
            let (status, _, raw) = fx.send_json(token, "PATCH", path, Some(&body)).await;
            let (_, _, stored) = fx.get(TEST_TOKEN, path).await;
            let renamed = stored.contains(&format!("renamed by {token}"));
            if scope == "mobile:readonly" {
                assert_eq!(status, StatusCode::FORBIDDEN, "{context}: {raw}");
                assert!(!renamed, "{context}: {stored}");
                continue;
            }
            if status != StatusCode::OK || !renamed {
                problems.push(format!("{context}: {status} {raw:.300}"));
            }
            let phone = fx.send_json(token, "PATCH", missing, Some(&body)).await;
            let owner = fx
                .send_json(TEST_TOKEN, "PATCH", missing, Some(&body))
                .await;
            assert_eq!(phone, owner, "{context}: a missing id keeps its answer");
        }
        if scope == "mobile:readonly" {
            continue;
        }
        for room in ["room-mixed", "room-bravosecret"] {
            let path = format!("/api/bots/rooms/{room}");
            let body = body("name");
            let (status, reply, raw) = fx.send_json(token, "PATCH", &path, Some(&body)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{projects:?} {path}: {raw}");
            assert_eq!(reply["error"]["code"], "room_not_found", "{raw}");
        }
        for (bot, expected) in [
            (
                "bot-bravosecret",
                (StatusCode::FORBIDDEN, "project_forbidden"),
            ),
            ("missing-2616", (StatusCode::NOT_FOUND, "bot_not_found")),
        ] {
            let path = format!("/api/bots/{bot}/result-checklists/blk-1/items/item-1");
            let body = json!({"checked": true});
            let (status, reply, raw) = fx.send_json(token, "PATCH", &path, Some(&body)).await;
            assert_eq!(status, expected.0, "{projects:?} {path}: {raw}");
            assert_eq!(
                reply["error"]["code"], expected.1,
                "{projects:?} {path}: {raw}"
            );
        }
        let path = "/api/bots/bot-free/result-checklists/blk-1/items/item-1";
        let body = json!({"checked": true});
        let (status, reply, raw) = fx.send_json(token, "PATCH", path, Some(&body)).await;
        assert_eq!(
            (status, &reply["items"][0]["checked"]),
            (StatusCode::OK, &json!(true)),
            "{projects:?}: the checklist contract keeps projectless bots open: {raw}"
        );
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    for room in ["room-mixed", "room-bravosecret"] {
        let detail = db.room_detail(room, false).expect("room detail");
        assert!(!detail.to_string().contains("renamed by"), "{detail}");
    }
    fx.stop().await;
}

#[tokio::test]
async fn scoped_phone_uses_the_whole_pm_conversation_like_an_unlimited_phone() {
    let fx = start_scope_fixture("whole-pm").await;
    const PATH: &str = "/api/orchestration/orchestrator";
    let (status, opened, raw) = fx.get(UNRESTRICTED_PHONE, PATH).await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    let id = opened["session"]["id"].as_str().expect("orchestrator id");
    let mut problems = Vec::new();
    for (token, scope, projects) in restricted_phones() {
        let context = format!("{scope} {projects:?}");
        let session = format!("/api/sessions/{id}");
        for path in [
            PATH,
            &session,
            "/api/orchestration/overview",
            "/api/orchestration/roles",
            "/api/snapshot",
        ] {
            let (status, _, raw) = fx.get(token, path).await;
            if status != StatusCode::OK || !raw.contains(id) {
                problems.push(format!("{context} GET {path}: {status} {raw:.300}"));
            }
            fx.assert_no_foreign_data(&format!("{context} GET {path}"), &raw);
        }
        for path in [PATH.to_string(), format!("{PATH}/messages")] {
            let body = json!({});
            let phone = send_json(fx.port, token, "POST", &path, Some(&body)).await;
            let unlimited =
                send_json(fx.port, UNRESTRICTED_PHONE, "POST", &path, Some(&body)).await;
            if scope == "mobile:readonly" {
                assert_eq!(phone.0, StatusCode::FORBIDDEN, "{context} {path}");
            } else if (phone.0, &phone.1["error"], &phone.1["session"]["id"])
                != (
                    unlimited.0,
                    &unlimited.1["error"],
                    &unlimited.1["session"]["id"],
                )
            {
                problems.push(format!("{context} POST {path}: {phone:?} != {unlimited:?}"));
            }
        }
        for tag in ["proj-bravosecret", "pub-bravosecret"] {
            let path = format!("/api/orchestration/projects/{tag}/pm");
            let (status, _, raw) = fx.get(token, &path).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{context} {path}: {raw}");
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    fx.stop().await;
}

fn write_incidents(fx: &ScopeFixture) {
    let data_dir = fx.root.join("data");
    let tags = [
        ("alpha", json!("proj-alpha")),
        ("free", Value::Null),
        ("bravosecret", json!("proj-bravosecret")),
    ];
    let (mut drafts, mut approvals, mut tracking) = (json!({}), json!({}), json!({}));
    let mut incidents = Vec::new();
    let mut dispatches = Vec::new();
    let mut keys = json!({});
    for (tag, project) in tags {
        let id = format!("inc-{tag}");
        drafts[&id] = json!({
            "status": "draft",
            "contract_id": "desk_projection_parity",
            "owner_repo": "desk",
            "data": {"projectId": project, "symptom": format!("{tag} symptom"), "summary": format!("{tag} summary")}
        });
        incidents.push(json!({"draft_id": format!("old-{tag}"), "project": project, "summary": format!("{tag} old")}));
        approvals[format!("approval-{tag}")] = json!({
            "approval_id": format!("approval-{tag}"),
            "draft_id": id,
            "target_repo": "desk",
            "action": "create",
            "visibility": "shareable",
            "body_sha256": sha256_lower_hex(tag.as_bytes()),
            "approved_by": format!("owner of {tag}"),
            "approved_at": SEED_NOW
        });
        tracking[&id] = json!({"status": "open", "summary": format!("{tag} tracking")});
        let key = format!("key-{tag}");
        dispatches.push(json!({
            "request_marker": format!("marker-{tag}"),
            "delivery_key": key,
            "target_repo": "desk",
            "draft_id": id,
            "approval_id": format!("approval-{tag}"),
            "action": "create",
            "state": "pending",
            "body_sha256": sha256_lower_hex(tag.as_bytes()),
            "external_requests_sent": 0,
            "created_at": SEED_NOW,
            "updated_at": SEED_NOW
        }));
        keys[&key] = json!(id);
    }
    fs::write(
        data_dir.join("af-incidents.json"),
        json!({
            "drafts": drafts,
            "incidents": incidents,
            "approvals": approvals,
            "tracking": tracking,
            "dispatchLedger": {"records": dispatches, "delivery_keys": keys}
        })
        .to_string(),
    )
    .expect("write incidents");
    fs::write(
        data_dir.join("af-incidents-tracking.json"),
        tracking.to_string(),
    )
    .expect("write tracking");
}

#[tokio::test]
async fn scoped_phone_incidents_and_repro_runs_keep_allowed_and_projectless_rows() {
    let fx = start_scope_fixture("incidents").await;
    write_incidents(&fx);
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let mut plans = BTreeMap::new();
    for (tag, project) in [
        ("alpha", Some("proj-alpha")),
        ("free", None),
        ("bravosecret", Some("proj-bravosecret")),
    ] {
        let created = fx
            .owner(
                "POST",
                "/api/oncall/repro-plan",
                json!({"title": format!("Repro {tag}"), "incidentSummary": format!("{tag} broke"), "surface": "web"}),
            )
            .await;
        let plan = created["plan"]["planId"]
            .as_str()
            .expect("plan id")
            .to_string();
        if let Some(project) = project {
            db.with_conn(|conn| {
                conn.execute(
                    "INSERT INTO qa_requests (request_id, project_id, commit_sha, af_run, card_key, kind, suite_id, suite_version, required_platforms_json, payload_sha256, state, created_at, updated_at) \
                     VALUES (?1, ?2, 'deadbeef', ?3, ?1, 'oncall_repro', 'repro', '1', '[\"web\"]', ?5, 'draft', ?4, ?4)",
                    [
                        format!("repro-{tag}").as_str(),
                        project,
                        format!("oncall-repro:{plan}").as_str(),
                        SEED_NOW,
                        sha256_lower_hex(tag.as_bytes()).as_str(),
                    ],
                )?;
                Ok(())
            })
            .expect("bind repro plan");
        }
        plans.insert(tag, plan);
    }
    let lists = [
        "/api/af/incidents",
        "/api/af/retro/incidents",
        "/api/oncall/repro-runs",
    ];
    let mut problems = Vec::new();
    for token in restricted_phones()
        .into_iter()
        .map(|(token, _, _)| token)
        .chain([UNRESTRICTED_PHONE, TEST_TOKEN])
    {
        let restricted = !matches!(token, UNRESTRICTED_PHONE | TEST_TOKEN);
        for path in lists {
            let (status, body, raw) = fx.get(token, path).await;
            if status != StatusCode::OK {
                problems.push(format!("{token} {path}: {status} {raw:.300}"));
                continue;
            }
            let is_repro = path == "/api/oncall/repro-runs";
            for (tag, plan) in &plans {
                let marker = if is_repro {
                    plan.clone()
                } else {
                    format!("inc-{tag}")
                };
                let visible = !restricted || *tag != "bravosecret";
                if raw.contains(&marker) != visible {
                    problems.push(format!("{token} {path} {tag}: {raw:.600}"));
                }
            }
            if restricted && raw.contains("bravosecret") {
                problems.push(format!("{token} {path} leaked: {raw:.600}"));
            }
            let expected = if restricted { 2 } else { 3 };
            for key in ["total", "awaitingApproval", "trackedCount"] {
                if body.get(key).is_some_and(|count| *count != expected) {
                    problems.push(format!("{token} {path} {key}: {raw:.300}"));
                }
            }
        }
        for (tag, visible) in [
            ("alpha", true),
            ("free", true),
            ("bravosecret", !restricted),
        ] {
            let path = format!("/api/af/incidents/drafts/inc-{tag}");
            let (status, _, raw) = fx.get(token, &path).await;
            let (missing_status, _, missing) =
                fx.get(token, "/api/af/incidents/drafts/inc-missing").await;
            assert_eq!(missing_status, StatusCode::NOT_FOUND, "{missing}");
            let hidden =
                status == missing_status && raw.replace(tag, "") == missing.replace("missing", "");
            if (status == StatusCode::OK) != visible || hidden == visible {
                problems.push(format!("{token} {path}: {status} {raw:.300}"));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    fx.stop().await;
}

async fn fake_qa_browser(listener: tokio::net::TcpListener) {
    while let Ok((stream, _)) = listener.accept().await {
        tokio::spawn(async move {
            let browser_pid = {
                let mut head = [0u8; 256];
                let n = stream.peek(&mut head).await.unwrap_or(0);
                String::from_utf8_lossy(&head[..n])
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .and_then(|path| path.strip_prefix("/devtools/browser/"))
                    .filter(|pid| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()))
                    .map(str::to_string)
            };
            let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await else {
                return;
            };
            while let Some(Ok(Message::Text(text))) = socket.next().await {
                let request: Value = serde_json::from_str(text.as_str()).expect("cdp request");
                let method = request["method"].as_str().unwrap_or_default();
                let result = match method {
                    "Target.getTargets" => {
                        json!({"targetInfos": [{"type": "page", "targetId": "page"}]})
                    }
                    "Target.attachToTarget" => json!({"sessionId": "target"}),
                    "Browser.getVersion" => json!({"userAgent": "Fixture desktop"}),
                    "Page.getFrameTree" => json!({"frameTree": {"frame": {"id": "frame"}}}),
                    "Page.createIsolatedWorld" => json!({"executionContextId": 1}),
                    "Runtime.evaluate" => {
                        json!({"result": {"value": {"url": "about:blank", "title": ""}}})
                    }
                    _ => json!({}),
                };
                let reply = json!({"id": request["id"], "result": result}).to_string();
                if socket.send(Message::Text(reply.into())).await.is_err() {
                    return;
                }
                if method == "Browser.close" {
                    if let Some(pid) = &browser_pid {
                        let _ = tokio::process::Command::new("/bin/kill")
                            .args(["-TERM", pid])
                            .output()
                            .await;
                    }
                    return;
                }
            }
        });
    }
}

async fn install_fake_qa_browser(fx: &ScopeFixture) -> tokio::task::JoinHandle<()> {
    use std::os::unix::fs::PermissionsExt;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake browser");
    let port = listener.local_addr().expect("addr").port();
    let binary = fx.root.join("bin/qa-browser");
    fs::write(
        &binary,
        format!(
            "#!/bin/sh\nfor arg in \"$@\"; do\n  case \"$arg\" in --user-data-dir=*) profile=\"${{arg#*=}}\" ;; esac\ndone\nprintf '%s\\n' '{port}' \"/devtools/browser/$$\" > \"$profile/DevToolsActivePort\"\nexec /bin/sleep 120\n"
        ),
    )
    .expect("write fake browser");
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).expect("chmod fake browser");
    fx.state.set_test_qa_browser_bin(binary).await;
    tokio::spawn(fake_qa_browser(listener))
}

#[tokio::test]
async fn scoped_phone_qa_browser_sessions_stay_inside_the_allowed_projects() {
    const SESSIONS: &str = "/api/qa/browser/sessions";
    let fx = start_scope_fixture("qa-browser").await;
    let browser = install_fake_qa_browser(&fx).await;
    let mut ids = BTreeMap::new();
    for (tag, body) in [
        ("alpha", json!({"projectId": "proj-alpha"})),
        ("free", json!({})),
        ("bravosecret", json!({"projectId": "proj-bravosecret"})),
    ] {
        let created = fx.owner("POST", SESSIONS, body).await;
        let id = created["session"]["sessionId"].as_str().expect("id");
        ids.insert(tag, id.to_string());
    }
    let mut problems = Vec::new();
    for (token, scope, projects) in restricted_phones() {
        let context = format!("{scope} {projects:?}");
        let (status, _, raw) = fx.get(token, SESSIONS).await;
        for (tag, id) in &ids {
            if status != StatusCode::OK || raw.contains(id) != (*tag != "bravosecret") {
                problems.push(format!("{context} list {tag}: {status} {raw:.300}"));
            }
            let path = format!("{SESSIONS}/{id}/diagnostics");
            let (status, _, raw) = fx.get(token, &path).await;
            let missing = format!("{SESSIONS}/00000000-0000-4000-8000-000000002616/diagnostics");
            let missing = fx.get(token, &missing).await;
            let hidden = (status, &raw) == (missing.0, &missing.2);
            if hidden != (*tag == "bravosecret") || (!hidden && status != StatusCode::OK) {
                problems.push(format!("{context} {tag} diagnostics: {status} {raw:.300}"));
            }
        }
        if scope == "mobile:readonly" {
            continue;
        }
        let foreign = format!("{SESSIONS}/{}", ids["bravosecret"]);
        let (status, _, raw) = send_json(fx.port, token, "DELETE", &foreign, None).await;
        if status != StatusCode::NOT_FOUND {
            problems.push(format!("{context} close foreign: {status} {raw}"));
        }
        for project in ["proj-bravosecret", "missing-2616"] {
            let body = json!({"projectId": project});
            let (status, reply, raw) =
                send_json(fx.port, token, "POST", SESSIONS, Some(&body)).await;
            if (status, reply["error"]["code"].as_str())
                != (StatusCode::NOT_FOUND, Some("project_not_found"))
            {
                problems.push(format!("{context} create {project}: {status} {raw}"));
            }
        }
        let body = json!({"projectId": projects[0]});
        let (status, own, raw) = send_json(fx.port, token, "POST", SESSIONS, Some(&body)).await;
        if status != StatusCode::CREATED {
            problems.push(format!("{context} create own: {status} {raw}"));
            continue;
        }
        let id = own["session"]["sessionId"].as_str().expect("own id");
        let path = format!("{SESSIONS}/{id}");
        let (status, _, raw) = send_json(fx.port, token, "DELETE", &path, None).await;
        if status != StatusCode::OK {
            problems.push(format!("{context} close own: {status} {raw}"));
        }
    }
    let (_, owner, raw) = fx.get(TEST_TOKEN, SESSIONS).await;
    if owner["sessions"].as_array().map(Vec::len) != Some(ids.len()) {
        problems.push(format!("a restricted phone closed another session: {raw}"));
    }
    for id in ids.values() {
        send_json(
            fx.port,
            TEST_TOKEN,
            "DELETE",
            &format!("{SESSIONS}/{id}"),
            None,
        )
        .await;
    }
    browser.abort();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    fx.stop().await;
}

#[tokio::test]
async fn scoped_phone_shared_screens_drop_only_foreign_rows() {
    let fx = start_scope_fixture("shared-screens").await;
    seed_scoped_rows(&fx);
    let free = seed_unbound_rows(&fx).await;
    seed_projectless_items(&fx);
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    db.with_conn(|conn| {
        for session in [&fx.alpha_session, &fx.bravo_session, &free] {
            conn.execute(
                "UPDATE sessions SET provider = 'codex', resume_token = id, status = 'running' WHERE id = ?1",
                [session.as_str()],
            )?;
        }
        conn.execute(
            "INSERT INTO bot_channel_bindings (bot_id, connector_id, created_at, updated_at) VALUES ('bot-free', 'connector-shared', 1, 1)",
            [],
        )?;
        Ok(())
    })
    .expect("seed shared screens");
    let mut blobs = BTreeMap::new();
    for tag in ["free", "alpha", "bravosecret"] {
        let blob = db
            .store_tool_output_blob(
                "bot_chat_message",
                &format!("msg-{tag}"),
                &format!("output {tag}"),
            )
            .expect("store output");
        blobs.insert(tag, blob.blob_id);
        fx.owner(
            "POST",
            &format!("/api/bots/bot-{tag}/computer/takeover"),
            json!({"mode": "user_takeover"}),
        )
        .await;
    }
    fx.owner(
        "POST",
        "/api/af/diagnostics/render",
        json!({"projectId": "proj-alpha", "note": "alpha trace"}),
    )
    .await;
    let recorded = |raw: &Value| raw["recorded"].as_i64();
    let mut problems = Vec::new();
    for token in restricted_phones()
        .into_iter()
        .map(|(token, _, _)| token)
        .chain([UNRESTRICTED_PHONE])
    {
        let restricted = token != UNRESTRICTED_PHONE;
        for (path, visible) in [
            ("/api/af/diagnostics", vec!["alpha trace"]),
            ("/api/computer/status", vec!["bot-alpha", "bot-free"]),
        ] {
            let (status, _, raw) = fx.get(token, path).await;
            if status != StatusCode::OK || !visible.iter().all(|marker| raw.contains(marker)) {
                problems.push(format!("{token} {path}: {status} {raw:.400}"));
            }
            if raw.contains("bravosecret") == restricted {
                problems.push(format!("{token} {path} foreign row: {raw:.400}"));
            }
        }
        for (tag, blob) in &blobs {
            let path = format!("/api/bots/tool-output/{blob}");
            let (status, _, raw) = fx.get(token, &path).await;
            let visible = !restricted || *tag != "bravosecret";
            if status.is_success() != visible
                || raw.contains("output bravosecret") == restricted && *tag == "bravosecret"
            {
                problems.push(format!("{token} {path} {tag}: {status} {raw:.300}"));
            }
        }
        for path in ["/api/channels/status", "/api/channels/ingress"] {
            let (status, body, raw) = fx.get(token, path).await;
            let expected = if restricted { [1, 1, 2] } else { [2, 2, 3] };
            let seen = [
                body["pairedCount"].as_i64(),
                body["activeTicketCount"].as_i64(),
                body["channels"][0]["boundBotCount"].as_i64(),
            ];
            if status != StatusCode::OK || seen != expected.map(Some) {
                problems.push(format!("{token} {path}: {status} {raw:.600}"));
            }
        }
        let (_, history, raw) = fx.get(token, "/api/providers/codex/history").await;
        if recorded(&history) != Some(if restricted { 2 } else { 3 }) {
            problems.push(format!("{token} history: {raw:.300}"));
        }
        for provider in af_desk_server::providers::SupportedProvider::ALL
            .iter()
            .map(|provider| provider.id())
            .chain(["provider-2616"])
        {
            let path = format!("/api/providers/{provider}/history");
            let (status, _, raw) = fx.get(token, &path).await;
            let (owner_status, _, _) = fx.get(TEST_TOKEN, &path).await;
            if status != owner_status || (restricted && raw.contains("bravosecret")) {
                problems.push(format!(
                    "{token} {path}: {status} != {owner_status} {raw:.300}"
                ));
            }
        }
        let retro = "/api/af/retro/proposals";
        let (own_status, _, own) = fx.get(token, &format!("{retro}?project=proj-alpha")).await;
        let (owner_status, _, _) = fx
            .get(TEST_TOKEN, &format!("{retro}?project=proj-alpha"))
            .await;
        if own_status != owner_status {
            problems.push(format!("{token} own retro: {own_status} {own:.300}"));
        }
        let (public_status, _, public) = fx.get(token, &format!("{retro}?project=pub-alpha")).await;
        let is_same_answer =
            (public_status, public.replace("pub-alpha", "proj-alpha")) == (own_status, own.clone());
        if !is_same_answer {
            problems.push(format!(
                "{token} own retro by public id: {public_status} {public:.300}"
            ));
        }
        let (foreign_status, _, foreign) = fx
            .get(token, &format!("{retro}?project=proj-bravosecret"))
            .await;
        let (missing_status, _, missing) = fx
            .get(token, &format!("{retro}?project=missing-2616"))
            .await;
        let hidden = foreign_status == missing_status
            && foreign.replace("proj-bravosecret", "") == missing.replace("missing-2616", "");
        if hidden != restricted {
            problems.push(format!(
                "{token} foreign retro: {foreign_status} {foreign:.300}"
            ));
        }
        let (all_status, _, all) = fx.get(token, retro).await;
        if (all_status == StatusCode::FORBIDDEN) != restricted {
            problems.push(format!(
                "{token} machine-wide retro: {all_status} {all:.300}"
            ));
        }
        let (status, studios, raw) = fx.get(token, "/api/studios").await;
        if status != StatusCode::OK || studios["studios"].is_null() {
            problems.push(format!("{token} studios: {status} {raw:.300}"));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    fx.stop().await;
}

fn inbox_row(db: &af_desk_db::DeskDb, id: &str) -> Value {
    serde_json::to_value(db.get_inbox_item(id).expect("inbox item")).expect("inbox json")
}

fn inbox_events(db: &af_desk_db::DeskDb, id: &str) -> i64 {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT count(*) FROM events WHERE type LIKE 'inbox.%' AND json_extract(payload, '$.id') = ?1",
            [id],
            |row| row.get(0),
        )?)
    })
    .expect("count inbox events")
}

#[tokio::test]
async fn scoped_phone_inbox_writes_treat_foreign_items_as_missing() {
    let fx = start_scope_fixture("inbox-writes").await;
    seed_unbound_rows(&fx).await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let post = |token: &'static str, path: String, body: Value| {
        let port = fx.port;
        async move { send_json(port, token, "POST", &path, Some(&body)).await }
    };
    let foreign = "inbox-bravosecret";
    let empty_project = "inbox-empty";
    let null_alpha_session = "inbox-null-alpha-sess";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, project_id, created_at, updated_at) \
             VALUES (?1, 'info', 'open', 'normal', 'needs_you', 'empty', '', ?2, ?2)",
            [empty_project, SEED_NOW],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, project_id, session_id, created_at, updated_at) \
             VALUES (?1, 'info', 'open', 'normal', 'needs_you', 'null-alpha', NULL, ?2, ?3, ?3)",
            [null_alpha_session, fx.alpha_session.as_str(), SEED_NOW],
        )?;
        Ok(())
    })
    .expect("seed projectless inbox rows");
    let hidden_ids = [foreign, "inbox-free", empty_project, null_alpha_session];
    let hidden_before: Vec<_> = hidden_ids
        .iter()
        .map(|id| (id, inbox_row(&db, id), inbox_events(&db, id)))
        .collect();
    let mut problems = Vec::new();
    for (token, scope, projects) in restricted_phones() {
        if scope == "mobile:readonly" {
            let before = inbox_row(&db, "inbox-alpha");
            for (path, body) in [
                ("/api/inbox/dismiss", json!({"ids": ["inbox-alpha"]})),
                ("/api/inbox/restore", json!({"ids": ["inbox-alpha"]})),
                ("/api/inbox/inbox-alpha/resolve", json!({})),
                ("/api/inbox/inbox-alpha/retry", json!({})),
            ] {
                let (status, _, raw) = post(token, path.to_string(), body).await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{projects:?} {path}: {raw}");
            }
            assert_eq!(inbox_row(&db, "inbox-alpha"), before);
            continue;
        }
        for hidden in hidden_ids {
            let (status, _, raw) = fx.get(token, &format!("/api/inbox/{hidden}")).await;
            let (missing_status, missing, missing_raw) =
                fx.get(token, "/api/inbox/missing-2616").await;
            assert_eq!(
                missing_status,
                StatusCode::NOT_FOUND,
                "{projects:?} GET {hidden}: {missing_raw}"
            );
            assert_eq!(
                missing["error"]["code"], "inbox_item_not_found",
                "{projects:?} GET {hidden}: {missing_raw}"
            );
            if status != missing_status
                || raw.replace(hidden, "") != missing_raw.replace("missing-2616", "")
            {
                problems.push(format!(
                    "{projects:?} GET {hidden}: {status} {raw} != {missing_status} {missing_raw}"
                ));
            }
            for (action, body) in [
                ("resolve", json!({})),
                ("resolve", json!({"status": "dismissed", "note": "x"})),
                ("retry", json!({})),
            ] {
                let context = format!("{projects:?} {hidden} {action} {body}");
                let (status, _, raw) =
                    post(token, format!("/api/inbox/{hidden}/{action}"), body.clone()).await;
                let (missing_status, missing, missing_raw) = post(
                    token,
                    format!("/api/inbox/missing-2616/{action}"),
                    body.clone(),
                )
                .await;
                assert_eq!(
                    missing_status,
                    StatusCode::NOT_FOUND,
                    "{context}: {missing_raw}"
                );
                assert_eq!(
                    missing["error"]["code"], "inbox_item_not_found",
                    "{context}"
                );
                if status != missing_status
                    || raw.replace(hidden, "") != missing_raw.replace("missing-2616", "")
                {
                    problems.push(format!(
                        "{context}: {status} {raw} != {missing_status} {missing_raw}"
                    ));
                }
            }
        }
        let mut invalid = Vec::new();
        for id in [foreign, "inbox-free", "missing-2616", "inbox-alpha"] {
            let (status, _, raw) = post(
                token,
                format!("/api/inbox/{id}/resolve"),
                json!({"status": "bogus"}),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{projects:?} {id}: {raw}");
            invalid.push(raw);
        }
        assert!(
            invalid.windows(2).all(|pair| pair[0] == pair[1]),
            "{invalid:?}"
        );
        for (action, target) in [("dismiss", "dismissed"), ("restore", "open")] {
            let path = format!("/api/inbox/{action}");
            for hidden in hidden_ids {
                for body in [json!({"id": hidden}), json!({"ids": [hidden]})] {
                    let (status, _, raw) = post(token, path.clone(), body.clone()).await;
                    let (missing_status, _, missing_raw) =
                        post(token, path.clone(), json!({"ids": ["missing-2616"]})).await;
                    assert_eq!(missing_status, StatusCode::OK, "{missing_raw}");
                    if (status, &raw) != (missing_status, &missing_raw) {
                        problems.push(format!(
                            "{projects:?} {action} {body}: {raw} != {missing_raw}"
                        ));
                    }
                }
            }
            let seen = inbox_events(&db, "inbox-alpha");
            let mixed = json!({
                "id": "inbox-alpha",
                "ids": [foreign, "inbox-free", empty_project, null_alpha_session, "missing-2616"]
            });
            let (status, reply, raw) = post(token, path.clone(), mixed).await;
            assert_eq!(status, StatusCode::OK, "{projects:?} {action}: {raw}");
            if reply["updated"] != 1
                || raw.contains("bravosecret")
                || raw.contains("inbox-free")
                || raw.contains(empty_project)
                || raw.contains(null_alpha_session)
            {
                problems.push(format!("{projects:?} mixed {action}: {raw}"));
            }
            assert_eq!(inbox_row(&db, "inbox-alpha")["status"], target, "{action}");
            assert_eq!(inbox_events(&db, "inbox-alpha"), seen + 1, "{action}");
        }
        let (status, item, raw) = post(
            token,
            "/api/inbox/inbox-alpha/resolve".to_string(),
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{projects:?}: {raw}");
        assert_eq!(item["status"], "resolved", "{raw}");
        assert_eq!(inbox_row(&db, "inbox-alpha")["status"], "resolved");
        let attempts = inbox_row(&db, "inbox-alpha")["attempts"]
            .as_i64()
            .unwrap_or(0);
        let (status, item, raw) =
            post(token, "/api/inbox/inbox-alpha/retry".to_string(), json!({})).await;
        assert_eq!(status, StatusCode::OK, "{projects:?}: {raw}");
        assert_eq!(item["status"], "open", "{raw}");
        assert_eq!(inbox_row(&db, "inbox-alpha")["attempts"], attempts + 1);

        for action in ["resolve", "retry"] {
            let mut replies = Vec::new();
            for project in ["pub-alpha", "pub-bravosecret", "missing-2616"] {
                let path = format!("/api/inbox/af%3A{project}%3Acard%3Aapproval%3A0/{action}");
                let (status, reply, raw) = post(token, path, json!({})).await;
                assert_eq!(
                    status,
                    StatusCode::CONFLICT,
                    "{projects:?} {project}: {raw}"
                );
                assert_eq!(reply["error"]["code"], "af_inbox_read_only", "{raw}");
                replies.push(raw.replace(project, ""));
            }
            assert!(
                replies.windows(2).all(|pair| pair[0] == pair[1]),
                "{replies:?}"
            );
        }
        for action in ["dismiss", "restore"] {
            let id = "af:pub-bravosecret:card:approval:0";
            let (status, reply, raw) =
                post(token, format!("/api/inbox/{action}"), json!({"ids": [id]})).await;
            assert_eq!(status, StatusCode::OK, "{raw}");
            assert_eq!(
                reply,
                json!({"ok": true, "updated": 0, "skippedAfIds": [id]}),
                "{raw}"
            );
        }
    }
    let hidden_after: Vec<_> = hidden_ids
        .iter()
        .map(|id| (id, inbox_row(&db, id), inbox_events(&db, id)))
        .collect();
    if hidden_after != hidden_before {
        problems.push(format!(
            "a restricted phone changed hidden inbox rows: {hidden_after:?} != {hidden_before:?}"
        ));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));

    for token in [UNRESTRICTED_PHONE, TEST_TOKEN] {
        let (miss_status, miss_body, miss_raw) = fx.get(token, "/api/inbox/missing-2616").await;
        assert_eq!(miss_status, StatusCode::NOT_FOUND, "{token}: {miss_raw}");
        assert_eq!(
            miss_body["error"]["code"], "inbox_not_found",
            "{token}: {miss_raw}"
        );
        for id in [foreign, "inbox-free", empty_project, null_alpha_session] {
            let (status, _, raw) = fx.get(token, &format!("/api/inbox/{id}")).await;
            assert_eq!(status, StatusCode::OK, "{token} GET {id}: {raw}");
            for (path, body, status_after) in [
                (
                    "/api/inbox/dismiss".to_string(),
                    json!({"ids": [id]}),
                    "dismissed",
                ),
                (
                    "/api/inbox/restore".to_string(),
                    json!({"ids": [id]}),
                    "open",
                ),
                (format!("/api/inbox/{id}/resolve"), json!({}), "resolved"),
                (format!("/api/inbox/{id}/retry"), json!({}), "open"),
            ] {
                let seen = inbox_events(&db, id);
                let (status, _, raw) = post(token, path.clone(), body).await;
                assert_eq!(status, StatusCode::OK, "{token} {path}: {raw}");
                assert_eq!(inbox_row(&db, id)["status"], status_after, "{token} {path}");
                assert!(inbox_events(&db, id) > seen, "{token} {path}");
            }
        }
    }
    fx.stop().await;
}

#[tokio::test]
async fn scoped_phone_browser_socket_treats_foreign_sessions_as_missing() {
    let fx = start_scope_fixture("browser-socket").await;
    for token in ["cds_2616_alpha_std", "cds_2616_pub_alpha_std"] {
        let mut first_frames = Vec::new();
        for session in [
            fx.bravo_session.as_str(),
            "missing-2616",
            fx.alpha_session.as_str(),
        ] {
            let url = format!("ws://127.0.0.1:{}/ws/browser?sessionId={session}", fx.port);
            let mut ws = connect_ws(&url, Some(token)).await;
            let frame = tokio::time::timeout(Duration::from_secs(20), ws.next())
                .await
                .expect("frame in time")
                .expect("open socket")
                .expect("frame");
            first_frames.push(frame.to_text().expect("text frame").to_string());
        }
        assert!(
            first_frames[0].contains("session_not_found"),
            "{first_frames:?}"
        );
        assert_eq!(first_frames[0], first_frames[1]);
        assert!(
            !first_frames[2].contains("session_not_found"),
            "{first_frames:?}"
        );
    }
    fx.stop().await;
}

#[tokio::test]
async fn scoped_phone_gets_the_same_answers_for_every_provider_and_an_unknown_one() {
    let fx = start_scope_fixture("providers").await;
    let free = seed_unbound_rows(&fx).await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let sessions = [
        (fx.alpha_session.as_str(), StatusCode::OK),
        (free.as_str(), StatusCode::OK),
        (fx.bravo_session.as_str(), StatusCode::NOT_FOUND),
    ];
    let mut problems = Vec::new();
    for provider in af_desk_server::providers::SupportedProvider::ALL
        .iter()
        .map(|provider| provider.id())
        .chain(["provider-2616"])
    {
        db.with_conn(|conn| {
            conn.execute("UPDATE sessions SET provider = ?1", [provider])?;
            Ok(())
        })
        .expect("set provider");
        for token in ["cds_2616_alpha_std", "cds_2616_pub_alpha_std"] {
            for path in ["/api/sessions", "/api/snapshot"] {
                let (status, _, raw) = fx.get(token, path).await;
                for (id, expected) in sessions {
                    if status != StatusCode::OK || raw.contains(id) != (expected == StatusCode::OK)
                    {
                        problems.push(format!("{provider} {token} {path} {id}: {status}"));
                    }
                }
            }
            for (id, expected) in sessions {
                let path = format!("/api/sessions/{id}");
                let (read, _, raw) = fx.get(token, &path).await;
                if read != expected || raw.contains(provider) != (expected == StatusCode::OK) {
                    problems.push(format!("{provider} {token} GET {path}: {read} {raw:.200}"));
                }
                let title = json!({"title": format!("{provider} {token}")});
                let (written, _, raw) =
                    send_json(fx.port, token, "PATCH", &path, Some(&title)).await;
                let saved = db.get_session(id).expect("session").title
                    == title["title"].as_str().map(str::to_string);
                let read_only_locked = expected == StatusCode::OK
                    && provider == af_desk_server::providers::SupportedProvider::Agy.id();
                let wanted = if read_only_locked {
                    StatusCode::SERVICE_UNAVAILABLE
                } else {
                    expected
                };
                if written != wanted
                    || saved != (wanted == StatusCode::OK)
                    || (read_only_locked && !raw.contains("capability_unavailable"))
                {
                    problems.push(format!(
                        "{provider} {token} PATCH {path}: {written} {raw:.200}"
                    ));
                }
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    fx.stop().await;
}

const STANDARD_PHONES: [&str; 2] = ["cds_2616_alpha_std", "cds_2616_pub_alpha_std"];

fn stored_work(fx: &ScopeFixture) -> Vec<String> {
    let db = fx.state.db.as_ref().expect("db");
    let queries = [
        "SELECT json_array('project', id, name, path, sort_order, archived_at) FROM projects",
        "SELECT json_array('session', id, title, project_id, cwd, archived_at) FROM sessions",
        "SELECT json_array('bot', bot_id, display_name, state) FROM bots",
        "SELECT json_array('bot project', key, value) FROM desk_flags WHERE key LIKE 'bot_project_id:%'",
        "SELECT json_array('automation', id, name, enabled, target) FROM automations",
        "SELECT json_array('run', id, status, project_id) FROM automation_runs",
        "SELECT json_array('tool approval', approval_id, status) FROM session_tool_approvals",
        "SELECT json_array('bot approval', approval_id, status) FROM bot_approvals",
        "SELECT json_array('watch', watch_id, watch_disabled) FROM bot_watch_cursors",
        "SELECT json_array('inbox', id, status, resolution) FROM inbox_items",
        "SELECT json_array('workflow', workflow_run_id, status) FROM workflow_runs",
        "SELECT json_array('room', room_id, name) FROM p4_rooms",
        "SELECT json_array('member', room_id, bot_id) FROM p4_room_members",
        "SELECT json_array('home', binding_id, target_project_id) FROM home_target_bindings",
        "SELECT json_array('qa', request_id, state) FROM qa_requests",
    ];
    let mut rows = db
        .with_conn(|conn| {
            let mut rows = Vec::new();
            for query in queries {
                let mut stmt = conn.prepare(query)?;
                let found = stmt
                    .query_map([], |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                rows.extend(found);
            }
            Ok(rows)
        })
        .expect("stored work");
    rows.sort();
    rows
}

fn automation_id(db: &af_desk_db::DeskDb, name: &str) -> String {
    db.list_automations()
        .expect("automations")
        .into_iter()
        .find(|automation| automation.name == name)
        .unwrap_or_else(|| panic!("no automation {name}"))
        .id
}

#[tokio::test]
async fn scoped_phone_cannot_open_change_fill_or_remove_another_project() {
    let fx = start_scope_fixture("repro").await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let new_session = |project: &str| json!({"provider": "claude", "projectId": project, "title": "from the phone"});
    let sessions_in = |project: &str| {
        db.list_sessions(Some(project), None, None, true)
            .expect("sessions")
            .len()
    };
    let work = [
        ("proj-alpha", "Alpha work"),
        ("proj-bravosecret", "Bravo Secret work"),
    ];
    for (project, title) in work {
        db.upsert_factory_item(project, None, "done", title, &json!({"title": title}))
            .expect("seed factory item");
    }
    let before = stored_work(&fx);
    for token in STANDARD_PHONES {
        for foreign in ["proj-bravosecret", "pub-bravosecret"] {
            for (method, path, body) in [
                ("GET", format!("/api/projects/{foreign}"), None),
                ("GET", format!("/api/projects/{foreign}/files"), None),
                ("GET", format!("/api/projects/{foreign}/factory"), None),
                (
                    "PATCH",
                    format!("/api/projects/{foreign}"),
                    Some(json!({"name": "from the phone"})),
                ),
                (
                    "POST",
                    "/api/sessions".to_string(),
                    Some(new_session(foreign)),
                ),
                ("DELETE", format!("/api/projects/{foreign}"), None),
            ] {
                let context = format!("{token} {method} {path} {foreign}");
                let (status, reply, raw) =
                    send_json(fx.port, token, method, &path, body.as_ref()).await;
                assert_eq!(status, StatusCode::NOT_FOUND, "{context}: {raw}");
                assert_eq!(
                    reply["error"]["code"], "project_not_found",
                    "{context}: {raw}"
                );
                assert!(!raw.contains("Bravo Secret"), "{context}: {raw}");
                assert_eq!(stored_work(&fx), before, "{context}");
            }
        }
    }

    for (token, project, stored) in [
        (STANDARD_PHONES[0], "pub-alpha", "proj-alpha"),
        (STANDARD_PHONES[1], "proj-alpha", "proj-alpha"),
        (UNRESTRICTED_PHONE, "pub-alpha", "proj-alpha"),
        (UNRESTRICTED_PHONE, "pub-bravosecret", "proj-bravosecret"),
    ] {
        for path in [
            format!("/api/projects/{project}"),
            format!("/api/projects/{project}/files"),
        ] {
            let phone = fx.get(token, &path).await;
            let owner = fx.get(TEST_TOKEN, &path).await;
            assert_eq!(phone, owner, "{token} GET {path}");
        }
        let path = format!("/api/projects/{project}/factory");
        let (status, reply, raw) = fx.get(token, &path).await;
        assert_eq!(status, StatusCode::OK, "{token} GET {path}: {raw}");
        let titles: Vec<&Value> = reply["items"]
            .as_array()
            .expect("factory items")
            .iter()
            .map(|item| &item["item"]["title"])
            .collect();
        let expected = work.iter().find(|(id, _)| *id == stored).expect("work").1;
        assert_eq!(titles, [expected], "{token} GET {path}: {raw}");
        let name = format!("{project} by {token}");
        let path = format!("/api/projects/{project}");
        let (status, _, raw) =
            send_json(fx.port, token, "PATCH", &path, Some(&json!({"name": name}))).await;
        assert_eq!(status, StatusCode::OK, "{token} PATCH {path}: {raw}");
        assert_eq!(db.get_project(stored).expect("project").name, name);
        let count = sessions_in(stored);
        let body = new_session(project);
        let (status, _, raw) =
            send_json(fx.port, token, "POST", "/api/sessions", Some(&body)).await;
        assert!(
            status.is_success(),
            "{token} POST /api/sessions {project}: {status} {raw}"
        );
        assert_eq!(sessions_in(stored), count + 1, "{token} {project}: {raw}");
    }
    for (token, project, stored) in [
        (STANDARD_PHONES[0], "pub-alpha", "proj-alpha"),
        (UNRESTRICTED_PHONE, "pub-bravosecret", "proj-bravosecret"),
    ] {
        let path = format!("/api/projects/{project}");
        let (status, _, raw) = send_json(fx.port, token, "DELETE", &path, None).await;
        assert_eq!(status, StatusCode::OK, "{token} DELETE {path}: {raw}");
        let archived = db.get_project(stored).expect("project").archived_at;
        assert!(archived.is_some(), "{token} DELETE {path}");
    }
    fx.stop().await;
}

#[tokio::test]
async fn scoped_phone_writes_that_name_foreign_work_change_nothing() {
    let mut fx = start_scope_fixture("named-writes").await;
    seed_scoped_rows(&fx);
    seed_child_rows(&mut fx);
    seed_unbound_rows(&fx).await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let shared = db
        .create_automation(&json!({
            "name": "Everywhere",
            "enabled": false,
            "trigger": {},
            "action": {},
            "target": {}
        }))
        .expect("shared automation")
        .id;
    let own_automation = automation_id(&db, "Automation alpha");
    let foreign_automation = automation_id(&db, "Automation bravosecret");
    let foreign_folder = fx.root.join("work-bravo").to_string_lossy().into_owned();
    let nested_folder = format!("{foreign_folder}/src");
    let bot_approval = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT approval_id FROM bot_approvals WHERE bot_id = 'bot-bravosecret'",
                [],
                |row| row.get::<_, String>(0),
            )?)
        })
        .expect("bot approval");
    let hash = sha256_lower_hex(b"bravosecret");
    let session = |extra: Value| {
        let mut body = json!({"provider": "claude", "title": "from the phone"});
        for (key, value) in extra.as_object().expect("session fields") {
            body[key] = value.clone();
        }
        body
    };
    let room = |members: Value| json!({"roomId": "room-phone", "name": "from the phone", "mode": "coordinator", "members": members, "autoRun": false});
    let automation = |target: Value| json!({"name": "from the phone", "trigger": {}, "action": {}, "target": target});
    let mut writes: Vec<(&str, String, Value, String, &str)> = Vec::new();
    for project in ["proj-bravosecret", "pub-bravosecret"] {
        let id = project.to_string();
        for (method, path, body) in [
            (
                "POST",
                "/api/automations",
                automation(json!({"projectId": project})),
            ),
            (
                "POST",
                "/api/automations/import",
                json!({"automations": [automation(json!({"projectId": project}))]}),
            ),
            (
                "POST",
                "/api/automations/events",
                json!({"event": "phone.event", "projectId": project}),
            ),
            (
                "POST",
                "/api/bots",
                json!({"botId": "bot-phone", "slug": "bot-phone", "displayName": "phone", "projectId": project}),
            ),
            (
                "PATCH",
                "/api/bots/bot-alpha",
                json!({"projectId": project}),
            ),
            (
                "POST",
                "/api/orchestration/home/project-request",
                json!({"content": "from the phone", "targetProjectId": project}),
            ),
            (
                "PATCH",
                "/api/settings",
                json!({"tokenSaver": {"projects": {project: {"level": "lite"}}}}),
            ),
        ] {
            writes.push((
                method,
                path.to_string(),
                body,
                id.clone(),
                "project_not_found",
            ));
        }
        for action in ["run", "enable", "pause"] {
            let path = format!("/api/automations/{own_automation}/{action}");
            let body = json!({"projectId": project});
            writes.push(("POST", path, body, id.clone(), "project_not_found"));
        }
    }
    for extra in [
        json!({"cwd": foreign_folder}),
        json!({"cwd": nested_folder, "projectId": "proj-alpha"}),
        json!({"worktreePath": nested_folder, "projectId": "proj-alpha"}),
    ] {
        let path = "/api/sessions".to_string();
        writes.push((
            "POST",
            path,
            session(extra),
            String::new(),
            "project_not_found",
        ));
    }
    writes.push((
        "POST",
        "/api/projects".to_string(),
        json!({"path": foreign_folder}),
        String::new(),
        "project_add_restricted",
    ));
    let automation_path = format!("/api/automations/{foreign_automation}");
    let not_found = "automation_not_found";
    for (method, suffix, body) in [
        ("PATCH", "", json!({"name": "from the phone"})),
        ("DELETE", "", json!({})),
        ("POST", "/run", json!({})),
        ("POST", "/enable", json!({})),
        ("POST", "/disable", json!({})),
        ("POST", "/pause", json!({})),
        ("POST", "/duplicate", json!({})),
    ] {
        let id = foreign_automation.clone();
        writes.push((
            method,
            format!("{automation_path}{suffix}"),
            body,
            id,
            not_found,
        ));
    }
    for (method, suffix, body) in [
        ("PATCH", "", json!({"name": "from the phone"})),
        ("DELETE", "", json!({})),
        ("POST", "/enable", json!({})),
        ("POST", "/pause", json!({})),
        ("POST", "/skip-next", json!({})),
    ] {
        let path = format!("/api/automations/{shared}{suffix}");
        writes.push((method, path, body, shared.clone(), not_found));
    }
    for (method, path, body, id, code) in [
        (
            "POST",
            "/api/automations/runs/autorun-bravosecret/cancel",
            json!({}),
            "autorun-bravosecret",
            "automation_run_not_found",
        ),
        (
            "POST",
            "/api/automations/triage/inbox-bravosecret/accept",
            json!({}),
            "inbox-bravosecret",
            "inbox_not_found",
        ),
        (
            "POST",
            "/api/automations/triage/inbox-bravosecret/decline",
            json!({}),
            "inbox-bravosecret",
            "inbox_not_found",
        ),
        (
            "POST",
            "/api/tool-approvals/approval-bravosecret/decision",
            json!({"decision": "deny", "actionHash": hash}),
            "approval-bravosecret",
            "tool_approval_not_found",
        ),
        (
            "POST",
            "/api/bots/workflows/workflow-bravosecret/cancel",
            json!({}),
            "workflow-bravosecret",
            "workflow_run_not_found",
        ),
        (
            "POST",
            "/api/bots/watches",
            json!({"action": "set_disabled", "watchId": "watch-bravosecret", "disabled": true}),
            "watch-bravosecret",
            "watch_not_found",
        ),
        (
            "POST",
            "/api/bots/rooms",
            room(json!(["bot-alpha", "bot-bravosecret"])),
            "bot-bravosecret",
            "room_member_not_found",
        ),
    ] {
        writes.push((method, path.to_string(), body, id.to_string(), code));
    }
    writes.push((
        "POST",
        format!("/api/bots/approvals/{bot_approval}/deny"),
        json!({}),
        bot_approval,
        "approval_not_found",
    ));

    let before = stored_work(&fx);
    let mut problems = Vec::new();
    for token in STANDARD_PHONES {
        for (method, path, body, id, code) in &writes {
            let context = format!("{token} {method} {path} {body}");
            let (status, reply, raw) = send_json(fx.port, token, method, path, Some(body)).await;
            let expected = match *code {
                "room_member_not_found" => StatusCode::BAD_REQUEST,
                "project_add_restricted" => StatusCode::FORBIDDEN,
                _ => StatusCode::NOT_FOUND,
            };
            if status != expected || reply["error"]["code"] != *code {
                problems.push(format!("{context}: {status} {raw:.300}"));
            }
            if !id.is_empty() && *id != shared {
                let missing_path = path.replace(id, "missing-2616");
                let missing_body: Value =
                    serde_json::from_str(&body.to_string().replace(id, "missing-2616"))
                        .expect("missing body");
                let (missing, reply, raw) =
                    send_json(fx.port, token, method, &missing_path, Some(&missing_body)).await;
                if missing != status || reply["error"]["code"] != *code {
                    problems.push(format!("missing id for {context}: {missing} {raw:.300}"));
                }
            }
            if stored_work(&fx) != before {
                problems.push(format!("{context} changed stored work"));
            }
        }
        for action in ["commit", "push"] {
            let path = format!("/api/sessions/{}/git/{action}", fx.bravo_session);
            let body = json!({"message": "from the phone"});
            let (status, reply, raw) = send_json(fx.port, token, "POST", &path, Some(&body)).await;
            if status != StatusCode::FORBIDDEN || reply["error"]["code"] != "project_forbidden" {
                problems.push(format!("{token} {path}: {status} {raw:.300}"));
            }
        }
        let request = |project: &str| json!({"projectId": project, "commitSha": "deadbeef"});
        let foreign = request("proj-bravosecret");
        let missing = request("missing-2616");
        let path = "/api/qa/requests";
        let foreign = send_json(fx.port, token, "POST", path, Some(&foreign)).await;
        let missing = send_json(fx.port, token, "POST", path, Some(&missing)).await;
        assert_eq!(foreign, missing, "{token}: a QA request hides existence");
        assert_eq!(foreign.0, StatusCode::FORBIDDEN, "{}", foreign.2);
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert_eq!(stored_work(&fx), before);

    for token in STANDARD_PHONES.into_iter().chain([UNRESTRICTED_PHONE]) {
        let body = json!({"projectId": "pub-alpha"});
        let path = "/api/bots/bot-alpha";
        let (status, reply, raw) = send_json(fx.port, token, "PATCH", path, Some(&body)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{token}: {raw}");
        assert_eq!(
            reply["error"]["code"], "project_not_found",
            "{token}: {raw}"
        );
        assert_eq!(stored_work(&fx), before, "{token}");
    }

    let free_folder = fx.root.join("free-folder");
    fs::create_dir_all(&free_folder).expect("mkdir free folder");
    for token in STANDARD_PHONES.into_iter().chain([UNRESTRICTED_PHONE]) {
        let allowed = [
            (
                "POST",
                "/api/sessions".to_string(),
                session(json!({"cwd": free_folder})),
            ),
            (
                "POST",
                "/api/automations".to_string(),
                automation(json!({"projectId": "pub-alpha"})),
            ),
            (
                "PATCH",
                format!("/api/automations/{own_automation}"),
                json!({"name": "Automation alpha"}),
            ),
            (
                "POST",
                format!("/api/automations/{own_automation}/disable"),
                json!({"projectId": "pub-alpha"}),
            ),
            (
                "POST",
                format!("/api/automations/{shared}/disable"),
                json!({"projectId": "pub-alpha"}),
            ),
            (
                "POST",
                "/api/bots/watches".to_string(),
                json!({"action": "set_disabled", "watchId": "watch-alpha", "disabled": true}),
            ),
            (
                "PATCH",
                "/api/bots/bot-alpha".to_string(),
                json!({"projectId": "proj-alpha"}),
            ),
        ];
        for (method, path, body) in allowed {
            let (status, _, raw) = send_json(fx.port, token, method, &path, Some(&body)).await;
            assert!(
                status.is_success(),
                "{token} {method} {path}: {status} {raw}"
            );
        }
    }
    let (status, _, raw) = send_json(
        fx.port,
        UNRESTRICTED_PHONE,
        "PATCH",
        &format!("/api/automations/{shared}"),
        Some(&json!({"name": "Everywhere renamed"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    let (status, _, raw) = send_json(
        fx.port,
        UNRESTRICTED_PHONE,
        "DELETE",
        &automation_path,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    fx.stop().await;
}

#[tokio::test]
async fn scoped_phone_shared_writes_reach_only_allowed_projects() {
    let fx = start_scope_fixture("shared-writes").await;
    seed_scoped_rows(&fx);
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let target = |name: &str| {
        db.list_automations()
            .expect("automations")
            .into_iter()
            .find(|automation| automation.name == name)
            .unwrap_or_else(|| panic!("no automation {name}"))
            .target
    };
    let order = |id: &str| {
        db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT sort_order FROM projects WHERE id = ?1",
                [id],
                |row| row.get::<_, Option<i64>>(0),
            )?)
        })
        .expect("sort order")
    };
    fx.owner(
        "PUT",
        "/api/projects/order",
        json!({"projectIds": ["proj-bravosecret", "proj-alpha", "proj-charlie"]}),
    )
    .await;
    let shared = db
        .create_automation(&json!({
            "name": "Everywhere",
            "enabled": true,
            "trigger": {"type": "event", "event": "phone.event"},
            "action": {"type": "start_session", "prompt": "shared work"},
            "target": {}
        }))
        .expect("shared automation")
        .id;
    db.create_automation(&json!({
        "name": "Only bravosecret",
        "enabled": true,
        "trigger": {"type": "event", "event": "phone.event"},
        "action": {"type": "start_session", "prompt": "bravosecret work"},
        "target": {"projectId": "proj-bravosecret"}
    }))
    .expect("foreign automation");
    let bravo_work = || {
        stored_work(&fx)
            .into_iter()
            .filter(|row| row.contains("bravosecret"))
            .collect::<Vec<_>>()
    };
    let before = bravo_work();

    let untimed = |mut reply: Value| {
        for project in reply["projects"].as_array_mut().into_iter().flatten() {
            project["updatedAt"] = Value::Null;
        }
        reply
    };

    for (index, token) in STANDARD_PHONES.into_iter().enumerate() {
        let ids = json!({"projectIds": ["proj-alpha", "proj-bravosecret"]});
        let (status, reply, raw) =
            send_json(fx.port, token, "PUT", "/api/projects/order", Some(&ids)).await;
        assert_eq!(status, StatusCode::OK, "{token}: {raw}");
        fx.assert_no_foreign_data(&format!("{token} order"), &raw);
        assert_eq!(order("proj-bravosecret"), Some(0), "{token}");
        assert_eq!(order("proj-alpha"), Some(0), "{token}");
        let hidden = untimed(reply);
        for other in ["pub-bravosecret", "proj-missing-2616"] {
            let ids = json!({"projectIds": ["proj-alpha", other]});
            let (status, reply, raw) =
                send_json(fx.port, token, "PUT", "/api/projects/order", Some(&ids)).await;
            assert_eq!(status, StatusCode::OK, "{token} {other}: {raw}");
            assert_eq!(untimed(reply), hidden, "{token} {other}: {raw}");
            assert_eq!(order("proj-bravosecret"), Some(0), "{token} {other}");
        }

        let path = "/api/automations/reload";
        let (status, _, raw) = send_json(fx.port, token, "POST", path, Some(&json!({}))).await;
        assert_eq!(status, StatusCode::OK, "{token}: {raw}");
        assert!(raw.contains(&shared), "{token}: {raw}");
        fx.assert_no_foreign_data(&format!("{token} reload"), &raw);
        for path in [
            "/api/automations?format=list".to_string(),
            format!("/api/automations/{shared}?format=list"),
        ] {
            let (status, _, raw) = fx.get(token, &path).await;
            assert_eq!(status, StatusCode::OK, "{token} {path}: {raw}");
            assert!(raw.contains("pub-alpha"), "{token} {path}: {raw}");
            fx.assert_no_foreign_data(&format!("{token} {path}"), &raw);
        }

        let name = format!("No project {index}");
        let body = json!({
            "name": name,
            "trigger": {"type": "cron", "expression": "17 11 * * *"},
            "action": {"type": "start_session", "prompt": "phone work"}
        });
        let path = "/api/automations";
        let (status, _, raw) = send_json(fx.port, token, "POST", path, Some(&body)).await;
        assert_eq!(status, StatusCode::CREATED, "{token}: {raw}");
        assert_eq!(target(&name)["projectId"], "proj-alpha", "{token}: {raw}");
        let copy = format!("/api/automations/{shared}/duplicate");
        let (status, _, raw) = send_json(fx.port, token, "POST", &copy, Some(&json!({}))).await;
        assert_eq!(status, StatusCode::CREATED, "{token}: {raw}");
        assert_eq!(target("Everywhere (copy)")["projectId"], "proj-alpha");
        db.delete_automation(&automation_id(&db, "Everywhere (copy)"))
            .expect("delete copy");
        let own = format!("/api/automations/{}", automation_id(&db, &name));
        let widen = json!({"target": {"type": "all_projects"}});
        let (status, _, raw) = send_json(fx.port, token, "PATCH", &own, Some(&widen)).await;
        assert_eq!(status, StatusCode::OK, "{token}: {raw}");
        assert_eq!(target(&name)["projectId"], "proj-alpha", "{token}: {raw}");

        db.with_conn(|conn| {
            Ok(conn.execute(
                "UPDATE automation_runs SET status = 'completed', admission_state = 'released' \
                 WHERE automation_id = ?1",
                [shared.as_str()],
            )?)
        })
        .expect("finish the earlier phone's runs");

        for (path, body) in [
            (
                "/api/automations/events".to_string(),
                json!({"event": "phone.event"}),
            ),
            (
                format!("/api/automations/{shared}/run"),
                json!({"conflict": {"resolution": "force", "reason": "phone"}}),
            ),
        ] {
            let context = format!("{token} {path}");
            let (status, reply, raw) = send_json(fx.port, token, "POST", &path, Some(&body)).await;
            assert_eq!(status, StatusCode::OK, "{context}: {raw}");
            fx.assert_no_foreign_data(&context, &raw);
            let run = reply["runs"].get(0).unwrap_or(&reply["run"]);
            assert_eq!(run["automationId"], shared.as_str(), "{context}: {raw}");
            assert_eq!(run["projectId"], "pub-alpha", "{context}: {raw}");
            let session = run["sessionId"]
                .as_str()
                .unwrap_or_else(|| panic!("{context} automation session id: {raw}"));
            let (status, snapshot, raw) = fx.get(token, "/api/snapshot").await;
            assert_eq!(status, StatusCode::OK, "{context}: {raw}");
            let listed = snapshot["sessions"]
                .as_array()
                .expect("sessions")
                .iter()
                .any(|row| row["id"] == session);
            assert!(listed, "{context} {session}: {raw}");
            fx.assert_no_foreign_data(&format!("{context} snapshot"), &raw);
        }

        let budgets = json!({"budgets": [
            {"id": "budget-alpha", "projectId": "proj-alpha", "period": "daily", "limitUsd": 7.0}
        ]});
        let path = "/api/usage/settings";
        let (status, _, raw) = send_json(fx.port, token, "PUT", path, Some(&budgets)).await;
        assert_eq!(status, StatusCode::OK, "{token}: {raw}");
        fx.assert_no_foreign_data(&format!("{token} usage settings"), &raw);
        let (_, saved, raw) = fx.get(TEST_TOKEN, path).await;
        let limits: BTreeMap<&str, f64> = saved["settings"]["budgets"]
            .as_array()
            .expect("budgets")
            .iter()
            .filter_map(|budget| Some((budget["id"].as_str()?, budget["limitUsd"].as_f64()?)))
            .collect();
        let expected = BTreeMap::from([("budget-alpha", 7.0), ("budget-bravosecret", 6.0)]);
        assert_eq!(limits, expected, "{token}: {raw}");

        let ask = |name: &str| json!({"content": "from the phone", "projectName": name});
        let path = "/api/orchestration/home/project-request";
        let (foreign, card, raw) = send_json(
            fx.port,
            token,
            "POST",
            path,
            Some(&ask("Bravo Secret Project")),
        )
        .await;
        let (missing, missing_card, _) =
            send_json(fx.port, token, "POST", path, Some(&ask("Missing 2616"))).await;
        assert_eq!(foreign, missing, "{token}: {raw}");
        assert_eq!(card["reason"], missing_card["reason"], "{token}: {raw}");
        assert_eq!(card["candidates"], missing_card["candidates"], "{raw}");
        fx.assert_no_foreign_data(&format!("{token} project by name"), &raw);
        assert_eq!(bravo_work(), before, "{token}");
    }

    let ids = json!({"projectIds": ["proj-charlie", "proj-alpha", "proj-bravosecret"]});
    let path = "/api/projects/order";
    let (status, _, raw) = send_json(fx.port, UNRESTRICTED_PHONE, "PUT", path, Some(&ids)).await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    assert_eq!(order("proj-bravosecret"), Some(2));
    let body = json!({"name": "Free phone", "trigger": {}, "action": {}});
    let path = "/api/automations";
    let (status, _, raw) = send_json(fx.port, UNRESTRICTED_PHONE, "POST", path, Some(&body)).await;
    assert_eq!(status, StatusCode::CREATED, "{raw}");
    assert!(target("Free phone")["projectId"].is_null(), "{raw}");
    let path = "/api/automations/events";
    let body = json!({"event": "phone.event", "projectId": "pub-bravosecret"});
    let (status, reply, raw) =
        send_json(fx.port, UNRESTRICTED_PHONE, "POST", path, Some(&body)).await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    assert_eq!(reply["count"], 2, "{raw}");
    fx.stop().await;
}

#[tokio::test]
async fn scoped_phone_cannot_tell_foreign_from_missing_work_when_starts_are_refused() {
    let fx = start_scope_fixture("held").await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let own_automation = automation_id(&db, "Automation alpha");
    let foreign_automation = automation_id(&db, "Automation bravosecret");
    let projects = ("proj-alpha", "proj-bravosecret", "project_not_found");
    let sessions = (
        fx.alpha_session.as_str(),
        fx.bravo_session.as_str(),
        "session_not_found",
    );
    let bots = ("bot-alpha", "bot-bravosecret", "bot_not_found");
    let rooms = ("room-alpha", "room-bravosecret", "room_not_found");
    let automations = (
        own_automation.as_str(),
        foreign_automation.as_str(),
        "automation_not_found",
    );
    let approve = "/api/projects/{id}/swarm/batches/batch-1/approve";
    let retry = "/api/projects/{id}/swarm/batches/batch-1/retry";
    let starts = [
        (approve, json!({}), projects),
        (retry, json!({}), projects),
        ("/api/projects/{id}/factory/tick", json!({}), projects),
        (
            "/api/sessions",
            json!({"provider": "claude", "projectId": "{id}"}),
            projects,
        ),
        ("/api/sessions/{id}/fork", json!({}), sessions),
        ("/api/sessions/{id}/compact", json!({}), sessions),
        (
            "/api/sessions/{id}/queue/message-1/send-now",
            json!({}),
            sessions,
        ),
        ("/api/bots/{id}/messages", json!({"content": "hi"}), bots),
        ("/api/bots/workflows", json!({"botId": "{id}"}), bots),
        (
            "/api/bots/rooms/{id}/messages",
            json!({"content": "hi"}),
            rooms,
        ),
        ("/api/automations/{id}/run", json!({}), automations),
    ];
    let port = fx.port;
    let send = |token: &'static str, path: &str, body: &Value, id: &str| {
        let path = path.replace("{id}", id);
        let body: Value =
            serde_json::from_str(&body.to_string().replace("{id}", id)).expect("body");
        async move { send_json(port, token, "POST", &path, Some(&body)).await }
    };
    let refused = |answer: &(StatusCode, Value, String)| {
        let code = answer.1["error"]["code"].as_str().unwrap_or_default();
        (answer.0, code.to_string())
    };
    let before = stored_work(&fx);
    let mut problems = Vec::new();
    for (mode, starts, expected) in [
        (
            HostMode::BootHold,
            &starts[..],
            (StatusCode::CONFLICT, "host_boot_hold"),
        ),
        (
            HostMode::Normal,
            &starts[..2],
            (StatusCode::BAD_REQUEST, "invalid_request"),
        ),
    ] {
        fx.state.host_state.mark_resumed(mode);
        let expected = (expected.0, expected.1.to_string());
        for &(path, ref body, (own, foreign, not_found)) in starts {
            for token in STANDARD_PHONES {
                let context = format!("{token} {mode:?} POST {path} {body}");
                let allowed = send(token, path, body, own).await;
                if refused(&allowed) != expected {
                    problems.push(format!("{context} {own}: {} {}", allowed.0, allowed.2));
                }
                let hidden = send(token, path, body, foreign).await;
                let missing = send(token, path, body, "missing-2616").await;
                let not_found = (StatusCode::NOT_FOUND, not_found.to_string());
                if refused(&hidden) != not_found
                    || refused(&missing) != not_found
                    || hidden.2.replace(foreign, "") != missing.2.replace("missing-2616", "")
                {
                    problems.push(format!(
                        "{context}: foreign {} {} missing {} {}",
                        hidden.0, hidden.2, missing.0, missing.2
                    ));
                }
            }
            for id in [own, foreign, "missing-2616"] {
                let phone = send(UNRESTRICTED_PHONE, path, body, id).await;
                let wanted = if mode == HostMode::Normal && id == "missing-2616" {
                    (StatusCode::NOT_FOUND, not_found.to_string())
                } else {
                    expected.clone()
                };
                if refused(&phone) != wanted {
                    problems.push(format!(
                        "unlimited phone {mode:?} POST {path} {id}: {} {}",
                        phone.0, phone.2
                    ));
                }
                if mode == HostMode::BootHold {
                    let owner = send(TEST_TOKEN, path, body, id).await;
                    assert_eq!(owner, phone, "{path} {id}");
                }
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert_eq!(stored_work(&fx), before);
    let path = "/api/bots/hill-climb-runs";
    let scoped = send_json(port, STANDARD_PHONES[0], "POST", path, Some(&json!({}))).await;
    let unlimited = send_json(port, UNRESTRICTED_PHONE, "POST", path, Some(&json!({}))).await;
    assert_eq!(scoped, unlimited, "a fixed path keeps its own errors");
    assert_eq!(scoped.0, StatusCode::FORBIDDEN, "{}", scoped.2);
    fx.stop().await;
}

fn seed_question(fx: &ScopeFixture, session: &str, request: &str) {
    let db = fx.state.db.as_ref().expect("db");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, session_id, request_id, created_at, updated_at) \
             VALUES (?1, 'question', 'open', 'high', 'needs_you', 'Pick one', ?2, ?1, ?3, ?3)",
            [request, session, SEED_NOW],
        )?;
        Ok(())
    })
    .expect("seed question");
}

#[tokio::test]
async fn scoped_phone_answers_questions_of_allowed_and_projectless_sessions_only() {
    let fx = start_scope_fixture("answers").await;
    let free = seed_unbound_rows(&fx).await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let port = fx.port;
    let respond = |token: &'static str, session: &str, request: &str| {
        let path = format!("/api/sessions/{session}/respond");
        let body = json!({
            "requestId": request,
            "response": {"kind": "answer", "answers": {"default": ["approve"]}}
        });
        async move { send_json(port, token, "POST", &path, Some(&body)).await }
    };
    let own = [&fx.alpha_session, &fx.alpha_public_session, &free];
    for (phone, token) in STANDARD_PHONES
        .into_iter()
        .chain([UNRESTRICTED_PHONE, TEST_TOKEN])
        .enumerate()
    {
        for (at, session) in own.into_iter().enumerate() {
            let request = format!("question-{phone}-{at}");
            seed_question(&fx, session, &request);
            let (status, reply, raw) = respond(token, session, &request).await;
            assert_eq!(status, StatusCode::OK, "{token} {at}: {raw}");
            assert_eq!(reply["settledInboxCount"], 1, "{token} {at}: {raw}");
            assert_eq!(inbox_row(&db, &request)["status"], "resolved", "{request}");
        }
    }

    seed_question(&fx, &fx.alpha_session, "question-own");
    seed_question(&fx, &fx.bravo_session, "question-other");
    let before = ["question-own", "question-other"].map(|id| inbox_row(&db, id));
    for token in STANDARD_PHONES {
        let (hidden, _, raw) = respond(token, &fx.bravo_session, "question-other").await;
        let (absent, _, missing) = respond(token, "missing-2616", "question-other").await;
        assert_eq!(hidden, StatusCode::NOT_FOUND, "{token}: {raw}");
        assert_eq!(hidden, absent, "{token}: {missing}");
        assert_eq!(
            raw.replace(&fx.bravo_session, ""),
            missing.replace("missing-2616", ""),
            "{token}"
        );
    }
    for token in ["cds_2616_alpha_ro", "cds_2616_pub_alpha_ro"] {
        let (status, _, raw) = respond(token, &fx.alpha_session, "question-own").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{token}: {raw}");
    }
    let after = ["question-own", "question-other"].map(|id| inbox_row(&db, id));
    assert_eq!(after, before);
    let (status, _, raw) = respond(UNRESTRICTED_PHONE, &fx.bravo_session, "question-other").await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    fx.stop().await;
}

#[tokio::test]
async fn scoped_phone_automation_lists_hide_foreign_projects_and_bots() {
    let fx = start_scope_fixture("automation-lists").await;
    seed_scoped_rows(&fx);
    fx.owner(
        "PATCH",
        "/api/settings",
        json!({"automations": {"enabled": true}}),
    )
    .await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let cron = |name: &str, target: Value| {
        db.create_automation(&json!({
            "name": name,
            "enabled": true,
            "trigger": {"type": "cron", "expression": "17 11 * * *"},
            "action": {"type": "start_session", "prompt": name},
            "target": target
        }))
        .expect("create cron")
        .id
    };
    let shared = cron("Shared nightly", json!({}));
    let bot_bound = cron("Bot nightly", json!({"botId": "bot-bravosecret"}));
    let own = automation_id(&db, "Cron alpha");
    let foreign = automation_id(&db, "Cron bravosecret");
    let scheduled = |rows: &Value| -> BTreeSet<String> {
        rows.as_array()
            .expect("scheduled rows")
            .iter()
            .filter_map(|row| row["automationId"].as_str().map(str::to_string))
            .collect()
    };
    let everything = BTreeSet::from([&shared, &bot_bound, &own, &foreign].map(Clone::clone));
    let visible = BTreeSet::from([&shared, &own].map(Clone::clone));
    let phones = restricted_phones().into_iter().map(|(token, _, _)| token);
    for token in phones.chain([UNRESTRICTED_PHONE, TEST_TOKEN]) {
        let restricted = token != UNRESTRICTED_PHONE && token != TEST_TOKEN;
        let expected = if restricted { &visible } else { &everything };
        let (_, snapshot, raw) = fx.get(token, "/api/snapshot").await;
        assert_eq!(
            &scheduled(&snapshot["scheduled"]),
            expected,
            "{token}: {raw}"
        );
        let (_, rows, raw) = fx.get(token, "/api/automations/upcoming?limit=100").await;
        assert_eq!(&scheduled(&rows), expected, "{token}: {raw}");

        for path in ["/api/automations", "/api/automations/export"] {
            for id in ["proj-alpha", "pub-alpha"] {
                let (status, body, raw) = fx.get(token, &format!("{path}?projectId={id}")).await;
                assert_eq!(status, StatusCode::OK, "{token} {path} {id}: {raw}");
                if path == "/api/automations" {
                    assert!(raw.contains(&own), "{token} {id}: {raw}");
                    assert!(raw.contains(&shared), "{token} {id}: {raw}");
                    assert!(!raw.contains(&foreign), "{token} {id}: {raw}");
                } else {
                    let (_, owner, _) = fx.get(TEST_TOKEN, &format!("{path}?projectId={id}")).await;
                    assert!(body["count"].as_u64() >= Some(2), "{token} {id}: {raw}");
                    assert_eq!(body, owner, "{token} {id}");
                }
            }
            let (_, _, missing) = fx
                .get(token, &format!("{path}?projectId=missing-2616"))
                .await;
            for id in ["proj-bravosecret", "pub-bravosecret"] {
                let (status, body, raw) = fx.get(token, &format!("{path}?projectId={id}")).await;
                assert_eq!(status, StatusCode::OK, "{token} {path} {id}: {raw}");
                assert_eq!(raw == missing, restricted, "{token} {path} {id}: {raw}");
                if restricted {
                    assert!(!raw.contains(&shared), "{token} {path} {id}: {raw}");
                    let count = body["count"].as_u64().unwrap_or_default();
                    assert_eq!(count, 0, "{token} {path} {id}: {raw}");
                }
            }
        }
    }
    fx.stop().await;
}

#[tokio::test]
async fn scoped_phone_budget_and_settings_writes_keep_what_the_phone_cannot_see() {
    let fx = start_scope_fixture("hidden-budgets").await;
    let path = "/api/usage/settings";
    let budget = |id: &str, project: &str, limit: f64| json!({"id": id, "projectId": project, "period": "daily", "limitUsd": limit});
    let own = budget("budget-alpha", "proj-alpha", 5.0);
    let hidden = budget("budget-bravosecret", "proj-bravosecret", 6.0);
    let both = json!({"budgets": [own, hidden]});
    let stored = || -> Value {
        let file = fs::read(fx.root.join("data/usage-settings.json")).expect("read budgets");
        serde_json::from_slice::<Value>(&file).expect("parse budgets")["budgets"].take()
    };
    for token in STANDARD_PHONES {
        for (body, own_budgets) in [
            (json!({}), vec![&own]),
            (json!({"budgets": null}), vec![&own]),
            (json!({"budgets": []}), vec![]),
        ] {
            fx.owner("PUT", path, both.clone()).await;
            let (status, reply, raw) = fx.send_json(token, "PUT", path, Some(&body)).await;
            assert_eq!(status, StatusCode::OK, "{token} {body}: {raw}");
            fx.assert_no_foreign_data(&format!("{token} {body}"), &raw);
            let shown = &reply["settings"]["budgets"];
            assert_eq!(shown, &json!(own_budgets), "{token} {body}: {raw}");
            let kept: Vec<&Value> = own_budgets.into_iter().chain([&hidden]).collect();
            assert_eq!(stored(), json!(kept), "{token} {body}");
        }
        let empty = json!({"usage": {"budgets": []}});
        for body in [json!({}), json!({"budgets": null})] {
            fx.owner("PUT", path, json!({"budgets": []})).await;
            fx.owner("PATCH", "/api/settings", json!({"usage": both}))
                .await;
            let (status, _, raw) = fx.send_json(token, "PUT", path, Some(&body)).await;
            assert_eq!(status, StatusCode::OK, "{token} {body}: {raw}");
            fx.assert_no_foreign_data(&format!("{token} {body}"), &raw);
            let (_, kept, _) = fx.get(TEST_TOKEN, path).await;
            let kept = &kept["settings"]["budgets"];
            assert_eq!(kept, &both["budgets"], "{token} {body}: saved by Android");
            fx.owner("PATCH", "/api/settings", empty.clone()).await;
        }

        fx.owner("PUT", path, both.clone()).await;
        let guesses = ["budget-bravosecret", "budget-unused"];
        let body = json!({"budgets": [
            budget("budget-alpha", "pub-alpha", 7.0),
            budget(guesses[0], "proj-alpha", 1.0),
            budget(guesses[1], "proj-alpha", 2.0),
        ]});
        let (status, reply, raw) = fx.send_json(token, "PUT", path, Some(&body)).await;
        assert_eq!(status, StatusCode::OK, "{token}: {raw}");
        assert_eq!(
            reply["settings"]["budgets"], body["budgets"],
            "{token}: a taken id must look like a free one"
        );
        fx.assert_no_foreign_data(
            &format!("{token} taken budget id"),
            &raw.replace(guesses[0], "budget-own"),
        );
        let kept = stored();
        let rows = kept.as_array().expect("stored budgets");
        let ids: BTreeSet<&str> = rows.iter().filter_map(|row| row["id"].as_str()).collect();
        assert_eq!((rows.len(), ids.len()), (4, 4), "{token}: {kept}");
        let mut other = rows[3].clone();
        other["id"] = hidden["id"].clone();
        assert_eq!(other, hidden, "{token}: {kept}");
        fx.owner("PUT", path, json!({"budgets": kept})).await;

        let alert = |id: &str, limit: f64| json!({"id": id, "projectId": null, "period": "daily", "limitUsd": limit, "warnAtPercent": 80, "enabled": true});
        let alert_id = "mobile-daily-alert";
        fx.owner("PUT", path, json!({"budgets": []})).await;
        for taken in [false, true] {
            let mut other = hidden.clone();
            if taken {
                other["id"] = json!(alert_id);
            }
            let start = json!({"usage": {"budgets": [own, other]}});
            fx.owner("PATCH", "/api/settings", start).await;
            for limit in [3.0, 4.0] {
                let (_, seen, raw) = fx.get(token, path).await;
                fx.assert_no_foreign_data(&format!("{token} daily alert"), &raw);
                let budgets = seen["settings"]["budgets"].as_array().expect("budgets");
                let mut budgets = budgets.clone();
                budgets.retain(|row| row["id"] != alert_id);
                budgets.push(alert(alert_id, limit));
                let change = json!({"usage": {"budgets": budgets}});
                let (status, _, raw) = fx
                    .send_json(token, "PATCH", "/api/settings", Some(&change))
                    .await;
                assert_eq!(status, StatusCode::OK, "{token} {limit}: {raw}");
                fx.assert_no_foreign_data(&format!("{token} daily alert"), &raw);
                let (_, kept, _) = fx.get(TEST_TOKEN, "/api/settings").await;
                let context = format!("{token} {limit} {taken}: {}", kept["usage"]);
                let rows = kept["usage"]["budgets"].as_array().expect("budgets");
                assert_eq!(rows.len(), 3, "{context}");
                assert_eq!(rows[0]["id"], own["id"], "{context}");
                assert_eq!(rows[1], alert(alert_id, limit), "{context}");
                assert_ne!(rows[2]["id"], alert_id, "{context}");
                let mut row = rows[2].clone();
                if taken {
                    row["id"] = hidden["id"].clone();
                }
                assert_eq!(row, hidden, "{context}");
            }
        }
        fx.owner("PATCH", "/api/settings", empty).await;
        fx.owner("PUT", path, both.clone()).await;

        let (_, before, _) = fx.get(TEST_TOKEN, "/api/settings").await;
        for (change, expected) in [
            (json!({"projects": null}), StatusCode::FORBIDDEN),
            (json!({"usage": null}), StatusCode::BAD_REQUEST),
            (json!({"usage": {"budgets": null}}), StatusCode::BAD_REQUEST),
            (json!({"providers": null}), StatusCode::FORBIDDEN),
            (
                json!({"providers": {"projects": null}}),
                StatusCode::BAD_REQUEST,
            ),
            (json!({"imageGeneration": null}), StatusCode::BAD_REQUEST),
            (
                json!({"imageGeneration": {"projects": null}}),
                StatusCode::BAD_REQUEST,
            ),
            (json!({"tokenSaver": null}), StatusCode::BAD_REQUEST),
            (
                json!({"tokenSaver": {"projects": null}}),
                StatusCode::BAD_REQUEST,
            ),
        ] {
            let (status, reply, raw) = fx
                .send_json(token, "PATCH", "/api/settings", Some(&change))
                .await;
            assert_eq!(status, expected, "{token} {change}: {raw}");
            if expected == StatusCode::FORBIDDEN {
                assert_eq!(reply["error"]["code"], "owner_required", "{raw}");
            }
            let (_, after, _) = fx.get(TEST_TOKEN, "/api/settings").await;
            assert_eq!(after, before, "{token} {change}");
        }
    }
    let body = json!({"budgets": [budget("budget-free", "proj-alpha", 3.0)]});
    let (status, _, raw) = fx
        .send_json(UNRESTRICTED_PHONE, "PUT", path, Some(&body))
        .await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    assert_eq!(
        stored(),
        body["budgets"],
        "an unlimited phone replaces the list"
    );
    fx.stop().await;
}

async fn open_event_stream(port: u16, token: &str, path: &str) -> hyper::body::Incoming {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let request = Request::builder()
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .body(Full::new(bytes::Bytes::new()))
        .expect("stream request");
    let response = sender.send_request(request).await.expect("open stream");
    assert_eq!(response.status(), StatusCode::OK, "{token} {path}");
    response.into_body()
}

async fn read_stream_until(body: &mut hyper::body::Incoming, needles: &[&str]) -> String {
    let mut seen = String::new();
    let read = async {
        while !needles.iter().all(|needle| seen.contains(needle)) {
            let frame = body.frame().await.expect("open stream").expect("frame");
            if let Ok(data) = frame.into_data() {
                seen.push_str(&String::from_utf8_lossy(&data));
            }
        }
    };
    let arrived = tokio::time::timeout(Duration::from_secs(20), read).await;
    assert!(arrived.is_ok(), "{needles:?} never arrived: {seen}");
    seen
}

#[tokio::test]
async fn scoped_phone_bot_stream_drops_events_that_name_another_project() {
    let fx = start_scope_fixture("bot-stream").await;
    seed_unbound_rows(&fx).await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bots SET parent_bot_id = 'bot-bravosecret' WHERE bot_id = 'bot-free'",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
             VALUES ('run-stream', 'bot-free', 'custom', 'run-stream', 'owner', 0, 1, 1, 'RUNNING', 1000, 1, 1)",
            [],
        )?;
        Ok(())
    })
    .expect("seed stream rows");
    let owners = [
        (json!({}), true),
        (json!({"sessionId": fx.alpha_session}), true),
        (json!({"projectId": "pub-alpha"}), true),
        (json!({"sessionId": fx.bravo_session}), false),
        (json!({"result": {"projectId": "proj-bravosecret"}}), false),
        (json!({"linkedProjectId": "pub-bravosecret"}), false),
    ];
    let note = |stage: &str, kind: &str, at: usize| format!("{stage}-{kind}<{at}>");
    let payload = |stage: &str, kind: &str, at: usize| {
        let mut payload = owners[at].0.clone();
        payload["botId"] = json!("bot-free");
        payload["note"] = json!(note(stage, kind, at));
        payload
    };
    let store = |stage: &str| {
        for at in 0..owners.len() {
            db.append_bot_run_event(
                "run-stream",
                "bot.run.progress",
                &payload(stage, "RUN", at),
                None,
            )
            .expect("append run event");
            db.append_event(None, "bot.chat.message", &payload(stage, "GLOBAL", at))
                .expect("append global event");
        }
    };
    let mut problems = Vec::new();
    let mut check = |token: &str, stage: &str, kinds: &[&str], seen: &str| {
        let restricted = token != UNRESTRICTED_PHONE && token != TEST_TOKEN;
        for kind in kinds {
            for (at, (owner, visible)) in owners.iter().enumerate() {
                if seen.contains(&note(stage, kind, at)) != (*visible || !restricted) {
                    problems.push(format!("{token} {stage} {kind} {owner}"));
                }
            }
        }
        if restricted == seen.contains("bravosecret") {
            problems.push(format!("{token} {stage}: foreign names {seen:.600}"));
        }
    };

    store("past");
    let path = "/api/ag-ui/bots/bot-free/stream";
    let phones: Vec<&str> = restricted_phones()
        .into_iter()
        .map(|(token, _, _)| token)
        .chain([UNRESTRICTED_PHONE, TEST_TOKEN])
        .collect();
    let mut streams = Vec::new();
    for token in phones {
        let (status, _, once) = fx.get(token, &format!("{path}?once=1")).await;
        assert_eq!(status, StatusCode::OK, "{token}: {once}");
        assert!(once.contains("\"botId\":\"bot-free\""), "{token}: {once}");
        check(token, "past", &["RUN", "GLOBAL"], &once);
        let mut body = open_event_stream(fx.port, token, path).await;
        read_stream_until(
            &mut body,
            &[&note("past", "RUN", 2), &note("past", "GLOBAL", 2)],
        )
        .await;
        streams.push((token, body));
    }

    let realtime = &fx.state.batch4_state;
    for at in 0..owners.len() {
        realtime.publish_ephemeral_event(
            "bot.chat.message",
            Some("bot-free".to_string()),
            None,
            payload("live", "PASSING", at),
        );
    }
    store("live");
    db.append_event(
        None,
        "bot.chat.message",
        &json!({"botId": "bot-free", "note": "GLOBAL<end>"}),
    )
    .expect("append end");
    af_desk_server::event_hub::sync_db_events_and_notify(&db, realtime).await;
    realtime.publish_ephemeral_event(
        "bot.chat.message",
        Some("bot-free".to_string()),
        None,
        json!({"botId": "bot-free", "note": "PASSING<end>"}),
    );
    for (token, body) in &mut streams {
        let ends = ["GLOBAL<end>", "PASSING<end>", "live-RUN<2>"];
        let mut seen = read_stream_until(body, &ends).await;
        if *token == UNRESTRICTED_PHONE || *token == TEST_TOKEN {
            let last = note("live", "RUN", owners.len() - 1);
            if !seen.contains(&last) {
                seen.push_str(&read_stream_until(body, &[&last]).await);
            }
        }
        check(token, "live", &["RUN", "GLOBAL", "PASSING"], &seen);
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    fx.stop().await;
}

#[tokio::test]
async fn scoped_phone_image_usage_counts_only_allowed_projects() {
    let fx = start_scope_fixture("image-usage").await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    db.with_conn(|conn| {
        for (id, project, session) in [
            ("image-alpha", Some("proj-alpha"), &fx.alpha_session),
            ("image-bravosecret", Some("proj-bravosecret"), &fx.bravo_session),
            ("image-loose", None, &fx.bravo_session),
        ] {
            conn.execute(
                "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, project_id, session_id, created_at) \
                 VALUES (?1, 'image', ?1, 'image/png', ?1, 1, ?2, ?3, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))",
                af_desk_db::rusqlite::params![id, project, session],
            )?;
        }
        Ok(())
    })
    .expect("seed images");
    fx.owner(
        "PATCH",
        "/api/settings",
        json!({"imageGeneration": {"projects": {
            "pub-alpha": {"dailyCap": 11},
            "proj-bravosecret": {"dailyCap": 22}
        }}}),
    )
    .await;
    let path = "/api/images/engines";
    for (token, scope, projects) in restricted_phones() {
        let context = format!("{scope} {projects:?}");
        for id in ["proj-alpha", "pub-alpha"] {
            let (status, body, raw) = fx.get(token, &format!("{path}?projectId={id}")).await;
            assert_eq!(status, StatusCode::OK, "{context} {id}: {raw}");
            assert_eq!(body["dailyCap"], 11, "{context} {id}: {raw}");
            assert_eq!(body["usage"]["total"], 1, "{context} {id}: {raw}");
            assert_eq!(
                body["usage"]["byProject"],
                json!({"proj-alpha": 1}),
                "{context} {id}: {raw}"
            );
        }
        let (_, _, missing) = fx
            .get(token, &format!("{path}?projectId=missing-2616"))
            .await;
        for id in ["proj-bravosecret", "pub-bravosecret"] {
            let (_, _, raw) = fx.get(token, &format!("{path}?projectId={id}")).await;
            assert_eq!(raw, missing, "{context} {id}");
        }
    }
    let foreign = format!("{path}?projectId=proj-bravosecret");
    let (_, phone, raw) = fx.get(UNRESTRICTED_PHONE, &foreign).await;
    let (_, owner, _) = fx.get(TEST_TOKEN, &foreign).await;
    assert_eq!(phone, owner);
    assert_eq!(phone["dailyCap"], 22, "{raw}");
    assert_eq!(phone["usage"]["total"], 3, "{raw}");
    fx.stop().await;
}

#[tokio::test]
async fn scoped_phone_device_list_hides_which_projects_other_phones_use() {
    let fx = start_scope_fixture("devices").await;
    let neighbour = format!("dev-{}", NEIGHBOUR_PHONE.0);
    let projects_of = |body: &Value, id: &str| -> Option<Value> {
        let devices = body["devices"].as_array().expect("devices");
        let device = devices.iter().find(|device| device["id"] == id);
        device.expect("listed device").get("projectIds").cloned()
    };
    for (token, scope, projects) in restricted_phones() {
        let context = format!("{scope} {projects:?}");
        let (status, body, raw) = fx.get(token, "/api/mobile/devices").await;
        assert_eq!(status, StatusCode::OK, "{context}: {raw}");
        fx.assert_no_foreign_data(&context, &raw);
        assert_eq!(projects_of(&body, &neighbour), None, "{context}: {raw}");
        assert_eq!(
            projects_of(&body, &format!("dev-{token}")),
            Some(json!(projects)),
            "{context}: {raw}"
        );
    }
    for token in [UNRESTRICTED_PHONE, TEST_TOKEN] {
        let (_, body, raw) = fx.get(token, "/api/mobile/devices").await;
        assert_eq!(
            projects_of(&body, &neighbour),
            Some(json!(["proj-bravosecret"])),
            "{token}: {raw}"
        );
    }
    fx.stop().await;
}

#[tokio::test]
async fn scoped_phone_bot_dashboards_open_and_change_only_for_allowed_bots() {
    let fx = start_scope_fixture("bot-dashboards").await;
    seed_unbound_rows(&fx).await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bots SET slug = 'slug-bravosecret' WHERE bot_id = 'bot-bravosecret'",
            [],
        )?;
        Ok(())
    })
    .expect("name the foreign bot");
    let dashboard = |bot: &str, tail: &str| format!("/api/bots/{bot}/dashboard{tail}");
    let decide = |title: &str| json!({"decisionItems": [{"title": title}]});
    let titles = |reply: &Value| -> Vec<String> {
        let items = reply["decisionItems"].as_array().expect("decision items");
        items
            .iter()
            .map(|item| item["title"].as_str().expect("title").to_string())
            .collect()
    };
    for bot in ["bot-alpha", "bot-free", "bot-bravosecret"] {
        let title = format!("{bot} by the owner");
        fx.owner("POST", &dashboard(bot, "/decisions"), decide(&title))
            .await;
    }
    let stored = || -> String {
        db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT json_array(goal, milestones_json, layout_preview_json, confirmed_layout_json, confirmed_version, \
                 metrics_json, decision_items_json, deleted_at, revoked_at, updated_at) \
                 FROM bot_dashboards WHERE bot_id = 'bot-bravosecret'",
                [],
                |row| row.get(0),
            )?)
        })
        .expect("stored dashboard")
    };
    let before = stored();
    assert!(before.contains("bot-bravosecret by the owner"), "{before}");

    let reads = [("GET", "", None), ("GET", "/diagnostics", None)];
    let writes = [
        ("POST", "/decisions", Some(decide("from the phone"))),
        (
            "POST",
            "/starter-draft",
            Some(json!({"prompt": "from the phone"})),
        ),
        (
            "POST",
            "/preview",
            Some(json!({"goal": "from the phone", "milestones": [{"title": "one"}]})),
        ),
        (
            "POST",
            "/metrics",
            Some(json!({"metrics": [{"metricId": "one", "label": "one", "value": 1}]})),
        ),
        (
            "POST",
            "/confirm",
            Some(json!({"confirm": true, "previewSha256": "0", "requestId": "one"})),
        ),
        ("POST", "/delete", Some(json!({}))),
        ("POST", "/restore", Some(json!({}))),
        ("POST", "/revoke", Some(json!({}))),
        ("DELETE", "", None),
    ];
    for (token, phone_scope, _) in restricted_phones() {
        let writable = phone_scope == "mobile:standard";
        let requests = reads.iter().chain(writes.iter().filter(|_| writable));
        for (method, tail, body) in requests {
            let missing = dashboard("bot-missing", tail);
            let (_, _, missing) = send_json(fx.port, token, method, &missing, body.as_ref()).await;
            for bot in ["bot-bravosecret", "slug-bravosecret"] {
                let path = dashboard(bot, tail);
                let context = format!("{token} {method} {path}");
                let (status, reply, raw) =
                    send_json(fx.port, token, method, &path, body.as_ref()).await;
                assert_eq!(status, StatusCode::NOT_FOUND, "{context}: {raw}");
                assert_eq!(reply["error"]["code"], "bot_not_found", "{context}: {raw}");
                assert_eq!(raw, missing.replace("bot-missing", bot), "{context}");
                assert_eq!(stored(), before, "{context}");
            }
        }
    }

    let changes = STANDARD_PHONES
        .into_iter()
        .flat_map(|token| [(token, "bot-alpha"), (token, "bot-free")])
        .chain([
            (UNRESTRICTED_PHONE, "bot-alpha"),
            (UNRESTRICTED_PHONE, "bot-free"),
            (UNRESTRICTED_PHONE, "bot-bravosecret"),
        ]);
    for (at, (token, bot)) in changes.enumerate() {
        let path = dashboard(bot, "");
        let (_, owner, _) = fx.get(TEST_TOKEN, &path).await;
        let (status, seen, raw) = fx.get(token, &path).await;
        assert_eq!(status, StatusCode::OK, "{token} {path}: {raw}");
        assert!(!titles(&seen).is_empty(), "{token} {path}: {raw}");
        assert_eq!(titles(&seen), titles(&owner), "{token} {path}: {raw}");
        let title = format!("change number {at}");
        let decisions = dashboard(bot, "/decisions");
        let (status, _, raw) =
            send_json(fx.port, token, "POST", &decisions, Some(&decide(&title))).await;
        assert_eq!(status, StatusCode::OK, "{token} {decisions}: {raw}");
        let (_, after, raw) = fx.get(TEST_TOKEN, &path).await;
        assert_eq!(titles(&after), [title], "{token} {decisions}: {raw}");
    }
    assert_ne!(stored(), before, "an unlimited phone changes every bot");
    fx.stop().await;
}

#[tokio::test]
async fn an_ambiguous_project_registration_stops_only_limited_phones_from_saving_settings() {
    let (port, root, data_dir, state, server) = start_test_server("settings-ambiguous").await;
    let db = state.db.as_ref().expect("db");
    let alpha_dir = root.join("work-alpha");
    let bravo_dir = root.join("work-bravo");
    for (id, dir) in [("proj-alpha", &alpha_dir), ("proj-bravosecret", &bravo_dir)] {
        fs::create_dir_all(dir).expect("mkdir project");
        db.create_project(&json!({"id": id, "name": id, "path": dir.to_string_lossy()}))
            .expect("create project");
    }
    let applied = af_desk_db::ProjectionWriter::for_data_dir(&data_dir)
        .apply_snapshot_value(&json!({
            "schema": "af-board/1",
            "projects": [
                {"id": "proj-alpha", "path": bravo_dir.to_string_lossy(), "board": {"runs": []}}
            ]
        }))
        .expect("apply af projection");
    assert!(applied.is_complete());
    let stored = || -> Value {
        let file = fs::read(data_dir.join("settings.json")).expect("read settings");
        serde_json::from_slice::<Value>(&file).expect("parse settings")["tokenSaver"]["default"]
            .take()
    };
    let change = |level: &str| json!({"tokenSaver": {"default": level}});

    for (token, level) in [(TEST_TOKEN, "full"), (UNRESTRICTED_PHONE, "ultra")] {
        let body = change(level);
        let (status, _, raw) = send_json(port, token, "PATCH", "/api/settings", Some(&body)).await;
        assert_eq!(status, StatusCode::OK, "{token}: {raw}");
        assert_eq!(stored(), level, "{token}: {raw}");
    }
    for token in STANDARD_PHONES {
        let body = change("off");
        let (status, reply, raw) =
            send_json(port, token, "PATCH", "/api/settings", Some(&body)).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{token}: {raw}");
        assert_eq!(reply["error"]["code"], "internal_error", "{token}: {raw}");
        assert_eq!(stored(), "ultra", "{token}: {raw}");
    }
    server.abort();
    let _ = fs::remove_dir_all(&root);
}

type PhoneSocket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

async fn deletion_socket(port: u16, token: &str, replay: bool) -> PhoneSocket {
    let mut ws = connect_ws(&format!("ws://127.0.0.1:{port}/ws"), Some(token)).await;
    let hello = ws.next().await.expect("hello").expect("hello ok");
    let parsed: Value = serde_json::from_str(hello.to_text().expect("txt")).expect("json");
    assert_eq!(parsed["type"], "hello");
    if replay {
        ws.send(Message::Text(
            json!({ "type": "subscribe", "fromSeq": 0 })
                .to_string()
                .into(),
        ))
        .await
        .expect("send replay subscribe");
    }
    ws
}

fn assert_deletions(label: &str, text: &str, told: &[&str], hidden: &[&str]) {
    assert_eq!(
        text.matches("\"session.deleted\"").count(),
        told.len(),
        "{label}: {text}"
    );
    for id in told {
        assert!(text.contains(id), "{label} missing {id}: {text}");
    }
    for id in hidden {
        assert!(!text.contains(id), "{label} leaked {id}: {text}");
    }
}

#[tokio::test]
async fn scoped_phone_hears_of_deletions_only_in_allowed_or_no_project_live_and_on_replay() {
    let (port, root, _data_dir, state, srv_task) = start_test_server("ws-delete").await;
    let db = state.db.as_ref().expect("db");
    let new_session = |label: &str, project: Option<&str>| {
        let dir = root.join(format!("work-{label}"));
        fs::create_dir_all(&dir).expect("mkdir work");
        let mut body = json!({ "provider": "claude", "cwd": dir.to_string_lossy() });
        if let Some(id) = project {
            db.create_project(&json!({ "id": id, "name": label, "path": dir.to_string_lossy() }))
                .expect("create project");
            body["projectId"] = json!(id);
        }
        db.create_session(&body, af_desk_db::UsageInitiatorKind::Unknown)
            .expect("create session")
            .0
            .id
    };
    let allowed = new_session("alpha", Some("proj-alpha"));
    let foreign = new_session("bravo", Some("proj-bravosecret"));
    let loose = new_session("loose", None);

    let mut open = [
        ("owner", deletion_socket(port, TEST_TOKEN, false).await),
        (
            "unrestricted",
            deletion_socket(port, "cds_2616_unrestricted", false).await,
        ),
    ];
    let mut scoped = deletion_socket(port, "cds_2616_alpha_std", false).await;

    for id in [&allowed, &foreign, &loose] {
        let (status, body, _) = send_json(
            port,
            TEST_TOKEN,
            "DELETE",
            &format!("/api/sessions/{id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    let everything = [allowed.as_str(), foreign.as_str(), loose.as_str()];
    let kept = [allowed.as_str(), loose.as_str()];
    let window = Duration::from_millis(800);
    let mut replay_unrestricted = deletion_socket(port, "cds_2616_unrestricted", true).await;
    let mut replay_scoped = deletion_socket(port, "cds_2616_alpha_std", true).await;
    let [(_, ws_owner), (_, ws_unrestricted)] = &mut open;
    let (owner_live, unrestricted_live, scoped_live, unrestricted_replay, scoped_replay) = tokio::join!(
        collect_ws_texts(ws_owner, window),
        collect_ws_texts(ws_unrestricted, window),
        collect_ws_texts(&mut scoped, window),
        collect_ws_texts(&mut replay_unrestricted, window),
        collect_ws_texts(&mut replay_scoped, window),
    );
    assert_deletions("owner", &owner_live.join("\n"), &everything, &[]);
    assert_deletions(
        "unrestricted",
        &unrestricted_live.join("\n"),
        &everything,
        &[],
    );
    assert_deletions(
        "scoped live",
        &scoped_live.join("\n"),
        &kept,
        &[foreign.as_str()],
    );
    assert_deletions(
        "cds_2616_unrestricted",
        &unrestricted_replay.join("\n"),
        &everything,
        &[],
    );
    assert_deletions(
        "cds_2616_alpha_std",
        &scoped_replay.join("\n"),
        &kept,
        &everything[1..2],
    );

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn scoped_phone_drops_a_deletion_event_that_records_no_project() {
    let (port, root, _data_dir, state, srv_task) = start_test_server("ws-delete-keyless").await;
    let db = state.db.as_ref().expect("db");
    let mut owner = deletion_socket(port, TEST_TOKEN, false).await;
    let mut scoped = deletion_socket(port, "cds_2616_alpha_std", false).await;

    db.append_event(
        None,
        "session.deleted",
        &json!({ "sessionId": "no-project-key" }),
    )
    .expect("keyless event");
    db.append_event(
        None,
        "session.deleted",
        &json!({ "sessionId": "odd-project-key", "projectId": 7 }),
    )
    .expect("odd event");
    state.batch4_state.notify_db_changed();

    let window = Duration::from_millis(800);
    let hidden = ["no-project-key", "odd-project-key"];
    let (told, text) = tokio::join!(
        collect_ws_texts(&mut owner, window),
        collect_ws_texts(&mut scoped, window),
    );
    assert_deletions("owner", &told.join("\n"), &hidden, &[]);
    assert_deletions("scoped", &text.join("\n"), &[], &hidden);

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn scoped_phone_deletes_no_conversation_outside_its_projects() {
    let fx = start_scope_fixture("delete-conversation").await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let plain = |project: &str, title: &str| {
        db.create_session(
            &json!({
                "provider": "claude",
                "projectId": project,
                "cwd": fx.root.to_string_lossy(),
                "title": title
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session")
        .0
        .id
    };
    let foreign = plain("proj-bravosecret", "Bravo Secret Deletable");
    let own = plain("proj-alpha", "Alpha Deletable");
    let kept = |id: &str| {
        db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COALESCE(title, ''), \
                 (SELECT COUNT(*) FROM history_purge WHERE owner_id = ?1) \
                 FROM sessions WHERE id = ?1",
                [id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
            )?)
        })
        .expect("session row")
    };

    let path = format!("/api/sessions/{foreign}");
    for (token, scope, projects) in restricted_phones() {
        let context = format!("{scope} {projects:?}");
        let (status, body, raw) = send_json(fx.port, token, "DELETE", &path, None).await;
        let (missing_status, missing, _) =
            send_json(fx.port, token, "DELETE", "/api/sessions/missing-2977", None).await;
        let expected = if scope == "mobile:standard" {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::FORBIDDEN
        };
        assert_eq!(status, expected, "{context}: {raw}");
        assert_eq!(status, missing_status, "{context}: {raw}");
        assert_eq!(body["error"]["code"], missing["error"]["code"], "{context}");
        assert!(!raw.contains("Bravo Secret"), "{context}: {raw}");
    }
    assert_eq!(kept(&foreign), ("Bravo Secret Deletable".to_string(), 0));

    let (status, _, raw) = send_json(
        fx.port,
        "cds_2616_alpha_std",
        "DELETE",
        &format!("/api/sessions/{own}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    assert_eq!(kept(&own), (String::new(), 1));
    fx.stop().await;
}

#[tokio::test]
async fn scoped_mobile_qa_requests_list_filters_project_and_af_run() {
    let (port, root, _data_dir, state, srv_task) = start_test_server("qa-requests-filter").await;
    let db = state.db.as_ref().expect("db");
    for (id, name, dir) in [
        ("proj-alpha", "Alpha QA", "work-alpha"),
        ("proj-bravosecret", "Bravo QA", "work-bravo"),
    ] {
        let path = root.join(dir);
        fs::create_dir_all(&path).expect("mkdir project");
        db.create_project(&json!({ "id": id, "name": name, "path": path.to_string_lossy() }))
            .expect("create project");
    }

    for (request_id, project_id, af_run, commit_sha) in [
        ("req-a1", "proj-alpha", "run_a1", "aaaa1111"),
        ("req-a2", "proj-alpha", "run_a2", "aaaa2222"),
        ("req-b1", "proj-bravosecret", "run_b1", "bbbb1111"),
    ] {
        db.create_qa_request(&json!({
            "requestId": request_id,
            "projectId": project_id,
            "commitSha": commit_sha,
            "afRun": af_run,
            "cardKey": format!("card-{request_id}")
        }))
        .expect("create qa request");
    }

    let request_ids = |body: &Value| -> BTreeSet<String> {
        body["requests"]
            .as_array()
            .expect("requests array")
            .iter()
            .map(|item| item["requestId"].as_str().expect("requestId").to_string())
            .collect()
    };

    let (status, all_body, all_raw) =
        send_json(port, "cds_2616_alpha_std", "GET", "/api/qa/requests", None).await;
    assert_eq!(status, StatusCode::OK, "{all_raw}");
    assert_eq!(
        request_ids(&all_body),
        BTreeSet::from(["req-a1".to_string(), "req-a2".to_string()]),
        "{all_raw}"
    );
    assert!(!all_raw.contains("req-b1"), "{all_raw}");
    assert!(!all_raw.contains("proj-bravosecret"), "{all_raw}");

    let (status, filtered_body, filtered_raw) = send_json(
        port,
        "cds_2616_alpha_std",
        "GET",
        "/api/qa/requests?projectId=proj-alpha&afRun=run_a1",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{filtered_raw}");
    assert_eq!(
        request_ids(&filtered_body),
        BTreeSet::from(["req-a1".to_string()]),
        "{filtered_raw}"
    );
    assert_eq!(filtered_body["requests"][0]["projectId"], "proj-alpha");
    assert_eq!(filtered_body["requests"][0]["afRun"], "run_a1");

    let (status, foreign_body, foreign_raw) = send_json(
        port,
        "cds_2616_alpha_std",
        "GET",
        "/api/qa/requests?projectId=proj-bravosecret",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{foreign_raw}");
    assert_eq!(request_ids(&foreign_body), BTreeSet::new(), "{foreign_raw}");
    assert!(!foreign_raw.contains("req-b1"), "{foreign_raw}");
    assert!(!foreign_raw.contains("proj-bravosecret"), "{foreign_raw}");

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn archived_and_deleted_session_events_carry_public_project_id() {
    let (port, root, data_dir, state, srv_task) =
        start_test_server("ws-archive-delete-public-id").await;
    let db = state.db.as_ref().expect("db");
    let alpha_dir = root.join("work-alpha");
    fs::create_dir_all(&alpha_dir).expect("mkdir alpha");
    db.create_project(&json!({
        "id": "proj-alpha",
        "name": "Alpha",
        "path": alpha_dir.to_string_lossy()
    }))
    .expect("create alpha");
    let applied = af_desk_db::ProjectionWriter::for_data_dir(&data_dir)
        .apply_snapshot_value(&json!({
            "schema": "af-board/1",
            "projects": [
                {
                    "id": "pub-alpha",
                    "path": alpha_dir.to_string_lossy(),
                    "board": { "runs": [] }
                }
            ]
        }))
        .expect("apply af projection");
    assert!(applied.is_complete());

    let (session, _) = db
        .create_session(
            &json!({
                "provider": "claude",
                "projectId": "proj-alpha",
                "cwd": alpha_dir.to_string_lossy()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    assert_eq!(session.project_id.as_deref(), Some("proj-alpha"));
    assert_eq!(session.scope["projectId"], "proj-alpha");
    let sid = session.id;

    let mut ws = deletion_socket(port, TEST_TOKEN, false).await;

    let (status, body, raw) = send_json(
        port,
        TEST_TOKEN,
        "POST",
        &format!("/api/sessions/{sid}/archive"),
        Some(&json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "archive {body}: {raw}");

    let (status, body, raw) = send_json(
        port,
        TEST_TOKEN,
        "DELETE",
        &format!("/api/sessions/{sid}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "delete {body}: {raw}");

    let mut archived_payload = None;
    let mut deleted_payload = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while archived_payload.is_none() || deleted_payload.is_none() {
        let remain = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remain.is_zero() {
            break;
        }
        let msg = match tokio::time::timeout(remain, ws.next()).await {
            Ok(Some(Ok(msg))) => msg,
            Ok(Some(Err(_))) | Ok(None) | Err(_) => break,
        };
        let Ok(txt) = msg.to_text() else {
            continue;
        };
        let Ok(frame) = serde_json::from_str::<Value>(txt) else {
            continue;
        };
        if frame["type"] != "events" {
            continue;
        }
        for ev in frame["events"].as_array().into_iter().flatten() {
            if ev["payload"]["sessionId"].as_str() != Some(sid.as_str()) {
                continue;
            }
            match ev["type"].as_str() {
                Some("session.archived") => archived_payload = Some(ev["payload"].clone()),
                Some("session.deleted") => deleted_payload = Some(ev["payload"].clone()),
                _ => {}
            }
        }
    }

    let archived = archived_payload.expect("session.archived event");
    assert_eq!(archived["projectId"], "pub-alpha", "{archived}");
    assert_eq!(archived["session"]["projectId"], "pub-alpha", "{archived}");
    assert_eq!(
        archived["session"]["scope"]["projectId"], "pub-alpha",
        "{archived}"
    );

    let deleted = deleted_payload.expect("session.deleted event");
    assert_eq!(deleted["projectId"], "pub-alpha", "{deleted}");

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

async fn setup_ambiguous_ws_server(
    label: &str,
) -> (
    u16,
    PathBuf,
    Arc<ServerState>,
    tokio::task::JoinHandle<()>,
    af_desk_db::SessionRecord,
) {
    let (port, root, data_dir, state, srv_task) = start_test_server(label).await;
    let db = state.db.as_ref().expect("db");
    let alpha_dir = root.join("work-alpha");
    let bravo_dir = root.join("work-bravo");
    for (id, dir) in [("proj-alpha", &alpha_dir), ("proj-bravosecret", &bravo_dir)] {
        fs::create_dir_all(dir).expect("mkdir project");
        db.create_project(&json!({"id": id, "name": id, "path": dir.to_string_lossy()}))
            .expect("create project");
    }
    let applied = af_desk_db::ProjectionWriter::for_data_dir(&data_dir)
        .apply_snapshot_value(&json!({
            "schema": "af-board/1",
            "projects": [
                {"id": "proj-alpha", "path": bravo_dir.to_string_lossy(), "board": {"runs": []}}
            ]
        }))
        .expect("apply ambiguous projection");
    assert!(applied.is_complete());
    let (session, _) = db
        .create_session(
            &json!({
                "provider": "claude",
                "projectId": "proj-alpha",
                "cwd": alpha_dir.to_string_lossy()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    (port, root, state, srv_task, session)
}

async fn expect_resync_then_close(ws: &mut PhoneSocket, sid: &str, label: &str) {
    let mut saw_resync = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let remain = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(
            !remain.is_zero(),
            "{label}: timed out waiting for resync and close (saw_resync={saw_resync})"
        );
        match tokio::time::timeout(remain, ws.next()).await {
            Ok(Some(Ok(Message::Text(txt)))) => {
                let frame: Value = serde_json::from_str(&txt).expect("json frame");
                assert!(
                    !frame["events"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|ev| ev["payload"]["sessionId"].as_str() == Some(sid)),
                    "{label}: unexpected session event: {txt}"
                );
                if frame["type"] == "resync" {
                    saw_resync = true;
                }
            }
            Ok(Some(Ok(Message::Close(_)))) | Ok(None) | Ok(Some(Err(_))) => break,
            Ok(Some(Ok(_))) => continue,
            Err(_) => {
                panic!("{label}: timed out waiting for resync and close (saw_resync={saw_resync})")
            }
        }
    }
    assert!(saw_resync, "{label}: socket closed without resync frame");
}

#[tokio::test]
async fn owner_receives_item_updated_under_ambiguous_registration_and_resyncs_on_session_updated() {
    let (port, root, state, srv_task, session) =
        setup_ambiguous_ws_server("ws-ambiguous-owner").await;
    let db = state.db.as_ref().expect("db");
    let sid = session.id.clone();
    let mut ws = deletion_socket(port, TEST_TOKEN, false).await;

    db.append_event(
        Some(&sid),
        "agent.item.updated",
        &json!({
            "sessionId": sid,
            "threadId": "thread-1",
            "item": { "id": "item-1", "kind": "message", "status": "in_progress" }
        }),
    )
    .expect("append agent.item.updated");
    af_desk_server::event_hub::sync_db_events_and_notify(db, &state.batch4_state).await;

    let mut saw_item_updated = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !saw_item_updated {
        let remain = deadline.saturating_duration_since(tokio::time::Instant::now());
        let msg = tokio::time::timeout(remain, ws.next())
            .await
            .expect("owner item.updated timeout")
            .expect("owner item.updated stream open")
            .expect("owner item.updated ok");
        let txt = msg.to_text().expect("text frame");
        let frame: Value = serde_json::from_str(txt).expect("json frame");
        assert_ne!(
            frame["type"], "resync",
            "owner must not resync on agent.item.updated: {txt}"
        );
        if frame["type"] == "events"
            && frame["events"].as_array().is_some_and(|events| {
                events.iter().any(|ev| {
                    ev["type"] == "agent.item.updated"
                        && ev["payload"]["sessionId"].as_str() == Some(sid.as_str())
                })
            })
        {
            saw_item_updated = true;
        }
    }
    assert!(saw_item_updated);

    let session_json = serde_json::to_value(&session).expect("serialize session");
    db.append_event(
        Some(&sid),
        "session.updated",
        &json!({ "sessionId": sid, "projectId": "proj-alpha", "session": session_json }),
    )
    .expect("append session.updated");
    af_desk_server::event_hub::sync_db_events_and_notify(db, &state.batch4_state).await;

    expect_resync_then_close(&mut ws, &sid, "owner session.updated").await;

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

async fn events_through(ws: &mut PhoneSocket, last: &str) -> Vec<Value> {
    let mut seen = Vec::new();
    loop {
        let message = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .unwrap_or_else(|_| panic!("no {last} in {seen:?}"))
            .expect("open socket")
            .expect("ws message");
        let frame: Value =
            serde_json::from_str(message.to_text().expect("text frame")).expect("json frame");
        assert_ne!(frame["type"], "resync", "before {last}: {frame}");
        seen.extend(frame["events"].as_array().into_iter().flatten().cloned());
        if seen.iter().any(|event| event["type"] == last) {
            return seen;
        }
    }
}

#[tokio::test]
async fn unrestricted_phone_gets_public_ids_and_no_owner_only_events() {
    let (port, root, data_dir, state, srv_task) = start_test_server("ws-unrestricted").await;
    let db = state.db.as_ref().expect("db");
    let alpha_dir = root.join("work-alpha");
    fs::create_dir_all(&alpha_dir).expect("mkdir alpha");
    db.create_project(
        &json!({ "id": "proj-alpha", "name": "Alpha", "path": alpha_dir.to_string_lossy() }),
    )
    .expect("create alpha");
    let applied = af_desk_db::ProjectionWriter::for_data_dir(&data_dir)
        .apply_snapshot_value(&json!({
            "schema": "af-board/1",
            "projects": [
                { "id": "pub-alpha", "path": alpha_dir.to_string_lossy(), "board": { "runs": [] } }
            ]
        }))
        .expect("apply projection");
    assert!(applied.is_complete());
    let (session, _) = db
        .create_session(
            &json!({
                "provider": "claude",
                "projectId": "proj-alpha",
                "cwd": alpha_dir.to_string_lossy()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    let owner_only = "network.devices.updated";
    let mut phone = deletion_socket(port, UNRESTRICTED_PHONE, false).await;
    let mut owner = deletion_socket(port, TEST_TOKEN, false).await;

    db.append_event(None, owner_only, &json!({}))
        .expect("append owner event");
    db.append_event(
        Some(&session.id),
        "session.updated",
        &json!({ "sessionId": session.id, "projectId": "proj-alpha", "session": session }),
    )
    .expect("append session.updated");
    af_desk_server::event_hub::sync_db_events_and_notify(db, &state.batch4_state).await;

    let (phone_events, owner_events) = tokio::join!(
        events_through(&mut phone, "session.updated"),
        events_through(&mut owner, "session.updated"),
    );
    for (label, events, sees_owner_only) in [
        ("phone", &phone_events, false),
        ("owner", &owner_events, true),
    ] {
        assert_eq!(
            events.iter().any(|event| event["type"] == owner_only),
            sees_owner_only,
            "{label}: {events:?}"
        );
        let updated = events
            .iter()
            .rfind(|event| event["type"] == "session.updated")
            .expect("session.updated");
        for field in ["/projectId", "/session/projectId"] {
            assert_eq!(
                updated["payload"].pointer(field),
                Some(&json!("pub-alpha")),
                "{label} {field}: {updated}"
            );
        }
    }

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn unrestricted_phone_keeps_unmapped_events_under_ambiguous_registration() {
    let (port, root, state, srv_task, session) =
        setup_ambiguous_ws_server("ws-ambiguous-unrestricted").await;
    let db = state.db.as_ref().expect("db");
    let sid = session.id.clone();
    let mut ws = deletion_socket(port, UNRESTRICTED_PHONE, false).await;

    db.append_event(
        Some(&sid),
        "agent.item.updated",
        &json!({
            "sessionId": sid,
            "threadId": "thread-1",
            "item": { "id": "item-1", "kind": "message", "status": "in_progress" }
        }),
    )
    .expect("append agent.item.updated");
    af_desk_server::event_hub::sync_db_events_and_notify(db, &state.batch4_state).await;
    events_through(&mut ws, "agent.item.updated").await;

    state.batch4_state.publish_ephemeral_event(
        "agent.turn.progress",
        None,
        Some(sid.clone()),
        json!({ "sessionId": sid, "turnId": "turn-1", "label": "working" }),
    );
    events_through(&mut ws, "agent.turn.progress").await;

    db.append_event(
        Some(&sid),
        "session.updated",
        &json!({ "sessionId": sid, "projectId": "proj-alpha", "session": session }),
    )
    .expect("append session.updated");
    af_desk_server::event_hub::sync_db_events_and_notify(db, &state.batch4_state).await;
    expect_resync_then_close(&mut ws, &sid, "unrestricted phone session.updated").await;

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn limited_phone_receives_no_events_and_disconnects_under_ambiguous_registration() {
    let (port, root, state, srv_task, session) =
        setup_ambiguous_ws_server("ws-ambiguous-phone").await;
    let db = state.db.as_ref().expect("db");
    let sid = session.id.clone();
    let mut ws = deletion_socket(port, STANDARD_PHONES[0], false).await;

    db.append_event(
        Some(&sid),
        "agent.item.updated",
        &json!({
            "sessionId": sid,
            "threadId": "thread-1",
            "item": { "id": "item-1", "kind": "message", "status": "in_progress" }
        }),
    )
    .expect("append agent.item.updated");
    af_desk_server::event_hub::sync_db_events_and_notify(db, &state.batch4_state).await;

    expect_resync_then_close(&mut ws, &sid, "limited phone agent.item.updated").await;

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn host_status_and_resources_ws_respect_auth_and_mobile_project_scope() {
    use af_protocol::host_mode::{
        HostLocalServer, HostPressureKind, HostResourcesSnapshot, HostServerSource,
    };

    let fx = start_scope_fixture("host-resources").await;
    let snapshot = HostResourcesSnapshot {
        host_name: Some("DeskHost".to_string()),
        cpu_cores: 12,
        load_avg_1m: Some(22.6),
        cpu_busy_ratio: Some(0.94),
        overloaded: true,
        pressure_kind: Some(HostPressureKind::Cpu),
        memory_total_bytes: Some(34_359_738_368),
        memory_used_bytes: Some(19_541_101_445),
        disk_total_bytes: Some(994_662_584_320),
        disk_free_bytes: Some(212_400_000_000),
        disk_low: false,
        waiting_tasks_count: 2,
        sampled_at: "2026-12-26T14:52:00+09:00".to_string(),
    };
    let servers = vec![
        HostLocalServer {
            port: 5173,
            host: "localhost".to_string(),
            url: "http://localhost:5173".to_string(),
            label: "Alpha Web".to_string(),
            source: HostServerSource::Project,
            project_id: Some("proj-alpha".to_string()),
        },
        HostLocalServer {
            port: 5174,
            host: "localhost".to_string(),
            url: "http://localhost:5174".to_string(),
            label: "Bravo Secret Web".to_string(),
            source: HostServerSource::Project,
            project_id: Some("proj-bravosecret".to_string()),
        },
        HostLocalServer {
            port: 4226,
            host: "localhost".to_string(),
            url: "http://localhost:4226".to_string(),
            label: "sccache".to_string(),
            source: HostServerSource::Agent,
            project_id: None,
        },
        HostLocalServer {
            port: 5432,
            host: "localhost".to_string(),
            url: "http://localhost:5432".to_string(),
            label: "PostgreSQL".to_string(),
            source: HostServerSource::Host,
            project_id: None,
        },
    ];
    fx.state
        .host_resources
        .set_test_snapshot_override(Some(snapshot));
    fx.state
        .host_resources
        .set_test_servers_override(Some(servers));

    let (unauth_status, unauth_bytes) = fx
        .http_pool
        .send_raw(None, "GET", "/api/host/status", None)
        .await;
    let unauth_raw = String::from_utf8_lossy(&unauth_bytes).into_owned();
    let unauth_body: Value = serde_json::from_slice(&unauth_bytes).unwrap_or(Value::Null);
    assert_eq!(unauth_status, StatusCode::UNAUTHORIZED, "{unauth_raw}");
    assert!(unauth_body.get("hostResources").is_none(), "{unauth_raw}");
    assert!(unauth_body.get("servers").is_none(), "{unauth_raw}");

    let (owner_status, owner_body, owner_raw) = fx.get(TEST_TOKEN, "/api/host/status").await;
    assert_eq!(owner_status, StatusCode::OK, "{owner_raw}");
    assert_eq!(owner_body["hostResources"]["pressureKind"], "cpu");
    assert_eq!(owner_body["hostResources"]["waitingTasksCount"], 2);
    let owner_servers = owner_body["servers"].as_array().expect("owner servers");
    assert_eq!(owner_servers.len(), 4, "{owner_raw}");

    let (mobile_status, mobile_body, mobile_raw) =
        fx.get("cds_2616_alpha_std", "/api/host/status").await;
    assert_eq!(mobile_status, StatusCode::OK, "{mobile_raw}");
    assert_eq!(mobile_body["hostResources"]["pressureKind"], "cpu");
    let mobile_servers = mobile_body["servers"].as_array().expect("mobile servers");
    assert_eq!(mobile_servers.len(), 1, "{mobile_raw}");
    assert_eq!(mobile_servers[0]["source"], "project");
    assert_eq!(mobile_servers[0]["projectId"], "proj-alpha");
    assert!(!mobile_raw.contains("sccache"), "{mobile_raw}");
    assert!(!mobile_raw.contains("PostgreSQL"), "{mobile_raw}");
    assert!(!mobile_raw.contains("proj-bravosecret"), "{mobile_raw}");

    let mut owner_ws = deletion_socket(fx.port, TEST_TOKEN, false).await;
    let mut mobile_ws = deletion_socket(fx.port, "cds_2616_alpha_std", false).await;

    let emitted = fx
        .state
        .host_resources
        .publish_if_changed(fx.state.db.as_ref(), &fx.state.batch4_state)
        .await;
    assert!(emitted, "first publish must emit host.resources.changed");
    let emitted_again = fx
        .state
        .host_resources
        .publish_if_changed(fx.state.db.as_ref(), &fx.state.batch4_state)
        .await;
    assert!(!emitted_again, "identical snapshot must not spam WS");

    async fn recv_host_event(ws: &mut PhoneSocket) -> Option<Value> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            let remain = deadline.saturating_duration_since(tokio::time::Instant::now());
            let Ok(Some(Ok(msg))) = tokio::time::timeout(remain, ws.next()).await else {
                break;
            };
            let Ok(txt) = msg.to_text() else {
                continue;
            };
            let Ok(frame) = serde_json::from_str::<Value>(txt) else {
                continue;
            };
            if frame["type"] != "events" {
                continue;
            }
            for ev in frame["events"].as_array().into_iter().flatten() {
                if ev["type"].as_str() == Some("host.resources.changed") {
                    return Some(ev["payload"].clone());
                }
            }
        }
        None
    }

    let (owner_ev, mobile_ev) = tokio::join!(
        recv_host_event(&mut owner_ws),
        recv_host_event(&mut mobile_ws),
    );
    let owner_payload = owner_ev.expect("owner host.resources.changed event");
    assert_eq!(
        owner_payload["servers"]
            .as_array()
            .expect("owner ws servers")
            .len(),
        4,
        "{owner_payload}"
    );
    let mobile_payload = mobile_ev.expect("mobile host.resources.changed event");
    let mobile_ws_servers = mobile_payload["servers"]
        .as_array()
        .expect("mobile ws servers");
    assert_eq!(mobile_ws_servers.len(), 1, "{mobile_payload}");
    assert_eq!(mobile_ws_servers[0]["source"], "project");
    assert_eq!(mobile_ws_servers[0]["projectId"], "proj-alpha");
    let mobile_ev_raw = mobile_payload.to_string();
    assert!(!mobile_ev_raw.contains("sccache"), "{mobile_ev_raw}");
    assert!(!mobile_ev_raw.contains("PostgreSQL"), "{mobile_ev_raw}");
    assert!(
        !mobile_ev_raw.contains("proj-bravosecret"),
        "{mobile_ev_raw}"
    );

    fx.stop().await;
}

#[tokio::test]
async fn etag_unchanged_reads_answer_304_only_for_the_body_that_caller_would_get() {
    let root = temp_dir("etag");
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    let server = af_desk_server::server::spawn_server_with_isolated_discovery(
        test_config("etag", 0, root.join("lock"), data_dir.clone()),
        root.join("home"),
        root.join("bin"),
        true,
    )
    .await
    .expect("fixture server");
    let port = server.port();
    let state = server.state();
    write_phones(&data_dir, port);
    state.batch2_state.load_mobile_sessions(&data_dir);
    let db = state.db.as_ref().expect("db");
    let create_session = |project: &str| {
        let dir = root.join(project);
        fs::create_dir_all(&dir).expect("mkdir project");
        db.create_project(&json!({"id": project, "name": project, "path": dir.to_string_lossy()}))
            .expect("create project");
        let (session, _) = db
            .create_session(
                &json!({"provider": "claude", "projectId": project, "cwd": dir.to_string_lossy()}),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        db.append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": "ETAG_FIRST_BODY" }),
            af_desk_db::write_sessions::TurnOrigin::Host,
        )
        .expect("message");
        session.id
    };
    let alpha_id = create_session("proj-alpha");
    let bravo_id = create_session("proj-bravosecret");
    let alpha = format!("/api/sessions/{alpha_id}");
    let bravo = format!("/api/sessions/{bravo_id}");
    let list_path = "/api/sessions".to_string();
    let ids_path = format!("/api/sessions?ids={alpha_id},{bravo_id},missing-3140");
    let phone = "cds_2616_alpha_std";
    let get = async |token: &str, path: &str, tags: &[&str]| {
        send_with_tags(port, Some(token), "GET", path, None, tags).await
    };
    let tag_of = |headers: &HeaderMap| headers["etag"].to_str().expect("etag").to_string();
    let without_clock = |bytes: &[u8]| {
        let mut body: Value = serde_json::from_slice(bytes).expect("json");
        let obj = body.as_object_mut().expect("object");
        obj.remove("generatedAt");
        if let Some(version) = obj.get_mut("afInboxVersion").and_then(Value::as_object_mut) {
            version.remove("revision");
        }
        body
    };

    let mut tags = Vec::new();
    for (path, weak) in [
        (list_path.as_str(), false),
        (ids_path.as_str(), false),
        (alpha.as_str(), false),
        ("/api/snapshot", true),
    ] {
        let (status, full, body) = get(phone, path, &[]).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        let tag = tag_of(&full);
        assert_eq!(tag.starts_with("W/\""), weak, "{path}: {tag}");
        assert_eq!(full["cache-control"], "no-cache", "{path}");
        let vary = full["vary"].to_str().expect("vary").to_ascii_lowercase();
        assert!(
            vary.contains("authorization") && vary.contains("cookie"),
            "{path}: {vary}"
        );
        assert!(
            full.contains_key("content-security-policy") && full.contains_key("referrer-policy"),
            "{path}"
        );

        let flipped = if let Some(inner) = tag.strip_prefix("W/") {
            inner.to_string()
        } else {
            format!("W/{tag}")
        };
        let (status, unchanged, empty) = get(phone, path, &["\"other\"", flipped.as_str()]).await;
        assert_eq!(
            (status, empty.len()),
            (StatusCode::NOT_MODIFIED, 0),
            "{path}"
        );
        assert_eq!(tag_of(&unchanged), tag, "{path}");
        assert!(!unchanged.contains_key("content-type"), "{path}");
        assert!(!unchanged.contains_key("content-length"), "{path}");
        for name in [
            "content-security-policy",
            "referrer-policy",
            "cache-control",
            "vary",
        ] {
            assert_eq!(unchanged.get(name), full.get(name), "{path} {name}");
        }

        let (status, wildcard, empty) = get(phone, path, &["*"]).await;
        assert_eq!(
            (status, empty.len()),
            (StatusCode::NOT_MODIFIED, 0),
            "{path} wildcard"
        );
        assert_eq!(tag_of(&wildcard), tag, "{path} wildcard");

        let (status, _, _) = get(phone, path, &["not-a-tag"]).await;
        assert_eq!(status, StatusCode::OK, "{path} invalid if-none-match");

        let (status, _, again) = get(phone, path, &[]).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        if path == "/api/snapshot" {
            let first: Value = serde_json::from_slice(&body).expect("first snapshot json");
            let second: Value = serde_json::from_slice(&again).expect("second snapshot json");
            assert!(first["generatedAt"].is_string(), "{path}");
            assert!(second["generatedAt"].is_string(), "{path}");
            let first_rev = first["afInboxVersion"]["revision"]
                .as_u64()
                .expect("first afInboxVersion revision");
            let second_rev = second["afInboxVersion"]["revision"]
                .as_u64()
                .expect("second afInboxVersion revision");
            assert!(second_rev > first_rev, "{first_rev} -> {second_rev}");
            assert_eq!(without_clock(&again), without_clock(&body), "{path}");
        } else {
            assert_eq!(again, body, "{path}");
        }
        tags.push((path, tag));
    }

    for path in [list_path.as_str(), ids_path.as_str(), "/api/snapshot"] {
        let (status, owner_headers, _) = get(TEST_TOKEN, path, &[]).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        let owner_tag = tag_of(&owner_headers);
        let (status, phone_headers, phone_body) = get(phone, path, &[owner_tag.as_str()]).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{path} owner tag must not match phone"
        );
        assert_ne!(tag_of(&phone_headers), owner_tag, "{path}");
        let raw = String::from_utf8_lossy(&phone_body);
        assert!(!raw.contains("proj-bravosecret"), "{path}: {raw}");
        assert!(!raw.contains(&bravo_id), "{path}: {raw}");
    }

    let (status, _, raw) = send_json(
        port,
        TEST_TOKEN,
        "PATCH",
        &bravo,
        Some(&json!({"title": "ForeignRename"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    for (path, tag) in &tags[..2] {
        let (status, unchanged, empty) = get(phone, *path, &[tag.as_str()]).await;
        assert_eq!(
            (status, empty.len()),
            (StatusCode::NOT_MODIFIED, 0),
            "{path} foreign rename must not alter scoped etag"
        );
        assert_eq!(tag_of(&unchanged), *tag, "{path}");
    }

    let (status, _, raw) = send_json(
        port,
        TEST_TOKEN,
        "PATCH",
        &alpha,
        Some(&json!({"title": "Renamed"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    for (path, tag) in &mut tags {
        let (status, changed, changed_body) = get(phone, *path, &[tag.as_str()]).await;
        assert_eq!(status, StatusCode::OK, "{path} after rename");
        let next = tag_of(&changed);
        assert_ne!(next, *tag, "{path} after rename");
        assert!(
            String::from_utf8_lossy(&changed_body).contains("Renamed"),
            "{path}"
        );
        *tag = next;
    }

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE items SET data = replace(data, 'ETAG_FIRST_BODY', 'ETAG_GROWN_BODY')",
            [],
        )?;
        Ok(())
    })
    .expect("grow message");
    let (status, grown, body) = get(phone, &alpha, &[tags[2].1.as_str()]).await;
    assert_eq!(status, StatusCode::OK, "after the message grew");
    assert_ne!(tag_of(&grown), tags[2].1);
    assert!(String::from_utf8_lossy(&body).contains("ETAG_GROWN_BODY"));

    fs::write(
        data_dir.join("settings.json"),
        json!({ "providers": { "disabled": ["codex"] } }).to_string(),
    )
    .expect("write settings");
    let (status, desc_changed, desc_body) =
        get(phone, "/api/snapshot", &[tags[3].1.as_str()]).await;
    assert_eq!(status, StatusCode::OK, "snapshot descriptor change");
    assert_ne!(tag_of(&desc_changed), tags[3].1);
    let snap: Value = serde_json::from_slice(&desc_body).expect("snapshot json");
    assert!(snap["providers"].is_array(), "{snap}");

    let (status, owned, _) = get(TEST_TOKEN, &bravo, &[]).await;
    assert_eq!(status, StatusCode::OK);
    let foreign_tag = tag_of(&owned);
    let (refused, headers, refusal) = get(phone, &bravo, &[]).await;
    assert!(
        !refused.is_success() && !headers.contains_key("etag"),
        "{refused}"
    );
    for guess in [foreign_tag.as_str(), "*"] {
        let (status, headers, body) = get(phone, &bravo, &[guess]).await;
        assert_eq!((status, &body), (refused, &refusal), "{guess}");
        assert!(!headers.contains_key("etag"), "{guess}");
    }
    let (status, headers, _) = get(TEST_TOKEN, "/api/sessions/missing", &["*"]).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!headers.contains_key("etag"));
    let (status, headers, _) = get(TEST_TOKEN, "/api/sessions?ids=", &["*"]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(!headers.contains_key("etag"));

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn d23_s2a2_session_todos_mobile_scope_and_realtime_ws_e2e() {
    let fx = start_scope_fixture("d23-s2a2-todos").await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let pm_alpha = fx.alpha_session.as_str();
    let alpha_owned = db
        .create_session(
            &json!({
                "provider": "claude",
                "role": "worker",
                "projectId": "proj-alpha",
                "cwd": fx.root.join("work-alpha").to_string_lossy(),
                "title": "Alpha Worker Session"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create alpha worker session")
        .0
        .id;
    let bravo_owned = db
        .create_session(
            &json!({
                "provider": "claude",
                "role": "worker",
                "projectId": "proj-bravosecret",
                "cwd": fx.root.join("work-bravo").to_string_lossy(),
                "title": "Bravo Worker Session"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create bravo worker session")
        .0
        .id;
    let alpha = alpha_owned.as_str();
    let bravo = bravo_owned.as_str();

    let (st_pm_err, pm_err, raw_pm_err) = send_json(
        fx.port,
        TEST_TOKEN,
        "PUT",
        &format!("/api/sessions/{pm_alpha}/todos"),
        Some(&json!({
            "envelope": {
                "sessionId": pm_alpha,
                "rootThreadId": "thr-pm-alpha",
                "turnId": "turn-pm-1",
                "attemptId": "att-pm-1",
                "generation": 1,
                "planId": "plan-pm-1",
                "source": "native_tool",
                "operationId": "op-pm-denied",
                "baseRevision": 0,
                "semantics": "clear",
                "entries": [],
                "remove": [],
                "completeInput": true,
                "confirmed": true,
                "correlationId": "corr-pm-1"
            }
        })),
    )
    .await;
    assert_eq!(st_pm_err, StatusCode::FORBIDDEN, "{raw_pm_err}");
    assert_eq!(pm_err["error"]["code"], "todo_write_disabled");

    let (st_tkt, tkt_body, _) = send_json(
        fx.port,
        "cds_2616_alpha_ro",
        "POST",
        "/api/auth/ws-ticket",
        Some(&json!({})),
    )
    .await;
    assert_eq!(st_tkt, StatusCode::OK, "ws-ticket: {tkt_body}");
    let ro_ticket = tkt_body["ticket"].as_str().expect("ticket");

    let mut ws_owner =
        connect_ws(&format!("ws://127.0.0.1:{}/ws", fx.port), Some(TEST_TOKEN)).await;
    let mut ws_alpha_std = connect_ws(
        &format!("ws://127.0.0.1:{}/ws", fx.port),
        Some("cds_2616_alpha_std"),
    )
    .await;
    let mut ws_alpha_ro = connect_ws(
        &format!("ws://127.0.0.1:{}/ws?ticket={ro_ticket}", fx.port),
        None,
    )
    .await;
    for ws in [&mut ws_owner, &mut ws_alpha_std, &mut ws_alpha_ro] {
        let hello = ws.next().await.expect("hello").expect("hello ok");
        let parsed: Value = serde_json::from_str(hello.to_text().expect("txt")).expect("json");
        assert_eq!(parsed["type"], "hello");
    }

    let alpha_body = json!({
        "envelope": {
            "sessionId": alpha,
            "rootThreadId": "thr-alpha",
            "turnId": "turn-alpha-1",
            "attemptId": "att-alpha-1",
            "generation": 1,
            "planId": "plan-alpha-1",
            "source": "native_tool",
            "operationId": "op-alpha-1",
            "baseRevision": 0,
            "semantics": "replace_complete",
            "entries": [{
                "entryId": "a1",
                "position": 0,
                "entryRevision": 1,
                "text": "Alpha scoped step",
                "status": "in_progress",
                "source": "native_tool"
            }],
            "remove": [],
            "completeInput": true,
            "confirmed": true,
            "correlationId": "corr-alpha-1"
        }
    });

    let (st_ro_put, ro_put, raw_ro_put) = send_json(
        fx.port,
        "cds_2616_alpha_ro",
        "PUT",
        &format!("/api/sessions/{alpha}/todos"),
        Some(&alpha_body),
    )
    .await;
    assert_eq!(st_ro_put, StatusCode::FORBIDDEN, "{raw_ro_put}");
    assert_eq!(ro_put["error"]["code"], "forbidden");

    for bad_path in [
        format!("/api/sessions/{alpha}/todos/"),
        format!("/api/sessions/{alpha}/todos/history/"),
        format!("/api/sessions/{alpha}/todos/extra"),
        format!("/api/sessions/{alpha}/%74odos"),
        format!("/api/sessions/{alpha}/todos/%68istory"),
        "/api/sessions/%2e%2e/todos".to_string(),
        format!("/api/sessions/{alpha}/%2e%2e/todos"),
        "/api/sessions/a%2fb/todos".to_string(),
        "/api/sessions/a%252fb/todos".to_string(),
        "/api/sessions/a%2eb/todos".to_string(),
        format!("/api/sessions/{alpha}/./todos"),
        format!("/api/sessions/other/../{alpha}/todos"),
        "/api/sessions/sess-1%3ffoo/todos".to_string(),
    ] {
        let (st_bad, bad_body, raw_bad) =
            send_json(fx.port, "cds_2616_alpha_ro", "GET", &bad_path, None).await;
        assert_eq!(st_bad, StatusCode::FORBIDDEN, "{bad_path}: {raw_bad}");
        assert_eq!(bad_body["error"]["code"], "forbidden", "{bad_path}");
    }
    for bad_owner_path in [
        format!("/api/sessions/{alpha}/%74odos"),
        format!("/api/sessions/{alpha}/todos/%68istory"),
        format!("/api/sessions/{alpha}/%2e%2e/todos"),
        format!("/api/sessions/{alpha}/./todos"),
        format!("/api/sessions/other/../{alpha}/todos"),
        "/api/sessions/a%2eb/todos".to_string(),
    ] {
        let (st_owner_enc, owner_enc, raw_owner_enc) =
            send_json(fx.port, TEST_TOKEN, "GET", &bad_owner_path, None).await;
        assert_eq!(
            st_owner_enc,
            StatusCode::FORBIDDEN,
            "{bad_owner_path}: {raw_owner_enc}"
        );
        assert_eq!(owner_enc["error"]["code"], "forbidden", "{bad_owner_path}");
    }
    let (st_wi_create, wi_create, raw_wi_create) = send_json(
        fx.port,
        TEST_TOKEN,
        "POST",
        &format!("/api/sessions/{alpha}/work-items"),
        Some(&json!({
            "id": "todos",
            "originTurnSeq": 1,
            "title": "Work item named todos",
            "verbatimConstraint": "must not be blocked by session todos auth guard",
            "expectedRevision": 0
        })),
    )
    .await;
    assert_eq!(st_wi_create, StatusCode::CREATED, "{raw_wi_create}");
    let wi_rev = wi_create["workItem"]["revision"].as_u64().unwrap_or(1);
    let (st_wi_patch, _, raw_wi_patch) = send_json(
        fx.port,
        TEST_TOKEN,
        "PATCH",
        &format!("/api/sessions/{alpha}/work-items/todos"),
        Some(&json!({
            "title": "Updated work item named todos",
            "expectedRevision": wi_rev
        })),
    )
    .await;
    assert_eq!(st_wi_patch, StatusCode::OK, "{raw_wi_patch}");
    for (label, token) in [("owner", TEST_TOKEN), ("mobile_ro", "cds_2616_alpha_ro")] {
        let (st_wi_hist, wi_hist, raw_wi_hist) = send_json(
            fx.port,
            token,
            "GET",
            &format!("/api/sessions/{alpha}/work-items/todos/history"),
            None,
        )
        .await;
        assert_eq!(st_wi_hist, StatusCode::OK, "{label}: {raw_wi_hist}");
        assert_eq!(wi_hist["workItemId"], "todos", "{label}: {raw_wi_hist}");
    }
    let (st_ro_patch, ro_patch, raw_ro_patch) = send_json(
        fx.port,
        "cds_2616_alpha_ro",
        "PATCH",
        &format!("/api/sessions/{alpha}/todos"),
        Some(&alpha_body),
    )
    .await;
    assert_eq!(st_ro_patch, StatusCode::FORBIDDEN, "{raw_ro_patch}");
    assert_eq!(ro_patch["error"]["code"], "forbidden");

    let (st_std_bravo_get, std_bravo_get, raw_bg) = send_json(
        fx.port,
        "cds_2616_alpha_std",
        "GET",
        &format!("/api/sessions/{bravo}/todos"),
        None,
    )
    .await;
    assert_eq!(st_std_bravo_get, StatusCode::NOT_FOUND, "{raw_bg}");
    assert_eq!(std_bravo_get["error"]["code"], "session_not_found");

    let (st_std_bravo_hist, std_bravo_hist, raw_bh) = send_json(
        fx.port,
        "cds_2616_alpha_std",
        "GET",
        &format!("/api/sessions/{bravo}/todos/history"),
        None,
    )
    .await;
    assert_eq!(st_std_bravo_hist, StatusCode::NOT_FOUND, "{raw_bh}");
    assert_eq!(std_bravo_hist["error"]["code"], "session_not_found");

    let (st_std_bravo_put, std_bravo_put, raw_bp) = send_json(
        fx.port,
        "cds_2616_alpha_std",
        "PUT",
        &format!("/api/sessions/{bravo}/todos"),
        Some(&json!({
            "envelope": {
                "sessionId": bravo,
                "rootThreadId": "thr-bravo",
                "turnId": "turn-bravo-1",
                "attemptId": "att-bravo-1",
                "generation": 1,
                "planId": "plan-bravo-1",
                "source": "native_tool",
                "operationId": "op-bravo-blocked",
                "baseRevision": 0,
                "semantics": "clear",
                "entries": [],
                "remove": [],
                "completeInput": true,
                "confirmed": true,
                "correlationId": "corr-bravo-blocked"
            }
        })),
    )
    .await;
    assert_eq!(st_std_bravo_put, StatusCode::NOT_FOUND, "{raw_bp}");
    assert_eq!(std_bravo_put["error"]["code"], "session_not_found");

    let (st_ro_bravo_get, ro_bravo_get, raw_rbg) = send_json(
        fx.port,
        "cds_2616_alpha_ro",
        "GET",
        &format!("/api/sessions/{bravo}/todos"),
        None,
    )
    .await;
    assert_eq!(st_ro_bravo_get, StatusCode::NOT_FOUND, "{raw_rbg}");
    assert_eq!(ro_bravo_get["error"]["code"], "session_not_found");

    let (st_ro_bravo_hist, ro_bravo_hist, raw_rbh) = send_json(
        fx.port,
        "cds_2616_alpha_ro",
        "GET",
        &format!("/api/sessions/{bravo}/todos/history"),
        None,
    )
    .await;
    assert_eq!(st_ro_bravo_hist, StatusCode::NOT_FOUND, "{raw_rbh}");
    assert_eq!(ro_bravo_hist["error"]["code"], "session_not_found");

    let (st_alpha_create, alpha_create, raw_ac) = send_json(
        fx.port,
        "cds_2616_alpha_std",
        "PUT",
        &format!("/api/sessions/{alpha}/todos"),
        Some(&alpha_body),
    )
    .await;
    assert_eq!(st_alpha_create, StatusCode::CREATED, "{raw_ac}");
    assert_eq!(alpha_create["activeTodoPlan"]["planId"], "plan-alpha-1");
    assert_eq!(alpha_create["trackingMode"], "native_structured_plan_tool");

    let (st_alpha_replay, alpha_replay, raw_ar) = send_json(
        fx.port,
        "cds_2616_alpha_std",
        "PUT",
        &format!("/api/sessions/{alpha}/todos"),
        Some(&alpha_body),
    )
    .await;
    assert_eq!(st_alpha_replay, StatusCode::OK, "{raw_ar}");
    assert_eq!(alpha_replay["deduplicated"], true);

    let (st_ro_get, ro_get, raw_rg) = send_json(
        fx.port,
        "cds_2616_alpha_ro",
        "GET",
        &format!("/api/sessions/{alpha}/todos"),
        None,
    )
    .await;
    assert_eq!(st_ro_get, StatusCode::OK, "{raw_rg}");
    assert_eq!(ro_get["activeTodoPlan"]["planId"], "plan-alpha-1");

    let (st_ro_hist, ro_hist, raw_rh) = send_json(
        fx.port,
        "cds_2616_alpha_ro",
        "GET",
        &format!("/api/sessions/{alpha}/todos/history"),
        None,
    )
    .await;
    assert_eq!(st_ro_hist, StatusCode::OK, "{raw_rh}");
    assert_eq!(ro_hist["history"].as_array().map(Vec::len), Some(1));

    for path in [
        format!("/api/sessions/{alpha}/todos"),
        format!("/api/sessions/{alpha}/todos/history"),
    ] {
        let (st_head, _, raw_head) =
            send_json(fx.port, "cds_2616_alpha_ro", "HEAD", &path, None).await;
        assert_eq!(st_head, StatusCode::OK, "{path}: {raw_head}");
        assert!(raw_head.is_empty(), "{path}: {raw_head}");
    }

    let (st_bravo_owner, bravo_owner, raw_bo) = send_json(
        fx.port,
        TEST_TOKEN,
        "PUT",
        &format!("/api/sessions/{bravo}/todos"),
        Some(&json!({
            "envelope": {
                "sessionId": bravo,
                "rootThreadId": "thr-bravo",
                "turnId": "turn-bravo-1",
                "attemptId": "att-bravo-1",
                "generation": 1,
                "planId": "plan-bravo-secret",
                "source": "native_tool",
                "operationId": "op-bravo-owner-1",
                "baseRevision": 0,
                "semantics": "replace_complete",
                "entries": [{
                    "entryId": "b1",
                    "position": 0,
                    "entryRevision": 1,
                    "text": "Bravo secret step",
                    "status": "pending",
                    "source": "native_tool"
                }],
                "remove": [],
                "completeInput": true,
                "confirmed": true,
                "correlationId": "corr-bravo-owner-1"
            }
        })),
    )
    .await;
    assert_eq!(st_bravo_owner, StatusCode::CREATED, "{raw_bo}");
    assert_eq!(bravo_owner["activeTodoPlan"]["planId"], "plan-bravo-secret");

    let no_tools_session = db
        .create_session(
            &json!({
                "provider": "claude",
                "role": "worker",
                "projectId": "proj-alpha",
                "autonomy": "supervised",
                "startedBy": { "kind": "automation", "automationId": "auto-notools" },
                "cwd": fx.root.join("work-alpha").to_string_lossy(),
                "title": "NoTools Alpha Session"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create no_tools session")
        .0
        .id;
    let bot_plan_session = db
        .create_session(
            &json!({
                "provider": "claude",
                "role": "worker",
                "projectId": "proj-alpha",
                "autonomy": "full",
                "planMode": true,
                "startedBy": { "kind": "user", "botId": "b1" },
                "cwd": fx.root.join("work-alpha").to_string_lossy(),
                "title": "Bot PlanMode Alpha Session"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create bot plan_mode session")
        .0
        .id;
    let unatt_session = db
        .create_session(
            &json!({
                "provider": "claude",
                "role": "pm",
                "projectId": "proj-alpha",
                "autonomy": "supervised",
                "startedBy": { "kind": "automation", "automationId": "auto-1" },
                "cwd": fx.root.join("work-alpha").to_string_lossy(),
                "title": "Unattended Alpha Session"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create unattended session")
        .0
        .id;

    db.with_conn(|conn| {
        af_desk_db::write::append_event_on_conn(
            conn,
            Some(&unatt_session),
            "session.todo_plan.changed",
            &json!({
                "sessionId": unatt_session,
                "planId": "plan-blocked-unatt",
                "planRevision": 1,
                "semantics": "replace_complete",
                "active": true,
                "activeCount": 1,
                "trackingMode": "native_structured_plan_tool",
                "source": "native_tool",
                "turnId": "t-blocked",
                "correlationId": "c-blocked"
            }),
        )?;
        Ok(())
    })
    .expect("append blocked todo event");
    af_desk_server::event_hub::sync_db_events_and_notify(&db, &fx.state.batch4_state).await;

    let (owner_texts, std_texts, ro_texts) = tokio::join!(
        collect_ws_texts(&mut ws_owner, Duration::from_millis(600)),
        collect_ws_texts(&mut ws_alpha_std, Duration::from_millis(600)),
        collect_ws_texts(&mut ws_alpha_ro, Duration::from_millis(600)),
    );
    let count_plan = |texts: &[String], plan_id: &str| -> usize {
        texts
            .iter()
            .filter_map(|raw| serde_json::from_str::<Value>(raw).ok())
            .flat_map(|frame| {
                frame["events"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
            })
            .filter(|ev| {
                ev["type"] == "session.todo_plan.changed" && ev["payload"]["planId"] == plan_id
            })
            .count()
    };

    assert_eq!(
        count_plan(&owner_texts, "plan-alpha-1"),
        1,
        "{owner_texts:?}"
    );
    assert_eq!(
        count_plan(&owner_texts, "plan-bravo-secret"),
        1,
        "{owner_texts:?}"
    );
    assert_eq!(
        count_plan(&owner_texts, "plan-blocked-unatt"),
        0,
        "{owner_texts:?}"
    );
    assert_eq!(count_plan(&std_texts, "plan-alpha-1"), 1, "{std_texts:?}");
    assert_eq!(
        count_plan(&std_texts, "plan-bravo-secret"),
        0,
        "{std_texts:?}"
    );
    assert_eq!(
        count_plan(&std_texts, "plan-blocked-unatt"),
        0,
        "{std_texts:?}"
    );
    assert_eq!(count_plan(&ro_texts, "plan-alpha-1"), 1, "{ro_texts:?}");
    assert_eq!(
        count_plan(&ro_texts, "plan-bravo-secret"),
        0,
        "{ro_texts:?}"
    );
    assert_eq!(
        count_plan(&ro_texts, "plan-blocked-unatt"),
        0,
        "{ro_texts:?}"
    );

    for (label, blocked_sid) in [
        ("no_tools", no_tools_session.as_str()),
        ("bot_plan_mode", bot_plan_session.as_str()),
        ("unattended", unatt_session.as_str()),
    ] {
        for token in [TEST_TOKEN, "cds_2616_alpha_ro"] {
            for path in [
                format!("/api/sessions/{blocked_sid}/todos"),
                format!("/api/sessions/{blocked_sid}/todos/history"),
            ] {
                let (st, body, raw) = send_json(fx.port, token, "GET", &path, None).await;
                assert_eq!(st, StatusCode::FORBIDDEN, "{label} {token} {path}: {raw}");
                assert_eq!(
                    body["error"]["code"], "todo_read_disabled",
                    "{label} {token} {path}: {raw}"
                );
            }
        }
    }

    let (st_arch, _, raw_arch) = send_json(
        fx.port,
        TEST_TOKEN,
        "POST",
        &format!("/api/sessions/{alpha}/archive"),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st_arch, StatusCode::OK, "{raw_arch}");
    for token in [TEST_TOKEN, "cds_2616_alpha_ro"] {
        for path in [
            format!("/api/sessions/{alpha}/todos"),
            format!("/api/sessions/{alpha}/todos/history"),
        ] {
            let (st, body, raw) = send_json(fx.port, token, "GET", &path, None).await;
            assert_eq!(st, StatusCode::FORBIDDEN, "archived {token} {path}: {raw}");
            assert_eq!(
                body["error"]["code"], "todo_read_disabled",
                "archived {token} {path}: {raw}"
            );
        }
    }

    fx.stop().await;
}

#[tokio::test]
async fn approved_realtime_events_respect_owner_and_project_ws_boundaries() {
    let fx = start_scope_fixture("approved-rt-events").await;
    let db = Arc::clone(fx.state.db.as_ref().expect("db"));
    let mut sockets = Vec::new();
    for token in [
        TEST_TOKEN,
        UNRESTRICTED_PHONE,
        "cds_2616_alpha_std",
        "cds_2616_alpha_ro",
    ] {
        let mut ws = connect_ws(&format!("ws://127.0.0.1:{}/ws", fx.port), Some(token)).await;
        let hello = ws.next().await.expect("hello").expect("hello frame");
        assert!(hello.to_text().expect("text").contains("hello"));
        sockets.push((token, ws));
    }

    let before_seq = db.head_seq().expect("before_seq");
    fx.state.batch4_state.publish_ephemeral_event(
        "network.devices.updated",
        None,
        None,
        json!({ "action": "paired", "deviceId": "dev-owner-only" }),
    );
    fx.state.batch4_state.publish_ephemeral_event(
        "network.tailscale.updated",
        None,
        None,
        json!({ "enabled": true }),
    );
    let after_ephemeral_seq = db.head_seq().expect("after_ephemeral_seq");
    assert_eq!(
        after_ephemeral_seq, before_seq,
        "network ephemeral events must not write to SQLite events"
    );

    let persisted = [
        (
            "channel_pairing.requested",
            None,
            json!({ "id": "pair-owner-only", "provider": "slack", "status": "pending" }),
        ),
        (
            "remote.work_lease.result",
            Some(fx.alpha_session.as_str()),
            json!({ "leaseId": "lease-owner-result", "status": "reported", "isAfRunDone": false }),
        ),
        (
            "remote.work_lease.expired",
            Some(fx.alpha_session.as_str()),
            json!({ "leaseId": "lease-owner-expired", "status": "unknown", "isAfRunDone": false }),
        ),
        (
            "remote.work_lease.unknown",
            Some(fx.alpha_session.as_str()),
            json!({ "leaseId": "lease-owner-unknown", "status": "unknown", "isAfRunDone": false }),
        ),
        (
            "git.updated",
            Some(fx.alpha_session.as_str()),
            json!({
                "projectId": "proj-alpha",
                "sessionId": fx.alpha_session,
                "action": "commit",
                "branch": "main",
                "commitSha": "sha-alpha-1"
            }),
        ),
        (
            "git.updated",
            Some(fx.bravo_session.as_str()),
            json!({
                "projectId": "proj-bravosecret",
                "sessionId": fx.bravo_session,
                "action": "push",
                "branch": "main",
                "commitSha": "sha-bravo-1"
            }),
        ),
        (
            "github.updated",
            None,
            json!({ "projectId": "proj-alpha", "kind": "sync", "number": Value::Null }),
        ),
        (
            "github.updated",
            None,
            json!({ "projectId": "proj-bravosecret", "kind": "pr_merged", "number": 99 }),
        ),
        (
            "bot.dashboard.updated",
            None,
            json!({ "botId": "bot-alpha", "section": "metrics", "updatedAt": 1001 }),
        ),
        (
            "bot.dashboard.updated",
            None,
            json!({ "botId": "bot-bravosecret", "section": "decisions", "updatedAt": 1002 }),
        ),
        (
            "bot.channel_binding.updated",
            None,
            json!({ "botId": "bot-alpha", "connectorId": "conn-a", "mode": "owner_chat" }),
        ),
        (
            "bot.channel_binding.updated",
            None,
            json!({ "botId": "bot-bravosecret", "connectorId": "conn-b", "mode": "read_only" }),
        ),
        (
            "recall.memory.approved",
            None,
            json!({
                "memoryId": "mem-alpha-approved",
                "projectId": "proj-alpha",
                "status": "active",
                "updatedAt": "2026-12-25T00:00:00Z"
            }),
        ),
        (
            "recall.memory.revoked",
            None,
            json!({
                "memoryId": "mem-bravo-revoked",
                "projectId": "proj-bravosecret",
                "status": "revoked",
                "updatedAt": "2026-12-25T00:00:01Z"
            }),
        ),
        (
            "unregistered.future.event",
            None,
            json!({ "marker": "UNREGISTERED_EVENT" }),
        ),
    ];
    for (event_type, sid, payload) in persisted {
        db.append_event(sid, event_type, &payload)
            .expect("append event");
    }
    db.append_event(
        Some(&fx.alpha_session),
        "session.updated",
        &json!({ "sessionId": fx.alpha_session, "note": "APPROVED_RT_END_STORED" }),
    )
    .expect("append sentinel");
    af_desk_server::event_hub::sync_db_events_and_notify(&db, &fx.state.batch4_state).await;
    fx.state.batch4_state.publish_ephemeral_event(
        "agent.turn.progress",
        None,
        Some(fx.alpha_session.clone()),
        json!({ "sessionId": fx.alpha_session, "turnId": "end", "note": "APPROVED_RT_END_LIVE" }),
    );

    for (token, ws) in &mut sockets {
        let mut seen = read_ws_until(ws, "APPROVED_RT_END_STORED").await.join("\n");
        if !seen.contains("APPROVED_RT_END_LIVE") {
            seen.push_str(&read_ws_until(ws, "APPROVED_RT_END_LIVE").await.join("\n"));
        }
        let is_owner = *token == TEST_TOKEN;
        let is_restricted = matches!(*token, "cds_2616_alpha_std" | "cds_2616_alpha_ro");
        let is_readonly = *token == "cds_2616_alpha_ro";

        assert_eq!(seen.contains("dev-owner-only"), is_owner, "{token}");
        assert_eq!(
            seen.contains("network.tailscale.updated"),
            is_owner,
            "{token}"
        );
        assert_eq!(seen.contains("pair-owner-only"), is_owner, "{token}");
        assert_eq!(seen.contains("lease-owner-result"), is_owner, "{token}");
        assert_eq!(seen.contains("lease-owner-expired"), is_owner, "{token}");
        assert_eq!(seen.contains("lease-owner-unknown"), is_owner, "{token}");
        assert_eq!(
            seen.contains("UNREGISTERED_EVENT"),
            !is_restricted,
            "{token}"
        );

        assert!(seen.contains("sha-alpha-1"), "{token}");
        assert!(seen.contains("bot-alpha"), "{token}");
        assert!(seen.contains("conn-a"), "{token}");
        assert_eq!(seen.contains("sha-bravo-1"), !is_restricted, "{token}");
        assert_eq!(seen.contains("bot-bravosecret"), !is_restricted, "{token}");
        assert_eq!(seen.contains("conn-b"), !is_restricted, "{token}");

        assert_eq!(seen.contains("mem-alpha-approved"), !is_readonly, "{token}");
        assert_eq!(
            seen.contains("mem-bravo-revoked"),
            !is_restricted && !is_readonly,
            "{token}"
        );
    }

    for (method, path, body, owner_status, owner_err_code) in [
        (
            "GET",
            "/api/providers/runtime-settings",
            None,
            StatusCode::OK,
            None,
        ),
        (
            "HEAD",
            "/api/providers/runtime-settings",
            None,
            StatusCode::NOT_FOUND,
            None,
        ),
        (
            "GET",
            "/api/remote-work/status",
            None,
            StatusCode::SERVICE_UNAVAILABLE,
            None,
        ),
        (
            "GET",
            "/api/remote-work/plans",
            None,
            StatusCode::SERVICE_UNAVAILABLE,
            None,
        ),
        (
            "GET",
            "/api/remote-work/leases",
            None,
            StatusCode::SERVICE_UNAVAILABLE,
            None,
        ),
        (
            "POST",
            "/api/remote-work/leases/sweep",
            Some(json!({})),
            StatusCode::SERVICE_UNAVAILABLE,
            None,
        ),
        (
            "POST",
            "/api/remote-work/leases/sample-id/stop",
            Some(json!({})),
            StatusCode::SERVICE_UNAVAILABLE,
            None,
        ),
        (
            "GET",
            "/api/remote-work/unregistered-check",
            None,
            StatusCode::NOT_FOUND,
            Some("not_found"),
        ),
    ] {
        let (owner_st, owner_bytes) =
            send_raw(fx.port, Some(TEST_TOKEN), method, path, body.as_ref()).await;
        assert_eq!(
            owner_st,
            owner_status,
            "owner {method} {path}: {}",
            String::from_utf8_lossy(&owner_bytes)
        );
        if let Some(expected_code) = owner_err_code {
            let owner_json: Value = serde_json::from_slice(&owner_bytes).expect("json");
            assert_eq!(
                owner_json["error"]["code"], expected_code,
                "owner {method} {path}: {owner_json}"
            );
        }
        for token in [
            UNRESTRICTED_PHONE,
            "cds_2616_alpha_std",
            "cds_2616_alpha_ro",
        ] {
            let (st, raw_bytes) = send_raw(fx.port, Some(token), method, path, body.as_ref()).await;
            assert_eq!(
                st,
                StatusCode::FORBIDDEN,
                "{token} {method} {path}: {}",
                String::from_utf8_lossy(&raw_bytes)
            );
        }
    }
    fx.stop().await;
}

async fn cd_g6_send_method_with_bearer(
    port: u16,
    method: &str,
    path_and_query: &str,
    bearer: Option<&str>,
) -> (StatusCode, Vec<(String, String)>, Vec<u8>) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let mut builder = Request::builder()
        .method(method)
        .uri(path_and_query)
        .header("host", format!("127.0.0.1:{port}"));
    if let Some(token) = bearer {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let req = builder
        .body(http_body_util::Empty::<bytes::Bytes>::new())
        .expect("build req");
    let resp = sender.send_request(req).await.expect("send req");
    let status = resp.status();
    let headers = resp
        .headers()
        .iter()
        .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
        .collect();
    let body = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes()
        .to_vec();
    (status, headers, body)
}

async fn cd_g6_send_get_with_etag(
    port: u16,
    path_and_query: &str,
    bearer: &str,
    if_none_match: &str,
) -> StatusCode {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let req = Request::builder()
        .method("GET")
        .uri(path_and_query)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {bearer}"))
        .header("if-none-match", if_none_match)
        .body(http_body_util::Empty::<bytes::Bytes>::new())
        .expect("build req");
    sender.send_request(req).await.expect("send req").status()
}

struct CdG6ChildProcessGuard(tokio::process::Child);

impl Drop for CdG6ChildProcessGuard {
    fn drop(&mut self) {
        let _ = self.0.start_kill();
    }
}

#[tokio::test]
async fn cd_g6_turn_timing_and_readonly_harness_diagnostics_enforce_scope_and_kill_switch() {
    use af_desk_server::routes_batch2::{
        PairExchangeInput, QaNodeGrantScope, SCOPE_MOBILE_READONLY, SCOPE_MOBILE_STANDARD,
        SCOPE_QA_NODE,
    };

    let root = temp_dir("cd-g6");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let proj_dir = root.join("proj");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&proj_dir).expect("mkdir proj");

    let cfg = test_config("cd-g6", 0, lock_dir, data_dir.clone());
    let server = af_desk_server::server::spawn_server_with_isolated_discovery(
        cfg,
        root.join("home"),
        root.join("bin"),
        true,
    )
    .await
    .expect("spawn test server");
    let port = server.port();
    let state = server.state();
    let db = state.db.as_ref().expect("db handle");
    let proj_str = proj_dir.display().to_string();
    let queued_at = "2026-12-27T00:00:00Z";
    let exec_started_at = "2026-12-27T00:55:00Z";
    let exec_started_ms = chrono::DateTime::parse_from_rfc3339(exec_started_at)
        .expect("parse exec started")
        .timestamp_millis();
    let provider_id = af_desk_server::providers::SupportedProvider::ALL[0].id();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES ('p1', 'local', 'Demo', 'demo', ?1, '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z')",
            [&proj_str],
        )?;
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
             VALUES ('s1', 'p1', 'agent', '{\"kind\":\"human\"}', 'TimingCheck', 'wk1', '{\"kind\":\"repo\"}', ?2, 'assisted', 'running', ?1, '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z')",
            af_desk_db::rusqlite::params![&proj_str, provider_id],
        )?;
        conn.execute(
            "INSERT INTO threads (session_id, id, created_at) VALUES ('s1', 'th1', '2026-12-27T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES ('s1', 'tu1', 'th1', 'running', ?1)",
            [queued_at],
        )?;
        conn.execute(
            "INSERT INTO events (session_id, type, payload, ts) VALUES ('s1', 'agent.turn.started', ?1, ?2)",
            [
                serde_json::json!({
                    "type": "turn.started",
                    "sessionId": "s1",
                    "threadId": "th1",
                    "turnId": "tu1",
                    "turn": { "id": "tu1", "startedAt": exec_started_at }
                })
                .to_string(),
                exec_started_at.to_string(),
            ],
        )?;
        Ok(())
    })
    .expect("seed active turn");

    let counts_before: (i64, i64, i64) = db
        .with_conn(|conn| {
            Ok((
                conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?,
                conn.query_row("SELECT COUNT(*) FROM turns", [], |r| r.get(0))?,
                conn.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?,
            ))
        })
        .expect("counts before");

    let (st_unauth, _, _) =
        cd_g6_send_method_with_bearer(port, "GET", "/api/diagnostics/harness", None).await;
    assert_eq!(st_unauth, StatusCode::UNAUTHORIZED);

    let host_authority = format!("127.0.0.1:{port}");
    for scope in [SCOPE_MOBILE_READONLY, SCOPE_MOBILE_STANDARD, SCOPE_QA_NODE] {
        let qa_grant = if scope == SCOPE_QA_NODE {
            QaNodeGrantScope {
                node_id: Some("qa-node-1".to_string()),
                ..QaNodeGrantScope::default()
            }
        } else {
            QaNodeGrantScope::default()
        };
        let code = state.batch2_state.issue_pair_code_with_qa_grant(
            host_authority.clone(),
            "env-test".to_string(),
            scope.to_string(),
            qa_grant,
        );
        let exchanged = state
            .batch2_state
            .exchange_pair_code(PairExchangeInput {
                code: code.code,
                device_name: "Device".to_string(),
                platform: Some("ios".to_string()),
                requested_scope: Some(scope.to_string()),
                env: Some("env-test".to_string()),
                host: Some(host_authority.clone()),
                biometric_public_key: None,
                node_id: (scope == SCOPE_QA_NODE).then(|| "qa-node-1".to_string()),
                requested_project_ids: None,
                requested_platforms: None,
            })
            .expect("exchange pair code");
        for method in ["GET", "HEAD"] {
            let (st_denied, _, body_denied) = cd_g6_send_method_with_bearer(
                port,
                method,
                "/api/diagnostics/harness",
                Some(&exchanged.session_token),
            )
            .await;
            assert_eq!(
                st_denied,
                StatusCode::FORBIDDEN,
                "method={method} scope={scope} body={}",
                String::from_utf8_lossy(&body_denied)
            );
        }
    }

    let (st_head, head_headers, head_body) =
        cd_g6_send_method_with_bearer(port, "HEAD", "/api/diagnostics/harness", Some(TEST_TOKEN))
            .await;
    assert_eq!(st_head, StatusCode::OK);
    assert!(head_body.is_empty());
    assert!(
        head_headers
            .iter()
            .any(|(k, v)| k == "cache-control" && v.contains("no-store"))
    );

    let (st_diag, diag_headers, diag_body) =
        cd_g6_send_method_with_bearer(port, "GET", "/api/diagnostics/harness", Some(TEST_TOKEN))
            .await;
    assert_eq!(
        st_diag,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&diag_body)
    );
    assert!(
        diag_headers
            .iter()
            .any(|(k, v)| k == "cache-control" && v.contains("no-store"))
    );
    let diag_text = String::from_utf8_lossy(&diag_body);
    assert!(!diag_text.contains(TEST_TOKEN));
    assert!(!diag_text.contains(&data_dir.display().to_string()));
    let diag: Value = serde_json::from_slice(&diag_body).expect("diag json");
    assert_eq!(diag["schema"], "afdesk.harness-diagnostics.v1");
    assert_eq!(diag["readOnly"], true);
    assert_eq!(diag["isRunDoneTruth"], false);
    assert_eq!(diag["classBDisabled"], false);
    assert_eq!(
        diag["storage"]["diskLowThresholdBytes"],
        2 * 1024 * 1024 * 1024_u64
    );
    assert_eq!(diag["turnBudget"]["turnTimingEnabled"], true);
    assert_eq!(diag["turnBudget"]["activeTurnCount"], 1);
    assert_eq!(diag["turnBudget"]["activeTurns"][0]["turnId"], "tu1");
    assert_eq!(
        diag["turnBudget"]["activeTurns"][0]["timing"]["startedAtMs"],
        exec_started_ms
    );
    assert_eq!(
        diag["turnBudget"]["activeTurns"][0]["timing"]["startedAtSource"],
        "agent.turn.started"
    );
    assert_eq!(
        diag["turnBudget"]["activeTurns"][0]["timing"]["isRunDoneTruth"],
        false
    );
    let expected_providers: Vec<&str> = af_desk_server::providers::SupportedProvider::ALL
        .into_iter()
        .map(|p| p.descriptor().id)
        .collect();
    let actual_providers: Vec<&str> = diag["providers"]
        .as_array()
        .expect("providers array")
        .iter()
        .filter_map(|v| v["id"].as_str())
        .collect();
    assert_eq!(actual_providers, expected_providers);

    let (st_det, det_headers, det_body) =
        cd_g6_send_method_with_bearer(port, "GET", "/api/sessions/s1", Some(TEST_TOKEN)).await;
    assert_eq!(st_det, StatusCode::OK);
    let etag = det_headers
        .iter()
        .find(|(k, _)| k == "etag")
        .map(|(_, v)| v.clone())
        .expect("session detail must preserve ETag");
    assert_eq!(
        cd_g6_send_get_with_etag(port, "/api/sessions/s1", TEST_TOKEN, &etag).await,
        StatusCode::NOT_MODIFIED
    );
    let detail_payload: Value = serde_json::from_slice(&det_body).expect("detail payload");
    let detail_timing = &detail_payload["turnTiming"];
    assert_eq!(detail_timing["turnId"], "tu1");
    assert_eq!(detail_timing["startedAtMs"], exec_started_ms);
    assert_eq!(detail_timing["startedAtSource"], "agent.turn.started");
    assert_eq!(detail_timing["isRunDoneTruth"], false);
    assert!(detail_timing["budgetMs"].as_u64().unwrap_or(0) > 0);
    assert!(detail_timing["inactivityBudgetMs"].as_u64().unwrap_or(0) > 0);
    assert!(detail_timing.get("elapsedMs").is_none());
    assert!(detail_timing.get("remainingMs").is_none());
    assert!(detail_timing.get("nearingBudget").is_none());

    let (st_snap, _, snap_body) =
        cd_g6_send_method_with_bearer(port, "GET", "/api/sessions/s1/snapshot", Some(TEST_TOKEN))
            .await;
    assert_eq!(st_snap, StatusCode::OK);
    let snap_payload: Value = serde_json::from_slice(&snap_body).expect("snap payload");
    let snap_timing = &snap_payload["turnTiming"];
    assert_eq!(snap_timing["turnId"], "tu1");
    assert_eq!(snap_timing["startedAtMs"], exec_started_ms);
    assert!(snap_timing.get("elapsedMs").is_none());
    assert!(snap_timing.get("remainingMs").is_none());
    assert!(snap_timing.get("nearingBudget").is_none());

    let counts_after: (i64, i64, i64) = db
        .with_conn(|conn| {
            Ok((
                conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?,
                conn.query_row("SELECT COUNT(*) FROM turns", [], |r| r.get(0))?,
                conn.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?,
            ))
        })
        .expect("counts after");
    assert_eq!(counts_before, counts_after);

    drop(server);
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn cd_g6_class_b_off_subprocess_omits_turn_timing_and_reports_disabled() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, BufReader};

    let root = temp_dir("cd-g6-off");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("home");
    let proj_dir = root.join("proj");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&home_dir).expect("mkdir home");
    fs::create_dir_all(&proj_dir).expect("mkdir proj");
    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");

    let mut cmd = af_desk_server::git_env::command_tokio_without_git_env(env!(
        "CARGO_BIN_EXE_af-desk-server"
    ));
    cmd.env("HOME", &home_dir)
        .env("AFDESK_B_OFF", "1")
        .env(
            "AFDESK_MIGRATIONS_DIR",
            af_desk_db::test_support::migrations_dir(),
        )
        .env_remove("AF_BIN")
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            token_path.to_str().expect("token path"),
            "--lock-home",
            lock_dir.to_str().expect("lock path"),
            "--data-dir",
            data_dir.to_str().expect("data path"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut guard = CdG6ChildProcessGuard(cmd.spawn().expect("spawn server"));
    let stdout = guard.0.stdout.take().expect("stdout");
    let mut line = String::new();
    let read_res = tokio::time::timeout(
        Duration::from_secs(10),
        BufReader::new(stdout).read_line(&mut line),
    )
    .await
    .expect("ready line timeout")
    .expect("read ready");
    assert!(read_res > 0, "af-desk-server exited before ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
    let port = ready["port"].as_u64().expect("port") as u16;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(stream) = TcpStream::connect(("127.0.0.1", port)).await {
            drop(stream);
            if cd_g6_send_method_with_bearer(port, "GET", "/api/health", None)
                .await
                .0
                == StatusCode::OK
            {
                break;
            }
        }
        assert!(tokio::time::Instant::now() < deadline, "server unhealthy");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let db_path = data_dir.join("agentflow.db");
    let conn = af_desk_db::rusqlite::Connection::open(&db_path).expect("open db");
    let proj_str = proj_dir.display().to_string();
    let started_at = chrono::Utc::now().to_rfc3339();
    let provider_id = af_desk_server::providers::SupportedProvider::ALL[0].id();
    conn.execute(
        "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
         VALUES ('p1', 'local', 'Demo', 'demo', ?1, '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z')",
        [&proj_str],
    )
    .expect("seed project");
    conn.execute(
        "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
         VALUES ('s1', 'p1', 'agent', '{\"kind\":\"human\"}', 'OffCheck', 'wk1', '{\"kind\":\"repo\"}', ?2, 'assisted', 'running', ?1, '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z')",
        af_desk_db::rusqlite::params![&proj_str, provider_id],
    )
    .expect("seed session");
    conn.execute(
        "INSERT INTO threads (session_id, id, created_at) VALUES ('s1', 'th1', '2026-12-27T00:00:00Z')",
        [],
    )
    .expect("seed thread");
    conn.execute(
        "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES ('s1', 'tu1', 'th1', 'running', ?1)",
        [&started_at],
    )
    .expect("seed turn");
    drop(conn);

    let (st_diag, _, body_diag) =
        cd_g6_send_method_with_bearer(port, "GET", "/api/diagnostics/harness", Some(TEST_TOKEN))
            .await;
    assert_eq!(st_diag, StatusCode::OK);
    let diag: Value = serde_json::from_slice(&body_diag).expect("diag json");
    assert_eq!(diag["classBDisabled"], true);
    assert_eq!(diag["turnBudget"]["turnTimingEnabled"], false);
    assert_eq!(diag["turnBudget"]["activeTurnCount"], 0);
    assert_eq!(diag["turnBudget"]["activeTurns"], serde_json::json!([]));

    for session_route in ["/api/sessions/s1", "/api/sessions/s1/snapshot"] {
        let (st, _, body) =
            cd_g6_send_method_with_bearer(port, "GET", session_route, Some(TEST_TOKEN)).await;
        assert_eq!(st, StatusCode::OK, "{session_route}");
        let payload: Value = serde_json::from_slice(&body).expect("session json");
        assert!(payload.get("turnTiming").is_none(), "{session_route}");
    }

    let _ = guard.0.kill().await;
    let _ = guard.0.wait().await;
    let _ = fs::remove_dir_all(&root);
}
