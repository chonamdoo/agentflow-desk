#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::rusqlite::params;
use af_desk_db::write::sha256_lower_hex;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-bots-library-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

async fn send(port: u16, method: &str, path: &str, body: Option<&Value>) -> (StatusCode, Value) {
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
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"));
    let payload = match body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            serde_json::to_vec(v).expect("serialize body")
        }
        None => Vec::new(),
    };
    let req = builder
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

struct Harness {
    root: PathBuf,
    port: u16,
    state: Arc<ServerState>,
    task: tokio::task::JoinHandle<()>,
}

impl Harness {
    async fn start(label: &str) -> Self {
        let root = temp_dir(label);
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_dir).expect("mkdir lock");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let cfg = Config {
            host: "127.0.0.1".to_string(),
            port,
            token: TEST_TOKEN.to_string(),
            version: "0.0.0-bots-library".to_string(),
            host_mode: HostMode::Normal,
            attach_port: None,
            headless_host: true,
            enable_ssh_attach: false,
            instance_id: format!("inst-bots-library-{label}"),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: lock_dir,
            data_dir: Some(data_dir),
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
        let task = tokio::spawn(async move {
            let _ = serve_with_signals(listener, srv_state, signals).await;
        });
        Self {
            root,
            port,
            state,
            task,
        }
    }

    fn db(&self) -> &DeskDb {
        self.state.db.as_deref().expect("db")
    }

