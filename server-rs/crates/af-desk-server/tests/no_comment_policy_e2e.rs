#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use af_desk_db::rusqlite::params;
use af_desk_db::write::sha256_lower_hex;
use af_desk_db::{DeskDb, ProjectExecution, ProjectRecord};
use af_desk_server::agent_instructions::{
    NO_COMMENT_POLICY_INSTRUCTION_BLOCK, NO_COMMENT_POLICY_SECTION_HEADER,
    load_effective_instructions, load_effective_instructions_with_options,
};
use af_desk_server::comment_policy::{
    MAX_COMMENT_POLICY_FULL_FILES, MAX_COMMENT_POLICY_VIOLATIONS, WorktreeReadLimits,
    check_worktree_diff_with_limits,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::features::af_cli::attach::{
    AfAttachConfig, build_headless_worker_argv_with_policy, find_attach_project,
    resolve_project_no_comment_policy_from_db,
};
use af_desk_server::features::af_cli::attach_plan::{
    AttachDecision, LocalAttachState, parse_all_board_snapshot, plan_attach,
};
use af_desk_server::providers::SupportedProvider;
use af_desk_server::server::{
    ServerState, ShutdownSignals, serve_with_signals, spawn_server_with_attach_config,
};
use af_desk_server::session_runner::prepare_session_turn_context;
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-ncp-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn run_git_ok(dir: &Path, args: &[&str]) {
    let out = af_desk_server::git_env::git_std_command()
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Test User")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test User")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn init_git_repo(dir: &Path) {
    fs::create_dir_all(dir).expect("mkdir repo");
    run_git_ok(dir, &["init"]);
    run_git_ok(dir, &["config", "user.name", "Test User"]);
    run_git_ok(dir, &["config", "user.email", "test@example.com"]);
}

async fn send_req(
    port: u16,
    method: &str,
    path: &str,
    json_body: Option<&Value>,
) -> (StatusCode, Value) {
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
    let bytes = match json_body {
        Some(v) => bytes::Bytes::from(serde_json::to_vec(v).expect("encode")),
        None => bytes::Bytes::new(),
    };
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"));
    if json_body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder.body(Full::new(bytes)).expect("req");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes()
        .to_vec();
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

async fn spawn_test_server(root: &Path) -> (u16, Arc<ServerState>, tokio::task::JoinHandle<()>) {
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-ncp".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-ncp".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };
    let state = Arc::new(
        ServerState::from_config(cfg, port, None)
            .await
            .expect("from_config"),
    );
    let signals = ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state);
    let handle = tokio::spawn(async move {
        let _ = serve_with_signals(listener, srv_state, signals).await;
    });
    (port, state, handle)
}

fn seed_session_with_history(
    db: &DeskDb,
    session_id: &str,
    project_id: Option<&str>,
    cwd: &Path,
    turn_id: &str,
    evidence: &Value,
) {
    let now = "2026-12-06T00:00:00Z";
    let thread_id = format!("th-{session_id}");
    let item_id = format!("it-{session_id}-{turn_id}");
    let item_data = json!({ "fileEvidence": evidence }).to_string();
    let cwd_str = cwd.display().to_string();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
             VALUES (?1, ?2, 'agent', '{\"kind\":\"human\"}', 'Build', 'wk-ncp', '{\"kind\":\"repo\"}', 'claude', 'assisted', 'idle', ?3, ?4, ?4)",
            params![session_id, project_id, cwd_str, now],
        )?;
        conn.execute(
            "INSERT INTO threads (session_id, id, created_at) VALUES (?1, ?2, ?3)",
            params![session_id, thread_id, now],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, ?2, ?3, 'completed', ?4)",
            params![session_id, turn_id, thread_id, now],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 0, 'assistant_message', 'completed', ?5, ?6, ?6)",
            params![session_id, item_id, thread_id, turn_id, item_data, now],
        )?;
        Ok(())
    })
    .expect("seed session history");
}

fn sample_project_record(
    id: &str,
    path: &str,
    no_comment_policy: bool,
    archived_at: Option<&str>,
) -> ProjectRecord {
    ProjectRecord {
        id: id.to_string(),
        kind: "local".to_string(),
        name: id.to_string(),
        slug: id.to_string(),
        path: path.to_string(),
        is_git_repo: true,
        project_mode: af_desk_db::models::ProjectMode::Coding,
        code_scope_globs: None,
        default_branch: None,
        default_provider: None,
        default_model: None,
        default_effort: None,
        default_accounts: Default::default(),
        autonomy: None,
        autonomy_mode: "assisted".to_string(),
        vision_path: ".agent-flow/VISION.md".to_string(),
        factory_limits: None,
        kill_switch: false,
        timezone: None,
        agent_ci_env: true,
        no_comment_policy,
        execution: ProjectExecution {
            backend: "local".to_string(),
        },
        pinned: false,
        sort_order: 0,
        github: None,
        remote_warning: None,
        created_at: "2026-12-06T00:00:00Z".to_string(),
        updated_at: "2026-12-06T00:00:00Z".to_string(),
        archived_at: archived_at.map(ToString::to_string),
    }
}

fn hash_tree(root: &Path, rel_paths: &[&str]) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for rel in rel_paths {
        let bytes = fs::read(root.join(rel)).expect("read tracked file");
        map.insert((*rel).to_string(), sha256_lower_hex(&bytes));
    }
    map
}

