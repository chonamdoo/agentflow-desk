#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_adr_lint::wiring_inventory::collect_all_repo_calls;
use af_desk_db::write::sha256_lower_hex;
use af_desk_server::auth::is_cds_denied_path;
use af_desk_server::capability::{Verb, rows as capability_rows};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::mobile_project_scope::{
    MOBILE_READ_ROUTE_POLICIES, MobileReadScopePolicy, classify_mobile_read_route,
    realtime_event_policy, realtime_frame_policy,
};
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use futures_util::{SinkExt, StreamExt};
use http::{Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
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
        .chain([&MULTI_PHONE])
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
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.9.0-2616".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        instance_id: format!("inst-2616-{label}"),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
    };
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

async fn send_raw(
    port: u16,
    bearer: Option<&str>,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> (StatusCode, Vec<u8>) {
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
    let collected = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes()
        .to_vec();
    (status, collected)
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

fn strip_cfg_test_section(content: &str) -> String {
    let mut lines = Vec::new();
    for line in content.lines() {
        if line.trim_start().starts_with("#[cfg(test)]") {
            break;
        }
        lines.push(line);
    }
    lines.join("\n")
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

#[test]
fn exhaustive_realtime_events_and_frames_declare_project_scope_policy() {
    let root = repo_root();
    let mut files = Vec::new();
    collect_rs_files(&root.join("server-rs/crates/af-desk-db/src"), &mut files);
    collect_rs_files(
        &root.join("server-rs/crates/af-desk-server/src"),
        &mut files,
    );
    files.sort();

    let mut discovered_events = BTreeSet::new();
    let mut discovered_frames = BTreeSet::new();
    let mut dynamic_sites = BTreeSet::new();

    for file in &files {
        let content = fs::read_to_string(file).expect("read rs");
        let prod = strip_cfg_test_section(&content);
        let rel = file
            .strip_prefix(&root)
            .expect("rel path")
            .to_string_lossy()
            .replace('\\', "/");

        for needle in [
            "append_event(",
            "append_event_on_conn(",
            "publish_ephemeral_event(",
        ] {
            let mut offset = 0;
            while let Some(pos) = prod[offset..].find(needle) {
                let abs = offset + pos;
                let end = prod[abs..]
                    .find(';')
                    .map(|d| (abs + d).min(abs + 400))
                    .unwrap_or_else(|| prod.len().min(abs + 400));
                let before = &prod[abs.saturating_sub(16)..abs];
                let snippet = &prod[abs..end];
                if !before.contains("fn ") {
                    let tokens = extract_quoted_dot_tokens(snippet);
                    if let Some(first) = tokens.first() {
                        discovered_events.insert(first.clone());
                    } else {
                        dynamic_sites.insert(rel.clone());
                    }
                }
                offset = abs + needle.len();
            }
        }

        let mut offset = 0;
        while let Some(pos) = prod[offset..].find("publish_frame(") {
            let abs = offset + pos;
            let end = prod[abs..]
                .find(';')
                .map(|d| (abs + d).min(abs + 400))
                .unwrap_or_else(|| prod.len().min(abs + 400));
            let snippet = &prod[abs..end];
            if !snippet.contains("fn publish_frame")
                && let Some(ft) = extract_frame_type(snippet)
            {
                discovered_frames.insert(ft);
            }
            offset = abs + "publish_frame(".len();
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

    let allowed_dynamic_files: BTreeSet<&str> = [
        "server-rs/crates/af-desk-db/src/bot_browser_db.rs",
        "server-rs/crates/af-desk-db/src/bot_workflows.rs",
        "server-rs/crates/af-desk-db/src/channel_tickets.rs",
        "server-rs/crates/af-desk-db/src/connectors.rs",
        "server-rs/crates/af-desk-db/src/personal_connections/actions.rs",
        "server-rs/crates/af-desk-db/src/workflow_routine_webhook.rs",
        "server-rs/crates/af-desk-db/src/write.rs",
        "server-rs/crates/af-desk-db/src/write_bots.rs",
        "server-rs/crates/af-desk-db/src/write_realtime.rs",
        "server-rs/crates/af-desk-server/src/policy_shadow.rs",
    ]
    .into_iter()
    .collect();
    let unexpected_dynamic: Vec<String> = dynamic_sites
        .iter()
        .filter(|f| !allowed_dynamic_files.contains(f.as_str()))
        .cloned()
        .collect();
    assert!(
        unexpected_dynamic.is_empty(),
        "new dynamic event emitter files must register concrete variants and be audited: {unexpected_dynamic:?}"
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
    let mut out = BTreeMap::new();
    for file in files {
        let source = strip_cfg_test_section(&fs::read_to_string(&file).expect("read source"));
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
                if !route.starts_with("/api/") {
                    continue;
                }
                out.entry(route)
                    .or_insert_with(|| file.to_string_lossy().into_owned());
            }
        }
    }
    out
}

#[test]
fn exhaustive_mobile_read_routes_declare_project_scope_policy() {
    let root = repo_root();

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

    let calls = collect_all_repo_calls(&root).expect("collect client calls");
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
        "/api/stt",
        "/api/tts",
        "/api/utility/speech-summary",
        "/api/v1/messages",
        "/api/v1/responses",
        "/api/voice",
        "/api/ws/browser",
    ];
    let server_reads =
        collect_server_route_reads(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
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

    for (token, scope_label, projects) in PHONES {
        let limited = !projects.is_empty();
        let label = format!("{scope_label} {projects:?}");

        let (st, projects_json, projects_raw) =
            send_json(port, token, "GET", "/api/projects", None).await;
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
            let (st, proj, _) = send_json(
                port,
                token,
                "GET",
                &format!("/api/projects/{allowed_pid}"),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{label} {allowed_pid}");
            assert_eq!(proj["id"], "pub-alpha", "{label} {allowed_pid}");
        }
        let (miss_st, _, miss_raw) =
            send_json(port, token, "GET", "/api/projects/proj-nonexistent", None).await;
        assert_eq!(miss_st, StatusCode::NOT_FOUND, "{label}");
        for foreign_pid in ["proj-bravosecret", "pub-bravosecret"] {
            let (st, _, raw) = send_json(
                port,
                token,
                "GET",
                &format!("/api/projects/{foreign_pid}"),
                None,
            )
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

        let (st, snap, snap_raw) = send_json(port, token, "GET", "/api/snapshot", None).await;
        assert_eq!(st, StatusCode::OK, "{label}");
        assert!(snap_raw.contains("pub-alpha"), "{label}");
        assert_eq!(
            snap_raw.contains("bravosecret") || snap_raw.contains("Bravo Secret"),
            !limited,
            "{label}: /api/snapshot leaked bravosecret: {snap}"
        );

        let (st, _, af_raw) = send_json(port, token, "GET", "/api/af/state", None).await;
        assert_eq!(st, StatusCode::OK, "{label}");
        assert!(af_raw.contains("pub-alpha"), "{label}");
        assert_eq!(
            af_raw.contains("bravosecret"),
            !limited,
            "{label}: /api/af/state leaked bravosecret: {af_raw}"
        );

        let (st, _, sess_list_raw) = send_json(port, token, "GET", "/api/sessions", None).await;
        assert_eq!(st, StatusCode::OK, "{label}");
        assert!(sess_list_raw.contains(&sess_alpha.id), "{label}");
        assert!(sess_list_raw.contains(&sess_alpha_pub.id), "{label}");
        assert_eq!(
            sess_list_raw.contains(&sess_bravo.id),
            !limited,
            "{label}: /api/sessions leaked bravo"
        );
        let (miss_sess_st, _, miss_sess_raw) =
            send_json(port, token, "GET", "/api/sessions/sess-nonexistent", None).await;
        let (bravo_sess_st, _, bravo_sess_raw) = send_json(
            port,
            token,
            "GET",
            &format!("/api/sessions/{}", sess_bravo.id),
            None,
        )
        .await;
        if limited {
            assert_eq!(bravo_sess_st, StatusCode::NOT_FOUND, "{label}");
            assert_eq!(bravo_sess_st, miss_sess_st);
            assert_eq!(
                bravo_sess_raw,
                miss_sess_raw.replace("sess-nonexistent", &sess_bravo.id),
                "{label} session existence oracle"
            );
        } else {
            assert_eq!(bravo_sess_st, StatusCode::OK, "{label}");
        }

        let (st, _, inbox_raw) = send_json(port, token, "GET", "/api/inbox", None).await;
        assert_eq!(st, StatusCode::OK, "{label}");
        assert!(inbox_raw.contains(inbox_alpha_id), "{label}");
        assert_eq!(
            inbox_raw.contains(inbox_bravo_id),
            !limited,
            "{label}: /api/inbox leaked bravo"
        );
        let (st, inbox_counts, _) = send_json(port, token, "GET", "/api/inbox/counts", None).await;
        assert_eq!(st, StatusCode::OK, "{label}");
        assert_eq!(inbox_counts["open"], if limited { 1 } else { 2 }, "{label}");

        let (st, search, search_raw) = send_json(
            port,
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

            let (st_b, body_b, _) = send_json(
                port,
                token,
                "GET",
                "/api/search/transcripts?q=SHARED_NEEDLE_2616&projectId=proj-bravosecret",
                None,
            )
            .await;
            let (st_u, body_u, _) = send_json(
                port,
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

            let (st_sb, body_sb, _) = send_json(
                port,
                token,
                "GET",
                &format!(
                    "/api/search/transcripts?q=SHARED_NEEDLE_2616&sessionId={}",
                    sess_bravo.id
                ),
                None,
            )
            .await;
            let (st_su, body_su, _) = send_json(
                port,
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
                let (st_a, body_a, _) = send_json(
                    port,
                    token,
                    "GET",
                    &format!("/api/search/transcripts?q=SHARED_NEEDLE_2616&projectId={allowed_q}"),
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

        let (st_pr7, pr7, _) = send_json(port, token, "GET", "/api/prs/7", None).await;
        if limited {
            assert_eq!(
                st_pr7,
                StatusCode::OK,
                "{label}: bare /api/prs/7 must resolve to alpha PR without 409 oracle: {pr7}"
            );
            assert_eq!(pr7["title"], "Alpha PR 7", "{label}");
            for allowed_ref in ["proj-alpha:7", "pub-alpha:7"] {
                let (st_a, pr_a, _) =
                    send_json(port, token, "GET", &format!("/api/prs/{allowed_ref}"), None).await;
                assert_eq!(st_a, StatusCode::OK, "{label} {allowed_ref}: {pr_a}");
                assert_eq!(pr_a["title"], "Alpha PR 7", "{label} {allowed_ref}");
            }
            let (miss_pr_st, miss_pr, _) =
                send_json(port, token, "GET", "/api/prs/proj-nonexistent:99", None).await;
            assert_eq!(miss_pr_st, StatusCode::NOT_FOUND, "{label}");
            for foreign_ref in [
                "/api/prs/99",
                "/api/prs/proj-bravosecret:99",
                "/api/prs/pub-bravosecret:99",
                "/api/prs/acme/bravosecret/99",
                "/api/prs/99?projectId=proj-bravosecret",
            ] {
                let (st_f, body_f, _) = send_json(port, token, "GET", foreign_ref, None).await;
                assert_eq!(
                    st_f,
                    StatusCode::NOT_FOUND,
                    "{label} {foreign_ref}: {body_f}"
                );
                assert_eq!(body_f, miss_pr, "{label} {foreign_ref} PR existence oracle");
            }
            if scope_label == "mobile:standard" {
                let (st_m, body_m, _) = send_json(
                    port,
                    token,
                    "POST",
                    "/api/prs/proj-bravosecret:99/merge",
                    Some(&json!({})),
                )
                .await;
                let (st_mu, body_mu, _) = send_json(
                    port,
                    token,
                    "POST",
                    "/api/prs/proj-nonexistent:99/merge",
                    Some(&json!({})),
                )
                .await;
                assert_eq!(st_m, StatusCode::NOT_FOUND, "{label}: {body_m}");
                assert_eq!(st_m, st_mu);
                assert_eq!(body_m, body_mu, "{label}: merge existence oracle");
            }
        } else {
            assert_eq!(
                st_pr7,
                StatusCode::CONFLICT,
                "{label}: unrestricted sees ambiguity"
            );
            let (st_b99, pr_b99, _) = send_json(port, token, "GET", "/api/prs/99", None).await;
            assert_eq!(st_b99, StatusCode::OK, "{label}");
            assert_eq!(pr_b99["title"], "Bravo Secret PR 99", "{label}");
        }

        for denied_qa in [
            "/api/qa/browser/sessions",
            "/api/qa/browser/sessions/nonexistent/screenshot",
            "/api/qa/mobile/devices",
            "/api/qa/mobile/devices/android/emu-1/screenshot",
        ] {
            let (st_qa, body_qa, _) = send_json(port, token, "GET", denied_qa, None).await;
            if limited {
                assert_eq!(
                    st_qa,
                    StatusCode::FORBIDDEN,
                    "{label} {denied_qa} must be denied for a limited phone: {body_qa}"
                );
                assert_eq!(body_qa["error"]["code"], "forbidden");
            } else {
                let (st_owner, _, _) = send_json(port, TEST_TOKEN, "GET", denied_qa, None).await;
                assert_eq!(st_qa, st_owner, "{label} {denied_qa}: {body_qa}");
            }
        }

        let (st_bots, _, bots_raw) = send_json(port, token, "GET", "/api/bots", None).await;
        assert_eq!(st_bots, StatusCode::OK, "{label}");
        assert!(bots_raw.contains(bot_alpha_id), "{label}");
        assert_eq!(bots_raw.contains(bot_bravo_id), !limited, "{label}");
        assert_eq!(bots_raw.contains(bot_global_id), !limited, "{label}");

        if limited {
            let (st_unreg, body_unreg, _) = send_json(
                port,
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
                let (st_comp, body_comp, raw_comp) = send_json(
                    port,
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

    let (st_owner_proj, _, owner_proj_raw) =
        send_json(port, TEST_TOKEN, "GET", "/api/projects", None).await;
    assert_eq!(st_owner_proj, StatusCode::OK);
    assert!(owner_proj_raw.contains("pub-alpha"));
    assert!(owner_proj_raw.contains("pub-bravosecret"));

    let (st_owner_qa_browser, _, _) =
        send_json(port, TEST_TOKEN, "GET", "/api/qa/browser/sessions", None).await;
    assert_ne!(
        st_owner_qa_browser,
        StatusCode::FORBIDDEN,
        "owner must still access /api/qa/browser/sessions"
    );

    let (st_owner_qa_mobile, _, _) =
        send_json(port, TEST_TOKEN, "GET", "/api/qa/mobile/devices", None).await;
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
    state.batch4_state.publish_frame(json!({
        "type": "inbox",
        "items": [
            { "id": "af:bravo", "projectId": "proj-bravosecret", "title": "BRAVO_AF_INBOX" },
            { "id": "af:alpha", "projectId": "proj-alpha", "title": "ALPHA_AF_INBOX" }
        ],
        "afInboxVersion": { "serverId": "s", "revision": 2 }
    }));

    let owner_live = collect_ws_texts(&mut ws_owner, Duration::from_millis(600))
        .await
        .join("\n");
    let bearer_live = collect_ws_texts(&mut ws_alpha_bearer, Duration::from_millis(600))
        .await
        .join("\n");
    let ticket_live = collect_ws_texts(&mut ws_pub_alpha_ticket, Duration::from_millis(600))
        .await
        .join("\n");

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

    for (name, ws) in [
        ("bearer(proj-alpha)", &mut ws_alpha_bearer),
        ("ticket(pub-alpha,readonly)", &mut ws_pub_alpha_ticket),
    ] {
        ws.send(Message::Text(
            json!({ "type": "subscribe", "fromSeq": 0 })
                .to_string()
                .into(),
        ))
        .await
        .expect("send replay subscribe");
        let replay = collect_ws_texts(ws, Duration::from_millis(500))
            .await
            .join("\n");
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

    let pty_req = format!("ws://127.0.0.1:{port}/ws/pty?cols=80&rows=24");
    let mut req = pty_req.into_client_request().expect("pty req");
    req.headers_mut().insert(
        "Authorization",
        "Bearer cds_2616_alpha_std".parse().expect("auth"),
    );
    let pty_err = tokio_tungstenite::connect_async(req)
        .await
        .expect_err("project-scoped mobile must not open /ws/pty");
    let err_str = format!("{pty_err:?}");
    assert!(
        err_str.contains("403"),
        "expected 403 rejecting project-scoped /ws/pty, got {err_str}"
    );

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

const MULTI_PHONE: (&str, &str, &[&str]) = (
    "cds_2616_alpha_charlie",
    "mobile:standard",
    &["pub-alpha", "proj-charlie"],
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
    alpha_session: String,
    alpha_public_session: String,
    bravo_session: String,
    foreign_ids: Vec<(&'static str, String)>,
}

impl ScopeFixture {
    async fn owner(&self, method: &str, path: &str, body: Value) -> Value {
        let (status, parsed, raw) =
            send_json(self.port, TEST_TOKEN, method, path, Some(&body)).await;
        assert!(status.is_success(), "{method} {path}: {status} {raw}");
        parsed
    }

    async fn get(&self, token: &str, path: &str) -> (StatusCode, Value, String) {
        send_json(self.port, token, "GET", path, None).await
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
                    "pub-alpha": {"dailyLimit": 3},
                    "proj-bravosecret": {"dailyLimit": 4}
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
    for (token, scope, projects) in restricted_phones() {
        for path in ["/api/settings", "/api/snapshot"] {
            let context = format!("{scope} {projects:?} {path}");
            let (status, body, raw) = fx.get(token, path).await;
            assert_eq!(status, StatusCode::OK, "{context}: {raw}");
            fx.assert_no_foreign_data(&context, &raw);
            let settings = if path == "/api/snapshot" {
                assert_eq!(body["runners"][0]["id"], "runner-alpha", "{context}");
                &body["settings"]
            } else {
                &body
            };
            assert_eq!(
                settings["projects"]["proj-alpha"]["autonomy"], "read_only",
                "{context}"
            );
            assert_eq!(
                settings["imageGeneration"]["projects"]["pub-alpha"]["dailyLimit"], 3,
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
    let parts: Vec<&str> = template.split('/').collect();
    let Some(slot) = parts.iter().position(|part| *part == "{param}") else {
        return vec![(template.to_string(), None)];
    };
    let segment = parts[slot - 1];
    let fill = |id: &str| {
        parts
            .iter()
            .enumerate()
            .map(|(idx, part)| match *part {
                "{param}" if idx == slot => id.to_string(),
                "{param}" => "sample-id".to_string(),
                other => other.to_string(),
            })
            .collect::<Vec<_>>()
            .join("/")
    };
    let candidates: Vec<_> = fx
        .foreign_ids
        .iter()
        .filter(|(kind, _)| *kind == segment)
        .map(|(_, id)| (fill(id), Some((id.clone(), fill("missing-2616")))))
        .collect();
    if candidates.is_empty() {
        vec![(fill("sample-id"), None)]
    } else {
        candidates
    }
}

#[tokio::test]
async fn scoped_phone_client_reads_never_return_foreign_data_or_reveal_existence() {
    let fx = start_scope_fixture("sweep").await;
    let mut templates: BTreeSet<String> = collect_all_repo_calls(&repo_root())
        .expect("collect client calls")
        .into_iter()
        .filter(|call| matches!(call.method.as_str(), "GET" | "HEAD"))
        .map(|call| call.path)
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
        ]
        .map(str::to_string),
    );
    let phones = restricted_phones();
    let mut problems = Vec::new();
    for template in &templates {
        for (path, compare) in foreign_paths(&fx, template) {
            for (token, scope, projects) in [phones[0], phones[3], phones[4]] {
                let context = format!("{scope} {projects:?} GET {path}");
                let (status, _, raw) = fx.get(token, &path).await;
                if let Some((id, missing_path)) = &compare {
                    let (missing_status, _, missing_raw) = fx.get(token, missing_path).await;
                    if status.is_success()
                        || status != missing_status
                        || raw.replace(id.as_str(), "") != missing_raw.replace("missing-2616", "")
                    {
                        problems.push(format!(
                            "{context}: {status} {raw:.200} != missing {missing_status} {missing_raw:.200}"
                        ));
                    }
                    continue;
                }
                let body = if status.is_success() {
                    raw.clone()
                } else {
                    raw.replace("bot-bravosecret", "")
                        .replace("room-bravosecret", "")
                        .replace("proj-bravosecret", "")
                };
                for marker in fx.foreign_markers() {
                    if body.contains(&marker) {
                        problems.push(format!("{context}: {status} leaked {marker}: {body:.300}"));
                        break;
                    }
                }
            }
        }
    }
    problems.dedup();
    assert!(
        problems.is_empty(),
        "{} scoped reads leak or reveal foreign data:\n{}",
        problems.len(),
        problems.join("\n")
    );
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
    for path in [
        "/api/qa/browser/sessions",
        "/api/qa/mobile/devices",
        "/api/providers/claude/history",
        "/api/af/diagnostics",
        "/api/decision-metrics/summary",
        "/api/af/incidents",
        "/api/mobile/devices",
    ] {
        let (owner_status, _, _) = fx.get(TEST_TOKEN, path).await;
        let (status, _, raw) = fx.get(UNRESTRICTED_PHONE, path).await;
        assert_eq!(status, owner_status, "{path}: {raw}");
        assert_ne!(status, StatusCode::FORBIDDEN, "{path}: {raw}");
    }
    for (token, scope, projects) in restricted_phones() {
        for path in MOBILE_READ_ROUTE_POLICIES
            .iter()
            .filter(|entry| entry.policy == MobileReadScopePolicy::DeniedWhenProjectScoped)
            .map(|entry| entry.sample_path)
        {
            let (status, body, raw) = fx.get(token, path).await;
            assert_eq!(
                status,
                StatusCode::FORBIDDEN,
                "{scope} {projects:?} {path}: {raw}"
            );
            assert_eq!(body["error"]["code"], "forbidden", "{path}: {raw}");
        }
    }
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
        let (status, _, raw) = send_json(
            fx.port,
            token,
            "GET",
            "/api/orchestration/orchestrator",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{scope} {projects:?}: {raw}");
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
    for (token, projects) in readers {
        for (project, tag) in projects {
            let batches = format!("/api/projects/{project}/swarm/batches");
            let reads = lists
                .iter()
                .map(|query| format!("{batches}{query}"))
                .chain([format!("{batches}/batch-{tag}")]);
            for path in reads {
                let (status, _, raw) = fx.get(token, &path).await;
                assert_eq!(status, StatusCode::OK, "{token} {path}: {raw}");
                assert!(raw.contains(&format!("batch-{tag}")), "{token} {path}");
                for text in plan_text(tag) {
                    assert!(raw.contains(&text), "{token} {path} lost {text}: {raw}");
                }
                if *tag == "alpha" {
                    fx.assert_no_foreign_data(&format!("{token} {path}"), &raw);
                }
            }
        }
    }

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
    for (token, scope, _) in restricted_phones() {
        for foreign in ["proj-bravosecret", "pub-bravosecret"] {
            let batches = format!("/api/projects/{foreign}/swarm/batches");
            let missing_batches = "/api/projects/missing-2616/swarm/batches";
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
                let (missing_status, _, missing_raw) = fx.get(token, &missing).await;
                assert_eq!(status, StatusCode::NOT_FOUND, "{context}: {raw}");
                assert_eq!(body["error"]["code"], "project_not_found", "{context}");
                assert_eq!(missing_status, status, "{context}: {missing_raw}");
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
            let foreign = project.ends_with("bravosecret");
            for (method, action, body) in [
                ("PATCH", "", &revised),
                ("POST", "/retry", &decision),
                ("POST", "/approve", &decision),
                ("POST", "/reject", &decision),
            ] {
                let batches = format!("/api/projects/{project}/swarm/batches");
                let path = format!("{batches}/{bravo_batch}{action}");
                let context = format!("{token} {method} {path}");
                let (status, _, raw) = send_json(fx.port, token, method, &path, Some(body)).await;
                let missing = format!("{batches}/missing-batch{action}");
                let (missing_status, _, missing_raw) =
                    send_json(fx.port, token, method, &missing, Some(body)).await;
                let expected = if foreign && scope == "mobile:standard" {
                    StatusCode::NOT_FOUND
                } else {
                    StatusCode::FORBIDDEN
                };
                assert_eq!(status, expected, "{context}: {raw}");
                assert_eq!((status, &raw), (missing_status, &missing_raw), "{context}");
                fx.assert_no_foreign_data(&context, &raw.replace(project, ""));
            }
        }
    }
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
            assert_eq!(
                raw.contains(&orchestrator),
                !restricted,
                "{token} {path}: {raw}"
            );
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
        if restricted {
            assert_eq!(ids, [format!("dev-{token}")], "{token}: {raw}");
        } else {
            assert_eq!(ids.len(), PHONES.len() + 1, "{token}: {raw}");
        }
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
    ];
    let fill = |template: &str, project: &str, tag: &str| {
        template.replace("{project}", project).replace("{tag}", tag)
    };
    for (token, scope, projects) in restricted_phones() {
        for (template, marker) in &templates {
            for foreign in ["proj-bravosecret", "pub-bravosecret"] {
                let path = fill(template, foreign, "bravosecret");
                let context = format!("{scope} {projects:?} {path}");
                let (status, _, raw) = fx.get(token, &path).await;
                let (missing_status, _, missing) = fx
                    .get(token, &fill(template, "missing-2616", "missing"))
                    .await;
                let plain = raw.replace(foreign, "").replace("-bravosecret", "");
                assert_eq!(status, missing_status, "{context}: {raw} / {missing}");
                assert_eq!(
                    plain,
                    missing.replace("missing-2616", "").replace("-missing", ""),
                    "{context}"
                );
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
    for (template, _) in &templates {
        let path = fill(template, "proj-bravosecret", "bravosecret");
        let (owner_status, _, owner_raw) = fx.get(TEST_TOKEN, &path).await;
        let (status, _, raw) = fx.get(UNRESTRICTED_PHONE, &path).await;
        assert_eq!(owner_status, StatusCode::OK, "{path}: {owner_raw}");
        assert_eq!(status, owner_status, "{path}: {raw}");
    }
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
