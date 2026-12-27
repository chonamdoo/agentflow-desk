#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command as StdCommand, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::publish_credential::{
    AFDESK_DATA_VOLUME_ROOT_ENV, CODEDEN_GIT_CREDENTIAL_FILE_ENV, PUBLISH_CREDENTIAL_REDACTION,
    PUBLISH_GIT_PASSWORD_ENV, PUBLISH_GIT_USERNAME_ENV, PublishCredentialError,
    PublishCredentialErrorCode, PublishCredentialOptions, load_publish_credential,
};
use af_desk_server::routes_batch2::af_cli::{
    AfCallKind, AfInvokeOptions, invoke_af_with_env, is_publish_af_call,
};
use af_desk_server::server::{ServerState, spawn_server_with_publish_credential};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const INSTALL_TOKEN: &str = "cd50123456789abcdef0123456789abcdef0123456789abcdef0123456789abc";
const SYNTHETIC_TOKEN: &str = "ghp_SyntheticCd5PublishToken+9988/7766=5544";
const SYNTHETIC_TOKEN_ENCODED: &str = "ghp_SyntheticCd5PublishToken%2B9988%2F7766%3D5544";

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempGuard(PathBuf);

impl TempGuard {
    fn new(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "af-desk-cd5-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp root");
        let canonical = fs::canonicalize(&dir).unwrap_or(dir);
        Self(canonical)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn write_credential_file(path: &Path, content: &str, mode: u32) -> PathBuf {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir cred parent");
    }
    fs::write(path, content).expect("write cred file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod cred");
    }
    #[cfg(not(unix))]
    let _ = mode;
    path.to_path_buf()
}

fn write_executable(path: &Path, content: &str) -> PathBuf {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir exe parent");
    }
    fs::write(path, content).expect("write executable");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod exe");
    }
    path.to_path_buf()
}

fn write_tools_lock(dir: &Path, af_exe: &Path) {
    fs::create_dir_all(dir).expect("mkdir lock dir");
    let payload = json!({
        "schema": 1,
        "af": {
            "path": af_exe.display().to_string(),
            "sha256": "cd5-stub-sha256",
            "version": "2.0.0-stub"
        },
        "providers": { "claude": null, "codex": null },
        "path_env": "/usr/local/bin:/usr/bin:/bin"
    });
    fs::write(
        dir.join("tools.lock.json"),
        serde_json::to_string_pretty(&payload).expect("serialize lock"),
    )
    .expect("write tools.lock.json");
}

fn init_git_repo(repo_dir: &Path) {
    fs::create_dir_all(repo_dir).expect("mkdir repo");
    let init = af_desk_server::git_env::git_std_command()
        .args(["init", "-q"])
        .current_dir(repo_dir)
        .status()
        .expect("git init");
    assert!(init.success(), "git init must succeed");
    let remote = af_desk_server::git_env::git_std_command()
        .args([
            "remote",
            "add",
            "origin",
            "https://github.com/example/cd5-repo.git",
        ])
        .current_dir(repo_dir)
        .status()
        .expect("git remote add");
    assert!(remote.success(), "git remote add must succeed");
}

fn test_config(data_dir: PathBuf, lock_home: PathBuf, host_mode: HostMode) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        token: INSTALL_TOKEN.to_string(),
        version: "0.7.10-cd5".to_string(),
        host_mode,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-cd5".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        attach_port: None,
    }
}

fn process_env_contains(needle: &str) -> bool {
    std::env::vars().any(|(k, v)| k.contains(needle) || v.contains(needle))
}

fn parse_env_dump(raw: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for line in raw.lines() {
        if let Some((k, v)) = line.split_once('=') {
            map.insert(k.to_string(), v.to_string());
        }
    }
    map
}