#[tokio::test]
async fn http_project_setting_and_off_project_behavior_remain_unchanged() {
    let root = temp_dir("http-setting-off");
    let repo_dir = root.join("repo");
    init_git_repo(&repo_dir);
    fs::create_dir_all(repo_dir.join("src")).expect("mkdir src");
    fs::write(
        repo_dir.join("src/lib.rs"),
        "pub fn base() -> i32 {\n    1\n}\n",
    )
    .expect("write");
    run_git_ok(&repo_dir, &["add", "."]);
    run_git_ok(&repo_dir, &["commit", "-m", "initial"]);

    fs::write(
        repo_dir.join("src/lib.rs"),
        "pub fn base() -> i32 {\n    // forbidden if policy were on\n    2\n}\n",
    )
    .expect("modify");

    let (port, state, srv_task) = spawn_test_server(&root).await;

    for invalid in [json!("yes"), json!(null), json!(1)] {
        let (st, err) = send_req(
            port,
            "POST",
            "/api/projects",
            Some(&json!({
                "path": repo_dir.display().to_string(),
                "name": "BadProj",
                "noCommentPolicy": invalid,
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(err["error"]["code"], "invalid_no_comment_policy");
    }

    let (st, created) = send_req(
        port,
        "POST",
        "/api/projects",
        Some(&json!({
            "path": repo_dir.display().to_string(),
            "name": "OffProj",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(created["project"]["noCommentPolicy"], json!(false));
    let pid = created["project"]["id"].as_str().expect("pid").to_string();

    let (st, snap) = send_req(port, "GET", "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    let snap_proj = snap["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .find(|p| p["id"] == pid)
        .expect("project in snapshot");
    assert_eq!(snap_proj["noCommentPolicy"], json!(false));

    for invalid in [json!("true"), json!(null), json!(0)] {
        let (st, err) = send_req(
            port,
            "PATCH",
            &format!("/api/projects/{pid}"),
            Some(&json!({ "noCommentPolicy": invalid })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(err["error"]["code"], "invalid_no_comment_policy");
    }

    let db = state.db.as_ref().expect("db");
    let evidence = json!({
        "truncated": false,
        "files": [{
            "path": "src/lib.rs",
            "action": "edit",
            "state": "applied",
            "patch": "@@ -1,3 +1,4 @@\n pub fn base() -> i32 {\n+    // historical comment\n     2\n }\n",
            "patchTruncated": false
        }]
    });
    seed_session_with_history(db, "sess-off", Some(&pid), &repo_dir, "turn-1", &evidence);
    seed_session_with_history(db, "sess-orphan", None, &repo_dir, "turn-orphan", &evidence);

    let (st, uncommitted) = send_req(
        port,
        "POST",
        "/api/sessions/sess-off/diff",
        Some(&json!({ "kind": "uncommitted" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        uncommitted.get("commentPolicy").is_none(),
        "off project uncommitted diff must omit commentPolicy: {uncommitted}"
    );

    let (st, hist_session) = send_req(
        port,
        "POST",
        "/api/sessions/sess-off/diff",
        Some(&json!({ "kind": "session" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        hist_session.get("commentPolicy").is_none(),
        "off project session historical diff must omit commentPolicy: {hist_session}"
    );

    let (st, hist_turn) = send_req(
        port,
        "POST",
        "/api/sessions/sess-off/diff",
        Some(&json!({ "kind": "turn", "turnId": "turn-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        hist_turn.get("commentPolicy").is_none(),
        "off project turn historical diff must omit commentPolicy: {hist_turn}"
    );

    let (st, hist_orphan) = send_req(
        port,
        "POST",
        "/api/sessions/sess-orphan/diff",
        Some(&json!({ "kind": "session" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        hist_orphan.get("commentPolicy").is_none(),
        "session without project_id must treat policy as off: {hist_orphan}"
    );

    let (st, toggled_on) = send_req(
        port,
        "PATCH",
        &format!("/api/projects/{pid}"),
        Some(&json!({ "noCommentPolicy": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(toggled_on["noCommentPolicy"], json!(true));

    let (st, toggled_off) = send_req(
        port,
        "PATCH",
        &format!("/api/projects/{pid}"),
        Some(&json!({ "noCommentPolicy": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(toggled_off["noCommentPolicy"], json!(false));

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn instruction_injection_is_memory_only_and_scoped_by_role_and_attach_rules() {
    assert!(!NO_COMMENT_POLICY_INSTRUCTION_BLOCK.contains("#[allow"));
    assert!(!NO_COMMENT_POLICY_INSTRUCTION_BLOCK.contains("#[expect"));
    assert!(!NO_COMMENT_POLICY_INSTRUCTION_BLOCK.contains("@Suppress"));
    assert!(NO_COMMENT_POLICY_INSTRUCTION_BLOCK.starts_with(NO_COMMENT_POLICY_SECTION_HEADER));

    let root = temp_dir("instructions");
    let data_dir = root.join("data");
    let proj_dir = root.join("user-repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&proj_dir).expect("mkdir proj");

    let entries_before: Vec<String> = fs::read_dir(&proj_dir)
        .expect("read_dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    let mtime_before = fs::metadata(&proj_dir)
        .expect("meta")
        .modified()
        .expect("mtime");

    let off_base = load_effective_instructions(&data_dir, Some(&proj_dir));
    let off_explicit = load_effective_instructions_with_options(&data_dir, Some(&proj_dir), false);
    assert_eq!(off_base, off_explicit);
    assert!(
        !off_explicit
            .as_deref()
            .unwrap_or_default()
            .contains(NO_COMMENT_POLICY_SECTION_HEADER)
    );

    let on_with_proj = load_effective_instructions_with_options(&data_dir, Some(&proj_dir), true)
        .expect("injected instructions");
    assert!(on_with_proj.contains(NO_COMMENT_POLICY_INSTRUCTION_BLOCK));

    let on_no_proj = load_effective_instructions_with_options(&data_dir, None, true);
    assert!(
        !on_no_proj
            .as_deref()
            .unwrap_or_default()
            .contains(NO_COMMENT_POLICY_SECTION_HEADER)
    );

    let entries_after: Vec<String> = fs::read_dir(&proj_dir)
        .expect("read_dir after")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    let mtime_after = fs::metadata(&proj_dir)
        .expect("meta after")
        .modified()
        .expect("mtime after");
    assert_eq!(entries_before, entries_after);
    assert_eq!(mtime_before, mtime_after);
    assert!(!proj_dir.join(".agent-flow").exists());

    let db = Arc::new(
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
    );
    let (proj_on, _) = db
        .create_project(&json!({
            "name": "PolicyOn",
            "path": proj_dir.display().to_string(),
            "noCommentPolicy": true,
        }))
        .expect("create proj on");
    let proj_off_dir = root.join("user-repo-off");
    fs::create_dir_all(&proj_off_dir).expect("mkdir proj off");
    let (proj_off, _) = db
        .create_project(&json!({
            "name": "PolicyOff",
            "path": proj_off_dir.display().to_string(),
            "noCommentPolicy": false,
        }))
        .expect("create proj off");

    let cwd_on = proj_dir.display().to_string();
    let cwd_off = proj_off_dir.display().to_string();
    let now = "2026-12-06T00:00:00Z";
    for (sid, pid, role, cwd) in [
        ("s-coding-on", &proj_on.id, "agent", &cwd_on),
        ("s-pm-on", &proj_on.id, "pm", &cwd_on),
        ("s-orch-on", &proj_on.id, "orchestrator", &cwd_on),
        ("s-coding-off", &proj_off.id, "agent", &cwd_off),
    ] {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES (?1, ?2, ?3, '{\"kind\":\"human\"}', 'Build', 'wk', '{\"kind\":\"repo\"}', 'claude', 'assisted', 'idle', ?4, ?5, ?5)",
                params![sid, pid, role, cwd, now],
            )?;
            Ok(())
        })
        .expect("insert session");
    }

    let coding_on = prepare_session_turn_context(
        &db,
        &data_dir,
        &db.get_session("s-coding-on").expect("s-coding-on"),
        &cwd_on,
        "implement feature",
    )
    .await;
    assert!(
        coding_on
            .instructions
            .as_deref()
            .unwrap_or_default()
            .contains(NO_COMMENT_POLICY_INSTRUCTION_BLOCK),
        "coding session on enabled project must receive no-comment block"
    );

    let pm_on = prepare_session_turn_context(
        &db,
        &data_dir,
        &db.get_session("s-pm-on").expect("s-pm-on"),
        &cwd_on,
        "plan task",
    )
    .await;
    assert!(
        pm_on
            .instructions
            .as_deref()
            .unwrap_or_default()
            .contains(NO_COMMENT_POLICY_INSTRUCTION_BLOCK),
        "PM session on enabled project must receive no-comment block"
    );

    let orch_on = prepare_session_turn_context(
        &db,
        &data_dir,
        &db.get_session("s-orch-on").expect("s-orch-on"),
        &cwd_on,
        "orchestrate",
    )
    .await;
    assert!(
        !orch_on
            .instructions
            .as_deref()
            .unwrap_or_default()
            .contains(NO_COMMENT_POLICY_SECTION_HEADER),
        "orchestrator role must NOT receive project no-comment block"
    );

    let coding_off = prepare_session_turn_context(
        &db,
        &data_dir,
        &db.get_session("s-coding-off").expect("s-coding-off"),
        &cwd_off,
        "implement feature",
    )
    .await;
    assert!(
        !coding_off
            .instructions
            .as_deref()
            .unwrap_or_default()
            .contains(NO_COMMENT_POLICY_SECTION_HEADER),
        "coding session on disabled project must NOT receive no-comment block"
    );

    let fake_bin = Path::new("/usr/bin/fake-cli");
    let claude_off = build_headless_worker_argv_with_policy(
        fake_bin,
        SupportedProvider::Claude,
        &[],
        &proj_dir,
        false,
    )
    .expect("claude off");
    assert!(
        !claude_off
            .iter()
            .any(|arg| arg.contains(NO_COMMENT_POLICY_SECTION_HEADER))
    );
    let claude_on = build_headless_worker_argv_with_policy(
        fake_bin,
        SupportedProvider::Claude,
        &[],
        &proj_dir,
        true,
    )
    .expect("claude on");
    let append_idx = claude_on
        .iter()
        .position(|arg| arg == "--append-system-prompt")
        .expect("claude --append-system-prompt");
    assert!(claude_on[append_idx + 1].contains(NO_COMMENT_POLICY_INSTRUCTION_BLOCK));

    let codex_off = build_headless_worker_argv_with_policy(
        fake_bin,
        SupportedProvider::Codex,
        &[],
        &proj_dir,
        false,
    )
    .expect("codex off");
    assert!(
        !codex_off
            .iter()
            .any(|arg| arg.contains(NO_COMMENT_POLICY_SECTION_HEADER))
    );
    let codex_on = build_headless_worker_argv_with_policy(
        fake_bin,
        SupportedProvider::Codex,
        &[],
        &proj_dir,
        true,
    )
    .expect("codex on");
    assert!(
        codex_on
            .iter()
            .any(|arg| arg.contains(NO_COMMENT_POLICY_INSTRUCTION_BLOCK))
    );

    let projects = vec![
        sample_project_record("p-active-on", "/repo/a", true, None),
        sample_project_record("p-archived-on", "/repo/archived", true, Some(now)),
        sample_project_record("p-readded-active", "/repo/readded", true, None),
        sample_project_record("p-readded-archived", "/repo/readded", false, Some(now)),
        sample_project_record("p-dup-1", "/repo/dup", true, None),
        sample_project_record("p-dup-2", "/repo/dup", false, None),
    ];
    let attach_policy = |id: &str, path: Option<&str>| {
        find_attach_project(&projects, id, path).is_some_and(|proj| proj.no_comment_policy)
    };
    assert!(attach_policy("p-active-on", None));
    assert!(!attach_policy("p-archived-on", Some("/repo/a")));
    assert!(attach_policy("af-board-id", Some("/repo/a")));
    assert!(!attach_policy("af-board-id", Some("/repo/archived")));
    assert!(attach_policy("af-board-id", Some("/repo/readded")));
    assert!(!attach_policy("af-board-id", Some("/repo/dup")));

    assert!(resolve_project_no_comment_policy_from_db(
        &db,
        &proj_on.id,
        None
    ));
    assert!(resolve_project_no_comment_policy_from_db(
        &db,
        "af-board-unknown-id",
        Some(&cwd_on)
    ));
    assert!(!resolve_project_no_comment_policy_from_db(
        &db,
        &proj_off.id,
        Some(&cwd_on)
    ));
    assert!(!resolve_project_no_comment_policy_from_db(
        &db,
        "af-board-unknown-id",
        Some(&cwd_off)
    ));

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn http_session_diff_on_checks_five_languages_exceptions_pre_existing_and_historical() {
    let root = temp_dir("http-diff-on");
    let repo_dir = root.join("repo");
    init_git_repo(&repo_dir);
    for sub in ["src", "Sources", "app"] {
        fs::create_dir_all(repo_dir.join(sub)).expect("mkdir");
    }

    fs::write(
        repo_dir.join("src/lib.rs"),
        "// pre-existing rust comment\npub fn base() -> i32 {\n    1\n}\n",
    )
    .expect("write rs");
    fs::write(
        repo_dir.join("src/app.ts"),
        "// pre-existing ts comment\nexport function base(): number {\n  return 1;\n}\n",
    )
    .expect("write ts");
    fs::write(
        repo_dir.join("src/Main.kt"),
        "// pre-existing kt comment\nclass Main {\n    fun base(): Int = 1\n}\n",
    )
    .expect("write kt");
    fs::write(
        repo_dir.join("Sources/App.swift"),
        "// pre-existing swift comment\npublic func base() -> Int { 1 }\n",
    )
    .expect("write swift");
    fs::write(
        repo_dir.join("app/core.py"),
        "# pre-existing py comment\ndef base() -> int:\n    return 1\n",
    )
    .expect("write py");
    run_git_ok(&repo_dir, &["add", "."]);
    run_git_ok(&repo_dir, &["commit", "-m", "seed five languages"]);

    fs::write(
        repo_dir.join("src/lib.rs"),
        concat!(
            "// pre-existing rust comment\n",
            "// SPDX-License-Identifier: MIT\n",
            "// rustfmt::skip\n",
            "/// Public doc.\n",
            "pub fn base() -> i32 {\n",
            "    // new rust explain\n",
            "    2\n",
            "}\n",
        ),
    )
    .expect("edit rs");
    fs::write(
        repo_dir.join("src/app.ts"),
        concat!(
            "// pre-existing ts comment\n",
            "// prettier-ignore\n",
            "/** Public TS doc. */\n",
            "export function base(): number {\n",
            "  // @ts-ignore\n",
            "  return 2;\n",
            "}\n",
        ),
    )
    .expect("edit ts");
    fs::write(
        repo_dir.join("src/Main.kt"),
        concat!(
            "// pre-existing kt comment\n",
            "class Main {\n",
            "    // new kt explain\n",
            "    fun base(): Int = 2\n",
            "}\n",
        ),
    )
    .expect("edit kt");
    fs::write(
        repo_dir.join("Sources/App.swift"),
        concat!(
            "// pre-existing swift comment\n",
            "/// Public Swift doc.\n",
            "public func base() -> Int {\n",
            "    // swiftlint:disable force_cast\n",
            "    2\n",
            "}\n",
        ),
    )
    .expect("edit swift");
    fs::write(
        repo_dir.join("app/core.py"),
        concat!(
            "# pre-existing py comment\n",
            "# SPDX-License-Identifier: MIT\n",
            "def base() -> int:\n",
            "    \"\"\"Public Python docstring.\"\"\"\n",
            "    # new py explain\n",
            "    return 2  # noqa: E501\n",
        ),
    )
    .expect("edit py");
    fs::write(
        repo_dir.join("app/untracked.py"),
        "def extra() -> int:\n    return 1  # type: ignore\n",
    )
    .expect("write untracked py");

    let tracked_paths = [
        "src/lib.rs",
        "src/app.ts",
        "src/Main.kt",
        "Sources/App.swift",
        "app/core.py",
        "app/untracked.py",
    ];
    let hashes_before = hash_tree(&repo_dir, &tracked_paths);

    let (port, state, srv_task) = spawn_test_server(&root).await;
    let (st, created) = send_req(
        port,
        "POST",
        "/api/projects",
        Some(&json!({
            "path": repo_dir.display().to_string(),
            "name": "OnProj",
            "noCommentPolicy": true,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created["project"]["id"].as_str().expect("pid").to_string();

    let db = state.db.as_ref().expect("db");
    let evidence_clean_trunc = json!({
        "truncated": false,
        "files": [{
            "path": "src/lib.rs",
            "action": "edit",
            "state": "applied",
            "patch": "@@ -1,3 +1,4 @@\n pub fn base() -> i32 {\n+    // recorded turn explain\n     2\n }\n",
            "patchTruncated": false
        }]
    });
    let evidence_truncated = json!({
        "truncated": true,
        "files": [{
            "path": "app/core.py",
            "action": "edit",
            "state": "applied",
            "patch": "@@ -1,2 +1,3 @@\n def base():\n+    # recorded py explain\n     return 2\n",
            "patchTruncated": false
        }]
    });
    seed_session_with_history(
        db,
        "sess-on",
        Some(&pid),
        &repo_dir,
        "turn-clean",
        &evidence_clean_trunc,
    );
    seed_session_with_history(
        db,
        "sess-trunc",
        Some(&pid),
        &repo_dir,
        "turn-trunc",
        &evidence_truncated,
    );

    let (st, resp) = send_req(
        port,
        "POST",
        "/api/sessions/sess-on/diff",
        Some(&json!({ "kind": "uncommitted" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let policy = &resp["commentPolicy"];
    assert_eq!(policy["checked"], json!(true));
    assert_eq!(policy["truncated"], json!(false));
    assert_eq!(policy["partialContext"], json!(false));

    let violations = policy["violations"].as_array().expect("violations array");
    let actual: Vec<(String, u64, String)> = violations
        .iter()
        .map(|v| {
            (
                v["file"].as_str().expect("file").to_string(),
                v["line"].as_u64().expect("line"),
                v["kind"].as_str().expect("kind").to_string(),
            )
        })
        .collect();
    let expected = vec![
        (
            "Sources/App.swift".to_string(),
            4u64,
            "lint_suppression".to_string(),
        ),
        (
            "app/core.py".to_string(),
            5u64,
            "explanatory_comment".to_string(),
        ),
        (
            "app/core.py".to_string(),
            6u64,
            "lint_suppression".to_string(),
        ),
        (
            "app/untracked.py".to_string(),
            2u64,
            "lint_suppression".to_string(),
        ),
        (
            "src/Main.kt".to_string(),
            3u64,
            "explanatory_comment".to_string(),
        ),
        (
            "src/app.ts".to_string(),
            5u64,
            "lint_suppression".to_string(),
        ),
        (
            "src/lib.rs".to_string(),
            6u64,
            "explanatory_comment".to_string(),
        ),
    ];
    assert_eq!(actual, expected, "unexpected violations: {policy}");
    assert_eq!(policy["totalCount"], json!(expected.len()));

    assert_eq!(
        hashes_before,
        hash_tree(&repo_dir, &tracked_paths),
        "commentPolicy check must be strictly read-only"
    );
    assert!(
        !root.join("data/af-calls.jsonl").exists(),
        "diff check must never invoke af CLI"
    );

    let (st, hist_resp) = send_req(
        port,
        "POST",
        "/api/sessions/sess-on/diff",
        Some(&json!({ "kind": "turn", "turnId": "turn-clean" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let hist_policy = &hist_resp["commentPolicy"];
    assert_eq!(hist_policy["checked"], json!(true));
    assert_eq!(hist_policy["partialContext"], json!(true));
    assert_eq!(hist_policy["truncated"], json!(false));
    assert_eq!(hist_policy["totalCount"], json!(1));
    assert_eq!(hist_policy["violations"][0]["file"], "src/lib.rs");
    assert_eq!(hist_policy["violations"][0]["line"], 2);
    assert_eq!(hist_policy["violations"][0]["kind"], "explanatory_comment");

    let (st, hist_trunc_resp) = send_req(
        port,
        "POST",
        "/api/sessions/sess-trunc/diff",
        Some(&json!({ "kind": "session" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let hist_trunc_policy = &hist_trunc_resp["commentPolicy"];
    assert_eq!(hist_trunc_policy["checked"], json!(true));
    assert_eq!(hist_trunc_policy["partialContext"], json!(true));
    assert_eq!(hist_trunc_policy["truncated"], json!(true));
    assert_eq!(hist_trunc_policy["totalCount"], json!(1));
    assert_eq!(hist_trunc_policy["violations"][0]["file"], "app/core.py");

    let (st, from_ref_resp) = send_req(
        port,
        "POST",
        "/api/sessions/sess-on/diff",
        Some(&json!({ "kind": "fromRef", "fromRef": "HEAD" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let from_ref_policy = &from_ref_resp["commentPolicy"];
    assert_eq!(from_ref_policy["checked"], json!(true));
    assert_eq!(from_ref_policy["partialContext"], json!(false));
    assert_eq!(from_ref_policy["truncated"], json!(false));
    assert_eq!(from_ref_policy["totalCount"], json!(6));

    let clean_repo = root.join("clean-repo");
    init_git_repo(&clean_repo);
    fs::create_dir_all(clean_repo.join("src")).expect("mkdir clean src");
    fs::write(clean_repo.join("src/lib.rs"), "pub fn v() -> i32 { 1 }\n").expect("write clean");
    run_git_ok(&clean_repo, &["add", "."]);
    run_git_ok(&clean_repo, &["commit", "-m", "clean base"]);
    fs::write(
        clean_repo.join("src/lib.rs"),
        "// SPDX-License-Identifier: MIT\n/// Public API.\npub fn v() -> i32 { 2 }\n",
    )
    .expect("edit clean");
    let (st, clean_proj) = send_req(
        port,
        "POST",
        "/api/projects",
        Some(&json!({
            "path": clean_repo.display().to_string(),
            "name": "CleanOnProj",
            "noCommentPolicy": true,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let clean_pid = clean_proj["project"]["id"]
        .as_str()
        .expect("clean pid")
        .to_string();
    seed_session_with_history(
        db,
        "sess-clean-on",
        Some(&clean_pid),
        &clean_repo,
        "turn-clean-0",
        &json!({ "truncated": false, "files": [] }),
    );
    let (st, clean_diff) = send_req(
        port,
        "POST",
        "/api/sessions/sess-clean-on/diff",
        Some(&json!({ "kind": "uncommitted" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(clean_diff["commentPolicy"]["checked"], json!(true));
    assert_eq!(clean_diff["commentPolicy"]["violations"], json!([]));
    assert_eq!(clean_diff["commentPolicy"]["totalCount"], json!(0));
    assert_eq!(clean_diff["commentPolicy"]["truncated"], json!(false));
    assert_eq!(clean_diff["commentPolicy"]["partialContext"], json!(false));

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn worktree_diff_enforces_symlink_fifo_read_bounds_and_violation_cap() {
    let root = temp_dir("bounds");
    let workdir = root.join("worktree");
    let outside = root.join("outside");
    fs::create_dir_all(workdir.join("src")).expect("mkdir src");
    fs::create_dir_all(&outside).expect("mkdir outside");
    fs::write(
        outside.join("secret.rs"),
        "pub fn secret() {}\n// escaped secret comment\n",
    )
    .expect("write outside");

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        symlink(&outside, workdir.join("linked_dir")).expect("symlink ancestor");
        symlink(outside.join("secret.rs"), workdir.join("src/leaf_link.rs")).expect("symlink leaf");

        let fifo_path = workdir.join("src/pipe.rs");
        let mkfifo_status = Command::new("mkfifo")
            .arg(&fifo_path)
            .status()
            .expect("run mkfifo");
        assert!(mkfifo_status.success(), "mkfifo failed");

        let ancestor_symlink_diff = concat!(
            "diff --git a/linked_dir/secret.rs b/linked_dir/secret.rs\n",
            "--- a/linked_dir/secret.rs\n",
            "+++ b/linked_dir/secret.rs\n",
            "@@ -1,1 +1,2 @@\n",
            " pub fn secret() {}\n",
            "+// escaped secret comment\n",
        );
        let ancestor_report = check_worktree_diff_with_limits(
            &workdir,
            ancestor_symlink_diff,
            false,
            WorktreeReadLimits::default(),
        );
        assert!(ancestor_report.checked);
        assert!(
            ancestor_report.partial_context,
            "ancestor symlink must be rejected and fall back to hunk synthesis even when outside file matches added lines"
        );
        assert!(!ancestor_report.truncated);
        assert_eq!(ancestor_report.total_count, 1);
        assert_eq!(ancestor_report.violations[0].file, "linked_dir/secret.rs");
        assert_eq!(ancestor_report.violations[0].line, 2);

        let leaf_symlink_diff = concat!(
            "diff --git a/src/leaf_link.rs b/src/leaf_link.rs\n",
            "--- a/src/leaf_link.rs\n",
            "+++ b/src/leaf_link.rs\n",
            "@@ -1,1 +1,2 @@\n",
            " pub fn secret() {}\n",
            "+// escaped secret comment\n",
        );
        let leaf_report = check_worktree_diff_with_limits(
            &workdir,
            leaf_symlink_diff,
            false,
            WorktreeReadLimits::default(),
        );
        assert!(leaf_report.checked);
        assert!(
            leaf_report.partial_context,
            "leaf symlink must be rejected and fall back to hunk synthesis even when outside file matches added lines"
        );
        assert!(!leaf_report.truncated);
        assert_eq!(leaf_report.total_count, 1);
        assert_eq!(leaf_report.violations[0].file, "src/leaf_link.rs");
        assert_eq!(leaf_report.violations[0].line, 2);

        let fifo_diff = concat!(
            "diff --git a/src/pipe.rs b/src/pipe.rs\n",
            "--- /dev/null\n",
            "+++ b/src/pipe.rs\n",
            "@@ -0,0 +1,2 @@\n",
            "+pub fn pipe() {\n",
            "+    // fifo fallback comment\n",
        );
        let fifo_report = check_worktree_diff_with_limits(
            &workdir,
            fifo_diff,
            false,
            WorktreeReadLimits::default(),
        );
        assert!(fifo_report.checked);
        assert!(
            fifo_report.partial_context,
            "FIFO must be rejected without blocking and fall back to hunk synthesis"
        );
        assert!(!fifo_report.truncated);
        assert_eq!(fifo_report.total_count, 1);
        assert_eq!(fifo_report.violations[0].file, "src/pipe.rs");
        assert_eq!(fifo_report.violations[0].line, 2);
    }

    let mut diff_257 = String::new();
    for idx in 0..=MAX_COMMENT_POLICY_FULL_FILES {
        let rel = format!("src/f_{idx:03}.rs");
        let body = if idx == MAX_COMMENT_POLICY_FULL_FILES {
            "pub fn last() {\n    // 257th file comment\n}\n".to_string()
        } else {
            format!("pub fn f_{idx}() -> usize {{ {idx} }}\n")
        };
        fs::write(workdir.join(&rel), &body).expect("write file");
        let lines: Vec<&str> = body.lines().collect();
        diff_257.push_str(&format!(
            "diff --git a/{rel} b/{rel}\nnew file mode 100644\n--- /dev/null\n+++ b/{rel}\n@@ -0,0 +1,{} @@\n",
            lines.len()
        ));
        for line in lines {
            diff_257.push('+');
            diff_257.push_str(line);
            diff_257.push('\n');
        }
    }
    let report_257 =
        check_worktree_diff_with_limits(&workdir, &diff_257, false, WorktreeReadLimits::default());
    assert!(report_257.checked);
    assert!(
        report_257.partial_context,
        "257th file must fall back to hunk synthesis and set partialContext"
    );
    assert!(
        report_257.truncated,
        "exceeding MAX_COMMENT_POLICY_FULL_FILES must set truncated"
    );
    assert_eq!(report_257.total_count, 1);
    assert_eq!(
        report_257.violations[0].file,
        format!("src/f_{:03}.rs", MAX_COMMENT_POLICY_FULL_FILES)
    );

    let budget_a = workdir.join("src/budget_a.rs");
    let budget_b = workdir.join("src/budget_b.rs");
    let body_a = "pub fn a() {}\n".to_string();
    let body_b = "pub fn b() {\n    // over cumulative budget comment\n}\n".to_string();
    fs::write(&budget_a, &body_a).expect("write budget_a");
    fs::write(&budget_b, &body_b).expect("write budget_b");
    let budget_diff = concat!(
        "diff --git a/src/budget_a.rs b/src/budget_a.rs\n",
        "--- /dev/null\n+++ b/src/budget_a.rs\n@@ -0,0 +1,1 @@\n+pub fn a() {}\n",
        "diff --git a/src/budget_b.rs b/src/budget_b.rs\n",
        "--- /dev/null\n+++ b/src/budget_b.rs\n@@ -0,0 +1,3 @@\n",
        "+pub fn b() {\n+    // over cumulative budget comment\n+}\n",
    );
    let report_budget = check_worktree_diff_with_limits(
        &workdir,
        budget_diff,
        false,
        WorktreeReadLimits {
            max_file_bytes: 1024,
            max_total_bytes: body_a.len() as u64,
            max_full_files: 10,
            max_violations: MAX_COMMENT_POLICY_VIOLATIONS,
        },
    );
    assert!(report_budget.partial_context);
    assert!(report_budget.truncated);
    assert_eq!(report_budget.total_count, 1);

    let single_oversize = workdir.join("src/single_oversize.rs");
    let oversize_body = "pub fn big() {\n    // over single file byte limit\n}\n";
    fs::write(&single_oversize, oversize_body).expect("write single_oversize");
    let oversize_diff = concat!(
        "diff --git a/src/single_oversize.rs b/src/single_oversize.rs\n",
        "--- /dev/null\n+++ b/src/single_oversize.rs\n@@ -0,0 +1,3 @@\n",
        "+pub fn big() {\n+    // over single file byte limit\n+}\n",
    );
    let report_single_limit = check_worktree_diff_with_limits(
        &workdir,
        oversize_diff,
        false,
        WorktreeReadLimits {
            max_file_bytes: 16,
            max_total_bytes: 1024,
            max_full_files: 10,
            max_violations: MAX_COMMENT_POLICY_VIOLATIONS,
        },
    );
    assert!(report_single_limit.partial_context);
    assert!(report_single_limit.truncated);
    assert_eq!(report_single_limit.total_count, 1);

    let mut many_body = String::from("pub fn many() {\n");
    let total_violations = MAX_COMMENT_POLICY_VIOLATIONS + 5;
    for i in 0..total_violations {
        many_body.push_str(&format!("    // violation {i}\n"));
    }
    many_body.push_str("}\n");
    fs::write(workdir.join("src/many.rs"), &many_body).expect("write many");
    let many_lines: Vec<&str> = many_body.lines().collect();
    let mut many_diff = format!(
        "diff --git a/src/many.rs b/src/many.rs\n--- /dev/null\n+++ b/src/many.rs\n@@ -0,0 +1,{} @@\n",
        many_lines.len()
    );
    for line in many_lines {
        many_diff.push('+');
        many_diff.push_str(line);
        many_diff.push('\n');
    }
    let report_many =
        check_worktree_diff_with_limits(&workdir, &many_diff, false, WorktreeReadLimits::default());
    assert!(report_many.checked);
    assert!(!report_many.partial_context);
    assert!(report_many.truncated);
    assert_eq!(report_many.total_count, total_violations);
    assert_eq!(report_many.violations.len(), MAX_COMMENT_POLICY_VIOLATIONS);

    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn plan_attach_and_live_supervisor_inject_no_comment_policy_from_db_project_path() {
    const FAKE_AF_SOURCE: &str = include_str!("fixtures/fake_af_stateful.sh");
    const FAKE_HOST_ID: &str = "0190a1b2-c3d4-7e5f-8a9b-00000000f00d";

    let board_json = json!({
        "schema": "af-board/1",
        "projects": [{
            "id": "board-p1",
            "path": "/repo/policy-on-path",
            "board": {
                "cards": [{
                    "key": "card:plan1",
                    "origin": "card:plan1",
                    "card_state": "IDLE",
                    "host": FAKE_HOST_ID,
                    "run": "run-plan-1",
                    "provider": "claude"
                }],
                "runs": [{
                    "run": "run-plan-1",
                    "origin": "card:plan1",
                    "host": FAKE_HOST_ID,
                    "desired": "live",
                    "card_state": "IDLE",
                    "provider": "claude",
                    "worktree": "/wt/run-plan-1",
                    "attempt": { "task": "t1", "n": 1 },
                    "exec_args": ["--permission-mode", "auto"]
                }]
            }
        }],
        "global": {}
    })
    .to_string();
    let snapshot = parse_all_board_snapshot(&board_json).expect("parse board snapshot");
    let local = LocalAttachState {
        existing_worktrees: BTreeSet::from(["/wt/run-plan-1".to_string()]),
        ..LocalAttachState::default()
    };
    let decisions = plan_attach(&snapshot, FAKE_HOST_ID, &local, 1_000);
    assert_eq!(decisions.len(), 1);
    match &decisions[0] {
        AttachDecision::Attach(target) => {
            assert_eq!(target.project_id, "board-p1");
            assert_eq!(
                target.project_path.as_deref(),
                Some("/repo/policy-on-path"),
                "plan_attach must propagate BoardProject.path into AttachTarget.project_path"
            );
        }
        other => panic!("expected Attach decision, got {other:?}"),
    }

    let raw_root = temp_dir("attach-live-ncp");
    let root = fs::canonicalize(&raw_root).unwrap_or(raw_root);
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    let bin_dir = root.join("bin");
    let state_root = root.join("state-a");
    let claude_rec_dir = root.join("rec-claude");
    let codex_rec_dir = root.join("rec-codex");
    for d in [
        &lock_home,
        &data_dir,
        &bin_dir,
        &state_root,
        &claude_rec_dir,
        &codex_rec_dir,
    ] {
        fs::create_dir_all(d).expect("mkdir attach fixture");
    }

    let af_bin = bin_dir.join("af");
    fs::write(&af_bin, FAKE_AF_SOURCE).expect("write fake af");
    fs::set_permissions(&af_bin, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
    let af_state = bin_dir.join("fake-af-state");
    fs::create_dir_all(af_state.join("runs")).expect("mkdir af state");
    fs::write(
        af_state.join("state_root"),
        state_root.display().to_string(),
    )
    .expect("write state_root");

    let write_recorder = |name: &str, out_dir: &Path| -> PathBuf {
        let p = bin_dir.join(name);
        let script = format!(
            "#!/bin/sh\nrm -rf \"{d}\"\nmkdir -p \"{d}\"\ni=0\nfor a in \"$@\"; do\n  printf '%s' \"$a\" > \"{d}/arg_$(printf '%04d' \"$i\")\"\n  i=$((i + 1))\ndone\nexit 0\n",
            d = out_dir.display()
        );
        fs::write(&p, script).expect("write recorder script");
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).expect("chmod recorder");
        p
    };
    let claude_bin = write_recorder("claude", &claude_rec_dir);
    let codex_bin = write_recorder("codex", &codex_rec_dir);

    fs::write(
        data_dir.join("tools.lock.json"),
        json!({
            "schema": 1,
            "af": { "path": af_bin.display().to_string() },
            "providers": {
                "claude": { "path": claude_bin.display().to_string() },
                "codex": { "path": codex_bin.display().to_string() }
            }
        })
        .to_string(),
    )
    .expect("write tools.lock.json");

    let attach_cfg = AfAttachConfig {
        poll_interval: Duration::from_secs(300),
        exit_rewake_delay: Duration::from_secs(300),
        shutdown_wait_timeout: Duration::from_secs(5),
        admit_wait_timeout: Duration::from_secs(3),
        max_log_bytes: 256 * 1024,
        class_b_off_override: Some(false),
        ..AfAttachConfig::default()
    };
    let server = spawn_server_with_attach_config(
        Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TEST_TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir),
            web_dir: None,
            migrations_dir: Some(migrations_dir()),
            version: "0.7.10-ncp-attach".to_string(),
            instance_id: "inst-ncp-attach".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        },
        None,
        Some(attach_cfg),
    )
    .await
    .expect("spawn server with attach config");
    let port = server.port();

    let (st, created) = send_req(
        port,
        "POST",
        "/api/projects",
        Some(&json!({
            "path": af_state.display().to_string(),
            "name": "AttachNcpProj",
            "noCommentPolicy": true,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created["project"]["id"].as_str().expect("pid").to_string();
    assert_ne!(pid, "fake");

    let start_fake_run = |origin: &str, provider: &str, exec_args: &[&str]| -> String {
        let mut args = vec![
            "start",
            "--origin",
            origin,
            "--host",
            FAKE_HOST_ID,
            "--provider",
            provider,
        ];
        for ea in exec_args {
            args.push("--exec-arg");
            args.push(ea);
        }
        args.push("task");
        let out = Command::new(&af_bin)
            .args(&args)
            .env_remove("AF_HUMAN_SURFACE")
            .output()
            .expect("run fake af start");
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let first = String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .expect("requested json line")
            .to_string();
        let val: Value = serde_json::from_str(&first).expect("parse requested json");
        val["run"].as_str().expect("run id").to_string()
    };

    let board_turns = |run: &str| -> u64 {
        let out = Command::new(&af_bin)
            .args(["status", "--board", "--run", run])
            .env_remove("AF_HUMAN_SURFACE")
            .output()
            .expect("run fake af status");
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let val: Value = serde_json::from_slice(&out.stdout).expect("parse board json");
        val["runs"][0]["turns"].as_u64().unwrap_or(0)
    };

    let read_recorded_args = |dir: &Path| -> Vec<String> {
        let mut entries: Vec<PathBuf> = fs::read_dir(dir)
            .expect("read rec dir")
            .filter_map(Result::ok)
            .map(|e| e.path())
            .collect();
        entries.sort();
        entries
            .into_iter()
            .map(|p| fs::read_to_string(p).expect("read recorded arg"))
            .collect()
    };

    let attach = server.af_attach().expect("attach supervisor");

    let run_claude_on = start_fake_run(
        "card:ncp-claude-on",
        "claude",
        &["--permission-mode", "auto"],
    );
    let run_codex_on = start_fake_run("card:ncp-codex-on", "codex", &["-a", "never"]);
    let report_on = attach.tick_once().await;
    assert_eq!(report_on.attached_runs.len(), 2, "{report_on:?}");

    let deadline = Instant::now() + Duration::from_secs(10);
    while !(board_turns(&run_claude_on) == 1
        && board_turns(&run_codex_on) == 1
        && attach.attach_status().active_runs.is_empty())
    {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for ON workers"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let claude_on_args = read_recorded_args(&claude_rec_dir);
    let append_idx = claude_on_args
        .iter()
        .position(|a| a == "--append-system-prompt")
        .expect("ON attach claude worker must receive --append-system-prompt");
    assert!(
        claude_on_args
            .get(append_idx + 1)
            .is_some_and(|v| v.contains(NO_COMMENT_POLICY_INSTRUCTION_BLOCK)),
        "ON attach claude worker missing no-comment policy block: {claude_on_args:?}"
    );
    let codex_on_args = read_recorded_args(&codex_rec_dir);
    assert!(
        codex_on_args
            .iter()
            .any(|a| a.contains(NO_COMMENT_POLICY_INSTRUCTION_BLOCK)),
        "ON attach codex worker missing no-comment policy block: {codex_on_args:?}"
    );

    let (st, patched) = send_req(
        port,
        "PATCH",
        &format!("/api/projects/{pid}"),
        Some(&json!({ "noCommentPolicy": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(patched["noCommentPolicy"], json!(false));

    let run_claude_off = start_fake_run(
        "card:ncp-claude-off",
        "claude",
        &["--permission-mode", "auto"],
    );
    let run_codex_off = start_fake_run("card:ncp-codex-off", "codex", &["-a", "never"]);
    let report_off = attach.tick_once().await;
    assert_eq!(report_off.attached_runs.len(), 2, "{report_off:?}");

    let deadline_off = Instant::now() + Duration::from_secs(10);
    while !(board_turns(&run_claude_off) == 1
        && board_turns(&run_codex_off) == 1
        && attach.attach_status().active_runs.is_empty())
    {
        assert!(
            Instant::now() < deadline_off,
            "timed out waiting for OFF workers"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let claude_off_args = read_recorded_args(&claude_rec_dir);
    assert!(
        !claude_off_args
            .iter()
            .any(|a| a.contains(NO_COMMENT_POLICY_SECTION_HEADER)),
        "OFF attach claude worker must omit no-comment policy block: {claude_off_args:?}"
    );
    let codex_off_args = read_recorded_args(&codex_rec_dir);
    assert!(
        !codex_off_args
            .iter()
            .any(|a| a.contains(NO_COMMENT_POLICY_SECTION_HEADER)),
        "OFF attach codex worker must omit no-comment policy block: {codex_off_args:?}"
    );

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn http_diff_marks_truncated_for_untracked_caps_and_patch_truncated_and_handles_monorepo_subdir()
 {
    let root = temp_dir("http-trunc-subdir");
    let (port, state, srv_task) = spawn_test_server(&root).await;
    let db = state.db.as_ref().expect("db");

    let many_repo = root.join("many-untracked");
    init_git_repo(&many_repo);
    fs::write(many_repo.join("README.md"), "# base\n").expect("write readme");
    run_git_ok(&many_repo, &["add", "."]);
    run_git_ok(&many_repo, &["commit", "-m", "base"]);
    for i in 0..50 {
        fs::write(
            many_repo.join(format!("u_{i:02}.txt")),
            format!("item {i}\n"),
        )
        .expect("write untracked txt");
    }
    fs::write(
        many_repo.join("z_extra.rs"),
        "pub fn extra() {\n    // comment past 50 untracked files\n}\n",
    )
    .expect("write 51st rs");

    let (st, many_proj) = send_req(
        port,
        "POST",
        "/api/projects",
        Some(&json!({
            "path": many_repo.display().to_string(),
            "name": "ManyUntrackedOn",
            "noCommentPolicy": true,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let many_pid = many_proj["project"]["id"]
        .as_str()
        .expect("many pid")
        .to_string();
    seed_session_with_history(
        db,
        "sess-many-untracked",
        Some(&many_pid),
        &many_repo,
        "turn-many",
        &json!({ "truncated": false, "files": [] }),
    );

    let (st, many_resp) = send_req(
        port,
        "POST",
        "/api/sessions/sess-many-untracked/diff",
        Some(&json!({ "kind": "uncommitted" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(many_resp["commentPolicy"]["checked"], json!(true));
    assert_eq!(
        many_resp["commentPolicy"]["truncated"],
        json!(true),
        "exceeding MAX_UNTRACKED_DIFF_FILES with an extra supported-language file must set truncated: {many_resp}"
    );
    assert_eq!(many_resp["commentPolicy"]["partialContext"], json!(false));
    assert_eq!(many_resp["commentPolicy"]["totalCount"], json!(0));

    fs::remove_file(many_repo.join("z_extra.rs")).expect("remove 51st rs");
    fs::write(many_repo.join("z_extra.txt"), "unsupported 51st file\n").expect("write 51st txt");
    let (st, many_txt_resp) = send_req(
        port,
        "POST",
        "/api/sessions/sess-many-untracked/diff",
        Some(&json!({ "kind": "uncommitted" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(many_txt_resp["commentPolicy"]["truncated"], json!(false));

    let (st, _) = send_req(
        port,
        "PATCH",
        &format!("/api/projects/{many_pid}"),
        Some(&json!({ "noCommentPolicy": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    fs::write(many_repo.join("z_extra.rs"), "pub fn off_extra() {}\n").expect("restore 51st rs");
    let (st, many_off_resp) = send_req(
        port,
        "POST",
        "/api/sessions/sess-many-untracked/diff",
        Some(&json!({ "kind": "uncommitted" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(many_off_resp.get("commentPolicy").is_none());
    assert_eq!(
        many_off_resp["files"]
            .as_array()
            .map(Vec::len)
            .unwrap_or_default(),
        50
    );

    let oversize_repo = root.join("oversize-untracked");
    init_git_repo(&oversize_repo);
    fs::create_dir_all(oversize_repo.join("src")).expect("mkdir oversize src");
    fs::write(oversize_repo.join("README.md"), "# base\n").expect("write readme");
    run_git_ok(&oversize_repo, &["add", "."]);
    run_git_ok(&oversize_repo, &["commit", "-m", "base"]);
    let mut big_rs = String::from("pub fn big() {}\n");
    big_rs.push_str(&" ".repeat(256 * 1024 + 64));
    big_rs.push('\n');
    fs::write(oversize_repo.join("src/oversize.rs"), &big_rs).expect("write oversize rs");

    let (st, oversize_proj) = send_req(
        port,
        "POST",
        "/api/projects",
        Some(&json!({
            "path": oversize_repo.display().to_string(),
            "name": "OversizeUntrackedOn",
            "noCommentPolicy": true,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let oversize_pid = oversize_proj["project"]["id"]
        .as_str()
        .expect("oversize pid")
        .to_string();
    seed_session_with_history(
        db,
        "sess-oversize-untracked",
        Some(&oversize_pid),
        &oversize_repo,
        "turn-oversize",
        &json!({ "truncated": false, "files": [] }),
    );

    let (st, oversize_resp) = send_req(
        port,
        "POST",
        "/api/sessions/sess-oversize-untracked/diff",
        Some(&json!({ "kind": "uncommitted" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(oversize_resp["commentPolicy"]["checked"], json!(true));
    assert_eq!(
        oversize_resp["commentPolicy"]["truncated"],
        json!(true),
        "untracked supported-language file > MAX_UNTRACKED_DIFF_FILE_BYTES must set truncated: {oversize_resp}"
    );
    assert_eq!(
        oversize_resp["commentPolicy"]["partialContext"],
        json!(false)
    );
    assert_eq!(oversize_resp["commentPolicy"]["totalCount"], json!(0));

    fs::remove_file(oversize_repo.join("src/oversize.rs")).expect("remove oversize rs");
    fs::write(oversize_repo.join("oversize.txt"), &big_rs).expect("write oversize txt");
    let (st, oversize_txt_resp) = send_req(
        port,
        "POST",
        "/api/sessions/sess-oversize-untracked/diff",
        Some(&json!({ "kind": "uncommitted" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        oversize_txt_resp["commentPolicy"]["truncated"],
        json!(false)
    );

    let applied_patch_trunc_evidence = json!({
        "truncated": false,
        "files": [
            {
                "path": "src/lib.rs",
                "action": "edit",
                "state": "applied",
                "patch": "@@ -1,2 +1,3 @@\n pub fn kept() {}\n+// recorded violation\n",
                "patchTruncated": false
            },
            {
                "path": "src/big.rs",
                "action": "edit",
                "state": "applied",
                "patch": "@@ -1,2 +1,3 @@\n pub fn big() {}\n+// truncated file\n",
                "patchTruncated": true
            }
        ]
    });
    let failed_patch_trunc_evidence = json!({
        "truncated": false,
        "files": [
            {
                "path": "src/lib.rs",
                "action": "edit",
                "state": "applied",
                "patch": "@@ -1,2 +1,3 @@\n pub fn kept() {}\n+// recorded violation\n",
                "patchTruncated": false
            },
            {
                "path": "src/failed.rs",
                "action": "edit",
                "state": "failed",
                "patch": "@@ -1,2 +1,3 @@\n pub fn fail() {}\n",
                "patchTruncated": true
            }
        ]
    });
    seed_session_with_history(
        db,
        "sess-hist-patch-trunc",
        Some(&oversize_pid),
        &oversize_repo,
        "turn-patch-trunc",
        &applied_patch_trunc_evidence,
    );
    seed_session_with_history(
        db,
        "sess-hist-failed-trunc",
        Some(&oversize_pid),
        &oversize_repo,
        "turn-failed-trunc",
        &failed_patch_trunc_evidence,
    );

    let (st, patch_trunc_resp) = send_req(
        port,
        "POST",
        "/api/sessions/sess-hist-patch-trunc/diff",
        Some(&json!({ "kind": "session" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(patch_trunc_resp["commentPolicy"]["checked"], json!(true));
    assert_eq!(
        patch_trunc_resp["commentPolicy"]["partialContext"],
        json!(true)
    );
    assert_eq!(
        patch_trunc_resp["commentPolicy"]["truncated"],
        json!(true),
        "applied file record with patchTruncated=true must set truncated even when evidence.truncated=false: {patch_trunc_resp}"
    );
    assert_eq!(patch_trunc_resp["commentPolicy"]["totalCount"], json!(1));
    assert_eq!(
        patch_trunc_resp["commentPolicy"]["violations"][0]["file"],
        "src/lib.rs"
    );

    let (st, failed_trunc_resp) = send_req(
        port,
        "POST",
        "/api/sessions/sess-hist-failed-trunc/diff",
        Some(&json!({ "kind": "session" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        failed_trunc_resp["commentPolicy"]["truncated"],
        json!(false)
    );

    let mono_repo = root.join("monorepo");
    init_git_repo(&mono_repo);
    let api_dir = mono_repo.join("packages/api");
    fs::create_dir_all(api_dir.join("src")).expect("mkdir api src");
    fs::write(
        api_dir.join("src/lib.rs"),
        "// pre-existing monorepo comment\npub fn api() -> i32 {\n    1\n}\n",
    )
    .expect("write mono lib.rs");
    run_git_ok(&mono_repo, &["add", "."]);
    run_git_ok(&mono_repo, &["commit", "-m", "monorepo base"]);

    fs::write(
        api_dir.join("src/lib.rs"),
        "// pre-existing monorepo comment\npub fn api() -> i32 {\n    // new monorepo subdir comment\n    2\n}\n",
    )
    .expect("edit mono lib.rs");
    fs::write(
        api_dir.join("src/untracked_sub.rs"),
        "pub fn sub() -> i32 {\n    // untracked subdir comment\n    3\n}\n",
    )
    .expect("write untracked subdir rs");

    let (st, mono_proj) = send_req(
        port,
        "POST",
        "/api/projects",
        Some(&json!({
            "path": api_dir.display().to_string(),
            "name": "MonorepoSubdirOn",
            "noCommentPolicy": true,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let mono_pid = mono_proj["project"]["id"]
        .as_str()
        .expect("mono pid")
        .to_string();
    seed_session_with_history(
        db,
        "sess-mono-subdir",
        Some(&mono_pid),
        &api_dir,
        "turn-mono",
        &json!({ "truncated": false, "files": [] }),
    );

    let (st, mono_resp) = send_req(
        port,
        "POST",
        "/api/sessions/sess-mono-subdir/diff",
        Some(&json!({ "kind": "uncommitted" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let mono_files: Vec<&str> = mono_resp["files"]
        .as_array()
        .expect("mono files")
        .iter()
        .map(|f| f["path"].as_str().expect("mono file path"))
        .collect();
    assert_eq!(
        mono_files,
        vec![
            "packages/api/src/lib.rs",
            "packages/api/src/untracked_sub.rs",
        ],
        "{mono_resp}"
    );
    let mono_policy = &mono_resp["commentPolicy"];
    assert_eq!(mono_policy["checked"], json!(true));
    assert_eq!(
        mono_policy["partialContext"],
        json!(false),
        "monorepo subdirectory session must resolve tracked diff paths against git toplevel without degrading to partialContext: {mono_policy}"
    );
    assert_eq!(mono_policy["truncated"], json!(false));
    assert_eq!(mono_policy["totalCount"], json!(2), "{mono_policy}");
    let mono_violations: Vec<(&str, u64)> = mono_policy["violations"]
        .as_array()
        .expect("mono violations")
        .iter()
        .map(|v| {
            (
                v["file"].as_str().expect("file"),
                v["line"].as_u64().expect("line"),
            )
        })
        .collect();
    assert_eq!(
        mono_violations,
        vec![
            ("packages/api/src/lib.rs", 3),
            ("packages/api/src/untracked_sub.rs", 2),
        ],
        "{mono_policy}"
    );

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}
