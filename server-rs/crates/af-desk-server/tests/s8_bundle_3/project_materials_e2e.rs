#![forbid(unsafe_code)]

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::rusqlite::params;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::project_materials::encode_material_id;
use af_desk_server::routes_batch2::{SCOPE_MOBILE_READONLY, SCOPE_MOBILE_STANDARD, SCOPE_QA_NODE};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use chrono::{Duration as ChronoDuration, SecondsFormat, Utc};
use http::header::CACHE_CONTROL;
use http_body_util::{BodyExt, Full};
use hyper::{HeaderMap, Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;

#[path = "../support/material_input.rs"]
mod material_input;

const TOKEN: &str = "project-materials-e2e-token-0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

struct Harness {
    server: RunningServer,
    data_dir: PathBuf,
    root: PathBuf,
    discovery_home: PathBuf,
    discovery_bin: PathBuf,
}

impl Harness {
    async fn start(label: &str, pre_seed_remote: Option<(&str, &str, Vec<&str>)>) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "af-project-materials-{label}-{}-{}-{nanos}",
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

        let port = if let Some((raw_token, scope, project_ids)) = pre_seed_remote {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
            let reserved = listener.local_addr().expect("local addr").port();
            drop(listener);
            write_scoped_mobile_session(&data_dir, reserved, raw_token, scope, &project_ids);
            reserved
        } else {
            0
        };

        let server =
            spawn_harness_server(port, &lock_home, &data_dir, &discovery_home, &discovery_bin)
                .await;
        let fake_cli = root.join("fake-provider.sh");
        write_fake_provider_script(&fake_cli);
        server.set_test_provider_bin(Some(fake_cli));

        Self {
            server,
            data_dir,
            root,
            discovery_home,
            discovery_bin,
        }
    }

    async fn restart(&mut self) {
        let old = std::mem::replace(
            &mut self.server,
            spawn_harness_server(
                0,
                &self.root.join("home-tmp"),
                &self.data_dir,
                &self.discovery_home,
                &self.discovery_bin,
            )
            .await,
        );
        old.shutdown().await;
        let fake_cli = self.root.join("fake-provider.sh");
        self.server.set_test_provider_bin(Some(fake_cli));
    }

    async fn reopen_on_the_same_port(self) -> Self {
        let port = self.port();
        self.server.shutdown().await;
        let server = spawn_harness_server(
            port,
            &self.root.join("home"),
            &self.data_dir,
            &self.discovery_home,
            &self.discovery_bin,
        )
        .await;
        Self { server, ..self }
    }

    fn port(&self) -> u16 {
        self.server.port()
    }

    fn open_db(&self) -> DeskDb {
        DeskDb::open(
            &self.data_dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db")
    }

    async fn pair_token(&self, scope: &str) -> String {
        self.pair_token_for(scope, &[]).await
    }

    async fn pair_token_for(&self, scope: &str, project_ids: &[&str]) -> String {
        let mut issue_payload = json!({
            "allowLoopback": true,
            "scope": scope,
        });
        if !project_ids.is_empty() {
            issue_payload["projectIds"] = json!(project_ids);
        }
        if scope == SCOPE_QA_NODE {
            issue_payload["nodeId"] = json!("qa-node-materials-test");
        }
        let (st, _, issued) = request_with_body(
            self.port(),
            Some(TOKEN),
            Method::POST,
            "/api/network/mobile-pair",
            Some(&issue_payload),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "issue pair: {issued}");
        let code = issued["code"].as_str().expect("code");
        let env_id = issued["environmentId"].as_str().expect("env");
        let mut ex_payload = json!({
            "code": code,
            "deviceName": format!("dev-{scope}"),
            "platform": "ios",
            "scope": scope,
            "env": env_id,
        });
        if scope == SCOPE_QA_NODE {
            ex_payload["nodeId"] = json!("qa-node-materials-test");
        }
        let (ex_st, _, exchanged) = request_with_body(
            self.port(),
            None,
            Method::POST,
            "/api/auth/pair/exchange",
            Some(&ex_payload),
        )
        .await;
        assert_eq!(ex_st, StatusCode::OK, "exchange pair: {exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .expect("sessionToken")
            .to_string()
    }

    async fn shutdown(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

async fn spawn_harness_server(
    port: u16,
    lock_home: &Path,
    data_dir: &Path,
    discovery_home: &Path,
    discovery_bin: &Path,
) -> RunningServer {
    fs::create_dir_all(lock_home).expect("lock home");
    let config = Config {
        port,
        host: "127.0.0.1".to_string(),
        token: TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_home.to_path_buf(),
        data_dir: Some(data_dir.to_path_buf()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.0.0-materials".to_string(),
        instance_id: "materials-e2e-inst".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    spawn_server_with_isolated_discovery(
        config,
        discovery_home.to_path_buf(),
        discovery_bin.to_path_buf(),
        true,
    )
    .await
    .expect("spawn server")
}

fn write_fake_provider_script(script_path: &Path) {
    let body = r#"#!/bin/sh
set -eu
printf '%s\n' '{"type":"thread.started","thread_id":"t-mat"}'
printf '%s\n' '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"ok"}}'
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":5,"output_tokens":5}}'
"#;
    fs::write(script_path, body).expect("write fake provider");
    #[cfg(unix)]
    fs::set_permissions(script_path, fs::Permissions::from_mode(0o755)).expect("chmod provider");
}

fn write_scoped_mobile_session(
    data_dir: &Path,
    port: u16,
    raw_token: &str,
    scope: &str,
    project_ids: &[&str],
) {
    let digest = Sha256::digest(raw_token.as_bytes());
    let mut hash_hex = String::with_capacity(64);
    for b in digest {
        hash_hex.push_str(&format!("{b:02x}"));
    }
    let expires_at =
        (Utc::now() + ChronoDuration::hours(2)).to_rfc3339_opts(SecondsFormat::Secs, true);
    let payload = json!({
        "devices": [{
            "id": "dev-scoped-mat",
            "tokenHash": hash_hex,
            "label": "Scoped Mobile",
            "scope": scope,
            "boundHost": format!("127.0.0.1:{port}"),
            "expiresAt": expires_at,
            "projectIds": project_ids
        }]
    });
    fs::write(
        data_dir.join("remote-access.json"),
        serde_json::to_vec(&payload).expect("serialize remote-access"),
    )
    .expect("write remote-access");
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

async fn request_with_body(
    port: u16,
    token: Option<&str>,
    method: Method,
    path: &str,
    body: Option<&Value>,
) -> (StatusCode, HeaderMap, Value) {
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

    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"));
    if let Some(tok) = token {
        req = req.header("authorization", format!("Bearer {tok}"));
    }
    let payload_bytes = match body {
        Some(v) => {
            req = req.header("content-type", "application/json");
            serde_json::to_vec(v).expect("serialize body")
        }
        None => Vec::new(),
    };
    let resp = sender
        .send_request(
            req.body(Full::new(bytes::Bytes::from(payload_bytes)))
                .expect("build req"),
        )
        .await
        .expect("send req");
    let status = resp.status();
    let headers = resp.headers().clone();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let json_val = serde_json::from_slice(&raw)
        .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&raw).to_string() }));
    (status, headers, json_val)
}

fn db_counts(db: &DeskDb) -> (i64, i64, i64, i64, i64) {
    db.with_conn(|conn| {
        let sessions: i64 = conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?;
        let turns: i64 = conn.query_row("SELECT COUNT(*) FROM turns", [], |r| r.get(0))?;
        let bot_msgs: i64 =
            conn.query_row("SELECT COUNT(*) FROM bot_chat_messages", [], |r| r.get(0))?;
        let room_msgs: i64 =
            conn.query_row("SELECT COUNT(*) FROM p4_room_messages", [], |r| r.get(0))?;
        let home_bindings: i64 =
            conn.query_row("SELECT COUNT(*) FROM home_target_bindings", [], |r| {
                r.get(0)
            })?;
        Ok((sessions, turns, bot_msgs, room_msgs, home_bindings))
    })
    .expect("query db counts")
}

#[tokio::test]
async fn b1_materials_read_api_enforces_security_ordering_cache_and_scopes() {
    let scoped_token = "cds_scoped_materials_token_0123456789abcdef";
    let harness = Harness::start(
        "b1",
        Some((scoped_token, "mobile:standard", vec!["proj-a"])),
    )
    .await;

    let (snap_st, _, snap) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        "/api/snapshot",
        None,
    )
    .await;
    assert_eq!(snap_st, StatusCode::OK, "{snap}");
    assert_eq!(
        snap["capabilities"]["items"]["projects.materials"],
        json!({ "state": "available" })
    );
    assert_eq!(
        snap["capabilities"]["items"]["sessions.material_ref_guard"],
        json!({ "state": "available" })
    );
    assert_eq!(
        snap["capabilities"]["items"]["bots.result_checklists"],
        json!({ "state": "available" })
    );

    let proj_a_dir = harness.root.join("proj-a");
    let proj_b_dir = harness.root.join("proj-b");
    let outside_dir = harness.root.join("outside");
    fs::create_dir_all(proj_a_dir.join("docs")).expect("docs dir");
    fs::create_dir_all(proj_a_dir.join("notes")).expect("notes dir");
    fs::create_dir_all(proj_a_dir.join("src")).expect("src dir");
    fs::create_dir_all(proj_a_dir.join(".git")).expect("git dir");
    fs::create_dir_all(proj_a_dir.join(".agent-flow")).expect("af dir");
    fs::create_dir_all(proj_a_dir.join("certs")).expect("certs dir");
    fs::create_dir_all(&proj_b_dir).expect("proj-b dir");
    fs::create_dir_all(&outside_dir).expect("outside dir");

    let older_bytes = b"# Old Spec\nOlder draft content";
    fs::write(proj_a_dir.join("docs/older.md"), older_bytes).expect("write older");
    tokio::time::sleep(Duration::from_millis(25)).await;
    let notes_bytes = b"Event preparation checklist memo";
    fs::write(proj_a_dir.join("notes/event-memo.md"), notes_bytes).expect("write notes");
    tokio::time::sleep(Duration::from_millis(25)).await;
    let newer_bytes = b"# Launch Draft\nLatest manuscript paragraph";
    fs::write(proj_a_dir.join("docs/draft.md"), newer_bytes).expect("write draft");
    fs::write(proj_a_dir.join("src/main.rs"), b"fn main() {}\n").expect("write code");
    fs::write(proj_a_dir.join("binary.bin"), b"\x00\x01\x02\x03").expect("write bin");
    fs::write(proj_a_dir.join(".env"), b"SECRET=1").expect("write .env");
    fs::write(proj_a_dir.join(".env.local"), b"SECRET=2").expect("write .env.local");
    fs::write(proj_a_dir.join(".git/config"), b"[core]\n").expect("write .git/config");
    fs::write(proj_a_dir.join(".agent-flow/state.json"), b"{}").expect("write .agent-flow");
    fs::write(proj_a_dir.join("certs/server.pem"), b"PRIVATE").expect("write pem");
    fs::write(outside_dir.join("escape.txt"), b"outside secret").expect("write outside");
    fs::write(proj_b_dir.join("secret-b.md"), b"# Project B Doc").expect("write proj-b");

    #[cfg(unix)]
    {
        symlink(
            outside_dir.join("escape.txt"),
            proj_a_dir.join("docs/link-escape.md"),
        )
        .expect("create file symlink");
        symlink(&outside_dir, proj_a_dir.join("linked-dir")).expect("create dir symlink");
    }

    for (id, name, dir) in [
        ("proj-a", "Alpha", &proj_a_dir),
        ("proj-b", "Beta", &proj_b_dir),
    ] {
        let (st, _, body) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::POST,
            "/api/projects",
            Some(&json!({ "id": id, "name": name, "path": dir.display().to_string() })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "create {id}: {body}");
    }

    let (st, headers, listed) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        "/api/projects/proj-a/materials?limit=20",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{listed}");
    assert_eq!(
        headers.get(CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let items = listed["items"].as_array().expect("items array");
    let rels: Vec<&str> = items
        .iter()
        .filter_map(|it| it["relPath"].as_str())
        .collect();
    assert!(rels.contains(&"docs/draft.md"), "{rels:?}");
    assert!(rels.contains(&"docs/older.md"), "{rels:?}");
    assert!(rels.contains(&"notes/event-memo.md"), "{rels:?}");
    assert!(rels.contains(&"src/main.rs"), "{rels:?}");
    for forbidden in [
        ".env",
        ".env.local",
        ".git/config",
        ".agent-flow/state.json",
        "certs/server.pem",
        "docs/link-escape.md",
        "linked-dir/escape.txt",
    ] {
        assert!(
            !rels.contains(&forbidden),
            "must exclude {forbidden}: {rels:?}"
        );
    }

    let draft_idx = rels
        .iter()
        .position(|r| *r == "docs/draft.md")
        .expect("draft idx");
    let older_idx = rels
        .iter()
        .position(|r| *r == "docs/older.md")
        .expect("older idx");
    assert!(draft_idx < older_idx, "expected mtime DESC order: {rels:?}");

    let draft_item = &items[draft_idx];
    assert_eq!(draft_item["kind"], json!("document"));
    assert_eq!(draft_item["sha256"], json!(sha256_hex(newer_bytes)));
    let draft_id = draft_item["materialId"].as_str().expect("materialId");

    let (det_st, det_headers, detail) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        &format!("/api/projects/proj-a/materials/{draft_id}?forSend=false"),
        None,
    )
    .await;
    assert_eq!(det_st, StatusCode::OK, "{detail}");
    assert_eq!(
        det_headers.get(CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(detail["previewAvailable"], json!(true));
    assert_eq!(
        detail["content"],
        json!("# Launch Draft\nLatest manuscript paragraph")
    );
    assert_eq!(detail["sha256"], json!(sha256_hex(newer_bytes)));

    let bin_id = encode_material_id("binary.bin");
    let (bin_st, _, bin_detail) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        &format!("/api/projects/proj-a/materials/{bin_id}"),
        None,
    )
    .await;
    assert_eq!(bin_st, StatusCode::OK, "{bin_detail}");
    assert_eq!(bin_detail["previewAvailable"], json!(false));
    assert!(bin_detail["content"].is_null());

    for forbidden_rel in [
        ".env",
        ".env.local",
        ".git/config",
        ".agent-flow/state.json",
        "certs/server.pem",
        "../outside/escape.txt",
    ] {
        let encoded = encode_material_id(forbidden_rel);
        let (fst, _, fbody) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::GET,
            &format!("/api/projects/proj-a/materials/{encoded}"),
            None,
        )
        .await;
        assert_eq!(fst, StatusCode::FORBIDDEN, "{forbidden_rel}: {fbody}");
        assert_eq!(fbody["error"]["code"], json!("material_permission_denied"));
    }

    #[cfg(unix)]
    for symlink_rel in ["docs/link-escape.md", "linked-dir/escape.txt"] {
        let encoded = encode_material_id(symlink_rel);
        let (sst, _, sbody) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::GET,
            &format!("/api/projects/proj-a/materials/{encoded}"),
            None,
        )
        .await;
        assert_eq!(sst, StatusCode::FORBIDDEN, "{symlink_rel}: {sbody}");
        assert_eq!(sbody["error"]["code"], json!("material_permission_denied"));
    }

    let (mob_ok_st, mob_ok_headers, mob_ok_body) = request_with_body(
        harness.port(),
        Some(scoped_token),
        Method::GET,
        "/api/projects/proj-a/materials",
        None,
    )
    .await;
    assert_eq!(mob_ok_st, StatusCode::OK, "{mob_ok_body}");
    assert_eq!(
        mob_ok_headers
            .get(CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );

    let (mob_forbid_st, _, mob_forbid_body) = request_with_body(
        harness.port(),
        Some(scoped_token),
        Method::GET,
        "/api/projects/proj-b/materials",
        None,
    )
    .await;
    assert_eq!(mob_forbid_st, StatusCode::FORBIDDEN, "{mob_forbid_body}");
    assert_eq!(mob_forbid_body["error"]["code"], json!("project_forbidden"));

    for denied_fs in ["/api/files", "/api/directories", "/api/fs"] {
        let (fs_st, _, fs_body) = request_with_body(
            harness.port(),
            Some(scoped_token),
            Method::GET,
            denied_fs,
            None,
        )
        .await;
        assert_eq!(fs_st, StatusCode::FORBIDDEN, "{denied_fs}: {fs_body}");
    }

    let ro_token = harness.pair_token(SCOPE_MOBILE_READONLY).await;
    let (ro_read_st, _, ro_read_body) = request_with_body(
        harness.port(),
        Some(&ro_token),
        Method::GET,
        &format!("/api/projects/proj-a/materials/{draft_id}?forSend=false"),
        None,
    )
    .await;
    assert_eq!(ro_read_st, StatusCode::OK, "{ro_read_body}");

    let (ro_send_st, _, ro_send_body) = request_with_body(
        harness.port(),
        Some(&ro_token),
        Method::GET,
        &format!("/api/projects/proj-a/materials/{draft_id}?forSend=true"),
        None,
    )
    .await;
    assert_eq!(ro_send_st, StatusCode::FORBIDDEN, "{ro_send_body}");
    assert_eq!(ro_send_body["error"]["code"], json!("readonly_forbidden"));

    let qa_token = harness.pair_token(SCOPE_QA_NODE).await;
    let (qa_st, _, qa_body) = request_with_body(
        harness.port(),
        Some(&qa_token),
        Method::GET,
        "/api/projects/proj-a/materials",
        None,
    )
    .await;
    assert_eq!(qa_st, StatusCode::FORBIDDEN, "{qa_body}");
    assert_eq!(qa_body["error"]["code"], json!("forbidden"));

    let (sessions, turns, bot_msgs, room_msgs, home_bindings) = db_counts(&harness.open_db());
    assert_eq!(
        (sessions, turns, bot_msgs, room_msgs, home_bindings),
        (0, 0, 0, 0, 0)
    );

    harness.shutdown().await;
}

#[tokio::test]
async fn a_phone_limited_to_a_project_stays_limited_after_a_restart() {
    let mut harness = Harness::start("limit-restart", None).await;
    for id in ["proj-a", "proj-b"] {
        let dir = harness.root.join(id);
        fs::create_dir_all(&dir).expect("project dir");
        let (status, _, made) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::POST,
            "/api/projects",
            Some(&json!({ "id": id, "name": id, "path": dir.display().to_string() })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
    }
    let mut phones = Vec::new();
    for scope in [SCOPE_MOBILE_STANDARD, SCOPE_MOBILE_READONLY] {
        for (limit, other_project) in [
            (vec!["proj-a"], StatusCode::FORBIDDEN),
            (Vec::new(), StatusCode::OK),
        ] {
            let token = harness.pair_token_for(scope, &limit).await;
            phones.push((format!("{scope} {limit:?}"), token, other_project));
        }
    }

    for restarted in [false, true] {
        if restarted {
            harness = harness.reopen_on_the_same_port().await;
        }
        for (phone, token, other_project) in &phones {
            for (project, expected) in [("proj-a", StatusCode::OK), ("proj-b", *other_project)] {
                let (status, _, body) = request_with_body(
                    harness.port(),
                    Some(token),
                    Method::GET,
                    &format!("/api/projects/{project}/materials"),
                    None,
                )
                .await;
                assert_eq!(
                    status, expected,
                    "{phone} {project} restarted: {restarted} {body}"
                );
            }
        }
    }
    harness.shutdown().await;
}

#[tokio::test]
async fn b3_material_ref_guard_enforces_five_step_verification_across_all_five_routes() {
    let scoped_token = "cds_scoped_guard_token_0123456789abcdef";
    let harness = Harness::start(
        "b3",
        Some((scoped_token, "mobile:standard", vec!["proj-a"])),
    )
    .await;

    let proj_a_dir = harness.root.join("proj-a");
    let proj_b_dir = harness.root.join("proj-b");
    fs::create_dir_all(proj_a_dir.join("docs")).expect("proj-a docs");
    fs::create_dir_all(proj_a_dir.join("src")).expect("proj-a src");
    fs::create_dir_all(proj_b_dir.join("docs")).expect("proj-b docs");

    let doc_bytes = b"# Event Proposal\nOutline for spring workshop";
    let doc_path = proj_a_dir.join("docs/draft.md");
    fs::write(&doc_path, doc_bytes).expect("write draft");
    let gone_path = proj_a_dir.join("docs/removed.md");
    fs::write(&gone_path, b"# Temp\nto be deleted").expect("write removed");
    let gone_sha = sha256_hex(b"# Temp\nto be deleted");
    fs::remove_file(&gone_path).expect("remove file");
    fs::write(proj_a_dir.join(".env"), b"TOKEN=secret").expect("write env");
    fs::write(proj_b_dir.join("docs/other.md"), b"# Other Project Doc").expect("write other");

    for (id, name, dir) in [
        ("proj-a", "Alpha", &proj_a_dir),
        ("proj-b", "Beta", &proj_b_dir),
    ] {
        let (st, _, body) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::POST,
            "/api/projects",
            Some(&json!({ "id": id, "name": name, "path": dir.display().to_string() })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "create {id}: {body}");
    }

    let (st, _, bot_a) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/bots",
        Some(&json!({
            "botId": "bot-a",
            "slug": "bot-a",
            "displayName": "Alpha Bot",
            "role": "general",
            "agentHarness": "codex",
            "projectId": "proj-a"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_a}");

    let (st, _, bot_b) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/bots",
        Some(&json!({
            "botId": "bot-b",
            "slug": "bot-b",
            "displayName": "Beta Bot",
            "role": "general",
            "agentHarness": "codex",
            "projectId": "proj-b"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_b}");

    let (st, _, room_a) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/bots/rooms",
        Some(&json!({
            "roomId": "room-a",
            "name": "Alpha Room",
            "mode": "coordinator",
            "members": ["bot-a"],
            "autoRun": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{room_a}");

    let (st, _, room_b) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/bots/rooms",
        Some(&json!({
            "roomId": "room-b",
            "name": "Beta Room",
            "mode": "coordinator",
            "members": ["bot-b"],
            "autoRun": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{room_b}");

    let (st, _, room_mixed) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/bots/rooms",
        Some(&json!({
            "roomId": "room-mixed",
            "name": "Mixed Room",
            "mode": "coordinator",
            "members": ["bot-a", "bot-b"],
            "autoRun": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{room_mixed}");

    let (st, _, sess_a_resp) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/sessions",
        Some(&json!({
            "projectId": "proj-a",
            "role": "agent",
            "provider": "codex",
            "purpose": "alpha session"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_a_resp}");
    let sess_a = sess_a_resp["sessionId"]
        .as_str()
        .expect("sess_a")
        .to_string();

    let (st, _, sess_b_resp) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/sessions",
        Some(&json!({
            "projectId": "proj-b",
            "role": "agent",
            "provider": "codex",
            "purpose": "beta session"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_b_resp}");
    let sess_b = sess_b_resp["sessionId"]
        .as_str()
        .expect("sess_b")
        .to_string();

    let (st, _, sess_unbound_resp) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/sessions",
        Some(&json!({
            "role": "worker",
            "provider": "codex",
            "purpose": "unbound session"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_unbound_resp}");
    let sess_unbound = sess_unbound_resp["sessionId"]
        .as_str()
        .expect("sess_unbound")
        .to_string();

    let doc_id = encode_material_id("docs/draft.md");
    let doc_sha = sha256_hex(doc_bytes);
    let valid_ref = json!({
        "id": doc_id,
        "projectId": "proj-a",
        "sha256": doc_sha,
        "kind": "document"
    });
    let env_ref = json!({
        "id": encode_material_id(".env"),
        "projectId": "proj-a",
        "sha256": sha256_hex(b"TOKEN=secret"),
        "kind": "other"
    });
    let gone_ref = json!({
        "id": encode_material_id("docs/removed.md"),
        "projectId": "proj-a",
        "sha256": gone_sha,
        "kind": "document"
    });
    let stale_sha_ref = json!({
        "id": doc_id,
        "projectId": "proj-a",
        "sha256": sha256_hex(b"stale bytes"),
        "kind": "document"
    });
    let forged_kind_ref = json!({
        "id": doc_id,
        "projectId": "proj-a",
        "sha256": doc_sha,
        "kind": "code"
    });
    let proj_b_ref = json!({
        "id": encode_material_id("docs/other.md"),
        "projectId": "proj-b",
        "sha256": sha256_hex(b"# Other Project Doc"),
        "kind": "document"
    });

    let baseline = db_counts(&harness.open_db());

    af_desk_server::test_support::set_test_material_ref_guard_disabled(&harness.server, true);
    for malformed_ref in [
        json!("not-an-object"),
        json!({ "id": doc_id, "projectId": "proj-a", "kind": "document" }),
    ] {
        let (unavail_st, _, unavail_resp) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::POST,
            "/api/sessions",
            Some(&json!({
                "projectId": "proj-a",
                "role": "agent",
                "provider": "codex",
                "purpose": "Summarize event draft",
                "materialRef": malformed_ref
            })),
        )
        .await;
        assert_eq!(
            unavail_st,
            StatusCode::SERVICE_UNAVAILABLE,
            "{unavail_resp}"
        );
        assert_eq!(
            unavail_resp["error"]["code"],
            json!("capability_unavailable")
        );
        assert_eq!(
            unavail_resp["error"]["capability"],
            json!("sessions.material_ref_guard")
        );
        assert_eq!(unavail_resp["error"]["reason"], json!("disabled"));
    }
    af_desk_server::test_support::set_test_material_ref_guard_disabled(&harness.server, false);
    assert_eq!(db_counts(&harness.open_db()), baseline);

    for bad_material_ref in [
        json!("not-an-object"),
        json!({ "id": doc_id, "projectId": "proj-a", "kind": "document" }),
        json!({
            "id": doc_id,
            "projectId": "proj-a",
            "sha256": "not-64-hex",
            "kind": "document"
        }),
    ] {
        let (bad_st, _, bad_resp) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::POST,
            "/api/sessions",
            Some(&json!({
                "projectId": "proj-a",
                "role": "agent",
                "provider": "codex",
                "purpose": "Summarize event draft",
                "materialRef": bad_material_ref
            })),
        )
        .await;
        assert_eq!(bad_st, StatusCode::BAD_REQUEST, "{bad_resp}");
        assert_eq!(bad_resp["error"]["code"], json!("invalid_material_ref"));
    }
    assert_eq!(db_counts(&harness.open_db()), baseline);

    let sess_a_messages_path = format!("/api/sessions/{sess_a}/messages");
    let routes_under_test: Vec<(&str, Value, Value, Value)> = vec![
        (
            "/api/sessions",
            json!({
                "projectId": "proj-a",
                "role": "agent",
                "provider": "codex",
                "purpose": "Summarize event draft"
            }),
            json!({
                "projectId": "proj-b",
                "role": "agent",
                "provider": "codex",
                "purpose": "Summarize event draft"
            }),
            json!({
                "projectId": "proj-a",
                "role": "agent",
                "provider": "codex",
                "purpose": "이 원고로 코드 변경하고 PR 검토해줘"
            }),
        ),
        (
            sess_a_messages_path.as_str(),
            json!({ "content": "이 초안 문단을 다듬어줘" }),
            json!({ "content": "이 초안 문단을 다듬어줘", "projectId": "proj-b" }),
            json!({ "content": "이 원고로 코드 변경하고 PR 검토해줘" }),
        ),
        (
            "/api/orchestration/home/project-request",
            json!({
                "content": "이 행사 초안을 정리해줘",
                "targetProjectId": "proj-a"
            }),
            json!({
                "content": "이 행사 초안을 정리해줘",
                "targetProjectId": "proj-b"
            }),
            json!({
                "content": "이 원고로 코드 변경하고 PR 검토해줘",
                "targetProjectId": "proj-a"
            }),
        ),
        (
            "/api/bots/bot-a/messages",
            json!({ "content": "이 초안을 요약해줘", "autoRun": false }),
            json!({ "content": "이 초안을 요약해줘", "autoRun": false, "projectId": "proj-b" }),
            json!({ "content": "이 원고로 코드 변경하고 PR 검토해줘", "autoRun": false }),
        ),
        (
            "/api/bots/rooms/room-a/messages",
            json!({ "content": "이 초안을 함께 검토해줘", "autoRun": false }),
            json!({ "content": "이 초안을 함께 검토해줘", "autoRun": false, "projectId": "proj-b" }),
            json!({ "content": "이 원고로 코드 변경하고 PR 검토해줘", "autoRun": false }),
        ),
        (
            "/api/rooms/room-a/messages",
            json!({ "content": "이 초안을 함께 검토해줘", "autoRun": false }),
            json!({ "content": "이 초안을 함께 검토해줘", "autoRun": false, "projectId": "proj-b" }),
            json!({ "content": "이 원고로 코드 변경하고 PR 검토해줘", "autoRun": false }),
        ),
    ];

    for (path, base_ok, base_mismatch, base_req_mismatch) in &routes_under_test {
        let mut body_env = base_ok.clone();
        body_env["materialRef"] = env_ref.clone();
        let (st, _, resp) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::POST,
            path,
            Some(&body_env),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{path} env: {resp}");
        assert_eq!(resp["error"]["code"], json!("material_permission_denied"));

        let mut body_forbid = base_ok.clone();
        body_forbid["materialRef"] = proj_b_ref.clone();
        let (st, _, resp) = request_with_body(
            harness.port(),
            Some(scoped_token),
            Method::POST,
            path,
            Some(&body_forbid),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{path} scoped: {resp}");
        assert_eq!(resp["error"]["code"], json!("project_forbidden"));

        let mut body_gone = base_ok.clone();
        body_gone["materialRef"] = gone_ref.clone();
        let (st, _, resp) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::POST,
            path,
            Some(&body_gone),
        )
        .await;
        assert_eq!(st, StatusCode::GONE, "{path} gone: {resp}");
        assert_eq!(resp["error"]["code"], json!("material_unavailable"));

        let mut body_stale = base_ok.clone();
        body_stale["materialRef"] = stale_sha_ref.clone();
        let (st, _, resp) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::POST,
            path,
            Some(&body_stale),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{path} stale sha: {resp}");
        assert_eq!(resp["error"]["code"], json!("material_version_mismatch"));

        let mut body_forged = base_ok.clone();
        body_forged["materialRef"] = forged_kind_ref.clone();
        let (st, _, resp) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::POST,
            path,
            Some(&body_forged),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{path} forged kind: {resp}");
        assert_eq!(resp["error"]["code"], json!("material_version_mismatch"));

        let mut body_recip = base_mismatch.clone();
        body_recip["materialRef"] = valid_ref.clone();
        let (st, _, resp) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::POST,
            path,
            Some(&body_recip),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{path} recipient: {resp}");
        assert_eq!(resp["error"]["code"], json!("material_recipient_mismatch"));

        let mut body_req = base_req_mismatch.clone();
        body_req["materialRef"] = valid_ref.clone();
        let (st, _, resp) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::POST,
            path,
            Some(&body_req),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{path} req mismatch: {resp}");
        assert_eq!(resp["error"]["code"], json!("material_request_mismatch"));

        assert_eq!(
            db_counts(&harness.open_db()),
            baseline,
            "rejections on {path} must leave 0 side effects"
        );
    }

    for (path, body) in [
        (
            "/api/rooms/room-a/messages",
            json!({
                "body": "이 원고로 코드 변경하고 PR 검토해줘",
                "autoRun": false,
                "materialRef": valid_ref
            }),
        ),
        (
            "/api/bots/rooms/room-a/messages",
            json!({
                "body": "이 원고로 코드 변경하고 PR 검토해줘",
                "autoRun": false,
                "materialRef": valid_ref
            }),
        ),
    ] {
        let (st, _, resp) =
            request_with_body(harness.port(), Some(TOKEN), Method::POST, path, Some(&body)).await;
        assert_eq!(st, StatusCode::CONFLICT, "{path} body step 5: {resp}");
        assert_eq!(resp["error"]["code"], json!("material_request_mismatch"));
    }
    assert_eq!(db_counts(&harness.open_db()), baseline);

    for (path, body) in [
        (
            format!("/api/sessions/{sess_b}/messages"),
            json!({ "content": "요약해줘", "materialRef": valid_ref }),
        ),
        (
            format!("/api/sessions/{sess_unbound}/messages"),
            json!({ "content": "요약해줘", "materialRef": valid_ref }),
        ),
        (
            "/api/bots/bot-b/messages".to_string(),
            json!({ "content": "요약해줘", "autoRun": false, "materialRef": valid_ref }),
        ),
        (
            "/api/bots/rooms/room-b/messages".to_string(),
            json!({ "content": "요약해줘", "autoRun": false, "materialRef": valid_ref }),
        ),
        (
            "/api/bots/rooms/room-mixed/messages".to_string(),
            json!({ "content": "요약해줘", "autoRun": false, "materialRef": valid_ref }),
        ),
        (
            "/api/rooms/room-mixed/messages".to_string(),
            json!({
                "content": "요약해줘",
                "autoRun": false,
                "replyTarget": { "mode": "all" },
                "materialRef": valid_ref
            }),
        ),
        (
            "/api/bots/rooms/room-mixed/messages".to_string(),
            json!({
                "content": "요약해줘",
                "autoRun": false,
                "replyTarget": { "mode": "all" },
                "targetBotId": "bot-a",
                "materialRef": valid_ref
            }),
        ),
        (
            "/api/bots/rooms/room-mixed/messages".to_string(),
            json!({
                "content": "@bot-b 요약해줘",
                "autoRun": false,
                "targetBotId": "bot-a",
                "materialRef": valid_ref
            }),
        ),
        (
            "/api/bots/rooms/room-mixed/messages".to_string(),
            json!({
                "content": "요약해줘",
                "autoRun": false,
                "handoffToBotId": "bot-a",
                "materialRef": valid_ref
            }),
        ),
        (
            "/api/bots/rooms/room-mixed/messages".to_string(),
            json!({
                "content": "요약해줘",
                "autoRun": false,
                "replyTarget": { "mode": "bot", "botId": "bot-a" },
                "deepDrill": true,
                "materialRef": valid_ref
            }),
        ),
        (
            "/api/bots/rooms/room-mixed/messages".to_string(),
            json!({
                "content": "요약해줘",
                "autoRun": false,
                "replyTarget": { "mode": "bot", "botId": "bot-a" },
                "targetBotId": "bot-b",
                "materialRef": valid_ref
            }),
        ),
    ] {
        let (st, _, resp) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::POST,
            &path,
            Some(&body),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{path}: {resp}");
        assert_eq!(resp["error"]["code"], json!("material_recipient_mismatch"));
    }
    assert_eq!(db_counts(&harness.open_db()), baseline);

    fs::write(
        &doc_path,
        b"# Event Proposal\nModified on disk right before send",
    )
    .expect("modify draft");
    let (drift_st, _, drift_resp) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/sessions",
        Some(&json!({
            "projectId": "proj-a",
            "role": "agent",
            "provider": "codex",
            "purpose": "Summarize event draft",
            "materialRef": valid_ref
        })),
    )
    .await;
    assert_eq!(drift_st, StatusCode::CONFLICT, "{drift_resp}");
    assert_eq!(
        drift_resp["error"]["code"],
        json!("material_version_mismatch")
    );
    assert_eq!(db_counts(&harness.open_db()), baseline);

    let fresh_sha = sha256_hex(b"# Event Proposal\nModified on disk right before send");
    let fresh_ref = json!({
        "id": doc_id,
        "projectId": "proj-a",
        "sha256": fresh_sha,
        "kind": "document"
    });

    let (pm_st, _, pm_body) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/orchestration/projects/proj-a/pm",
        Some(&json!({ "provider": "codex" })),
    )
    .await;
    assert_eq!(pm_st, StatusCode::OK, "{pm_body}");

    for (path, payload) in [
        (
            "/api/sessions".to_string(),
            json!({
                "projectId": "proj-a",
                "role": "agent",
                "provider": "codex",
                "purpose": "Summarize updated draft",
                "materialRef": fresh_ref
            }),
        ),
        (
            format!("/api/sessions/{sess_a}/messages"),
            json!({ "content": "이 초안 문단을 다듬어줘", "materialRef": fresh_ref }),
        ),
        (
            "/api/orchestration/home/project-request".to_string(),
            json!({
                "content": "이 행사 초안을 정리해줘",
                "targetProjectId": "proj-a",
                "materialRef": fresh_ref
            }),
        ),
        (
            "/api/bots/bot-a/messages".to_string(),
            json!({ "content": "이 초안을 요약해줘", "autoRun": false, "materialRef": fresh_ref }),
        ),
        (
            "/api/bots/rooms/room-a/messages".to_string(),
            json!({ "content": "이 초안을 함께 검토해줘", "autoRun": false, "materialRef": fresh_ref }),
        ),
        (
            "/api/rooms/room-a/messages".to_string(),
            json!({ "content": "별칭 경로로 초안 검토해줘", "autoRun": false, "materialRef": fresh_ref }),
        ),
        (
            "/api/bots/rooms/room-mixed/messages".to_string(),
            json!({
                "content": "단일 봇 지정으로 초안 검토해줘",
                "autoRun": false,
                "replyTarget": { "mode": "bot", "botId": "bot-a" },
                "materialRef": fresh_ref
            }),
        ),
    ] {
        let (st, _, resp) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::POST,
            &path,
            Some(&payload),
        )
        .await;
        assert!(
            st.is_success(),
            "expected valid materialRef accepted on {path}: {st} {resp}"
        );
    }

    harness.shutdown().await;
}

#[tokio::test]
async fn b2_bot_result_checklists_persist_without_approvals_and_enforce_guards() {
    let scoped_token = "cds_scoped_checklist_token_0123456789abcdef";
    let mut harness = Harness::start(
        "b2",
        Some((scoped_token, "mobile:standard", vec!["proj-a"])),
    )
    .await;

    let proj_a_dir = harness.root.join("proj-a");
    let proj_b_dir = harness.root.join("proj-b");
    fs::create_dir_all(&proj_a_dir).expect("proj-a");
    fs::create_dir_all(&proj_b_dir).expect("proj-b");
    for (id, name, dir) in [
        ("proj-a", "Alpha", &proj_a_dir),
        ("proj-b", "Beta", &proj_b_dir),
    ] {
        let (st, _, body) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::POST,
            "/api/projects",
            Some(&json!({ "id": id, "name": name, "path": dir.display().to_string() })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{body}");
    }

    for (bid, slug, pid) in [("bot-a", "bot-a", "proj-a"), ("bot-b", "bot-b", "proj-b")] {
        let (st, _, body) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::POST,
            "/api/bots",
            Some(&json!({
                "botId": bid,
                "slug": slug,
                "displayName": bid,
                "role": "general",
                "agentHarness": "codex",
                "projectId": pid
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{body}");
    }

    {
        let db = harness.open_db();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
                 VALUES ('conv-a-1', 'bot-a', 'Event Prep', 1000, 1000)",
                [],
            )?;
            conn.execute(
                "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
                 VALUES ('conv-a-2', 'bot-a', 'Second Thread', 1000, 1000)",
                [],
            )?;
            conn.execute(
                "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
                 VALUES ('conv-b-1', 'bot-b', 'Other Bot', 1000, 1000)",
                [],
            )?;
            Ok(())
        })
        .expect("seed conversations");
    }

    let (missing_st, _, _) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        "/api/bots/bot-does-not-exist/result-checklists/blk-1",
        None,
    )
    .await;
    assert_eq!(missing_st, StatusCode::NOT_FOUND);

    let (empty_st, empty_headers, empty_body) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        "/api/bots/bot-a/result-checklists/blk-event-1",
        None,
    )
    .await;
    assert_eq!(empty_st, StatusCode::OK, "{empty_body}");
    assert_eq!(
        empty_headers
            .get(CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(empty_body["isRunDoneTruth"], json!(false));
    assert_eq!(empty_body["createsApproval"], json!(false));
    assert_eq!(empty_body["items"], json!([]));

    let (patch_st, patch_headers, patched) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::PATCH,
        "/api/bots/bot-a/result-checklists/blk-event-1/items/item-venue",
        Some(&json!({ "checked": true, "conversationId": "conv-a-1" })),
    )
    .await;
    assert_eq!(patch_st, StatusCode::OK, "{patched}");
    assert_eq!(
        patch_headers
            .get(CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(patched["isRunDoneTruth"], json!(false));
    assert_eq!(patched["createsApproval"], json!(false));
    assert_eq!(patched["conversationId"], json!("conv-a-1"));
    assert_eq!(patched["items"][0]["itemId"], json!("item-venue"));
    assert_eq!(patched["items"][0]["checked"], json!(true));
    assert!(patched["items"][0]["updatedAt"].as_str().is_some());
    assert!(patched["items"][0].get("updatedByActor").is_none());
    assert_eq!(patched["items"][0].as_object().expect("item obj").len(), 3);

    let (extra_field_st, _, extra_body) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::PATCH,
        "/api/bots/bot-a/result-checklists/blk-event-1/items/item-venue",
        Some(&json!({ "checked": false, "label": "unpersisted" })),
    )
    .await;
    assert_eq!(extra_field_st, StatusCode::BAD_REQUEST, "{extra_body}");
    assert_eq!(
        extra_body["error"]["code"],
        json!("invalid_checklist_input")
    );

    let bad_long = "a".repeat(129);
    for bad_path in [
        format!("/api/bots/bot-a/result-checklists/{bad_long}"),
        "/api/bots/bot-a/result-checklists/bad%20space".to_string(),
        "/api/bots/bot-a/result-checklists/blk-event-1/items/bad!item".to_string(),
    ] {
        let method = if bad_path.contains("/items/") {
            Method::PATCH
        } else {
            Method::GET
        };
        let body = if method == Method::PATCH {
            Some(json!({ "checked": true }))
        } else {
            None
        };
        let (st, _, resp) = request_with_body(
            harness.port(),
            Some(TOKEN),
            method,
            &bad_path,
            body.as_ref(),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_path}: {resp}");
        assert_eq!(resp["error"]["code"], json!("invalid_checklist_input"));
    }

    for bad_conv in ["conv-a-2", "conv-b-1", "conv-unknown"] {
        let (st, _, resp) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::PATCH,
            "/api/bots/bot-a/result-checklists/blk-event-1/items/item-catering",
            Some(&json!({ "checked": true, "conversationId": bad_conv })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{bad_conv}: {resp}");
        assert_eq!(
            resp["error"]["code"],
            json!("checklist_conversation_mismatch")
        );
    }

    let (scoped_ok_st, _, _) = request_with_body(
        harness.port(),
        Some(scoped_token),
        Method::PATCH,
        "/api/bots/bot-a/result-checklists/blk-event-1/items/item-sound",
        Some(&json!({ "checked": true, "conversationId": "conv-a-1" })),
    )
    .await;
    assert_eq!(scoped_ok_st, StatusCode::OK);

    let (scoped_forbid_st, _, scoped_forbid_body) = request_with_body(
        harness.port(),
        Some(scoped_token),
        Method::PATCH,
        "/api/bots/bot-b/result-checklists/blk-b-1/items/item-1",
        Some(&json!({ "checked": true })),
    )
    .await;
    assert_eq!(
        scoped_forbid_st,
        StatusCode::FORBIDDEN,
        "{scoped_forbid_body}"
    );
    assert_eq!(
        scoped_forbid_body["error"]["code"],
        json!("project_forbidden")
    );

    let ro_token = harness.pair_token(SCOPE_MOBILE_READONLY).await;
    let (ro_get_st, _, _) = request_with_body(
        harness.port(),
        Some(&ro_token),
        Method::GET,
        "/api/bots/bot-a/result-checklists/blk-event-1",
        None,
    )
    .await;
    assert_eq!(ro_get_st, StatusCode::OK);

    let (ro_patch_st, _, ro_patch_body) = request_with_body(
        harness.port(),
        Some(&ro_token),
        Method::PATCH,
        "/api/bots/bot-a/result-checklists/blk-event-1/items/item-venue",
        Some(&json!({ "checked": false })),
    )
    .await;
    assert_eq!(ro_patch_st, StatusCode::FORBIDDEN, "{ro_patch_body}");
    assert_eq!(ro_patch_body["error"]["code"], json!("readonly_forbidden"));

    for idx in 0..100 {
        let (st, _, resp) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::PATCH,
            &format!("/api/bots/bot-a/result-checklists/blk-cap/items/i-{idx:03}"),
            Some(&json!({ "checked": idx % 2 == 0 })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "idx {idx}: {resp}");
    }
    let (update_existing_st, _, _) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::PATCH,
        "/api/bots/bot-a/result-checklists/blk-cap/items/i-000",
        Some(&json!({ "checked": false })),
    )
    .await;
    assert_eq!(update_existing_st, StatusCode::OK);

    let (overflow_st, _, overflow_body) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::PATCH,
        "/api/bots/bot-a/result-checklists/blk-cap/items/i-100",
        Some(&json!({ "checked": true })),
    )
    .await;
    assert_eq!(overflow_st, StatusCode::BAD_REQUEST, "{overflow_body}");
    assert_eq!(
        overflow_body["error"]["code"],
        json!("invalid_checklist_input")
    );

    let approval_count_before: i64 = harness
        .open_db()
        .with_conn(|conn| {
            conn.query_row("SELECT COUNT(*) FROM bot_approvals", [], |r| r.get(0))
                .map_err(af_desk_db::DbError::from)
        })
        .expect("count approvals");
    assert_eq!(approval_count_before, 0);

    {
        let db = harness.open_db();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_approvals
                 (approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at)
                 VALUES ('apr-blk-1', 'bot-a', 'run-1', 'act-1', 'send', 0, 0, ?1, 1, 'pending', 1000, 2000)",
                params![sha256_hex(b"approval")],
            )?;
            conn.execute(
                "INSERT INTO bot_genui_blocks
                 (bot_id, block_id, run_id, conversation_id, kind, block_json, status, created_at, updated_at)
                 VALUES ('bot-a', 'genui-apr-1', 'run-1', 'conv-a-1', 'approval_card', '{\"kind\":\"approval_card\"}', 'open', 1000, 1000)",
                [],
            )?;
            Ok(())
        })
        .expect("seed approval blocks");
    }

    for conflict_block in ["apr-blk-1", "genui-apr-1"] {
        let (cst, _, cbody) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::PATCH,
            &format!("/api/bots/bot-a/result-checklists/{conflict_block}/items/i-1"),
            Some(&json!({ "checked": true })),
        )
        .await;
        assert_eq!(cst, StatusCode::CONFLICT, "{conflict_block}: {cbody}");
        assert_eq!(
            cbody["error"]["code"],
            json!("checklist_approval_block_conflict")
        );
    }

    let (st, _, archived_bot_body) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/bots",
        Some(&json!({
            "botId": "bot-archived",
            "slug": "bot-archived",
            "displayName": "Archived Bot",
            "role": "general",
            "agentHarness": "codex",
            "projectId": "proj-a"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{archived_bot_body}");
    harness
        .open_db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET state = 'archived' WHERE bot_id = 'bot-archived'",
                [],
            )?;
            Ok(())
        })
        .expect("archive bot");

    let (arch_st, _, arch_body) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::PATCH,
        "/api/bots/bot-archived/result-checklists/blk-archived/items/item-1",
        Some(&json!({ "checked": true })),
    )
    .await;
    assert_eq!(arch_st, StatusCode::CONFLICT, "{arch_body}");
    assert_eq!(arch_body["error"]["code"], json!("bot_not_active"));
    let archived_rows: i64 = harness
        .open_db()
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM bot_result_checklist_items WHERE bot_id = 'bot-archived'",
                [],
                |r| r.get(0),
            )
            .map_err(af_desk_db::DbError::from)
        })
        .expect("count archived checklist items");
    assert_eq!(archived_rows, 0);

    harness.restart().await;

    let (rehydrated_st, _, rehydrated) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        "/api/bots/bot-a/result-checklists/blk-event-1",
        None,
    )
    .await;
    assert_eq!(rehydrated_st, StatusCode::OK, "{rehydrated}");
    assert_eq!(rehydrated["isRunDoneTruth"], json!(false));
    assert_eq!(rehydrated["createsApproval"], json!(false));
    assert_eq!(rehydrated["conversationId"], json!("conv-a-1"));
    let rehydrated_items = rehydrated["items"].as_array().expect("items");
    assert_eq!(rehydrated_items.len(), 2);
    assert_eq!(rehydrated_items[0]["itemId"], json!("item-sound"));
    assert_eq!(rehydrated_items[0]["checked"], json!(true));
    assert_eq!(rehydrated_items[1]["itemId"], json!("item-venue"));
    assert_eq!(rehydrated_items[1]["checked"], json!(true));

    harness.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn b1_b3_openat_toctou_symlink_fifo_nested_data_dir_and_concurrent_swap_race() {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    let harness = Harness::start("toctou", None).await;
    let proj_dir = harness.root.join("proj-openat");
    let outside_dir = harness.root.join("outside-secret");
    fs::create_dir_all(proj_dir.join("docs/deep/nested")).expect("nested docs");
    fs::create_dir_all(proj_dir.join("race_dir")).expect("race dir");
    fs::create_dir_all(outside_dir.join("sub")).expect("outside sub");

    let safe_nested_bytes = b"# Nested Brief\nSafe in-tree nested document";
    let safe_nested_sha = sha256_hex(safe_nested_bytes);
    fs::write(
        proj_dir.join("docs/deep/nested/brief.md"),
        safe_nested_bytes,
    )
    .expect("write nested");

    let race_in_tree_bytes = b"# Race Target\nIN_TREE_RACE_OK";
    let race_in_tree_sha = sha256_hex(race_in_tree_bytes);
    fs::write(proj_dir.join("race_dir/target.md"), race_in_tree_bytes).expect("write race target");

    let secret_marker = "OUTSIDE_TOCTOU_SECRET_999";
    let secret_bytes = format!("# Secret\n{secret_marker}").into_bytes();
    let secret_sha = sha256_hex(&secret_bytes);
    fs::write(outside_dir.join("target.md"), &secret_bytes).expect("write outside target");
    fs::write(outside_dir.join("sub/escape.md"), &secret_bytes).expect("write outside sub");

    symlink(
        outside_dir.join("target.md"),
        proj_dir.join("docs/final-link.md"),
    )
    .expect("create final symlink");
    symlink(&outside_dir, proj_dir.join("mid-link")).expect("create intermediate dir symlink");

    let fifo_path = proj_dir.join("docs/stream.fifo");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo_path)
            .status()
            .is_ok_and(|s| s.success()),
        "create fifo fixture"
    );

    let vault_dir = harness.data_dir.join("vault");
    fs::create_dir_all(&vault_dir).expect("vault dir");
    let vault_marker = "VAULT_SECRET_PAYLOAD_777";
    fs::write(vault_dir.join("vault-note.md"), vault_marker).expect("write vault secret");

    let (st, _, created_proj) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/projects",
        Some(&json!({
            "id": "proj-openat",
            "name": "OpenatProject",
            "path": proj_dir.to_string_lossy(),
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "create proj-openat: {created_proj}"
    );

    let (st, _, created_parent) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/projects",
        Some(&json!({
            "id": "proj-parent-with-data",
            "name": "ParentWithData",
            "path": harness.root.to_string_lossy(),
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "create proj-parent-with-data: {created_parent}"
    );

    let (st, _, bot_resp) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/bots",
        Some(&json!({
            "botId": "bot-openat",
            "slug": "bot-openat",
            "displayName": "OpenatBot",
            "role": "general",
            "agentHarness": "codex",
            "projectId": "proj-openat",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create bot-openat: {bot_resp}");

    let (st, _, room_resp) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/bots/rooms",
        Some(&json!({
            "roomId": "room-openat",
            "name": "OpenatRoom",
            "mode": "coordinator",
            "members": ["bot-openat"],
            "autoRun": false,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create room-openat: {room_resp}");

    let (st, _, sess_resp) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/sessions",
        Some(&json!({
            "projectId": "proj-openat",
            "role": "agent",
            "provider": "codex",
            "purpose": "Existing Openat Session",
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "create existing session: {sess_resp}"
    );
    let existing_session_id = sess_resp["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();

    let (list_st, list_headers, list_body) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        "/api/projects/proj-openat/materials?limit=50",
        None,
    )
    .await;
    assert_eq!(list_st, StatusCode::OK, "{list_body}");
    assert_eq!(
        list_headers
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let list_text = list_body.to_string();
    assert!(!list_text.contains(secret_marker), "{list_text}");
    assert!(!list_text.contains("final-link.md"), "{list_text}");
    assert!(!list_text.contains("mid-link"), "{list_text}");
    assert!(!list_text.contains("stream.fifo"), "{list_text}");
    assert!(
        list_body["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|i| i["relPath"] == json!("docs/deep/nested/brief.md"))
    );

    let (parent_list_st, _, parent_list_body) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        "/api/projects/proj-parent-with-data/materials?limit=50",
        None,
    )
    .await;
    assert_eq!(parent_list_st, StatusCode::OK, "{parent_list_body}");
    let parent_list_text = parent_list_body.to_string();
    assert!(
        !parent_list_text.contains(vault_marker),
        "{parent_list_text}"
    );
    assert!(
        !parent_list_text.contains("vault-note.md"),
        "{parent_list_text}"
    );

    let nested_vault_id = encode_material_id("data/vault/vault-note.md");
    let (vault_st, _, vault_body) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        &format!("/api/projects/proj-parent-with-data/materials/{nested_vault_id}"),
        None,
    )
    .await;
    assert_eq!(vault_st, StatusCode::FORBIDDEN, "{vault_body}");
    assert_eq!(
        vault_body["error"]["code"],
        json!("material_permission_denied")
    );
    assert!(!vault_body.to_string().contains(vault_marker));

    let nested_ok_id = encode_material_id("docs/deep/nested/brief.md");
    let (ok_st, ok_headers, ok_body) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        &format!("/api/projects/proj-openat/materials/{nested_ok_id}?forSend=true"),
        None,
    )
    .await;
    assert_eq!(ok_st, StatusCode::OK, "{ok_body}");
    assert_eq!(
        ok_headers
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(ok_body["sha256"], json!(safe_nested_sha));
    assert_eq!(ok_body["kind"], json!("document"));

    let db = harness.open_db();
    let baseline_counts = db_counts(&db);

    let rejected_targets = [
        ("final_symlink", encode_material_id("docs/final-link.md")),
        (
            "intermediate_dir_symlink",
            encode_material_id("mid-link/sub/escape.md"),
        ),
        ("fifo_non_regular", encode_material_id("docs/stream.fifo")),
        ("directory_non_regular", encode_material_id("docs")),
        (
            "dotdot_escape",
            encode_material_id("../outside-secret/target.md"),
        ),
    ];

    for (label, bad_id) in &rejected_targets {
        let (pst, _, pbody) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::GET,
            &format!("/api/projects/proj-openat/materials/{bad_id}?forSend=true"),
            None,
        )
        .await;
        assert_eq!(pst, StatusCode::FORBIDDEN, "preview {label}: {pbody}");
        assert_eq!(
            pbody["error"]["code"],
            json!("material_permission_denied"),
            "preview {label}: {pbody}"
        );
        assert!(!pbody.to_string().contains(secret_marker));
    }

    let session_msg_route = format!("/api/sessions/{existing_session_id}/messages");
    let send_routes: [(&str, serde_json::Value); 5] = [
        (
            "/api/sessions",
            json!({
                "projectId": "proj-openat",
                "role": "agent",
                "provider": "codex",
                "purpose": "Summarize this brief",
            }),
        ),
        (
            session_msg_route.as_str(),
            json!({
                "projectId": "proj-openat",
                "content": "Summarize this brief",
            }),
        ),
        (
            "/api/orchestration/home/project-request",
            json!({
                "targetProjectId": "proj-openat",
                "content": "Summarize this brief",
            }),
        ),
        (
            "/api/bots/bot-openat/messages",
            json!({
                "projectId": "proj-openat",
                "content": "Summarize this brief",
            }),
        ),
        (
            "/api/bots/rooms/room-openat/messages",
            json!({
                "projectId": "proj-openat",
                "content": "Summarize this brief",
            }),
        ),
    ];

    for (label, bad_id) in &rejected_targets {
        for (route_path, base_payload) in &send_routes {
            let mut payload = base_payload.clone();
            payload["materialRef"] = json!({
                "id": bad_id,
                "projectId": "proj-openat",
                "sha256": secret_sha,
                "kind": "document",
            });
            let (rst, _, rbody) = request_with_body(
                harness.port(),
                Some(TOKEN),
                Method::POST,
                route_path,
                Some(&payload),
            )
            .await;
            assert_eq!(
                rst,
                StatusCode::FORBIDDEN,
                "send {route_path} {label}: {rbody}"
            );
            assert_eq!(
                rbody["error"]["code"],
                json!("material_permission_denied"),
                "send {route_path} {label}: {rbody}"
            );
            assert!(!rbody.to_string().contains(secret_marker));
            assert_eq!(
                db_counts(&db),
                baseline_counts,
                "rejected send {route_path} {label} must cause 0 DB writes and 0 sessions"
            );
        }
    }

    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_for_swapper = Arc::clone(&stop_flag);
    let race_dir_path = proj_dir.join("race_dir");
    let race_backup_path = harness.root.join("race_dir_backup");
    let outside_for_swapper = outside_dir.clone();
    let swapper = std::thread::spawn(move || {
        while !stop_for_swapper.load(Ordering::Relaxed) {
            if fs::rename(&race_dir_path, &race_backup_path).is_ok() {
                let _ = symlink(&outside_for_swapper, &race_dir_path);
                std::thread::yield_now();
                let _ = fs::remove_file(&race_dir_path);
                let _ = fs::rename(&race_backup_path, &race_dir_path);
            }
            std::thread::yield_now();
        }
    });

    let race_id = encode_material_id("race_dir/target.md");
    for _ in 0..40 {
        let (lst, _, lbody) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::GET,
            "/api/projects/proj-openat/materials?limit=20",
            None,
        )
        .await;
        assert_eq!(lst, StatusCode::OK, "race list: {lbody}");
        assert!(!lbody.to_string().contains(secret_marker));

        let (pst, _, pbody) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::GET,
            &format!("/api/projects/proj-openat/materials/{race_id}?forSend=true"),
            None,
        )
        .await;
        assert!(
            matches!(
                pst,
                StatusCode::OK | StatusCode::FORBIDDEN | StatusCode::GONE
            ),
            "unexpected race preview status {pst}: {pbody}"
        );
        assert!(!pbody.to_string().contains(secret_marker));
        if pst == StatusCode::OK {
            assert_eq!(pbody["sha256"], json!(race_in_tree_sha));
            assert!(
                pbody["content"]
                    .as_str()
                    .is_some_and(|c| c.contains("IN_TREE_RACE_OK"))
            );
        }

        let before_send_counts = db_counts(&db);
        let (sst, _, sbody) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::POST,
            "/api/sessions",
            Some(&json!({
                "projectId": "proj-openat",
                "role": "agent",
                "provider": "codex",
                "purpose": "Summarize race target",
                "materialRef": {
                    "id": race_id,
                    "projectId": "proj-openat",
                    "sha256": secret_sha,
                    "kind": "document",
                }
            })),
        )
        .await;
        assert!(
            matches!(
                sst,
                StatusCode::FORBIDDEN | StatusCode::CONFLICT | StatusCode::GONE
            ),
            "outside secret sha256 must never pass send guard under swap race: {sst} {sbody}"
        );
        assert!(!sbody.to_string().contains(secret_marker));
        assert_eq!(
            db_counts(&db),
            before_send_counts,
            "rejected race send must create 0 sessions and 0 DB writes"
        );
    }

    stop_flag.store(true, Ordering::Relaxed);
    swapper.join().expect("join swapper");

    harness.shutdown().await;
}

#[tokio::test]
async fn material_ref_queued_session_message_rejects_edit_and_allows_delete() {
    let harness = Harness::start("mat-queued-edit", None).await;
    let gate_started = harness.root.join("gate-started");
    let gate_release = harness.root.join("gate-release");
    let gate_cli = harness.root.join("gate-provider.sh");
    fs::write(
        &gate_cli,
        format!(
            "#!/bin/sh\n\
             touch '{}'\n\
             i=0\n\
             while [ ! -f '{}' ] && [ $i -lt 400 ]; do sleep 0.05; i=$((i + 1)); done\n\
             printf '{{\"type\":\"item.completed\",\"item\":{{\"type\":\"agent_message\",\"text\":\"ok\"}}}}\\n'\n\
             printf '{{\"type\":\"turn.completed\"}}\\n'\n",
            gate_started.display(),
            gate_release.display()
        ),
    )
    .expect("write gate provider");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&gate_cli, fs::Permissions::from_mode(0o755)).expect("chmod gate");
    }
    harness.server.set_test_provider_bin(Some(gate_cli));

    let proj_dir = harness.root.join("proj-mat-q");
    fs::create_dir_all(proj_dir.join("docs")).expect("docs");
    let doc_bytes = b"# Draft\nSummary only";
    fs::write(proj_dir.join("docs/draft.md"), doc_bytes).expect("write draft");

    let (st, _, body) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/projects",
        Some(&json!({
            "id": "proj-mat-q",
            "name": "MatQueue",
            "path": proj_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");

    let (st, _, sess_resp) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/sessions",
        Some(&json!({
            "projectId": "proj-mat-q",
            "role": "agent",
            "provider": "codex",
            "purpose": "hold session"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_resp}");
    let sid = sess_resp["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();

    let (st, _, first_turn) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(&json!({ "content": "hold active turn" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{first_turn}");
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    while !gate_started.exists() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for held turn to start"
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }

    let doc_ref = json!({
        "id": encode_material_id("docs/draft.md"),
        "projectId": "proj-mat-q",
        "sha256": sha256_hex(doc_bytes),
        "kind": "document"
    });
    let (st, _, queued) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(&json!({
            "content": "Summarize draft.md",
            "materialRef": doc_ref
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{queued}");
    assert_eq!(queued["status"], "queued", "{queued}");
    let turn_id = queued["turnId"].as_str().expect("turnId").to_string();

    let (st, _, queue_list) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        &format!("/api/sessions/{sid}/queue"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{queue_list}");
    let msgs = queue_list["messages"].as_array().expect("messages");
    assert_eq!(msgs.len(), 1, "{queue_list}");
    assert_eq!(msgs[0]["id"], format!("turn-{turn_id}"));
    assert_eq!(msgs[0]["editable"], false);

    let (st, _, patch_err) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::PATCH,
        &format!("/api/sessions/{sid}/queue/turn-{turn_id}"),
        Some(&json!({ "text": "Review PR using draft.md" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{patch_err}");
    assert_eq!(patch_err["error"]["code"], "bound_turn_immutable");

    let (st, _, del_ok) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::DELETE,
        &format!("/api/sessions/{sid}/queue/turn-{turn_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{del_ok}");
    assert!(del_ok["messages"].as_array().is_some_and(Vec::is_empty));

    fs::write(&gate_release, "go").expect("release gate");
    harness.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn d27_bot_knowledge_folder_scopes_security_mobile_and_estop() {
    let harness = Harness::start("d27kf", None).await;
    let mobile_std = harness.pair_token_for("mobile:standard", &["proj-a"]).await;
    let mobile_ro = harness.pair_token("mobile:readonly").await;

    let proj_a_dir = harness.root.join("proj-a");
    let proj_b_dir = harness.root.join("proj-b");
    let kb_dir = harness.root.join("obsidian-kb");
    let kb_team_notes = kb_dir.join("team").join("notes");
    let kb_team_notes2 = kb_dir.join("team").join("notes2");
    let kb_plugins = kb_dir.join(".obsidian").join("plugins");
    let outside_dir = harness.root.join("outside");
    let kb_symlink = harness.root.join("obsidian-kb-link");
    let vault_named = harness.root.join("vault");
    for dir in [
        &proj_a_dir,
        &proj_b_dir,
        &kb_team_notes,
        &kb_team_notes2,
        &kb_plugins,
        &outside_dir,
        &vault_named,
    ] {
        fs::create_dir_all(dir).expect("mkdir");
    }

    let secret_sample = concat!("sk-ant-", "api03-", "TESTSECRET12345678901234567890");
    fs::write(
        kb_dir.join("readme.md"),
        format!("# Team Vault\n\nWelcome to shared notes.\nToken: {secret_sample}\n"),
    )
    .expect("write readme");
    fs::write(kb_team_notes.join("guide.markdown"), "Initial guide body\n").expect("write guide");
    fs::write(kb_team_notes2.join("secret_sibling.md"), "Outside scope\n").expect("write sibling");
    fs::write(kb_plugins.join("evil.md"), "plugin payload").expect("write plugin");
    fs::write(kb_dir.join(".env"), "API_KEY=should-never-show").expect("write env");
    fs::write(outside_dir.join("escape.md"), "outside vault").expect("write outside");
    fs::write(kb_dir.join("hardlink_target.txt"), "linked").expect("write target");
    #[cfg(unix)]
    {
        fs::hard_link(
            kb_dir.join("hardlink_target.txt"),
            kb_dir.join("hardlink_copy.txt"),
        )
        .expect("hardlink");
        std::os::unix::fs::symlink(&kb_dir, &kb_symlink).expect("symlink root");
        std::os::unix::fs::symlink(
            outside_dir.join("escape.md"),
            kb_team_notes.join("escape_link.md"),
        )
        .expect("symlink note");
    }

    for (id, name, dir) in [
        ("proj-a", "Alpha", &proj_a_dir),
        ("proj-b", "Beta", &proj_b_dir),
    ] {
        let (st, _, body) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::POST,
            "/api/projects",
            Some(&json!({ "id": id, "name": name, "path": dir.display().to_string() })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{body}");
    }

    let provider_ids: Vec<&str> = af_desk_server::providers::registered_descriptors()
        .map(|d| d.id)
        .collect();
    assert!(!provider_ids.is_empty(), "expected registered providers");
    let pick_provider = |idx: usize| provider_ids[idx % provider_ids.len()];

    for (bid, slug, provider_idx, pid) in [
        ("bot-a", "bot-a", 0, "proj-a"),
        ("bot-b", "bot-b-slug", 1, "proj-a"),
        ("bot-c", "bot-c", 2, "proj-b"),
        ("bot-empty", "bot-empty-slug", 0, "proj-a"),
        ("knowledge-folders", "kf-colliding-bot", 1, "proj-b"),
    ] {
        let (st, _, body) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::POST,
            "/api/bots",
            Some(&json!({
                "botId": bid,
                "slug": slug,
                "displayName": bid,
                "role": "general",
                "agentHarness": pick_provider(provider_idx),
                "projectId": pid
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{body}");
    }

    let kb_str = kb_dir.display().to_string();
    let (st, _, body) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/bots/knowledge-folders",
        Some(&json!({ "label": "KB", "rootPath": kb_str, "confirmedByOwner": false })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["code"], "owner_confirmation_required");

    let (st, _, body) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/bots/knowledge-folders",
        Some(&json!({
            "label": "KB",
            "rootPath": kb_str,
            "defaultAccess": "read_write",
            "confirmedByOwner": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "invalid_knowledge_folder_access");

    for (bad_path, expected_status) in [
        (kb_symlink.display().to_string(), StatusCode::FORBIDDEN),
        (vault_named.display().to_string(), StatusCode::FORBIDDEN),
        (
            harness.data_dir.display().to_string(),
            StatusCode::FORBIDDEN,
        ),
        (
            harness.root.join("nonexistent").display().to_string(),
            StatusCode::BAD_REQUEST,
        ),
        (
            kb_dir.join("readme.md").display().to_string(),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let (st, _, body) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::POST,
            "/api/bots/knowledge-folders",
            Some(&json!({
                "label": "Bad",
                "rootPath": bad_path,
                "confirmedByOwner": true
            })),
        )
        .await;
        assert_eq!(st, expected_status, "{bad_path}: {body}");
    }

    let (st, _, created) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/bots/knowledge-folders",
        Some(&json!({
            "label": "Team Obsidian",
            "rootPath": kb_str,
            "defaultAccess": "none",
            "confirmedByOwner": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let folder_id = created["folder"]["folderId"]
        .as_str()
        .expect("folderId")
        .to_string();

    let (st, _, body) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::PUT,
        &format!("/api/bots/bot-a/knowledge-folders/{folder_id}"),
        Some(&json!({
            "access": "read_only",
            "allowedSubpaths": [],
            "confirmedByOwner": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let (st, _, body) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::PUT,
        &format!("/api/bots/bot-b/knowledge-folders/{folder_id}"),
        Some(&json!({
            "access": "read_write",
            "allowedSubpaths": ["team/notes"],
            "confirmedByOwner": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["code"], "owner_confirmation_required");

    let (st, _, body) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::PUT,
        &format!("/api/bots/bot-b/knowledge-folders/{folder_id}"),
        Some(&json!({
            "access": "read_write",
            "allowedSubpaths": ["team/notes"],
            "confirmedByOwner": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let (st, _, listed_a) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        &format!("/api/bots/bot-a/knowledge-folders/{folder_id}/notes"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{listed_a}");
    let paths_a: Vec<&str> = listed_a["notes"]
        .as_array()
        .expect("notes")
        .iter()
        .filter_map(|n| n["path"].as_str())
        .collect();
    assert!(paths_a.contains(&"readme.md"), "{paths_a:?}");
    assert!(
        paths_a.contains(&"team/notes/guide.markdown"),
        "{paths_a:?}"
    );
    assert!(
        !paths_a.iter().any(|p| p.contains(".obsidian")),
        "{paths_a:?}"
    );
    assert!(!paths_a.iter().any(|p| p.contains(".env")), "{paths_a:?}");
    assert!(
        !paths_a.iter().any(|p| p.contains("escape_link")),
        "{paths_a:?}"
    );
    assert!(
        !paths_a.iter().any(|p| p.contains("hardlink")),
        "{paths_a:?}"
    );

    let (st, _, note_a) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        &format!("/api/bots/bot-a/knowledge-folders/{folder_id}/note?path=readme.md"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{note_a}");
    assert_eq!(note_a["redacted"], true, "{note_a}");
    assert!(
        !note_a["content"]
            .as_str()
            .expect("content")
            .contains(secret_sample),
        "{note_a}"
    );

    let (st, _, deny_a_write) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::PUT,
        &format!("/api/bots/bot-a/knowledge-folders/{folder_id}/note"),
        Some(&json!({ "path": "readme.md", "content": "nope" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{deny_a_write}");
    assert_eq!(
        deny_a_write["error"]["code"],
        "knowledge_folder_write_forbidden"
    );

    let (st, _, deny_c_read) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        &format!("/api/bots/bot-c/knowledge-folders/{folder_id}/note?path=readme.md"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{deny_c_read}");
    assert_eq!(deny_c_read["error"]["code"], "knowledge_folder_forbidden");

    let (st, _, write_ok) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::PUT,
        &format!("/api/bots/bot-b/knowledge-folders/{folder_id}/note"),
        Some(&json!({ "path": "team/notes/todo.md", "content": "line 1\n", "mode": "write" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{write_ok}");
    let v1 = write_ok["version"]
        .as_str()
        .expect("version token")
        .to_string();
    assert!(v1.starts_with("kv_"), "{write_ok}");
    assert!(write_ok.get("sha256").is_none(), "{write_ok}");

    let (st, _, cas_conflict) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::PUT,
        &format!("/api/bots/bot-b/knowledge-folders/{folder_id}/note"),
        Some(&json!({
            "path": "team/notes/todo.md",
            "content": "stale\n",
            "mode": "write",
            "expectedVersion": "kv_stale"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{cas_conflict}");
    assert_eq!(
        cas_conflict["error"]["code"],
        "knowledge_note_version_conflict"
    );

    let (st, _, append_ok) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::PUT,
        &format!("/api/bots/bot-b-slug/knowledge-folders/{folder_id}/note"),
        Some(&json!({
            "path": "team/notes/todo.md",
            "content": "line 2\n",
            "mode": "append",
            "expectedVersion": v1
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{append_ok}");
    assert_eq!(append_ok["botId"], "bot-b", "{append_ok}");

    let (st, _, slug_escape) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        &format!("/api/bots/bot-b-slug/knowledge-folders/{folder_id}/note?path=readme.md"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{slug_escape}");
    assert_eq!(slug_escape["error"]["code"], "knowledge_subpath_forbidden");

    let (st, _, read_b) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        &format!("/api/bots/bot-b/knowledge-folders/{folder_id}/note?path=team/notes/todo.md"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{read_b}");
    assert_eq!(read_b["content"], "line 1\nline 2\n");
    assert!(read_b.get("sha256").is_none(), "{read_b}");
    assert!(
        read_b["version"]
            .as_str()
            .is_some_and(|v| v.starts_with("kv_")),
        "{read_b}"
    );

    let (st, _, search_b) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        &format!("/api/bots/bot-b/knowledge-folders/{folder_id}/notes?q=line%202"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{search_b}");
    assert_eq!(search_b["notes"].as_array().expect("notes").len(), 1);

    for bad_target in [
        "readme.md",
        "team/notes2/secret_sibling.md",
        ".obsidian/plugins/evil.md",
        ".env",
        "team/notes/../../outside/escape.md",
        "team/notes/escape_link.md",
        "team/notes/．ｅｎｖ.md",
    ] {
        let (st, _, body) = request_with_body(
            harness.port(),
            Some(TOKEN),
            Method::PUT,
            &format!("/api/bots/bot-b/knowledge-folders/{folder_id}/note"),
            Some(&json!({ "path": bad_target, "content": "blocked" })),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{bad_target}: {body}");
    }

    let (st, _, estop_on) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/bots/estop",
        Some(&json!({ "active": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{estop_on}");

    let (st, _, estop_blocked) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::PUT,
        &format!("/api/bots/bot-b/knowledge-folders/{folder_id}/note"),
        Some(&json!({ "path": "team/notes/todo.md", "content": "blocked by estop" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{estop_blocked}");
    assert_eq!(estop_blocked["error"]["code"], "estop_active");

    let (st, _, estop_off) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/bots/estop",
        Some(&json!({ "active": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{estop_off}");

    let (st, _, bind_c) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::PUT,
        &format!("/api/bots/bot-c/knowledge-folders/{folder_id}"),
        Some(&json!({
            "access": "read_only",
            "allowedSubpaths": [],
            "confirmedByOwner": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{bind_c}");

    let (st, _, read_c) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        &format!("/api/bots/bot-c/knowledge-folders/{folder_id}/note?path=readme.md"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{read_c}");

    for (tok, is_ro) in [(&mobile_std, false), (&mobile_ro, true)] {
        let check_denied = |st: StatusCode, body: &Value| {
            assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
            let code = body["error"]["code"].as_str().unwrap_or("");
            if is_ro {
                assert!(
                    matches!(code, "owner_required" | "forbidden" | "readonly_forbidden"),
                    "unexpected ro error code: {body}"
                );
            } else {
                assert_eq!(code, "owner_required", "{body}");
            }
        };

        let (st, _, body) = request_with_body(
            harness.port(),
            Some(tok),
            Method::POST,
            "/api/bots/knowledge-folders",
            Some(&json!({
                "label": "Mobile Hack",
                "rootPath": kb_str,
                "confirmedByOwner": true
            })),
        )
        .await;
        check_denied(st, &body);

        let (st, _, body) = request_with_body(
            harness.port(),
            Some(tok),
            Method::PATCH,
            &format!("/api/bots/knowledge-folders/{folder_id}"),
            Some(&json!({ "label": "Renamed", "confirmedByOwner": true })),
        )
        .await;
        check_denied(st, &body);

        let (st, _, body) = request_with_body(
            harness.port(),
            Some(tok),
            Method::DELETE,
            &format!("/api/bots/knowledge-folders/{folder_id}?confirmedByOwner=true"),
            None,
        )
        .await;
        check_denied(st, &body);

        let (st, _, body) = request_with_body(
            harness.port(),
            Some(tok),
            Method::PUT,
            &format!("/api/bots/bot-a/knowledge-folders/{folder_id}"),
            Some(&json!({ "access": "read_write", "confirmedByOwner": true })),
        )
        .await;
        check_denied(st, &body);

        let (st, _, list_m) = request_with_body(
            harness.port(),
            Some(tok),
            Method::GET,
            "/api/bots/knowledge-folders",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{list_m}");
        let raw_list = list_m.to_string();
        assert!(!raw_list.contains("rootPath"), "{raw_list}");
        assert!(!raw_list.contains(&kb_str), "{raw_list}");
    }

    let (st, _, scoped_view) = request_with_body(
        harness.port(),
        Some(&mobile_std),
        Method::GET,
        &format!("/api/bots/knowledge-folders/{folder_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{scoped_view}");
    let scoped_bindings = scoped_view["folder"]["bindings"]
        .as_array()
        .expect("bindings");
    assert!(
        scoped_bindings.iter().all(|b| b["botId"] != "bot-c"),
        "foreign bot leaked: {scoped_bindings:?}"
    );
    assert!(!scoped_view.to_string().contains("rootPath"));

    let (st, _, ro_write) = request_with_body(
        harness.port(),
        Some(&mobile_ro),
        Method::PUT,
        &format!("/api/bots/bot-b/knowledge-folders/{folder_id}/note"),
        Some(&json!({ "path": "team/notes/todo.md", "content": "ro denied" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ro_write}");
    assert!(
        matches!(
            ro_write["error"]["code"].as_str(),
            Some("readonly_forbidden" | "forbidden")
        ),
        "{ro_write}"
    );

    for (method, path, expected_status, expected_code) in [
        (
            Method::GET,
            "/api/bots/knowledge-folders/memory",
            StatusCode::NOT_FOUND,
            "knowledge_folder_not_found",
        ),
        (
            Method::GET,
            "/api/bots/knowledge-folders/tone",
            StatusCode::NOT_FOUND,
            "knowledge_folder_not_found",
        ),
        (
            Method::GET,
            "/api/bots/knowledge-folders/approvals",
            StatusCode::NOT_FOUND,
            "knowledge_folder_not_found",
        ),
        (
            Method::POST,
            "/api/bots/knowledge-folders/approvals",
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
        ),
    ] {
        let (st, _, collide_reg) =
            request_with_body(harness.port(), Some(TOKEN), method.clone(), path, None).await;
        assert_eq!(st, expected_status, "{method} {path}: {collide_reg}");
        assert_eq!(
            collide_reg["error"]["code"], expected_code,
            "{method} {path}: {collide_reg}"
        );
    }

    let (st, _, collide_bot) = request_with_body(
        harness.port(),
        Some(&mobile_std),
        Method::GET,
        "/api/bots/knowledge-folders/conv-1/messages",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{collide_bot}");
    assert_eq!(collide_bot["error"]["code"], "bot_not_found");

    let (st, _, empty_list) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        "/api/bots/bot-empty-slug/knowledge-folders",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{empty_list}");
    assert_eq!(empty_list["botId"], "bot-empty", "{empty_list}");
    assert!(
        empty_list["folders"].as_array().is_some_and(Vec::is_empty),
        "{empty_list}"
    );

    let (st, _, unknown_reg) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        &format!("/api/bots/knowledge-folders/{folder_id}/unknown/path"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{unknown_reg}");
    assert_eq!(unknown_reg["error"]["code"], "knowledge_folder_not_found");

    let other_kb = harness.root.join("other-kb");
    fs::create_dir_all(&other_kb).expect("mkdir other-kb");
    let (st, _, other_created) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::POST,
        "/api/bots/knowledge-folders",
        Some(&json!({
            "label": "Foreign Only KB",
            "rootPath": other_kb.display().to_string(),
            "defaultAccess": "none",
            "confirmedByOwner": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{other_created}");
    let other_folder_id = other_created["folder"]["folderId"]
        .as_str()
        .expect("other folderId")
        .to_string();
    let (st, _, _) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::PUT,
        &format!("/api/bots/bot-c/knowledge-folders/{other_folder_id}"),
        Some(&json!({
            "access": "read_only",
            "allowedSubpaths": [],
            "confirmedByOwner": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _, scoped_list) = request_with_body(
        harness.port(),
        Some(&mobile_std),
        Method::GET,
        "/api/bots/knowledge-folders",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{scoped_list}");
    assert!(
        scoped_list["folders"]
            .as_array()
            .expect("folders")
            .iter()
            .all(|f| f["folderId"] != other_folder_id),
        "unrelated folder leaked: {scoped_list}"
    );
    let (st, _, scoped_other) = request_with_body(
        harness.port(),
        Some(&mobile_std),
        Method::GET,
        &format!("/api/bots/knowledge-folders/{other_folder_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{scoped_other}");

    let (st, _, scoped_bot_other) = request_with_body(
        harness.port(),
        Some(&mobile_std),
        Method::GET,
        &format!("/api/bots/bot-a/knowledge-folders/{other_folder_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{scoped_bot_other}");
    assert_eq!(
        scoped_bot_other["error"]["code"],
        "knowledge_folder_not_found"
    );
    assert!(
        !scoped_bot_other.to_string().contains("Foreign Only KB"),
        "{scoped_bot_other}"
    );

    let (st, _, deleted_slug) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::DELETE,
        &format!("/api/bots/bot-b-slug/knowledge-folders/{folder_id}?confirmedByOwner=true"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{deleted_slug}");
    assert_eq!(deleted_slug["botId"], "bot-b", "{deleted_slug}");

    let db = harness.open_db();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_knowledge_folder_bindings SET allowed_subpaths_json = '{corrupt' WHERE folder_id = ?1 AND bot_id = 'bot-c'",
            [&folder_id],
        )?;
        Ok(())
    })
    .expect("corrupt subpaths");
    let (st, _, corrupt_deny) = request_with_body(
        harness.port(),
        Some(TOKEN),
        Method::GET,
        &format!("/api/bots/bot-c/knowledge-folders/{folder_id}/note?path=readme.md"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{corrupt_deny}");
    assert_eq!(corrupt_deny["error"]["code"], "knowledge_folder_forbidden");

    let write_event_payloads: Vec<String> = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT payload FROM events WHERE type = 'bot.knowledge_folder.note_written' ORDER BY seq ASC",
            )?;
            let rows = stmt
                .query_map([], |row| row.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .expect("query write events");
    assert_eq!(write_event_payloads.len(), 2, "{write_event_payloads:?}");
    for payload in &write_event_payloads {
        assert!(!payload.contains("line 1"), "{payload}");
        assert!(!payload.contains("line 2"), "{payload}");
        assert!(!payload.contains(&kb_str), "{payload}");
        assert!(payload.contains("\"botId\":\"bot-b\""), "{payload}");
        assert!(payload.contains("\"version\":\"kv_"), "{payload}");
    }

    harness.shutdown().await;
}