async fn send_json_request(
    port: u16,
    method: &str,
    path: &str,
    body: &Value,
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
    let encoded = serde_json::to_vec(body).expect("encode body");
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {INSTALL_TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(encoded)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

fn seed_projection_db(data_dir: &Path, project_id: &str, repo_dir: &Path, worktree_dir: &Path) {
    let db_path = data_dir.join("projection.db");
    let status = StdCommand::new("python3")
        .args([
            "-c",
            r#"
import json, sqlite3, sys
db_path, pid, repo_dir, wt_dir = sys.argv[1:5]
conn = sqlite3.connect(db_path)
conn.execute("CREATE TABLE IF NOT EXISTS projects (id TEXT PRIMARY KEY, path TEXT NOT NULL, kit_json TEXT)")
conn.execute("CREATE TABLE IF NOT EXISTS runs (origin TEXT, project TEXT, run TEXT, card_state TEXT, desired TEXT, row_json TEXT)")
conn.execute("CREATE TABLE IF NOT EXISTS cards (project TEXT, key TEXT, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT)")
conn.execute("CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT)")
conn.execute("INSERT OR REPLACE INTO projects (id, path, kit_json) VALUES (?, ?, NULL)", (pid, repo_dir))
row = json.dumps({"run": "run-cd5-1", "worktree": wt_dir})
conn.execute("INSERT INTO runs (origin, project, run, card_state, desired, row_json) VALUES (?, ?, ?, ?, ?, ?)", ("card:cd5-1", pid, "run-cd5-1", "WORKING", "live", row))
conn.commit()
conn.close()
"#,
            &db_path.display().to_string(),
            project_id,
            &repo_dir.display().to_string(),
            &worktree_dir.display().to_string(),
        ])
        .status()
        .expect("seed projection.db");
    assert!(status.success(), "python3 projection.db seed must succeed");
}

#[cfg(unix)]
#[tokio::test]
async fn publish_only_credential_injection_git_fill_redaction_and_zero_leakage() {
    let guard = TempGuard::new("e2e-isolation");
    let root = guard.path();
    let etc_dir = root.join("etc-afdesk");
    let data_vol = root.join("data-vol");
    let home_dir = data_vol.join("desk-home");
    let lock_home = data_vol.join("lock-home");
    let state_root = data_vol.join("af-state");
    let repo_dir = data_vol.join("repos").join("demo");
    let worktree_dir = data_vol.join("repos").join("wt-1");
    let capture_dir = root.join("captures");

    fs::create_dir_all(&home_dir).expect("mkdir home");
    fs::create_dir_all(&lock_home).expect("mkdir lock");
    fs::create_dir_all(&state_root).expect("mkdir state");
    fs::create_dir_all(&worktree_dir).expect("mkdir wt");
    fs::create_dir_all(&capture_dir).expect("mkdir captures");
    init_git_repo(&repo_dir);

    let cred_file = write_credential_file(
        &etc_dir.join("git-credential"),
        &format!("{SYNTHETIC_TOKEN}\n"),
        0o400,
    );

    let fake_af = write_executable(
        &root.join("bin").join("af"),
        &format!(
            r#"#!/bin/sh
set -u
CAPTURE_DIR="{capture_dir}"
VERB="${{1:-unknown}}"
if [ "$VERB" = "--project" ]; then
  VERB="${{3:-unknown}}"
fi
if [ "$VERB" = "state-root" ]; then
  env > "$CAPTURE_DIR/state-root-env.$$" && mv -f "$CAPTURE_DIR/state-root-env.$$" "$CAPTURE_DIR/state-root-env.txt"
  printf '{{"resolved":"%s"}}\n' "{state_root}"
  exit 0
fi
CAPTURE="$VERB"
if [ "$*" = "status --board" ]; then
  CAPTURE="status-board"
fi
env > "$CAPTURE_DIR/${{CAPTURE}}-env.$$" && mv -f "$CAPTURE_DIR/${{CAPTURE}}-env.$$" "$CAPTURE_DIR/${{CAPTURE}}-env.txt"
if [ "$VERB" = "host" ]; then
  printf '0190a1b2-c3d4-7e5f-8a9b-00000000f00d\n'
  exit 0
fi
if [ "$VERB" = "status" ]; then
  printf '{{"schema":"af-board/1","state_root":"%s","global":{{"hold":null,"roles":[]}},"self":{{"version":"0.1.0"}},"projects":[]}}\n' "{state_root}"
  exit 0
fi
if [ "$VERB" = "publish" ]; then
  printf 'protocol=https\nhost=github.com\n\n' | git credential fill > "$CAPTURE_DIR/git-fill-github.txt" 2>&1
  printf 'protocol=https\nhost=evil.example\n\n' | git credential fill > "$CAPTURE_DIR/git-fill-other.txt" 2>&1 || true
  printf 'published ok raw=%s\n' "${{GH_TOKEN:-}}"
  printf 'debug leaked=%s encoded={encoded}\n' "${{GH_TOKEN:-}}" >&2
  exit 0
fi
printf '{{"ok":true,"verb":"%s"}}\n' "$VERB"
"#,
            capture_dir = capture_dir.display(),
            state_root = state_root.display(),
            encoded = SYNTHETIC_TOKEN_ENCODED,
        ),
    );
    write_tools_lock(&home_dir, &fake_af);
    write_tools_lock(&state_root, &fake_af);

    let server = spawn_server_with_publish_credential(
        test_config(home_dir.clone(), lock_home, HostMode::Normal),
        None,
        Some(PublishCredentialOptions {
            file: Some(cred_file),
            data_volume_root: Some(data_vol.clone()),
            ..PublishCredentialOptions::default()
        }),
    )
    .await
    .expect("spawn server");

    assert!(!process_env_contains(SYNTHETIC_TOKEN));

    let (pub_status, pub_body) = send_json_request(
        server.port(),
        "POST",
        "/api/af/publish",
        &json!({
            "project": repo_dir.display().to_string(),
            "run": "run-cd5-1"
        }),
    )
    .await;
    assert_eq!(pub_status, StatusCode::OK);
    assert_eq!(pub_body.get("code").and_then(Value::as_i64), Some(0));
    let stdout = pub_body
        .get("stdout")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let stderr = pub_body
        .get("stderr")
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(!stdout.contains(SYNTHETIC_TOKEN));
    assert!(stdout.contains(PUBLISH_CREDENTIAL_REDACTION));
    assert!(!stderr.contains(SYNTHETIC_TOKEN));
    assert!(!stderr.contains(SYNTHETIC_TOKEN_ENCODED));
    assert!(stderr.contains(PUBLISH_CREDENTIAL_REDACTION));

    let publish_env_raw =
        fs::read_to_string(capture_dir.join("publish-env.txt")).expect("read publish env");
    let publish_env = parse_env_dump(&publish_env_raw);
    assert_eq!(
        publish_env.get("GH_TOKEN").map(String::as_str),
        Some(SYNTHETIC_TOKEN)
    );
    assert_eq!(
        publish_env.get("GIT_TERMINAL_PROMPT").map(String::as_str),
        Some("0")
    );
    assert!(!publish_env.contains_key(CODEDEN_GIT_CREDENTIAL_FILE_ENV));
    let config_count = publish_env
        .get("GIT_CONFIG_COUNT")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    assert!(config_count >= 2);
    let mut git_pairs = Vec::new();
    for idx in 0..config_count {
        let key = publish_env
            .get(&format!("GIT_CONFIG_KEY_{idx}"))
            .cloned()
            .unwrap_or_default();
        let val = publish_env
            .get(&format!("GIT_CONFIG_VALUE_{idx}"))
            .cloned()
            .unwrap_or_default();
        git_pairs.push((key, val));
    }
    assert!(git_pairs.contains(&("credential.helper".to_string(), String::new())));
    let scoped = git_pairs
        .iter()
        .find(|(k, _)| k == "credential.https://github.com.helper")
        .expect("scoped github credential helper");
    assert!(!scoped.1.contains(SYNTHETIC_TOKEN));

    let gh_fill =
        fs::read_to_string(capture_dir.join("git-fill-github.txt")).expect("read github fill");
    assert!(gh_fill.contains("username=x-access-token"));
    assert!(gh_fill.contains(&format!("password={SYNTHETIC_TOKEN}")));
    let other_fill =
        fs::read_to_string(capture_dir.join("git-fill-other.txt")).expect("read other fill");
    assert!(!other_fill.contains(SYNTHETIC_TOKEN));

    for (endpoint, verb, body) in [
        (
            "/api/af/pause",
            "pause",
            json!({ "project": repo_dir.display().to_string(), "run": "run-cd5-1" }),
        ),
        (
            "/api/af/abort-run",
            "abort",
            json!({ "project": repo_dir.display().to_string(), "run": "019a1b2c-3d4e-7f80-9123-456789abcdef" }),
        ),
        ("/api/af/board", "status-board", json!({})),
        (
            "/api/af/start",
            "start",
            json!({ "project": repo_dir.display().to_string(), "task": "hello" }),
        ),
    ] {
        let (st, resp_body) = send_json_request(server.port(), "POST", endpoint, &body).await;
        assert_eq!(st, StatusCode::OK, "endpoint {endpoint} must succeed");
        assert!(!resp_body.to_string().contains(SYNTHETIC_TOKEN));
        let env_raw = fs::read_to_string(capture_dir.join(format!("{verb}-env.txt")))
            .unwrap_or_else(|e| panic!("read {verb}-env.txt: {e}"));
        let env_map = parse_env_dump(&env_raw);
        assert!(!env_raw.contains(SYNTHETIC_TOKEN));
        assert!(!env_map.contains_key(PUBLISH_GIT_PASSWORD_ENV));
        assert!(!env_map.contains_key(PUBLISH_GIT_USERNAME_ENV));
        assert!(!env_map.contains_key(CODEDEN_GIT_CREDENTIAL_FILE_ENV));
    }

    let handle = load_publish_credential(&PublishCredentialOptions {
        file: Some(etc_dir.join("git-credential")),
        data_volume_root: Some(data_vol.clone()),
        forbidden_roots: vec![home_dir.clone()],
        ..PublishCredentialOptions::default()
    })
    .expect("load handle")
    .expect("some handle");

    assert!(!format!("{handle:?}").contains(SYNTHETIC_TOKEN));
    assert!(!format!("{handle}").contains(SYNTHETIC_TOKEN));
    assert!(
        !handle
            .to_metadata_json()
            .to_string()
            .contains(SYNTHETIC_TOKEN)
    );

    assert!(is_publish_af_call(
        AfCallKind::Write,
        &[
            "--project".into(),
            "p1".into(),
            "publish".into(),
            "--run".into(),
            "r1".into()
        ]
    ));
    assert!(!is_publish_af_call(
        AfCallKind::Read,
        &["publish".into(), "--run".into(), "r1".into()]
    ));
    assert!(!is_publish_af_call(
        AfCallKind::Write,
        &[
            "incident".into(),
            "publish".into(),
            "--id".into(),
            "inc-1".into()
        ]
    ));
    assert!(!is_publish_af_call(
        AfCallKind::Write,
        &["scope".into(), "exec".into(), "--".into(), "publish".into()]
    ));

    let incident_argv = vec![
        "incident".to_string(),
        "publish".to_string(),
        "--reason".to_string(),
        format!("echo-{SYNTHETIC_TOKEN}"),
    ];
    let inc_res = invoke_af_with_env(
        AfInvokeOptions {
            home_dir: &home_dir,
            cwd: &repo_dir,
            argv: &incident_argv,
            kind: AfCallKind::Write,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: Some(&handle),
        },
        None,
        None,
    )
    .await
    .expect("invoke incident publish");
    assert_eq!(inc_res.code, Some(0));
    let incident_env =
        fs::read_to_string(capture_dir.join("incident-env.txt")).expect("read incident env");
    assert!(!incident_env.contains(SYNTHETIC_TOKEN));

    let sr_env = fs::read_to_string(capture_dir.join("state-root-env.txt"))
        .expect("state-root probe must run when state_root is unspecified");
    let sr_map = parse_env_dump(&sr_env);
    assert!(!sr_env.contains(SYNTHETIC_TOKEN));
    assert!(!sr_map.contains_key(CODEDEN_GIT_CREDENTIAL_FILE_ENV));
    assert!(!sr_map.contains_key(PUBLISH_GIT_PASSWORD_ENV));
    assert!(!sr_map.contains_key(PUBLISH_GIT_USERNAME_ENV));
    assert!(!sr_map.contains_key("GH_TOKEN"));

    let scope_argv = vec![
        "scope".to_string(),
        "exec".to_string(),
        "--run".to_string(),
        "run-cd5-1".to_string(),
        "--".to_string(),
        "echo".to_string(),
        "hi".to_string(),
    ];
    let scope_res = invoke_af_with_env(
        AfInvokeOptions {
            home_dir: &home_dir,
            cwd: &repo_dir,
            argv: &scope_argv,
            kind: AfCallKind::Write,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: Some(&state_root),
            publish_credential: Some(&handle),
        },
        None,
        None,
    )
    .await
    .expect("invoke scope exec");
    assert_eq!(scope_res.code, Some(0));
    let scope_env = fs::read_to_string(capture_dir.join("scope-env.txt")).expect("read scope env");
    assert!(!scope_env.contains(SYNTHETIC_TOKEN));

    let calls_log =
        fs::read_to_string(home_dir.join("af-calls.jsonl")).expect("read af-calls.jsonl");
    assert!(calls_log.contains("\"publish\""));
    assert!(!calls_log.contains(SYNTHETIC_TOKEN));

    let remote_url = af_desk_server::git_env::git_std_command()
        .args(["remote", "get-url", "origin"])
        .current_dir(&repo_dir)
        .output()
        .expect("git remote get-url");
    assert!(!String::from_utf8_lossy(&remote_url.stdout).contains(SYNTHETIC_TOKEN));

    let git_config =
        fs::read_to_string(repo_dir.join(".git").join("config")).expect("read .git/config");
    assert!(!git_config.contains(SYNTHETIC_TOKEN));
    assert!(!process_env_contains(SYNTHETIC_TOKEN));

    server.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn refuses_startup_when_credential_inside_forbidden_roots_or_git_repo_including_symlinks() {
    use std::os::unix::fs::symlink;

    let guard = TempGuard::new("forbidden-paths");
    let root = guard.path();
    let data_vol = root.join("data");
    let home_dir = data_vol.join("desk-home");
    let lock_home = root.join("lock-home");
    let state_root = root.join("af-state");
    let env_data_dir = root.join("env-data-dir");
    let db_repo_dir = root.join("repos").join("db-registered");
    let db_wt_dir = root.join("repos").join("db-worktree");
    let proj_repo_dir = root.join("repos").join("proj-registered");
    let proj_wt_dir = root.join("repos").join("proj-worktree");
    let unregistered_git = root.join("unregistered-git");
    let etc_dir = root.join("etc-afdesk");

    for dir in [
        &home_dir,
        &lock_home,
        &state_root,
        &env_data_dir,
        &db_wt_dir,
        &proj_repo_dir,
        &proj_wt_dir,
        &etc_dir,
    ] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    init_git_repo(&db_repo_dir);
    init_git_repo(&unregistered_git);

    let db =
        DeskDb::open(&home_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    let (project, _) = db
        .create_project(&json!({
            "id": "proj-guard-1",
            "name": "Guarded Repo",
            "path": db_repo_dir.display().to_string(),
        }))
        .expect("create project");
    let (session, _) = db
        .create_session(
            &json!({
                "projectId": project.id,
                "provider": "codex",
                "cwd": db_wt_dir.display().to_string(),
                "title": "Guard Session",
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    db.close().expect("close db");

    let update_wt = StdCommand::new("python3")
        .args([
            "-c",
            r#"
import sqlite3, sys
conn = sqlite3.connect(sys.argv[1])
conn.execute("UPDATE sessions SET worktree_path = ? WHERE id = ?", (sys.argv[2], sys.argv[3]))
conn.commit()
conn.close()
"#,
            &home_dir.join("agentflow.db").display().to_string(),
            &db_wt_dir.display().to_string(),
            &session.id,
        ])
        .status()
        .expect("set session worktree_path");
    assert!(update_wt.success(), "update worktree_path must succeed");

    seed_projection_db(&home_dir, "proj-projected-1", &proj_repo_dir, &proj_wt_dir);

    let inside_data_vol =
        write_credential_file(&data_vol.join("secret.token"), SYNTHETIC_TOKEN, 0o400);
    let inside_home = write_credential_file(&home_dir.join("secret.token"), SYNTHETIC_TOKEN, 0o400);
    let inside_lock =
        write_credential_file(&lock_home.join("secret.token"), SYNTHETIC_TOKEN, 0o400);
    let inside_state =
        write_credential_file(&state_root.join("secret.token"), SYNTHETIC_TOKEN, 0o400);
    let inside_env_data =
        write_credential_file(&env_data_dir.join("secret.token"), SYNTHETIC_TOKEN, 0o400);
    let inside_db_repo =
        write_credential_file(&db_repo_dir.join("secret.token"), SYNTHETIC_TOKEN, 0o400);
    let inside_db_wt =
        write_credential_file(&db_wt_dir.join("secret.token"), SYNTHETIC_TOKEN, 0o400);
    let inside_proj_repo =
        write_credential_file(&proj_repo_dir.join("secret.token"), SYNTHETIC_TOKEN, 0o400);
    let inside_proj_wt =
        write_credential_file(&proj_wt_dir.join("secret.token"), SYNTHETIC_TOKEN, 0o400);
    let inside_unreg_git = write_credential_file(
        &unregistered_git.join("nested").join("secret.token"),
        SYNTHETIC_TOKEN,
        0o400,
    );
    let valid_outside = write_credential_file(&etc_dir.join("real.token"), SYNTHETIC_TOKEN, 0o400);

    let symlink_to_data = etc_dir.join("link-to-data.token");
    symlink(&inside_data_vol, &symlink_to_data).expect("symlink data");

    let symlink_to_repo = etc_dir.join("link-to-repo.token");
    symlink(&inside_db_repo, &symlink_to_repo).expect("symlink repo");

    let symlink_to_unreg_git = etc_dir.join("link-to-git.token");
    symlink(&inside_unreg_git, &symlink_to_unreg_git).expect("symlink git");

    let symlink_dir_to_data = etc_dir.join("dir-link-to-data");
    symlink(&data_vol, &symlink_dir_to_data).expect("symlink dir");
    let via_symlink_dir = symlink_dir_to_data.join("secret.token");

    let symlink_inside_data_to_outside = data_vol.join("link-inside-data.token");
    symlink(&valid_outside, &symlink_inside_data_to_outside).expect("symlink inside data");

    let mut env_override = BTreeMap::new();
    env_override.insert(
        "AGENT_FLOW_STATE_ROOT".to_string(),
        state_root.display().to_string(),
    );
    env_override.insert(
        "AFDESK_DATA_DIR".to_string(),
        env_data_dir.display().to_string(),
    );

    let forbidden_cases = [
        ("data_volume", inside_data_vol),
        ("data_dir", inside_home),
        ("lock_home", inside_lock),
        ("state_root", inside_state),
        ("env_data_dir", inside_env_data),
        ("db_repo", inside_db_repo),
        ("db_worktree", inside_db_wt),
        ("projection_repo", inside_proj_repo),
        ("projection_worktree", inside_proj_wt),
        ("unregistered_git", inside_unreg_git),
        ("symlink_to_data", symlink_to_data),
        ("symlink_to_repo", symlink_to_repo),
        ("symlink_to_unreg_git", symlink_to_unreg_git),
        ("via_symlink_dir", via_symlink_dir),
        (
            "symlink_inside_data_to_outside",
            symlink_inside_data_to_outside,
        ),
    ];

    for (label, bad_path) in forbidden_cases {
        let res = ServerState::from_config_with_publish_credential(
            test_config(home_dir.clone(), lock_home.clone(), HostMode::Normal),
            0,
            None,
            Some(PublishCredentialOptions {
                file: Some(bad_path.clone()),
                data_volume_root: Some(data_vol.clone()),
                env_override: Some(env_override.clone()),
                ..PublishCredentialOptions::default()
            }),
        )
        .await;
        let err = match res {
            Ok(state) => {
                state.release_lock();
                panic!("case {label} ({}) must refuse startup", bad_path.display());
            }
            Err(err) => err,
        };
        let cred_err = err
            .downcast_ref::<PublishCredentialError>()
            .unwrap_or_else(|| panic!("case {label}: expected PublishCredentialError, got {err}"));
        assert_eq!(
            cred_err.code,
            PublishCredentialErrorCode::ForbiddenPath,
            "case {label}: expected ForbiddenPath, got {:?}",
            cred_err.code
        );
        assert_eq!(cred_err.code.as_str(), "publish_credential_forbidden_path");
    }

    let valid_0600 =
        write_credential_file(&etc_dir.join("valid-0600.token"), SYNTHETIC_TOKEN, 0o600);
    for (label, good_path) in [("0400", valid_outside), ("0600", valid_0600)] {
        let state = ServerState::from_config_with_publish_credential(
            test_config(home_dir.clone(), lock_home.clone(), HostMode::Normal),
            0,
            None,
            Some(PublishCredentialOptions {
                file: Some(good_path),
                data_volume_root: Some(data_vol.clone()),
                env_override: Some(env_override.clone()),
                ..PublishCredentialOptions::default()
            }),
        )
        .await
        .unwrap_or_else(|err| panic!("valid {label} credential must allow startup: {err}"));
        assert!(state.publish_credential.is_some());
        state.release_lock();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn refuses_startup_on_bad_permissions_non_regular_files_relative_paths_and_invalid_content() {
    use std::os::unix::fs::symlink;

    let guard = TempGuard::new("bad-files");
    let root = guard.path();
    let etc_dir = root.join("etc-afdesk");
    let data_vol = root.join("data");
    let home_dir = data_vol.join("home");
    let lock_home = data_vol.join("lock");
    fs::create_dir_all(&etc_dir).expect("mkdir etc");
    fs::create_dir_all(&home_dir).expect("mkdir home");
    fs::create_dir_all(&lock_home).expect("mkdir lock");

    let assert_refused = |res: Result<ServerState, Box<dyn std::error::Error + Send + Sync>>,
                          expected: PublishCredentialErrorCode,
                          label: &str| {
        let err = match res {
            Ok(state) => {
                state.release_lock();
                panic!("case {label} must fail");
            }
            Err(err) => err,
        };
        let cred_err = err
            .downcast_ref::<PublishCredentialError>()
            .unwrap_or_else(|| panic!("case {label}: expected PublishCredentialError, got {err}"));
        assert_eq!(cred_err.code, expected, "case {label}");
    };

    for bad_mode in [0o644u32, 0o440, 0o660, 0o604, 0o755] {
        let bad_file = write_credential_file(
            &etc_dir.join(format!("cred-{bad_mode:o}.token")),
            SYNTHETIC_TOKEN,
            bad_mode,
        );
        let res = ServerState::from_config_with_publish_credential(
            test_config(home_dir.clone(), lock_home.clone(), HostMode::Normal),
            0,
            None,
            Some(PublishCredentialOptions {
                file: Some(bad_file),
                data_volume_root: Some(data_vol.clone()),
                ..PublishCredentialOptions::default()
            }),
        )
        .await;
        assert_refused(
            res,
            PublishCredentialErrorCode::PermissionsTooOpen,
            &format!("mode-{bad_mode:o}"),
        );
    }

    let dir_path = etc_dir.join("a-directory");
    fs::create_dir_all(&dir_path).expect("mkdir dir_path");
    let dir_res = ServerState::from_config_with_publish_credential(
        test_config(home_dir.clone(), lock_home.clone(), HostMode::Normal),
        0,
        None,
        Some(PublishCredentialOptions {
            file: Some(dir_path),
            data_volume_root: Some(data_vol.clone()),
            ..PublishCredentialOptions::default()
        }),
    )
    .await;
    assert_refused(dir_res, PublishCredentialErrorCode::Unreadable, "directory");

    let fifo_path = etc_dir.join("cred.fifo");
    let mkfifo_status = StdCommand::new("mkfifo")
        .args(["-m", "0600", &fifo_path.display().to_string()])
        .status()
        .expect("mkfifo");
    assert!(mkfifo_status.success(), "mkfifo must succeed");
    let fifo_res = ServerState::from_config_with_publish_credential(
        test_config(home_dir.clone(), lock_home.clone(), HostMode::Normal),
        0,
        None,
        Some(PublishCredentialOptions {
            file: Some(fifo_path),
            data_volume_root: Some(data_vol.clone()),
            ..PublishCredentialOptions::default()
        }),
    )
    .await;
    assert_refused(fifo_res, PublishCredentialErrorCode::Unreadable, "fifo");

    let broken_link = etc_dir.join("broken.token");
    symlink(etc_dir.join("nonexistent-target"), &broken_link).expect("broken symlink");
    let broken_res = ServerState::from_config_with_publish_credential(
        test_config(home_dir.clone(), lock_home.clone(), HostMode::Normal),
        0,
        None,
        Some(PublishCredentialOptions {
            file: Some(broken_link),
            data_volume_root: Some(data_vol.clone()),
            ..PublishCredentialOptions::default()
        }),
    )
    .await;
    assert_refused(
        broken_res,
        PublishCredentialErrorCode::Unreadable,
        "broken-symlink",
    );

    let missing_res = ServerState::from_config_with_publish_credential(
        test_config(home_dir.clone(), lock_home.clone(), HostMode::Normal),
        0,
        None,
        Some(PublishCredentialOptions {
            file: Some(etc_dir.join("does-not-exist")),
            data_volume_root: Some(data_vol.clone()),
            ..PublishCredentialOptions::default()
        }),
    )
    .await;
    assert_refused(
        missing_res,
        PublishCredentialErrorCode::Unreadable,
        "missing",
    );

    let rel_res = ServerState::from_config_with_publish_credential(
        test_config(home_dir.clone(), lock_home.clone(), HostMode::Normal),
        0,
        None,
        Some(PublishCredentialOptions {
            file: Some(PathBuf::from("relative/git-credential")),
            data_volume_root: Some(data_vol.clone()),
            ..PublishCredentialOptions::default()
        }),
    )
    .await;
    assert_refused(rel_res, PublishCredentialErrorCode::InvalidPath, "relative");

    for (label, content) in [
        ("empty", ""),
        ("whitespace-only", "   \n"),
        ("multiline", &format!("{SYNTHETIC_TOKEN}\nextra-line\n")),
        ("embedded-space", "ghp_abc def\n"),
        ("embedded-nul", "ghp_abc\0def\n"),
    ] {
        let bad_content =
            write_credential_file(&etc_dir.join(format!("bad-{label}.token")), content, 0o400);
        let res = ServerState::from_config_with_publish_credential(
            test_config(home_dir.clone(), lock_home.clone(), HostMode::Normal),
            0,
            None,
            Some(PublishCredentialOptions {
                file: Some(bad_content),
                data_volume_root: Some(data_vol.clone()),
                ..PublishCredentialOptions::default()
            }),
        )
        .await;
        assert_refused(res, PublishCredentialErrorCode::InvalidContent, label);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn blocks_publish_in_boot_hold_and_refuses_quarantine_with_valid_credential() {
    let bin = env!("CARGO_BIN_EXE_af-desk-server");
    let guard = TempGuard::new("host-modes");
    let root = guard.path();
    let etc_dir = root.join("etc-afdesk");
    let data_vol = root.join("data");
    let home_dir = data_vol.join("home");
    let lock_home = data_vol.join("lock");
    let repo_dir = data_vol.join("repos").join("demo");
    fs::create_dir_all(&home_dir).expect("mkdir home");
    fs::create_dir_all(&lock_home).expect("mkdir lock");
    init_git_repo(&repo_dir);

    let cred_file = write_credential_file(
        &etc_dir.join("git-credential"),
        &format!("{SYNTHETIC_TOKEN}\n"),
        0o400,
    );
    let token_file = write_credential_file(&etc_dir.join("install-token"), INSTALL_TOKEN, 0o600);
    let mode_file = root.join("host-mode");
    fs::write(&mode_file, "quarantine\n").expect("write quarantine mode");

    let quarantine_out = af_desk_server::git_env::command_std_without_git_env(bin)
        .args([
            "--port",
            "0",
            "--token-file",
            &token_file.display().to_string(),
            "--lock-home",
            &lock_home.display().to_string(),
            "--data-dir",
            &home_dir.display().to_string(),
            "--migrations-dir",
            &migrations_dir().display().to_string(),
            "--headless-host",
            "--host-mode-file",
            &mode_file.display().to_string(),
        ])
        .env(CODEDEN_GIT_CREDENTIAL_FILE_ENV, &cred_file)
        .env(AFDESK_DATA_VOLUME_ROOT_ENV, &data_vol)
        .output()
        .expect("spawn quarantine binary");
    assert!(!quarantine_out.status.success());
    let q_stderr = String::from_utf8_lossy(&quarantine_out.stderr);
    assert!(q_stderr.contains("quarantine"), "stderr: {q_stderr}");
    assert!(!q_stderr.contains(SYNTHETIC_TOKEN));

    let publish_marker = root.join("publish-should-not-run");
    let fake_af = write_executable(
        &root.join("bin").join("af"),
        &format!(
            "#!/bin/sh\nif [ \"${{1:-}}\" = \"publish\" ]; then echo RAN > \"{}\"; fi\nif [ \"${{1:-}}\" = \"state-root\" ]; then printf '{{\"resolved\":\"%s/state-root\",\"source\":\"env\"}}\\n' \"$(CDPATH= cd -- \"$(dirname \"$0\")\" && pwd)\"; exit 0; fi\nif [ \"${{1:-}}\" = \"status\" ]; then printf '{{\"schema\":\"af-board/1\",\"state_root\":\"{}\",\"global\":{{\"hold\":null,\"roles\":[]}},\"self\":{{\"version\":\"0.1.0\"}},\"projects\":[]}}\\n'; exit 0; fi\necho '{{\"ok\":true}}'\n",
            publish_marker.display(),
            home_dir.display()
        ),
    );
    write_tools_lock(&home_dir, &fake_af);

    let server = spawn_server_with_publish_credential(
        test_config(home_dir.clone(), lock_home, HostMode::BootHold),
        None,
        Some(PublishCredentialOptions {
            file: Some(cred_file),
            data_volume_root: Some(data_vol),
            env_override: Some(BTreeMap::new()),
            ..PublishCredentialOptions::default()
        }),
    )
    .await
    .expect("spawn boot-hold server");

    let (status, body) = send_json_request(
        server.port(),
        "POST",
        "/api/af/publish",
        &json!({
            "project": repo_dir.display().to_string(),
            "run": "run-cd5-1"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        body.get("error")
            .and_then(|e| e.get("code"))
            .and_then(Value::as_str),
        Some("host_boot_hold")
    );
    assert!(!publish_marker.exists());

    server.shutdown().await;
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn live_binary_strips_ambient_credential_envs_from_non_publish_af_probe_and_worker_children()
{
    let bin = env!("CARGO_BIN_EXE_af-desk-server");
    let guard = TempGuard::new("live-bin-isolation");
    let root = guard.path();
    let etc_dir = root.join("etc-afdesk");
    let data_vol = root.join("data-vol");
    let home_dir = data_vol.join("desk-home");
    let lock_home = data_vol.join("lock-home");
    let state_root = data_vol.join("af-state");
    let repo_dir = data_vol.join("repos").join("demo");
    let capture_dir = root.join("captures");
    let bin_dir = root.join("bin");
    for dir in [
        &etc_dir,
        &home_dir,
        &lock_home,
        &state_root,
        &capture_dir,
        &bin_dir,
    ] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    init_git_repo(&repo_dir);

    let cred_file = write_credential_file(
        &etc_dir.join("git-credential"),
        &format!("{SYNTHETIC_TOKEN}\n"),
        0o400,
    );
    let token_file = write_credential_file(&etc_dir.join("install-token"), INSTALL_TOKEN, 0o600);

    let fake_af = write_executable(
        &bin_dir.join("af"),
        &format!(
            r#"#!/bin/sh
set -u
CAPTURE_DIR="{capture_dir}"
VERB="${{1:-unknown}}"
if [ "$VERB" = "state-root" ]; then
  env > "$CAPTURE_DIR/state-root-env.$$" && mv -f "$CAPTURE_DIR/state-root-env.$$" "$CAPTURE_DIR/state-root-env.txt"
  printf '{{"resolved":"%s"}}\n' "{state_root}"
  exit 0
fi
env > "$CAPTURE_DIR/${{VERB}}-env.$$" && mv -f "$CAPTURE_DIR/${{VERB}}-env.$$" "$CAPTURE_DIR/${{VERB}}-env.txt"
if [ "$VERB" = "host" ]; then
  printf '0190a1b2-c3d4-7e5f-8a9b-00000000f00d\n'
  exit 0
fi
if [ "$VERB" = "status" ]; then
  printf '{{"schema":"af-board/1","state_root":"%s","global":{{"hold":null,"roles":[]}},"self":{{"version":"0.1.0"}},"projects":[]}}\n' "{state_root}"
  exit 0
fi
if [ "$VERB" = "publish" ]; then
  printf 'published ok raw=%s\n' "${{GH_TOKEN:-}}"
  exit 0
fi
printf '{{"ok":true,"verb":"%s"}}\n' "$VERB"
"#,
            capture_dir = capture_dir.display(),
            state_root = state_root.display(),
        ),
    );
    write_tools_lock(&home_dir, &fake_af);
    write_tools_lock(&state_root, &fake_af);

    let worker_env_file = capture_dir.join("live-worker-env.txt");
    write_executable(
        &bin_dir.join("codex"),
        &format!(
            r#"#!/bin/sh
env > "{env_out}"
printf '{{"type":"thread.started","thread_id":"t-live-cd5"}}\n'
printf '{{"type":"item.completed","item":{{"type":"agent_message","text":"done"}}}}\n'
printf '{{"type":"turn.completed","usage":{{"input_tokens":1,"output_tokens":1}}}}\n'
"#,
            env_out = worker_env_file.display(),
        ),
    );

    let ambient_user = "ambient-leaked-user";
    let ambient_pass = "ambient-leaked-password";
    let ambient_gh = "ambient-leaked-gh-token";
    let base_path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_string());
    let server_path = format!("{}:{base_path}", bin_dir.display());

    let mut child = af_desk_server::git_env::command_std_without_git_env(bin)
        .args([
            "--port",
            "0",
            "--token-file",
            &token_file.display().to_string(),
            "--lock-home",
            &lock_home.display().to_string(),
            "--data-dir",
            &home_dir.display().to_string(),
            "--migrations-dir",
            &migrations_dir().display().to_string(),
        ])
        .env("PATH", &server_path)
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
        .env_remove("AGENT_FLOW_STATE_ROOT")
        .env_remove("AF_BIN")
        .env(CODEDEN_GIT_CREDENTIAL_FILE_ENV, &cred_file)
        .env(AFDESK_DATA_VOLUME_ROOT_ENV, &data_vol)
        .env(PUBLISH_GIT_USERNAME_ENV, ambient_user)
        .env(PUBLISH_GIT_PASSWORD_ENV, ambient_pass)
        .env("GH_TOKEN", ambient_gh)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn live af-desk-server");

    let stdout = child.stdout.take().expect("capture stdout");
    let _child_guard = ChildGuard(child);
    let mut reader = BufReader::new(stdout);
    let mut ready_line = String::new();
    reader.read_line(&mut ready_line).expect("read ready line");
    let ready: Value = serde_json::from_str(ready_line.trim())
        .unwrap_or_else(|err| panic!("invalid ready line '{ready_line}': {err}"));
    let port = ready
        .get("port")
        .and_then(Value::as_u64)
        .expect("bound port") as u16;

    let (pub_status, pub_body) = send_json_request(
        port,
        "POST",
        "/api/af/publish",
        &json!({
            "project": repo_dir.display().to_string(),
            "run": "run-live-1"
        }),
    )
    .await;
    assert_eq!(pub_status, StatusCode::OK);
    assert_eq!(pub_body.get("code").and_then(Value::as_i64), Some(0));
    let pub_stdout = pub_body
        .get("stdout")
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(!pub_stdout.contains(SYNTHETIC_TOKEN));
    assert!(pub_stdout.contains(PUBLISH_CREDENTIAL_REDACTION));

    let publish_env_raw =
        fs::read_to_string(capture_dir.join("publish-env.txt")).expect("read publish env");
    let publish_env = parse_env_dump(&publish_env_raw);
    assert_eq!(
        publish_env.get("GH_TOKEN").map(String::as_str),
        Some(SYNTHETIC_TOKEN)
    );
    assert_eq!(
        publish_env
            .get(PUBLISH_GIT_PASSWORD_ENV)
            .map(String::as_str),
        Some(SYNTHETIC_TOKEN)
    );
    assert_eq!(
        publish_env
            .get(PUBLISH_GIT_USERNAME_ENV)
            .map(String::as_str),
        Some("x-access-token")
    );
    assert!(!publish_env.contains_key(CODEDEN_GIT_CREDENTIAL_FILE_ENV));
    assert!(!publish_env_raw.contains(ambient_user));
    assert!(!publish_env_raw.contains(ambient_pass));
    assert!(!publish_env_raw.contains(ambient_gh));

    let (pause_status, _) = send_json_request(
        port,
        "POST",
        "/api/af/pause",
        &json!({
            "project": repo_dir.display().to_string(),
            "run": "run-live-1"
        }),
    )
    .await;
    assert_eq!(pause_status, StatusCode::OK);

    let (sess_status, _) = send_json_request(
        port,
        "POST",
        "/api/sessions",
        &json!({
            "provider": "codex",
            "text": "live worker env check",
            "cwd": repo_dir.display().to_string(),
        }),
    )
    .await;
    assert_eq!(sess_status, StatusCode::CREATED);

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while !worker_env_file.exists() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }

    for (label, path) in [
        ("state-root-probe", capture_dir.join("state-root-env.txt")),
        ("pause-af", capture_dir.join("pause-env.txt")),
        ("provider-worker", worker_env_file),
    ] {
        let raw = fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("expected {label} env dump at {}: {err}", path.display()));
        let map = parse_env_dump(&raw);
        assert!(
            !raw.contains(SYNTHETIC_TOKEN),
            "{label} leaked publish token"
        );
        assert!(
            !raw.contains(ambient_user),
            "{label} inherited ambient user"
        );
        assert!(
            !raw.contains(ambient_pass),
            "{label} inherited ambient password"
        );
        assert!(
            !raw.contains(ambient_gh),
            "{label} inherited ambient GH_TOKEN"
        );
        assert!(
            !map.contains_key(CODEDEN_GIT_CREDENTIAL_FILE_ENV),
            "{label} inherited CODEDEN_GIT_CREDENTIAL_FILE"
        );
        assert!(
            !map.contains_key(PUBLISH_GIT_USERNAME_ENV),
            "{label} inherited AF_PUBLISH_GIT_USERNAME"
        );
        assert!(
            !map.contains_key(PUBLISH_GIT_PASSWORD_ENV),
            "{label} inherited AF_PUBLISH_GIT_PASSWORD"
        );
        assert!(!map.contains_key("GH_TOKEN"), "{label} inherited GH_TOKEN");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn refuses_startup_when_projection_db_is_corrupt_and_credential_is_configured() {
    let guard = TempGuard::new("corrupt-projection");
    let root = guard.path();
    let etc_dir = root.join("etc-afdesk");
    let data_vol = root.join("data-vol");
    let home_dir = data_vol.join("desk-home");
    let lock_home = data_vol.join("lock-home");
    for dir in [&etc_dir, &home_dir, &lock_home] {
        fs::create_dir_all(dir).expect("mkdir");
    }

    let cred_file = write_credential_file(
        &etc_dir.join("git-credential"),
        &format!("{SYNTHETIC_TOKEN}\n"),
        0o400,
    );
    fs::write(
        home_dir.join("projection.db"),
        b"not-a-valid-sqlite-database",
    )
    .expect("write corrupt projection.db");

    let res = ServerState::from_config_with_publish_credential(
        test_config(home_dir, lock_home, HostMode::Normal),
        0,
        None,
        Some(PublishCredentialOptions {
            file: Some(cred_file),
            data_volume_root: Some(data_vol),
            env_override: Some(BTreeMap::new()),
            ..PublishCredentialOptions::default()
        }),
    )
    .await;
    let err = match res {
        Ok(state) => {
            state.release_lock();
            panic!("corrupt projection.db must fail closed on startup");
        }
        Err(err) => err,
    };
    let cred_err = err
        .downcast_ref::<PublishCredentialError>()
        .unwrap_or_else(|| panic!("expected PublishCredentialError, got {err}"));
    assert_eq!(cred_err.code, PublishCredentialErrorCode::Unreadable);
}

#[cfg(unix)]
#[tokio::test]
async fn allows_null_row_json_in_projection_db_when_credential_is_configured() {
    let guard = TempGuard::new("null-row-json");
    let root = guard.path();
    let etc_dir = root.join("etc-afdesk");
    let data_vol = root.join("data-vol");
    let home_dir = data_vol.join("desk-home");
    let lock_home = data_vol.join("lock-home");
    for dir in [&etc_dir, &home_dir, &lock_home] {
        fs::create_dir_all(dir).expect("mkdir");
    }

    let cred_file = write_credential_file(
        &etc_dir.join("git-credential"),
        &format!("{SYNTHETIC_TOKEN}\n"),
        0o400,
    );
    let seed = StdCommand::new("python3")
        .args([
            "-c",
            r#"
import sqlite3, sys
conn = sqlite3.connect(sys.argv[1])
conn.execute("CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT NOT NULL, kit_json TEXT)")
conn.execute("CREATE TABLE runs (origin TEXT, project TEXT, run TEXT, card_state TEXT, desired TEXT, row_json TEXT)")
conn.execute("INSERT INTO runs (origin, project, run, card_state, desired, row_json) VALUES ('card:1', 'p1', 'r1', 'WORKING', 'live', NULL)")
conn.commit()
conn.close()
"#,
            &home_dir.join("projection.db").display().to_string(),
        ])
        .status()
        .expect("seed null row_json");
    assert!(seed.success(), "seed projection.db with NULL row_json");

    let state = ServerState::from_config_with_publish_credential(
        test_config(home_dir, lock_home, HostMode::Normal),
        0,
        None,
        Some(PublishCredentialOptions {
            file: Some(cred_file),
            data_volume_root: Some(data_vol),
            env_override: Some(BTreeMap::new()),
            ..PublishCredentialOptions::default()
        }),
    )
    .await
    .expect("NULL row_json in projection.db must not fail startup");
    assert!(state.publish_credential.is_some());
    state.release_lock();
}

#[cfg(unix)]
#[tokio::test]
async fn local_mode_without_publish_credential_preserves_ambient_gh_token_while_stripping_publish_vars()
 {
    let bin = env!("CARGO_BIN_EXE_af-desk-server");
    let guard = TempGuard::new("local-gh-token");
    let root = guard.path();
    let etc_dir = root.join("etc-afdesk");
    let data_vol = root.join("data-vol");
    let home_dir = data_vol.join("desk-home");
    let lock_home = data_vol.join("lock-home");
    let state_root = data_vol.join("af-state");
    let repo_dir = data_vol.join("repos").join("demo");
    let capture_dir = root.join("captures");
    let bin_dir = root.join("bin");
    for dir in [
        &etc_dir,
        &home_dir,
        &lock_home,
        &state_root,
        &capture_dir,
        &bin_dir,
    ] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    init_git_repo(&repo_dir);

    let token_file = write_credential_file(&etc_dir.join("install-token"), INSTALL_TOKEN, 0o600);
    let fake_af = write_executable(
        &bin_dir.join("af"),
        &format!(
            r#"#!/bin/sh
set -u
CAPTURE_DIR="{capture_dir}"
VERB="${{1:-unknown}}"
if [ "$VERB" = "state-root" ]; then
  env > "$CAPTURE_DIR/state-root-env.$$" && mv -f "$CAPTURE_DIR/state-root-env.$$" "$CAPTURE_DIR/state-root-env.txt"
  printf '{{"resolved":"%s"}}\n' "{state_root}"
  exit 0
fi
env > "$CAPTURE_DIR/${{VERB}}-env.$$" && mv -f "$CAPTURE_DIR/${{VERB}}-env.$$" "$CAPTURE_DIR/${{VERB}}-env.txt"
if [ "$VERB" = "status" ]; then
  printf '{{"schema":"af-board/1","state_root":"%s","global":{{"hold":null,"roles":[]}},"self":{{"version":"0.1.0"}},"projects":[]}}\n' "{state_root}"
  exit 0
fi
printf '{{"ok":true,"verb":"%s"}}\n' "$VERB"
"#,
            capture_dir = capture_dir.display(),
            state_root = state_root.display(),
        ),
    );
    write_tools_lock(&home_dir, &fake_af);
    write_tools_lock(&state_root, &fake_af);

    let worker_env_file = capture_dir.join("local-worker-env.txt");
    write_executable(
        &bin_dir.join("codex"),
        &format!(
            r#"#!/bin/sh
env > "{env_out}"
printf '{{"type":"thread.started","thread_id":"t-local-cd5"}}\n'
printf '{{"type":"item.completed","item":{{"type":"agent_message","text":"done"}}}}\n'
printf '{{"type":"turn.completed","usage":{{"input_tokens":1,"output_tokens":1}}}}\n'
"#,
            env_out = worker_env_file.display(),
        ),
    );

    let local_gh_token = "gho_LocalDeveloperAmbientToken123456";
    let stray_user = "stray-publish-user";
    let stray_pass = "stray-publish-password";
    let base_path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_string());
    let server_path = format!("{}:{base_path}", bin_dir.display());

    let mut child = af_desk_server::git_env::command_std_without_git_env(bin)
        .args([
            "--port",
            "0",
            "--token-file",
            &token_file.display().to_string(),
            "--lock-home",
            &lock_home.display().to_string(),
            "--data-dir",
            &home_dir.display().to_string(),
            "--migrations-dir",
            &migrations_dir().display().to_string(),
        ])
        .env("PATH", &server_path)
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
        .env_remove("AGENT_FLOW_STATE_ROOT")
        .env_remove("AF_BIN")
        .env_remove(CODEDEN_GIT_CREDENTIAL_FILE_ENV)
        .env("GH_TOKEN", local_gh_token)
        .env(PUBLISH_GIT_USERNAME_ENV, stray_user)
        .env(PUBLISH_GIT_PASSWORD_ENV, stray_pass)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn local-mode af-desk-server");

    let stdout = child.stdout.take().expect("capture stdout");
    let _child_guard = ChildGuard(child);
    let mut reader = BufReader::new(stdout);
    let mut ready_line = String::new();
    reader.read_line(&mut ready_line).expect("read ready line");
    let ready: Value = serde_json::from_str(ready_line.trim())
        .unwrap_or_else(|err| panic!("invalid ready line '{ready_line}': {err}"));
    let port = ready
        .get("port")
        .and_then(Value::as_u64)
        .expect("bound port") as u16;

    let (pause_status, _) = send_json_request(
        port,
        "POST",
        "/api/af/pause",
        &json!({
            "project": repo_dir.display().to_string(),
            "run": "run-local-1"
        }),
    )
    .await;
    assert_eq!(pause_status, StatusCode::OK);

    let (pub_status, _) = send_json_request(
        port,
        "POST",
        "/api/af/publish",
        &json!({
            "project": repo_dir.display().to_string(),
            "run": "run-local-1"
        }),
    )
    .await;
    assert_eq!(pub_status, StatusCode::OK);

    let (sess_status, _) = send_json_request(
        port,
        "POST",
        "/api/sessions",
        &json!({
            "provider": "codex",
            "text": "local mode gh token check",
            "cwd": repo_dir.display().to_string(),
        }),
    )
    .await;
    assert_eq!(sess_status, StatusCode::CREATED);

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while !worker_env_file.exists() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }

    for (label, path) in [
        ("state-root-probe", capture_dir.join("state-root-env.txt")),
        ("pause-af", capture_dir.join("pause-env.txt")),
        ("publish-af", capture_dir.join("publish-env.txt")),
        ("provider-worker", worker_env_file),
    ] {
        let raw = fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("expected {label} env dump at {}: {err}", path.display()));
        let map = parse_env_dump(&raw);
        assert_eq!(
            map.get("GH_TOKEN").map(String::as_str),
            Some(local_gh_token),
            "{label} must preserve ambient GH_TOKEN in local mode"
        );
        assert!(
            !map.contains_key(CODEDEN_GIT_CREDENTIAL_FILE_ENV),
            "{label} must strip CODEDEN_GIT_CREDENTIAL_FILE"
        );
        assert!(
            !map.contains_key(PUBLISH_GIT_USERNAME_ENV),
            "{label} must strip AF_PUBLISH_GIT_USERNAME"
        );
        assert!(
            !map.contains_key(PUBLISH_GIT_PASSWORD_ENV),
            "{label} must strip AF_PUBLISH_GIT_PASSWORD"
        );
    }
}

#[cfg(unix)]
#[test]
fn binary_reads_codeden_git_credential_file_env_and_refuses_forbidden_or_permissive_files() {
    let bin = env!("CARGO_BIN_EXE_af-desk-server");
    let guard = TempGuard::new("bin-env");
    let root = guard.path();
    let etc_dir = root.join("etc-afdesk");
    let data_vol = root.join("data-vol");
    let home_dir = data_vol.join("desk-home");
    let lock_home = data_vol.join("lock-home");
    fs::create_dir_all(&etc_dir).expect("mkdir etc");
    fs::create_dir_all(&home_dir).expect("mkdir home");
    fs::create_dir_all(&lock_home).expect("mkdir lock");

    let token_file = write_credential_file(&etc_dir.join("install-token"), INSTALL_TOKEN, 0o600);
    let inside_data = write_credential_file(&data_vol.join("leaked.token"), SYNTHETIC_TOKEN, 0o400);
    let bad_perm = write_credential_file(&etc_dir.join("open.token"), SYNTHETIC_TOKEN, 0o644);

    for (label, cred_path, expected_substr) in [
        ("inside-data-volume", &inside_data, "forbidden root"),
        (
            "open-permissions",
            &bad_perm,
            "group/world access is forbidden",
        ),
    ] {
        let out = af_desk_server::git_env::command_std_without_git_env(bin)
            .args([
                "--port",
                "0",
                "--token-file",
                &token_file.display().to_string(),
                "--lock-home",
                &lock_home.display().to_string(),
                "--data-dir",
                &home_dir.display().to_string(),
                "--migrations-dir",
                &migrations_dir().display().to_string(),
            ])
            .env(CODEDEN_GIT_CREDENTIAL_FILE_ENV, cred_path)
            .env(
                af_desk_server::publish_credential::AFDESK_DATA_VOLUME_ROOT_ENV,
                &data_vol,
            )
            .output()
            .expect("spawn af-desk-server");
        assert!(
            !out.status.success(),
            "binary must refuse startup for {label}"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(expected_substr),
            "expected '{expected_substr}' in stderr for {label}, got: {stderr}"
        );
        assert!(
            !stderr.contains(SYNTHETIC_TOKEN),
            "startup error must never echo credential token"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn spawned_provider_worker_env_is_isolated_from_publish_credential() {
    let guard = TempGuard::new("worker-isolation");
    let root = guard.path();
    let etc_dir = root.join("etc-afdesk");
    let data_vol = root.join("data-vol");
    let home_dir = data_vol.join("desk-home");
    let lock_home = data_vol.join("lock-home");
    let repo_dir = data_vol.join("repos").join("demo");
    let worker_env_file = root.join("worker-env.txt");
    fs::create_dir_all(&home_dir).expect("mkdir home");
    fs::create_dir_all(&lock_home).expect("mkdir lock");
    init_git_repo(&repo_dir);

    let cred_file = write_credential_file(
        &etc_dir.join("git-credential"),
        &format!("{SYNTHETIC_TOKEN}\n"),
        0o400,
    );
    let fake_worker = write_executable(
        &root.join("bin").join("fake-codex"),
        &format!(
            r#"#!/bin/sh
env > "{env_out}"
printf '{{"type":"thread.started","thread_id":"t-cd5"}}\n'
printf '{{"type":"item.completed","item":{{"type":"agent_message","text":"done"}}}}\n'
printf '{{"type":"turn.completed","usage":{{"input_tokens":1,"output_tokens":1}}}}\n'
"#,
            env_out = worker_env_file.display(),
        ),
    );

    let server = spawn_server_with_publish_credential(
        test_config(home_dir.clone(), lock_home, HostMode::Normal),
        None,
        Some(PublishCredentialOptions {
            file: Some(cred_file),
            data_volume_root: Some(data_vol),
            env_override: Some(BTreeMap::new()),
            ..PublishCredentialOptions::default()
        }),
    )
    .await
    .expect("spawn server");
    server.set_test_provider_bin(Some(fake_worker));

    let (status, _) = send_json_request(
        server.port(),
        "POST",
        "/api/sessions",
        &json!({
            "provider": "codex",
            "text": "check worker env isolation",
            "cwd": repo_dir.display().to_string(),
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while !worker_env_file.exists() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let worker_env_raw = fs::read_to_string(&worker_env_file).expect("worker env captured");
    let worker_env = parse_env_dump(&worker_env_raw);
    assert!(!worker_env_raw.contains(SYNTHETIC_TOKEN));
    assert!(!worker_env.contains_key(CODEDEN_GIT_CREDENTIAL_FILE_ENV));
    assert!(!worker_env.contains_key(PUBLISH_GIT_PASSWORD_ENV));
    assert!(!worker_env.contains_key(PUBLISH_GIT_USERNAME_ENV));
    assert!(!process_env_contains(SYNTHETIC_TOKEN));

    server.shutdown().await;
}

const HOST_PROBE_CHILD_ENV: &str = "AF_A1_HOST_PROBE_CHILD";
const AMBIENT_GH_FOR_HOST_PROBE: &str = "ghp_AmbientHostProbeToken0123456789";

#[cfg(unix)]
#[tokio::test]
async fn start_host_id_probes_strip_ambient_gh_token_under_publish_isolation() {
    let test_name = "start_host_id_probes_strip_ambient_gh_token_under_publish_isolation";
    if std::env::var(HOST_PROBE_CHILD_ENV).ok().as_deref() != Some("1") {
        let out = StdCommand::new(std::env::current_exe().expect("current_exe"))
            .args(["--exact", test_name, "--nocapture"])
            .env(HOST_PROBE_CHILD_ENV, "1")
            .env("GH_TOKEN", AMBIENT_GH_FOR_HOST_PROBE)
            .env_remove(CODEDEN_GIT_CREDENTIAL_FILE_ENV)
            .env_remove("AGENT_FLOW_STATE_ROOT")
            .env_remove("AF_BIN")
            .output()
            .expect("spawn child test");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && stdout.contains("1 passed"),
            "child test failed:\n{stdout}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    }

    let guard = TempGuard::new("host-probe-isolation");
    let root = guard.path();
    let etc_dir = root.join("etc-afdesk");
    let data_vol = root.join("data-vol");
    let home_dir = data_vol.join("desk-home");
    let lock_home = data_vol.join("lock-home");
    let state_root = data_vol.join("af-state");
    let repo_dir = data_vol.join("repos").join("demo");
    let capture_dir = root.join("captures");
    for dir in [&home_dir, &lock_home, &state_root, &capture_dir] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    init_git_repo(&repo_dir);
    let cred_file = write_credential_file(
        &etc_dir.join("git-credential"),
        &format!("{SYNTHETIC_TOKEN}\n"),
        0o400,
    );
    let fake_af = write_executable(
        &root.join("bin").join("af"),
        &format!(
            r#"#!/bin/sh
set -u
printf '%s %s\n' "${{1:-}}" "${{GH_TOKEN:-unset}}" >> "{capture}/gh-by-verb.txt"
case "${{1:-}}" in
  state-root) printf '{{"resolved":"%s"}}\n' "{state_root}" ;;
  host) printf '0190a1b2-c3d4-7e5f-8a9b-00000000f00d\n' ;;
  status) printf '{{"schema":"af-board/1","state_root":"%s","global":{{"hold":null,"roles":[]}},"self":{{"version":"0.1.0"}},"projects":[]}}\n' "{state_root}" ;;
  *) printf '{{"ok":true}}\n' ;;
esac
"#,
            capture = capture_dir.display(),
            state_root = state_root.display(),
        ),
    );
    write_tools_lock(&home_dir, &fake_af);
    write_tools_lock(&state_root, &fake_af);

    let server = spawn_server_with_publish_credential(
        test_config(home_dir.clone(), lock_home, HostMode::Normal),
        None,
        Some(PublishCredentialOptions {
            file: Some(cred_file),
            data_volume_root: Some(data_vol.clone()),
            ..PublishCredentialOptions::default()
        }),
    )
    .await
    .expect("spawn server");

    let (st, body) = send_json_request(
        server.port(),
        "POST",
        "/api/af/start",
        &json!({ "project": repo_dir.display().to_string(), "task": "hello" }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let kit_dir = repo_dir.join(".git").join("agent-flow").join("kit");
    fs::create_dir_all(&kit_dir).expect("mkdir kit");
    fs::write(
        kit_dir.join("kit.json"),
        json!({ "version": "2.9.0", "capabilities": ["afdesk/6", "afdesk/9"] }).to_string(),
    )
    .expect("write kit.json");
    let capture = capture_dir.join("gh-by-verb.txt");
    let calls_before_review = fs::read_to_string(&capture)
        .expect("gh capture")
        .lines()
        .count();
    let (st, project) = send_json_request(
        server.port(),
        "POST",
        "/api/projects",
        &json!({ "name": "demo", "path": repo_dir.display().to_string() }),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{project}");
    let (st, body) = send_json_request(
        server.port(),
        "PUT",
        "/api/af/review/config",
        &json!({ "projectId": project["project"]["id"], "parallel": 2 }),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["error"]["capability"], "af.parallel_review", "{body}");

    let seen = fs::read_to_string(&capture).expect("gh capture");
    assert!(
        seen.lines()
            .skip(calls_before_review)
            .any(|line| line.starts_with("state-root ")),
        "review config did not resolve af: {seen}"
    );
    let verbs: Vec<&str> = seen.lines().filter_map(|l| l.split(' ').next()).collect();
    assert!(verbs.contains(&"host"), "host id probe did not run: {seen}");
    assert!(verbs.contains(&"start"), "start did not run: {seen}");
    for line in seen.lines() {
        assert!(
            line.ends_with(" unset"),
            "af child inherited ambient GH_TOKEN under publish isolation: {line}"
        );
    }
    server.shutdown().await;
}
