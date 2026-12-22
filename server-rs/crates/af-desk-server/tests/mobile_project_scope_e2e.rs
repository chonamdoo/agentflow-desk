#![forbid(unsafe_code)]

use std::collections::BTreeSet;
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
    let root = temp_dir(label);
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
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
            assert_eq!(
                st_qa,
                StatusCode::FORBIDDEN,
                "{label} {denied_qa} must be denied for mobile: {body_qa}"
            );
            assert_eq!(body_qa["error"]["code"], "forbidden");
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