    fn stop(self) {
        self.task.abort();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn assert_library_entry_contract(entry: &Value) {
    let id = entry["id"].as_str().unwrap_or_default();
    assert!(!id.is_empty(), "entry id missing: {entry}");
    assert!(
        entry["botId"].as_str().is_some_and(|s| !s.is_empty()),
        "entry botId missing: {entry}"
    );
    assert!(
        matches!(entry["category"].as_str(), Some("pages" | "files" | "apps")),
        "entry category outside LibraryCategorySchema: {entry}"
    );
    assert!(
        matches!(
            entry["subtype"].as_str(),
            Some("bot_page" | "deliverable" | "workflow" | "playbook")
        ),
        "entry subtype outside contract: {entry}"
    );
    assert!(
        entry["title"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s.chars().count() <= 200),
        "entry title outside contract: {entry}"
    );
    assert!(
        matches!(
            entry["integrity"].as_str(),
            Some("SEALED" | "DRAFT" | "TAMPERED")
        ),
        "entry integrity outside LibraryIntegrityStatusSchema: {entry}"
    );
    for key in ["expectedSha256", "observedSha256"] {
        let v = &entry[key];
        assert!(
            v.is_null()
                || v.as_str().is_some_and(|s| {
                    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                }),
            "entry {key} must be null or lowercase sha256 hex: {entry}"
        );
    }
    assert!(
        entry["updatedAt"].is_i64(),
        "entry updatedAt missing: {entry}"
    );
}

#[tokio::test]
async fn bot_library_entries_always_carry_contract_integrity() {
    let h = Harness::start("integrity").await;

    let (st, created) = send(
        h.port,
        "POST",
        "/api/bots",
        Some(&json!({ "slug": "lib-bot", "displayName": "lib-bot", "kind": "specialist", "role": "ops" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "bot create failed: {created}");
    let bot_id = created["bot"]["botId"].as_str().expect("botId").to_string();

    let (st, page) = send(
        h.port,
        "POST",
        &format!("/api/bots/{bot_id}/pages"),
        Some(&json!({ "title": "KPI Page", "sourceKind": "page_blocks_v1", "blocks": [] })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "page create failed: {page}");
    let page_id = page["pageId"].as_str().expect("pageId").to_string();

    let approved_sha = sha256_lower_hex(b"approved-playbook");
    let now = 1_700_000_000_000_i64;
    h.db()
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_playbooks (playbook_id, bot_id, name, revision, status, parameters_json, \
                 steps_json, playbook_sha256, last_dry_run_status, dry_run_revision, approval_id, \
                 created_at, updated_at) \
                 VALUES ('pb-draft', ?1, 'Draft Playbook', 1, 'draft', '{}', '[]', 'not-a-digest', \
                 NULL, NULL, NULL, ?2, ?2)",
                params![bot_id, now],
            )?;
            conn.execute(
                "INSERT INTO bot_playbooks (playbook_id, bot_id, name, revision, status, parameters_json, \
                 steps_json, playbook_sha256, last_dry_run_status, dry_run_revision, approval_id, \
                 created_at, updated_at) \
                 VALUES ('pb-approved', ?1, 'Approved Playbook', 1, 'owner_approved', '{}', '[]', ?2, \
                 'passed', 1, 'appr-1', ?3, ?3)",
                params![bot_id, approved_sha, now],
            )?;
            conn.execute(
                "INSERT INTO bot_playbooks (playbook_id, bot_id, name, revision, status, parameters_json, \
                 steps_json, playbook_sha256, last_dry_run_status, dry_run_revision, approval_id, \
                 created_at, updated_at) \
                 VALUES ('pb-bad-digest', ?1, 'Bad Digest Playbook', 1, 'owner_approved', '{}', '[]', \
                 'not-a-digest', 'passed', 1, 'appr-2', ?2, ?2)",
                params![bot_id, now],
            )?;
            conn.execute(
                "INSERT OR IGNORE INTO bot_skills (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at) \
                 VALUES (?1, 'lib-skill', ?2, ?3, 'owner', ?4)",
                params![
                    bot_id,
                    "0".repeat(40),
                    sha256_lower_hex(b"lib-skill-tree"),
                    now
                ],
            )?;
            Ok(())
        })
        .expect("seed playbooks and skill");

    let (st, library) = send(h.port, "GET", &format!("/api/bots/{bot_id}/library"), None).await;
    assert_eq!(st, StatusCode::OK, "library failed: {library}");
    let entries = library["entries"].as_array().expect("entries array");
    for entry in entries {
        assert_library_entry_contract(entry);
    }

    let by_id = |id: &str| -> &Value {
        entries
            .iter()
            .find(|e| e["id"] == id)
            .unwrap_or_else(|| panic!("entry {id} missing from {library}"))
    };

    let page_entry = by_id(&page_id);
    assert_eq!(page_entry["category"], "pages");
    assert_eq!(page_entry["subtype"], "bot_page");
    assert_eq!(page_entry["title"], "KPI Page");
    assert_eq!(page_entry["integrity"], "DRAFT");
    assert_eq!(page_entry["botId"], bot_id);
    assert_eq!(page_entry["visibility"], "private");
    assert_eq!(page_entry["version"], 1);

    let draft = by_id("pb-draft");
    assert_eq!(draft["category"], "apps");
    assert_eq!(draft["subtype"], "playbook");
    assert_eq!(draft["integrity"], "DRAFT");
    assert!(draft["expectedSha256"].is_null());

    let approved = by_id("pb-approved");
    assert_eq!(approved["integrity"], "SEALED");
    assert_eq!(approved["expectedSha256"], approved_sha);

    let bad = by_id("pb-bad-digest");
    assert_eq!(bad["integrity"], "TAMPERED");
    assert_eq!(bad["tamperReason"], "approved_app_missing_valid_digest");

    assert!(
        entries.iter().all(|e| e["id"] != "lib-skill"),
        "skills have no BotLibraryEntry subtype and must not be listed: {library}"
    );
    assert_eq!(library["total"].as_u64(), Some(entries.len() as u64));

    h.stop();
}

#[tokio::test]
async fn bot_library_sorts_by_updated_at_desc_then_id_and_caps_at_fifty() {
    let h = Harness::start("order").await;

    let (st, created) = send(
        h.port,
        "POST",
        "/api/bots",
        Some(&json!({ "slug": "order-bot", "displayName": "order-bot", "kind": "specialist", "role": "ops" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "bot create failed: {created}");
    let bot_id = created["bot"]["botId"].as_str().expect("botId").to_string();

    let sha = sha256_lower_hex(b"order-page");
    h.db()
        .with_conn(|conn| {
            for i in 0..50_i64 {
                let updated_at = 1_000 + i.min(48);
                conn.execute(
                    "INSERT INTO bot_pages (page_id, bot_id, owner_id, title, source_kind, current_version, \
                     visibility, allowed_readers_json, bundle_path, compiled_sha256, source_sha256, \
                     data_snapshot_sha256, assets_sha256, style_sha256, compiler_version, created_at, updated_at) \
                     VALUES (?1, ?2, 'local-human', ?3, 'page_blocks_v1', 1, 'private', '[]', ?4, ?5, ?5, ?5, ?5, ?5, \
                     'v1', ?6, ?6)",
                    params![
                        format!("page-{i:03}"),
                        bot_id,
                        format!("Old Page {i}"),
                        format!("pages/page-{i:03}"),
                        sha,
                        updated_at
                    ],
                )?;
            }
            conn.execute(
                "INSERT INTO bot_playbooks (playbook_id, bot_id, name, revision, status, parameters_json, \
                 steps_json, playbook_sha256, last_dry_run_status, dry_run_revision, approval_id, \
                 created_at, updated_at) \
                 VALUES ('pb-newest', ?1, 'Newest Playbook', 1, 'draft', '{}', '[]', ?2, \
                 NULL, NULL, NULL, 5000, 5000)",
                params![bot_id, sha],
            )?;
            Ok(())
        })
        .expect("seed pages and playbook");

    let (st, library) = send(h.port, "GET", &format!("/api/bots/{bot_id}/library"), None).await;
    assert_eq!(st, StatusCode::OK, "library failed: {library}");
    let entries = library["entries"].as_array().expect("entries array");
    let ids: Vec<&str> = entries
        .iter()
        .map(|e| e["id"].as_str().unwrap_or_default())
        .collect();

    assert_eq!(ids.len(), 50, "library must cap at 50 rows: {ids:?}");
    assert_eq!(ids[0], "pb-newest", "newest playbook must lead: {ids:?}");
    assert_eq!(
        &ids[1..3],
        &["page-048", "page-049"],
        "equal updatedAt must order by id ascending: {ids:?}"
    );
    assert_eq!(ids[3], "page-047");
    assert_eq!(ids[49], "page-001");
    assert!(
        !ids.contains(&"page-000"),
        "oldest row must fall past the cap: {ids:?}"
    );
    assert_eq!(library["total"].as_u64(), Some(50));

    h.stop();
}

#[tokio::test]
async fn all_bots_library_index_aggregates_sorts_and_caps_at_fifty() {
    let h = Harness::start("all-bots").await;

    let (st, created_a) = send(
        h.port,
        "POST",
        "/api/bots",
        Some(&json!({ "slug": "lib-agg-a", "displayName": "Lib Agg Bot A", "kind": "specialist", "role": "ops" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create bot a failed: {created_a}");
    let bot_a = created_a["bot"]["botId"]
        .as_str()
        .expect("botA id")
        .to_string();

    let (st, created_b) = send(
        h.port,
        "POST",
        "/api/bots",
        Some(&json!({ "slug": "lib-agg-b", "displayName": "Lib Agg Bot B", "kind": "specialist", "role": "ops" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create bot b failed: {created_b}");
    let bot_b = created_b["bot"]["botId"]
        .as_str()
        .expect("botB id")
        .to_string();

    h.db()
        .with_conn(|conn| {
            let valid_sha = sha256_lower_hex(b"cross-bot-sealed-playbook");
            conn.execute(
                "INSERT INTO bot_playbooks (playbook_id, bot_id, name, revision, status, parameters_json, \
                 steps_json, playbook_sha256, last_dry_run_status, dry_run_revision, approval_id, \
                 created_at, updated_at) \
                 VALUES (?1, ?2, ?3, 1, 'owner_approved', '{}', '[]', ?4, 'passed', 1, 'appr-agg', 1, ?5)",
                params![
                    "pb-agg-b",
                    bot_b,
                    "Cross-Bot Sealed App",
                    valid_sha,
                    900_000_i64
                ],
            )?;
            conn.execute(
                "INSERT OR IGNORE INTO bot_skills (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at) \
                 VALUES (?1, 'skill-omit', ?2, ?3, 'owner', 999999)",
                params![
                    bot_a,
                    "0".repeat(40),
                    sha256_lower_hex(b"skill-omit-tree")
                ],
            )?;
            for i in 0..55_i64 {
                let target_bot = if i % 2 == 0 { &bot_a } else { &bot_b };
                let page_id = format!("agg-page-{i:03}");
                let sha = sha256_lower_hex(page_id.as_bytes());
                conn.execute(
                    "INSERT INTO bot_pages (page_id, bot_id, owner_id, title, source_kind, current_version, \
                     visibility, allowed_readers_json, bundle_path, compiled_sha256, source_sha256, \
                     data_snapshot_sha256, assets_sha256, style_sha256, compiler_version, created_at, updated_at) \
                     VALUES (?1, ?2, 'local-human', ?3, 'page_blocks_v1', 1, 'private', '[]', ?4, ?5, ?5, ?5, ?5, ?5, \
                     'v1', 1, ?6)",
                    params![
                        page_id,
                        target_bot,
                        format!("Agg Page {i}"),
                        format!("pages/agg-page-{i:03}"),
                        sha,
                        10_000 + i
                    ],
                )?;
            }
            Ok(())
        })
        .expect("seed cross-bot library");

    let (st, library) = send(h.port, "GET", "/api/bots/library", None).await;
    assert_eq!(st, StatusCode::OK, "all-bots library failed: {library}");
    let entries = library["entries"].as_array().expect("entries array");
    assert_eq!(entries.len(), 50, "all-bots index must cap at 50");
    assert_eq!(library["total"].as_u64(), Some(50));
    assert_eq!(library["items"].as_array().map(Vec::len), Some(50));
    for entry in entries {
        assert_library_entry_contract(entry);
    }
    assert_eq!(entries[0]["id"], "pb-agg-b");
    assert_eq!(entries[0]["botId"], bot_b);
    assert_eq!(entries[0]["integrity"], "SEALED");
    assert_eq!(entries[1]["id"], "agg-page-054");
    assert_eq!(entries[1]["botId"], bot_a);
    assert!(
        !entries
            .iter()
            .any(|e| e["id"] == "skill-omit" || e["id"] == "agg-page-000"),
        "skills and overflow oldest entries must be excluded: {library}"
    );

    h.stop();
}
