#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command as StdCommand, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::rusqlite::{Connection, params};
use af_desk_db::write::sha256_lower_hex;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{spawn_server, spawn_server_without_af_projector};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-gaps-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn http_req_raw(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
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
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("serialize body"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes()
        .to_vec();
    (status, raw)
}

async fn http_req(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let (status, raw) = http_req_raw(port, token, method, path, body).await;
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

fn run_git_sync(dir: &Path, args: &[&str]) {
    let out = af_desk_server::git_env::git_std_command()
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

#[tokio::test]
async fn standalone_home_flag_install_token_and_server_json_lifecycle() {
    let temp = unique_temp_dir("home-cli");
    let home_dir = temp.join("home");
    let bin_path = env!("CARGO_BIN_EXE_af-desk-server");

    let mut child = af_desk_server::git_env::command_std_without_git_env(bin_path)
        .args([
            "--home",
            home_dir.to_str().expect("utf8 home"),
            "--port",
            "0",
            "--migrations-dir",
            migrations_dir().to_str().expect("utf8 mig"),
        ])
        .env_remove("AFDESK_TOKEN")
        .env_remove("AFDESK_LOCK_HOME")
        .env_remove("AFDESK_DATA_DIR")
        .env_remove("AFDESK_HOME")
        .env_remove("CODEDEN_HOME")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn af-desk-server");

    let stdout = child.stdout.take().expect("stdout");
    let mut reader = BufReader::new(stdout);
    let mut ready_line = String::new();
    reader.read_line(&mut ready_line).expect("read ready line");
    let ready: Value = serde_json::from_str(ready_line.trim()).expect("parse ready json");
    assert_eq!(ready["ready"], true);
    let port = ready["port"].as_u64().expect("port") as u16;
    assert!(port > 0);

    let token_path = home_dir.join("install-token");
    assert!(token_path.is_file());
    let token = fs::read_to_string(&token_path).expect("read install-token");
    assert_eq!(token.len(), 64);
    assert!(
        token
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let tok_mode = fs::metadata(&token_path)
            .expect("token meta")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(tok_mode, 0o600);
    }

    let server_json_path = home_dir.join("server.json");
    assert!(server_json_path.is_file());
    let server_json: Value =
        serde_json::from_str(&fs::read_to_string(&server_json_path).expect("read server.json"))
            .expect("parse server.json");
    assert_eq!(server_json["pid"], u64::from(child.id()));
    assert_eq!(server_json["port"], u64::from(port));
    assert_eq!(server_json["runtime"], "af-desk-server");
    let started_at = server_json["startedAt"].as_str().expect("startedAt");
    assert!(started_at.ends_with('Z'));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let srv_mode = fs::metadata(&server_json_path)
            .expect("server.json meta")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(srv_mode, 0o600);
    }

    let (st, health) = http_req(port, &token, Method::GET, "/api/health", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(health["ok"], true);

    #[cfg(unix)]
    {
        let _ = StdCommand::new("/bin/kill")
            .args(["-TERM", &child.id().to_string()])
            .status();
    }
    #[cfg(not(unix))]
    {
        let _ = child.kill();
    }

    let exit_status = child.wait().expect("wait child");
    #[cfg(unix)]
    assert!(exit_status.success());
    let _ = exit_status;

    assert!(!server_json_path.exists());
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn server_json_only_removed_when_pid_matches_and_never_written_in_strangler_mode() {
    let temp = unique_temp_dir("srv-json-guard");
    let lock_home = temp.join("lock");
    let data_dir = temp.join("data");
    fs::create_dir_all(&lock_home).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: "gap-closure-test-token-0123456789abcdef".to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.7.10-test".to_string(),
        instance_id: "gap-srv-json".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    let server_json_path = data_dir.join("server.json");
    assert!(server_json_path.is_file());

    fs::write(
        &server_json_path,
        r#"{"pid":99999999,"port":1234,"version":"0.7.10","startedAt":"2026-11-28T00:00:00Z","runtime":"af-desk-server"}"#,
    )
    .expect("overwrite foreign pid");

    srv.shutdown().await;
    assert!(server_json_path.exists());

    let strangler_lock = temp.join("strangler-lock");
    let strangler_data = temp.join("strangler-data");
    fs::create_dir_all(&strangler_lock).expect("strangler lock");
    fs::create_dir_all(&strangler_data).expect("strangler data");
    let strangler_cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: "gap-closure-test-token-0123456789abcdef".to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: Some("http://127.0.0.1:49999".to_string()),
        shadow_log: None,
        lock_home: strangler_lock,
        data_dir: Some(strangler_data.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.7.10-test".to_string(),
        instance_id: "gap-strangler".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let strangler_srv = spawn_server(strangler_cfg, None)
        .await
        .expect("spawn strangler");
    assert!(!strangler_data.join("server.json").exists());
    strangler_srv.shutdown().await;
    assert!(!strangler_data.join("server.json").exists());

    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn gap_closure_bots_channels_usage_workbench_studios_qa_and_factory() {
    let temp = unique_temp_dir("all-gaps");
    let lock_home = temp.join("lock");
    let data_dir = temp.join("data");
    let repo_dir = temp.join("repo");
    let remote_dir = temp.join("remote.git");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    fs::create_dir_all(&remote_dir).expect("remote dir");

    run_git_sync(&remote_dir, &["init", "--bare"]);
    run_git_sync(&repo_dir, &["init"]);
    run_git_sync(&repo_dir, &["config", "user.name", "Test User"]);
    run_git_sync(&repo_dir, &["config", "user.email", "test@example.com"]);
    fs::write(repo_dir.join("README.md"), "initial\n").expect("write readme");
    run_git_sync(&repo_dir, &["add", "README.md"]);
    run_git_sync(&repo_dir, &["commit", "-m", "init"]);
    run_git_sync(
        &repo_dir,
        &[
            "remote",
            "add",
            "origin",
            remote_dir.to_str().expect("remote path"),
        ],
    );

    let db_path = data_dir.join("agentflow.db");
    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
    let proj = db
        .create_project(&json!({
            "id": "proj-gap",
            "name": "Gap Project",
            "path": repo_dir.to_str().expect("repo path")
        }))
        .expect("create project")
        .0;
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let ts_now = chrono::Utc::now().to_rfc3339();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO usage_ledger \
             (session_id, turn_id, thread_id, project_id, provider, model, role, source, \
              input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, \
              reported_cost_usd, ts, updated_at) \
             VALUES ('s-u1', 't-u1', 'th-u1', ?1, 'codex', 'gpt-6.2-sol', 'worker', 'session', \
              1000, 500, 0, 0, 0, 0.25, ?2, ?2)",
            params![proj.id, ts_now],
        )?;
        Ok(())
    })
    .expect("seed usage");

    let proj_db_path = data_dir.join("projection.db");
    {
        let pconn = Connection::open(&proj_db_path).expect("open projection.db");
        pconn
            .execute_batch(
                "CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT NOT NULL, kit_json TEXT);
                 CREATE TABLE runs (origin TEXT, project TEXT NOT NULL, run TEXT NOT NULL, card_state TEXT, desired TEXT, row_json TEXT NOT NULL);
                 CREATE TABLE cards (project TEXT NOT NULL, key TEXT NOT NULL, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT);
                 CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);",
            )
            .expect("create projection tables");
        pconn
            .execute(
                "INSERT INTO runs (origin, project, run, card_state, desired, row_json) \
                 VALUES ('af', ?1, 'af-run-1', 'running', 'run', ?2)",
                params![
                    proj.id,
                    json!({ "provider": "codex", "card_key": "card-1", "updated_at": ts_now })
                        .to_string()
                ],
            )
            .expect("insert projection run");
    }
    drop(db);

    let token = "gap-closure-test-token-0123456789abcdef";
    let config = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_home.clone(),
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.7.10-test".to_string(),
        instance_id: "gap-inst".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server_without_af_projector(config.clone(), None)
        .await
        .expect("spawn server");
    let fake_cli = data_dir.join("fake-bot-chat.sh");
    fs::write(
        &fake_cli,
        r#"#!/bin/sh
printf '%s\n' '{"result":"Fixture bot reply"}'
"#,
    )
    .expect("write fake CLI");
    fs::set_permissions(&fake_cli, fs::Permissions::from_mode(0o755)).expect("chmod fake CLI");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    for group_by in ["provider", "model", "project", "day"] {
        let (st, bd) = http_req(
            port,
            token,
            Method::POST,
            "/api/usage/breakdown",
            Some(json!({ "groupBy": group_by, "from": today, "to": today })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(bd["groupBy"], group_by);
        assert_eq!(bd["buckets"].as_array().map(Vec::len), Some(1));
    }

    let (st, hosts_default) = http_req(port, token, Method::GET, "/api/bots/hosts", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hosts_default["hosts"][0]["hostId"], "local");

    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/bots/hosts",
        Some(
            json!({ "hostId": "ssh-1", "kind": "ssh", "label": "SSH Box", "address": "10.1.2.3" }),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, hosts_after) = http_req(port, token, Method::GET, "/api/bots/hosts", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hosts_after["hosts"][0]["hostId"], "ssh-1");

    let (st, bot_resp) = http_req(
        port,
        token,
        Method::POST,
        "/api/bots",
        Some(json!({ "slug": "gap-bot", "displayName": "Gap Bot", "kind": "specialist", "role": "ops" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let bot_id = bot_resp["bot"]["botId"]
        .as_str()
        .expect("botId")
        .to_string();

    let (st, _) = http_req(
        port,
        token,
        Method::PUT,
        "/api/bots/provider-bindings/bind-1",
        Some(json!({ "harness": "codex", "model": "gpt-6.2-sol", "authMode": "host_cli_login" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, bindings) = http_req(
        port,
        token,
        Method::GET,
        "/api/bots/provider-bindings",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(bindings["bindings"].as_array().map(Vec::len), Some(1));

    let (st, rs_put) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/bots/{bot_id}/route-steps"),
        Some(json!({
            "routineKey": "daily",
            "steps": [
                { "stepKey": "turn-1", "slot": "bot_turn", "bindingId": "bind-1", "requiredCaps": ["coding"] }
            ]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rs_put["steps"].as_array().map(Vec::len), Some(1));
    let (st, rs_get) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/bots/{bot_id}/route-steps?routineKey=daily"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rs_get["steps"][0]["stepKey"], "turn-1");

    let (st, run_resp) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/runs"),
        Some(json!({ "domain": "custom" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let run_id = run_resp["runId"].as_str().expect("runId").to_string();
    let step_id = run_resp["stepId"].as_str().expect("stepId").to_string();
    let (st, runs_list) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/bots/{bot_id}/runs"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(runs_list["runs"].as_array().map(Vec::len), Some(1));

    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/approvals"),
        Some(json!({ "runId": run_id, "stepId": step_id, "channel": "desktop" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, app_list) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/bots/approvals?botId={bot_id}&status=pending"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(app_list["approvals"].as_array().map(Vec::len), Some(1));

    let (st, msg_post) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/messages"),
        Some(json!({ "conversationId": "conv-1", "content": "hello bot" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(msg_post["conversationId"], "conv-1");
    let (st, msg_get) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/bots/{bot_id}/messages?conversationId=conv-1"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(msg_get["messages"].as_array().map(Vec::len), Some(2));

    let (st, page_post) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/pages"),
        Some(json!({ "title": "KPI Page", "sourceKind": "page_blocks_v1", "blocks": [] })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let page_id = page_post["pageId"].as_str().expect("pageId").to_string();
    let (st, pages_get) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/bots/{bot_id}/pages"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(pages_get["pages"].as_array().map(Vec::len), Some(1));
    let (st, bundle_get) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/bots/{bot_id}/pages/{page_id}/bundle"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(bundle_get["bundle"]["title"], "KPI Page");
    let (st, revoke_resp) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/pages/{page_id}/revoke"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(revoke_resp["revoked"], true);
    let (st, revoked_bundle) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/bots/{bot_id}/pages/{page_id}/bundle"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::GONE);
    assert_eq!(revoked_bundle["error"]["code"], "page_revoked");

    let db_reopen = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen db");
    let now_ms = chrono::Utc::now().timestamp_millis();
    let commit40 = "0123456789abcdef0123456789abcdef01234567";
    let sha64 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    db_reopen
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_worktrees \
                 (worktree_id, bot_id, run_id, repo_id, slug, canonical_path, mirror_repo_path, commit_sha, status, lock_reason, created_at, updated_at) \
                 VALUES ('wt-1', ?1, ?2, 'repo-1', 'wt-slug-1', '/tmp/wt-slug-1', '/tmp/mirror', ?3, 'ACTIVE', 'run', ?4, ?4)",
                params![bot_id, run_id, commit40, now_ms],
            )?;
            conn.execute(
                "INSERT INTO bot_skills \
                 (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at) \
                 VALUES (?1, 'skill-1', ?2, ?3, 'owner', ?4)",
                params![bot_id, commit40, sha64, now_ms],
            )?;
            conn.execute(
                "INSERT INTO bot_skill_catalog \
                 (bot_id, skill_id, git_commit, tree_sha256, name, description, manifest_json, instructions_bytes, origin, pinned_by, pinned_at) \
                 VALUES (?1, 'skill-1', ?2, ?3, 'Skill One', 'Desc', '{}', 10, 'owner', 'owner', ?4)",
                params![bot_id, commit40, sha64, now_ms],
            )?;
            conn.execute(
                "INSERT INTO bot_playbooks \
                 (playbook_id, bot_id, name, revision, status, parameters_json, steps_json, playbook_sha256, created_at, updated_at) \
                 VALUES ('pb-1', ?1, 'Playbook One', 1, 'draft', '{}', '[]', ?2, ?3, ?3)",
                params![bot_id, sha64, now_ms],
            )?;
            Ok(())
        })
        .expect("seed worktree/skill/playbook");

    let (st, wt_list) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/bots/{bot_id}/worktrees"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(wt_list["worktrees"].as_array().map(Vec::len), Some(1));
    let (st, wt_del) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/worktrees/wt-1/force-delete"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(wt_del["retired"], true);
    let (st, wt_del2) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/worktrees/wt-1/force-delete"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(wt_del2["error"]["code"], "worktree_already_retired");

    let (st, sk_list) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/bots/{bot_id}/skills"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(sk_list["skills"][0]["skillId"], "skill-1");
    let (st, pb_list) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/bots/{bot_id}/playbooks"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(pb_list["playbooks"][0]["playbookId"], "pb-1");

    db_reopen
        .create_bot_workflow_definition(
            &bot_id,
            &json!({
                "workflowId": "wf-gap",
                "name": "Gap Approval",
                "enabled": true,
                "steps": [{
                    "stepName": "approve",
                    "kind": "ask_owner",
                    "question": "Approve gap workflow?",
                    "outputKey": "decision"
                }]
            }),
        )
        .expect("create wf1 def");
    let wf1 = db_reopen
        .start_bot_workflow_run(&bot_id, "wf-gap", &json!({}))
        .expect("start wf1 run");
    let wfr1 = wf1["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("wfr1")
        .to_string();
    let ho1_id = wf1["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("ho1")
        .to_string();
    let wf2 = db_reopen
        .create_workflow_run(
            &bot_id,
            &json!({ "workflowId": "wf-cancel", "stepCount": 2 }),
        )
        .expect("create wf2 run");
    let wfr2 = wf2["workflowRunId"].as_str().expect("wfr2").to_string();

    let (st, wf_list) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/bots/workflows?botId={bot_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(wf_list["workflows"].as_array().map(Vec::len), Some(2));
    let (st, wf_steps) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/bots/workflows/{wfr1}/steps"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(wf_steps["handoffs"][0]["handoffId"], ho1_id);

    let (st, ho_done) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/workflows/{wfr1}/handoffs/{ho1_id}/complete"),
        Some(json!({ "output": { "approved": true } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ho_done["workflowRun"]["status"], "SUCCEEDED");

    let (st, wf_cancel) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/workflows/{wfr2}/cancel"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(wf_cancel["workflowRun"]["status"], "CANCELLED");

    let (st, w_post) = http_req(
        port,
        token,
        Method::POST,
        "/api/bots/watches",
        Some(json!({ "watchId": "w-1", "botId": bot_id, "routineId": "rt-w1" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(w_post["watchId"], "w-1");
    let (st, w_get) = http_req(port, token, Method::GET, "/api/bots/watches", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(w_get["watches"][0]["watchId"], "w-1");
    let (st, w_dis) = http_req(
        port,
        token,
        Method::POST,
        "/api/bots/watches",
        Some(json!({ "action": "set_disabled", "watchId": "w-1", "disabled": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(w_dis["watchDisabled"], true);

    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/bots/rooms",
        Some(json!({ "roomId": "room-1", "name": "Ops Room", "mode": "coordinator" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, rooms_get) = http_req(port, token, Method::GET, "/api/bots/rooms", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rooms_get["rooms"][0]["roomId"], "room-1");

    let (st, gen_post) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/genui"),
        Some(json!({ "blockId": "blk-1", "kind": "form" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(gen_post["blockId"], "blk-1");
    let (st, gen_get) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/bots/{bot_id}/genui/blk-1"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(gen_get["blockId"], "blk-1");
    let (st, gen_sub) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/genui/blk-1/submit"),
        Some(json!({ "values": { "answer": "yes" } })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert!(gen_sub["approvalId"].as_str().is_some());

    let (st, rt_post) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/routines"),
        Some(json!({ "routineId": "rt-1", "title": "Check", "paused": true })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let rt_id = rt_post["routineId"].as_str().expect("rt_id").to_string();
    let (st, rt_patch) = http_req(
        port,
        token,
        Method::PATCH,
        &format!("/api/bots/{bot_id}/routines/{rt_id}"),
        Some(json!({ "paused": false, "title": "Check Updated" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rt_patch["routine"]["paused"], false);
    let (st, rt_del) = http_req(
        port,
        token,
        Method::DELETE,
        &format!("/api/bots/{bot_id}/routines/{rt_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rt_del["ok"], true);

    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/connectors",
        Some(json!({ "id": "conn-1", "kind": "slack", "label": "Slack" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, _) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/connectors/bots/{bot_id}/bindings/conn-1"),
        Some(json!({ "mode": "read_only", "ownerOnlyChat": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, cb_get) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/connectors/bots/{bot_id}/bindings"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(cb_get["bindings"].as_array().map(Vec::len), Some(1));
    let (st, _) = http_req(
        port,
        token,
        Method::DELETE,
        &format!("/api/connectors/bots/{bot_id}/bindings/conn-1"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, cb_after) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/connectors/bots/{bot_id}/bindings"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(cb_after["bindings"].as_array().map(Vec::len), Some(0));

    let (st, pair_req) = http_req(
        port,
        token,
        Method::POST,
        "/api/channels/pairings/request",
        Some(json!({
            "provider": "telegram",
            "senderId": "tg_gap_test",
            "displayName": "Gap Test",
            "requestedScopes": ["board:read"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = pair_req["id"].as_str().expect("pid").to_string();
    let (st, pair_del) = http_req(
        port,
        token,
        Method::DELETE,
        &format!("/api/channels/pairings/{pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(pair_del["ok"], true);
    let (st, _) = http_req(
        port,
        token,
        Method::DELETE,
        &format!("/api/channels/pairings/{pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, s_resp) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "role": "worker",
            "projectId": proj.id,
            "cwd": repo_dir.to_str().expect("repo path")
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let sid = s_resp["session"]["id"].as_str().expect("sid").to_string();

    fs::write(repo_dir.join("README.md"), "updated\n").expect("modify readme");
    let (st, g_status) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/sessions/{sid}/git/status"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(g_status["clean"], false);
    assert_eq!(g_status["files"][0]["path"], "README.md");

    let (st, g_diff) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/sessions/{sid}/diff"),
        Some(json!({ "kind": "uncommitted" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        g_diff["diff"]
            .as_str()
            .is_some_and(|d| d.contains("+updated"))
    );

    let (st, g_commit) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/sessions/{sid}/git/commit"),
        Some(json!({ "message": "update readme" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(g_commit["sha"].as_str().is_some_and(|s| s.len() == 40));

    let (st, g_status_clean) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/sessions/{sid}/git/status"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(g_status_clean["clean"], true);

    let (st, g_push_bad) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/sessions/{sid}/git/push"),
        Some(json!({ "remote": "--exec=evil" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(g_push_bad["error"]["code"], "invalid_git_ref");

    let branch = g_status_clean["branch"]
        .as_str()
        .unwrap_or("main")
        .to_string();
    let (st, g_push) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/sessions/{sid}/git/push"),
        Some(json!({ "remote": "origin", "branch": branch })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(g_push["ok"], true);

    let (st, st_post) = http_req(
        port,
        token,
        Method::POST,
        "/api/studios",
        Some(json!({ "id": "studio-1", "name": "Design Studio" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(st_post["id"], "studio-1");
    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/studios/studio-1/sessions",
        Some(json!({ "id": "ss-1", "title": "Draft 1" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/studios/studio-1/deliverables",
        Some(json!({ "artifactId": "art-1", "filename": "report.pdf", "mimeType": "application/pdf" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, sign_err) = http_req(
        port,
        token,
        Method::POST,
        "/api/studios/studio-1/deliverables/art-1/sign-off",
        Some(json!({ "confirmedHuman": false })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(sign_err["error"]["code"], "human_confirmation_required");
    let (st, sign_ok) = http_req(
        port,
        token,
        Method::POST,
        "/api/studios/studio-1/deliverables/art-1/sign-off",
        Some(json!({ "confirmedHuman": true, "note": "LGTM" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(sign_ok["deliverable"]["verificationStatus"], "signed_off");

    let (st, rec_post) = http_req(
        port,
        token,
        Method::POST,
        "/api/studios/recipes",
        Some(json!({ "recipeId": "rec-1", "name": "Daily Digest" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(rec_post["recipeId"], "rec-1");
    let (st, rec_exp) = http_req(
        port,
        token,
        Method::POST,
        "/api/studios/recipes/rec-1/export",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rec_exp["bundle"]["recipe"]["recipeId"], "rec-1");
    let (st, rec_clone) = http_req(
        port,
        token,
        Method::POST,
        "/api/studios/recipes/rec-1/clone",
        Some(json!({ "name": "Daily Digest Clone" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let cloned_id = rec_clone["recipe"]["recipeId"]
        .as_str()
        .expect("cloned id")
        .to_string();

    let (st, hp_list) = http_req(port, token, Method::GET, "/api/harness-progress", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hp_list["runs"][0]["runId"], "af-run-1");
    let (st, hp_one) = http_req(
        port,
        token,
        Method::GET,
        "/api/harness-progress/af-run-1",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hp_one["runId"], "af-run-1");
    let (st, _) = http_req(
        port,
        token,
        Method::GET,
        "/api/harness-progress/..bad",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let qa_root = data_dir.join("qa-evidence");
    fs::create_dir_all(qa_root.join("shots")).expect("qa-evidence shots");
    let png_bytes = b"\x89PNG\r\n\x1a\nfake-png-bytes";
    fs::write(qa_root.join("shots/after.png"), png_bytes).expect("write png");
    let png_sha = sha256_lower_hex(png_bytes);
    let valid_build = json!({
        "platform": "android",
        "packageName": "com.example.gap",
        "sourceCommitSha": "a".repeat(40),
        "artifactSha256": "b".repeat(64),
        "versionCode": 1,
        "versionName": "1.0.0",
        "buildVariant": "release",
        "producer": "ci"
    });
    let (st, qa_post) = http_req(
        port,
        token,
        Method::POST,
        "/api/qa-evidence",
        Some(json!({
            "projectId": proj.id,
            "layer": "release_build",
            "hostCli": "codex",
            "build": valid_build,
            "artifacts": [{
                "artifactId": "shot-after",
                "kind": "moru_screenshot_jpeg",
                "mimeType": "image/png",
                "relativePath": "shots/after.png",
                "sha256": png_sha,
                "sizeBytes": png_bytes.len(),
                "capturedAt": "2026-12-22T04:30:00.000Z",
                "humanExportApproved": false
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let qa_id = qa_post["evidenceId"].as_str().expect("qa id").to_string();
    let (st, img_bytes) = http_req_raw(
        port,
        token,
        Method::GET,
        &format!("/api/qa-evidence/{qa_id}/image?artifactId=shot-after"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(img_bytes.as_slice(), png_bytes);

    let (st, qa_trav) = http_req(
        port,
        token,
        Method::POST,
        "/api/qa-evidence",
        Some(json!({
            "projectId": proj.id,
            "layer": "release_build",
            "hostCli": "codex",
            "build": valid_build,
            "artifacts": [{
                "artifactId": "bad",
                "kind": "moru_screenshot_jpeg",
                "mimeType": "image/png",
                "relativePath": "../../etc/passwd",
                "sha256": png_sha,
                "sizeBytes": png_bytes.len(),
                "capturedAt": "2026-12-22T04:30:00.000Z",
                "humanExportApproved": false
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(qa_trav["error"]["code"], "invalid_path");

    let (st, qa_abs) = http_req(
        port,
        token,
        Method::POST,
        "/api/qa-evidence",
        Some(json!({
            "projectId": proj.id,
            "layer": "release_build",
            "hostCli": "codex",
            "build": valid_build,
            "artifacts": [{
                "artifactId": "abs",
                "kind": "moru_screenshot_jpeg",
                "mimeType": "image/png",
                "relativePath": "/etc/passwd",
                "sha256": png_sha,
                "sizeBytes": png_bytes.len(),
                "capturedAt": "2026-12-22T04:30:00.000Z",
                "humanExportApproved": false
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(qa_abs["error"]["code"], "invalid_path");

    #[cfg(unix)]
    {
        let outside_file = data_dir.join("outside-secret.png");
        fs::write(&outside_file, png_bytes).expect("write outside");
        let link_path = qa_root.join("shots/escape-link.png");
        std::os::unix::fs::symlink(&outside_file, &link_path).expect("symlink");
        let (st, qa_sym) = http_req(
            port,
            token,
            Method::POST,
            "/api/qa-evidence",
            Some(json!({
                "projectId": proj.id,
                "layer": "release_build",
                "hostCli": "codex",
                "build": valid_build,
                "artifacts": [{
                    "artifactId": "sym",
                    "kind": "moru_screenshot_jpeg",
                    "mimeType": "image/png",
                    "relativePath": "shots/escape-link.png",
                    "sha256": png_sha,
                    "sizeBytes": png_bytes.len(),
                    "capturedAt": "2026-12-22T04:30:00.000Z",
                    "humanExportApproved": false
                }]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(qa_sym["error"]["code"], "invalid_path");
    }

    let (st, qa_missing_sha) = http_req(
        port,
        token,
        Method::POST,
        "/api/qa-evidence",
        Some(json!({
            "projectId": proj.id,
            "layer": "release_build",
            "hostCli": "codex",
            "build": valid_build,
            "artifacts": [{
                "artifactId": "no-sha",
                "kind": "moru_screenshot_jpeg",
                "mimeType": "image/png",
                "relativePath": "shots/after.png",
                "sizeBytes": png_bytes.len(),
                "capturedAt": "2026-12-22T04:30:00.000Z",
                "humanExportApproved": false
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(qa_missing_sha["error"]["code"], "artifact_unverified");

    let (st, qa_wrong_sha) = http_req(
        port,
        token,
        Method::POST,
        "/api/qa-evidence",
        Some(json!({
            "projectId": proj.id,
            "layer": "release_build",
            "hostCli": "codex",
            "build": valid_build,
            "artifacts": [{
                "artifactId": "wrong-sha",
                "kind": "moru_screenshot_jpeg",
                "mimeType": "image/png",
                "relativePath": "shots/after.png",
                "sha256": "0".repeat(64),
                "sizeBytes": png_bytes.len(),
                "capturedAt": "2026-12-22T04:30:00.000Z",
                "humanExportApproved": false
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(qa_wrong_sha["error"]["code"], "artifact_unverified");

    let (st, qa_wrong_size) = http_req(
        port,
        token,
        Method::POST,
        "/api/qa-evidence",
        Some(json!({
            "projectId": proj.id,
            "layer": "release_build",
            "hostCli": "codex",
            "build": valid_build,
            "artifacts": [{
                "artifactId": "bad-size",
                "kind": "moru_screenshot_jpeg",
                "mimeType": "image/png",
                "relativePath": "shots/after.png",
                "sha256": png_sha,
                "sizeBytes": 99999,
                "capturedAt": "2026-12-22T04:30:00.000Z",
                "humanExportApproved": false
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(qa_wrong_size["error"]["code"], "artifact_unverified");

    let (st, qa_bad_shape) = http_req(
        port,
        token,
        Method::POST,
        "/api/qa-evidence",
        Some(json!({
            "projectId": proj.id,
            "layer": "release_build",
            "hostCli": "codex",
            "build": valid_build,
            "artifacts": "not-an-array"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(qa_bad_shape["error"]["code"], "invalid_request");

    let legacy_trav = db_reopen
        .create_qa_evidence(
            &json!({
                "projectId": proj.id,
                "layer": "release_build",
                "artifacts": [{
                    "artifactId": "legacy-bad",
                    "mimeType": "image/png",
                    "relativePath": "../../etc/passwd"
                }]
            }),
            "desktop_owner:local-human",
        )
        .expect("insert legacy traversal record");
    let bad_qa_id = legacy_trav["evidenceId"]
        .as_str()
        .expect("bad qa id")
        .to_string();
    let (st, trav_err) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/qa-evidence/{bad_qa_id}/image"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(trav_err["error"]["code"], "invalid_path");

    let legacy_unhashed = db_reopen
        .create_qa_evidence(
            &json!({
                "projectId": proj.id,
                "layer": "release_build",
                "artifacts": [{
                    "artifactId": "legacy-no-sha",
                    "mimeType": "image/png",
                    "relativePath": "shots/after.png",
                    "sha256": ""
                }]
            }),
            "desktop_owner:local-human",
        )
        .expect("insert legacy unhashed record");
    let unhashed_qa_id = legacy_unhashed["evidenceId"]
        .as_str()
        .expect("unhashed qa id")
        .to_string();
    let (st, unhashed_err) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/qa-evidence/{unhashed_qa_id}/image"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(unhashed_err["error"]["code"], "artifact_unverified");

    let missing_file_rec = db_reopen
        .create_qa_evidence(
            &json!({
                "projectId": proj.id,
                "layer": "release_build",
                "artifacts": [{
                    "artifactId": "missing-on-disk",
                    "mimeType": "image/png",
                    "relativePath": "shots/does-not-exist.png",
                    "sha256": png_sha
                }]
            }),
            "desktop_owner:local-human",
        )
        .expect("insert missing file record");
    let missing_qa_id = missing_file_rec["evidenceId"]
        .as_str()
        .expect("missing qa id")
        .to_string();
    let (st, missing_err) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/qa-evidence/{missing_qa_id}/image"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(missing_err["error"]["code"], "image_not_found");

    fs::write(
        qa_root.join("shots/after.png"),
        b"\x89PNG\r\n\x1a\ntampered-bytes",
    )
    .expect("tamper png on disk");
    let (st, tampered_err) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/qa-evidence/{qa_id}/image?artifactId=shot-after"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(tampered_err["error"]["code"], "artifact_unverified");

    let (st, _) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "factory": { "enabled": true } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{}/vision", proj.id),
        Some(json!({ "vision": "# Goals\nShip verified work.\n" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{}/autonomy", proj.id),
        Some(json!({
            "mode": "software_factory",
            "limits": {
                "dailyBudgetUsd": 25.0,
                "specApproval": true
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, admitted) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{}/factory/admit", proj.id),
        Some(json!({
            "workKey": "issue:10",
            "title": "Spec approval real flow"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{admitted}");
    let fi_id = admitted["id"].as_str().expect("admitted id").to_string();

    let (st, tick_spec) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{}/factory/tick", proj.id),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{tick_spec}");

    let (st, pending_item) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{}/factory/items/{fi_id}", proj.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{pending_item}");
    assert_eq!(pending_item["stage"], "building", "{pending_item}");
    assert_eq!(
        pending_item["item"]["specApproval"]["state"], "pending",
        "{pending_item}"
    );

    let (st, f_spec_changes) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/{fi_id}/spec", proj.id),
        Some(json!({ "decision": "changes_requested", "feedback": "tighten scope" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{f_spec_changes}");
    assert_eq!(
        f_spec_changes["item"]["specApproval"]["state"],
        "changes_requested"
    );

    let (st, f_retry) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/{fi_id}/retry", proj.id),
        Some(json!({ "mode": "rebuild" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{f_retry}");
    assert_eq!(f_retry["stage"], "queued");

    let (st, tick_spec_2) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{}/factory/tick", proj.id),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{tick_spec_2}");

    let (st, f_spec) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/{fi_id}/spec", proj.id),
        Some(json!({ "decision": "approve" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{f_spec}");
    assert_eq!(f_spec["item"]["specApproval"]["state"], "approved");

    let (st, f_dismiss) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/{fi_id}/dismiss", proj.id),
        Some(json!({ "reason": "not needed" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(f_dismiss["stage"], "rejected");

    let (st, bad_usage) = http_req(
        port,
        token,
        Method::PUT,
        "/api/usage/settings",
        Some(json!({
            "budgets": [{
                "id": "b-bad",
                "projectId": null,
                "period": "yearly",
                "limitUsd": -5.0,
                "warnAtPercent": 80,
                "enabled": true
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_usage}");
    assert_eq!(bad_usage["error"]["code"], "invalid_usage_settings");

    let (st, valid_disabled_budget) = http_req(
        port,
        token,
        Method::PUT,
        "/api/usage/settings",
        Some(json!({
            "budgets": [{
                "id": "b-off",
                "projectId": null,
                "period": "daily",
                "limitUsd": 0.01,
                "warnAtPercent": 50,
                "enabled": false
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{valid_disabled_budget}");
    let (st, bud_resp) = http_req(port, token, Method::GET, "/api/usage/budgets", None).await;
    assert_eq!(st, StatusCode::OK, "{bud_resp}");
    assert_eq!(bud_resp["budgets"][0]["budget"]["id"], "b-off");
    assert_eq!(bud_resp["budgets"][0]["budget"]["enabled"], false);
    assert_eq!(bud_resp["budgets"][0]["state"], "ok");

    {
        let state_ref = srv.state();
        let db = state_ref.db.as_ref().expect("db");
        db.upsert_factory_item(
            &proj.id,
            Some("fi-2"),
            "merged",
            "issue-11",
            &json!({
                "id": "fi-2",
                "workKey": "issue-11",
                "stage": "merged",
                "spotCheck": {
                    "state": "pending",
                    "reason": "sampled",
                    "sampledAt": "2026-12-08T00:00:00Z"
                },
                "builderProvider": "codex",
                "reviewerProvider": "claude",
                "attempts": 0
            }),
        )
        .expect("seed fi-2");
    }
    let (st, f_spot) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/fi-2/spot-check", proj.id),
        Some(json!({ "state": "looks_good", "note": "clean merge" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(f_spot["spotCheck"]["state"], "looks_good");

    let (st, f_sc) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{}/factory/scorecard?days=30", proj.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(f_sc["finished"], 2);
    assert_eq!(f_sc["merged"], 1);
    assert_eq!(f_sc["firstPass"], 1);

    let (st, f_dig) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{}/factory/digest", proj.id),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(f_dig["digest"]["shipped"].as_array().map(Vec::len), Some(1));

    let (st, f_state) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{}/factory", proj.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{f_state}");
    assert_eq!(f_state["digests"].as_array().map(Vec::len), Some(1));
    assert_eq!(f_state["digests"][0]["id"], f_dig["id"]);

    let digest_day = f_dig["day"].as_str().expect("digest day").to_string();
    let digest_item = format!("inbox:factory-digest:{}:{digest_day}", proj.id);
    let digest_path = format!("/api/projects/{}/factory/digest", proj.id);
    let digest_entries = |inbox: &Value| -> Vec<Value> {
        inbox
            .as_array()
            .expect("inbox list")
            .iter()
            .filter(|item| {
                item["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("inbox:factory-digest:"))
            })
            .cloned()
            .collect()
    };
    for _ in 0..2 {
        let (st, inbox) = http_req(port, token, Method::GET, "/api/inbox", None).await;
        assert_eq!(st, StatusCode::OK, "{inbox}");
        let raised = digest_entries(&inbox);
        assert_eq!(raised.len(), 1, "{inbox}");
        assert_eq!(raised[0]["id"], digest_item.as_str());
        assert_eq!(raised[0]["kind"], "message");
        assert_eq!(raised[0]["status"], "open");
        assert_eq!(raised[0]["notify"], "factory");
        assert_eq!(raised[0]["priority"], "low");
        assert_eq!(raised[0]["projectId"], proj.id.as_str());
        assert!(
            raised[0]["body"]
                .as_str()
                .is_some_and(|body| body.starts_with("완료 1건 · 거절 1건")),
            "{inbox}"
        );
        let (st, again) = http_req(
            port,
            token,
            Method::POST,
            &digest_path,
            Some(json!({ "day": digest_day })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{again}");
    }

    let (st, resolved) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/inbox/{digest_item}/resolve"),
        Some(json!({ "status": "resolved" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{resolved}");
    assert_eq!(resolved["status"], "resolved");
    let (st, again) = http_req(
        port,
        token,
        Method::POST,
        &digest_path,
        Some(json!({ "day": digest_day })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{again}");
    let (st, inbox) = http_req(port, token, Method::GET, "/api/inbox", None).await;
    assert_eq!(st, StatusCode::OK, "{inbox}");
    let kept = digest_entries(&inbox);
    assert_eq!(kept.len(), 1, "{inbox}");
    assert_eq!(kept[0]["status"], "resolved", "{inbox}");

    srv.state()
        .db
        .as_ref()
        .expect("db")
        .upsert_factory_item(
            &proj.id,
            Some("fi-3"),
            "merged",
            "issue-12",
            &json!({ "id": "fi-3", "workKey": "issue-12", "stage": "merged", "attempts": 0 }),
        )
        .expect("seed fi-3");
    let (st, again) = http_req(
        port,
        token,
        Method::POST,
        &digest_path,
        Some(json!({ "day": digest_day })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{again}");
    let (st, inbox) = http_req(port, token, Method::GET, "/api/inbox", None).await;
    assert_eq!(st, StatusCode::OK, "{inbox}");
    let changed = digest_entries(&inbox);
    assert_eq!(changed.len(), 1, "{inbox}");
    assert_eq!(changed[0]["id"], digest_item.as_str());
    assert_eq!(changed[0]["status"], "open", "{inbox}");
    assert!(
        changed[0]["body"]
            .as_str()
            .is_some_and(|body| body.starts_with("완료 2건 · 거절 1건")),
        "{inbox}"
    );

    srv.shutdown().await;

    let srv2 = spawn_server(config, None).await.expect("respawn server");
    let port2 = srv2.port();
    let (st, st_persisted) =
        http_req(port2, token, Method::GET, "/api/studios/studio-1", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        st_persisted["deliverables"][0]["verificationStatus"],
        "signed_off"
    );
    let (st, rec_persisted) = http_req(
        port2,
        token,
        Method::GET,
        &format!("/api/studios/recipes/{cloned_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rec_persisted["recipe"]["name"], "Daily Digest Clone");

    srv2.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn factory_digest_lists_newest_first_and_says_how_many_it_left_out() {
    let temp = unique_temp_dir("digest-shape");
    let data_dir = temp.join("data");
    let lock_home = temp.join("lock");
    let repo_dir = temp.join("repo");
    for dir in [&data_dir, &lock_home, &repo_dir] {
        fs::create_dir_all(dir).expect("dir");
    }
    let db_path = data_dir.join("agentflow.db");
    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
    let project = db
        .create_project(&json!({
            "id": "proj-digest",
            "name": "Digest Project",
            "path": repo_dir.to_str().expect("repo path")
        }))
        .expect("create project")
        .0;
    let seed = |id: &str, stage: &str, item: &Value| {
        db.upsert_factory_item(&project.id, Some(id), stage, id, item)
            .expect("seed item");
    };
    seed("fi-m", "merged", &json!({ "title": "완료 글" }));
    seed("fi-r", "rejected", &json!({ "title": "거절 글" }));
    seed("fi-f", "failed", &json!({ "title": "실패 글" }));
    seed("fi-a", "queued", &json!({ "title": "첫 대기 글" }));
    seed("fi-b", "candidate", &json!({ "title": "둘째 대기 글" }));
    drop(db);

    let token = "gap-closure-test-token-0123456789abcdef";
    let config = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.7.10-test".to_string(),
        instance_id: "digest-inst".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server_without_af_projector(config, None)
        .await
        .expect("spawn server");
    let port = srv.port();
    let digest_path = format!("/api/projects/{}/factory/digest", project.id);
    let day = json!({ "day": "2026-12-23" });
    let (st, mut response) =
        http_req(port, token, Method::POST, &digest_path, Some(day.clone())).await;
    assert_eq!(st, StatusCode::CREATED, "{response}");
    for pointer in ["", "/digest"] {
        let part = response.pointer_mut(pointer).expect("digest part");
        part["id"] = json!("digest-id");
        part["projectId"] = json!("project-id");
        part["createdAt"] = json!("2026-12-23T00:00:00+00:00");
    }
    let expected: Value =
        serde_json::from_str(include_str!("fixtures/factory_digest_response.json"))
            .expect("fixture");
    assert_eq!(response, expected);

    let digest_item = format!("inbox:factory-digest:{}:2026-12-23", project.id);
    let (st, resolved) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/inbox/{digest_item}/resolve"),
        Some(json!({ "status": "resolved" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{resolved}");
    srv.state()
        .db
        .as_ref()
        .expect("db")
        .upsert_factory_item(
            &project.id,
            Some("fi-a"),
            "building",
            "fi-a",
            &json!({ "title": "첫 대기 글" }),
        )
        .expect("move item");
    let (st, again) = http_req(port, token, Method::POST, &digest_path, Some(day)).await;
    assert_eq!(st, StatusCode::CREATED, "{again}");
    let (st, inbox) = http_req(port, token, Method::GET, "/api/inbox", None).await;
    assert_eq!(st, StatusCode::OK, "{inbox}");
    let entry = inbox
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == digest_item.as_str()))
        .expect("digest entry");
    assert_eq!(entry["status"], "resolved", "{inbox}");

    for n in 0..10 {
        let id = format!("fi-w{n}");
        srv.state()
            .db
            .as_ref()
            .expect("db")
            .upsert_factory_item(
                &project.id,
                Some(&id),
                "queued",
                &id,
                &json!({ "title": format!("새 대기 {n}") }),
            )
            .expect("seed newer item");
    }
    let (st, newer) = http_req(
        port,
        token,
        Method::POST,
        &digest_path,
        Some(json!({ "day": "2026-12-23" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{newer}");
    let (st, inbox) = http_req(port, token, Method::GET, "/api/inbox", None).await;
    assert_eq!(st, StatusCode::OK, "{inbox}");
    let body = inbox
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == digest_item.as_str()))
        .and_then(|item| item["body"].as_str())
        .expect("digest body");
    assert!(body.contains("새 대기 9"), "{body}");
    assert!(!body.contains("첫 대기 글"), "{body}");
    assert!(body.contains("- 대기: 외 2건"), "{body}");

    let (st, blank) = http_req(
        port,
        token,
        Method::POST,
        &digest_path,
        Some(json!({ "day": "   " })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{blank}");
    assert_eq!(blank["day"], blank["digest"]["day"], "{blank}");

    let (st, short) = http_req(
        port,
        token,
        Method::POST,
        &digest_path,
        Some(json!({ "day": "2026-1-5" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{short}");
    assert_eq!(short["day"], "2026-01-05", "{short}");
    assert_eq!(short["digest"]["day"], "2026-01-05", "{short}");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn bot_route_steps_drive_provider_resolution_and_fail_closed() {
    let temp = unique_temp_dir("bot-route-steps-g005");
    let data_dir = temp.join("data");
    let lock_home = temp.join("lock");
    for dir in [&data_dir, &lock_home] {
        fs::create_dir_all(dir).expect("dir");
    }
    let token = "test-route-token-0123456789abcdef";
    let config = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.7.10-test".to_string(),
        instance_id: "route-steps-g005".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server_without_af_projector(config, None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-routed",
            "slug": "bot-routed",
            "displayName": "Routed Bot",
            "agentHarness": "codex"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let claude_harness = af_protocol::providers::ProviderId::Claude
        .registration()
        .bot_binding_harness;
    let codex_harness = af_protocol::providers::ProviderId::Codex
        .registration()
        .bot_binding_harness;
    for (binding_id, harness, model, auth_mode) in [
        (
            "bind-turn-claude",
            claude_harness,
            "claude-sonnet-4-5",
            "host_cli_login",
        ),
        (
            "bind-draft-codex",
            codex_harness,
            "gpt-5.4",
            "host_cli_login",
        ),
    ] {
        let (st, body) = http_req(
            port,
            token,
            Method::PUT,
            &format!("/api/bots/provider-bindings/{binding_id}"),
            Some(json!({
                "harness": harness,
                "model": model,
                "authMode": auth_mode
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{binding_id}: {body}");
    }

    let (st, body) = http_req(
        port,
        token,
        Method::PUT,
        "/api/bots/bot-routed/route-steps",
        Some(json!({
            "routineKey": "",
            "steps": [
                { "seq": 1, "stepKey": "turn", "slot": "bot_turn", "bindingId": "bind-turn-claude" },
                { "seq": 2, "stepKey": "draft", "slot": "bot_draft", "bindingId": "bind-draft-codex" }
            ]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    let resolved = af_desk_server::bot_chat_runner::resolve_bot_provider(&db, "bot-routed")
        .expect("resolve routed bot_turn");
    assert_eq!(
        resolved,
        (
            "claude".to_string(),
            Some("claude-sonnet-4-5".to_string()),
            None
        )
    );
    let target = af_desk_server::bot_chat_runner::resolve_bot_provider_target(&db, "bot-routed")
        .expect("resolve target");
    assert_eq!(target, resolved);
    let draft = af_desk_server::bot_chat_runner::resolve_bot_provider_for_route_step(
        &db,
        "bot-routed",
        "nightly",
        "bot_draft",
    )
    .expect("resolve draft fallback");
    assert_eq!(
        draft,
        ("codex".to_string(), Some("gpt-5.4".to_string()), None)
    );

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref) \
             VALUES ('bind-direct-api', 'openai-responses', 'gpt-5.4', 'vault_ref', 'vault://direct')",
            [],
        )?;
        Ok(())
    })
    .expect("seed direct api binding");
    let (st, body) = http_req(
        port,
        token,
        Method::PUT,
        "/api/bots/bot-routed/route-steps",
        Some(json!({
            "routineKey": "",
            "steps": [
                { "seq": 1, "stepKey": "turn", "slot": "bot_turn", "bindingId": "bind-direct-api" }
            ]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let err = af_desk_server::bot_chat_runner::resolve_bot_provider(&db, "bot-routed")
        .expect_err("direct api route step must fail closed");
    assert!(
        matches!(
            err,
            af_desk_db::DbError::Forbidden {
                code: "direct_api_owner_only_required",
                ..
            }
        ),
        "unexpected error: {err:?}"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}
