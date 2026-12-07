#![forbid(unsafe_code)]
#![deny(clippy::wildcard_enum_match_arm)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::chat_attachments::SavedChatAttachment;
use af_desk_server::providers::claude::{
    CLAUDE_AF_WORKER_ISOLATION_ARGS, CLAUDE_BOT_ISOLATION_ARGS, CLAUDE_SESSION_ISOLATION_ARGS,
    ClaudeAdapter,
};
use af_desk_server::providers::claude_isolation::{
    CLAUDE_SANDBOX_DENY_READ_PATTERNS, build_claude_session_isolation_settings_json,
};
use af_desk_server::providers::{
    AccountRuntimeEnv, IsolationScope, ProviderError, ResolvedPermission, SupportedProvider,
    TurnInstructions, TurnLauncher, TurnRequest,
};
use af_desk_server::session_runner::{ToolProfile, TurnPermissionPolicy};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "claude-isolation-e2e-token-0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-claude-iso-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, body).expect("write executable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
}

struct ChildServer {
    child: Child,
    port: u16,
}

impl Drop for ChildServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn spawn_server_subprocess(root: &Path, fake_provider_bin: &Path) -> ChildServer {
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    let home_dir = root.join("home");
    fs::create_dir_all(&lock_home).expect("lock dir");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&home_dir).expect("home dir");

    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod 0600");

    let bin = env!("CARGO_BIN_EXE_af-desk-server");
    let mut cmd = Command::new(bin);
    cmd.env("AFDESK_TEST_PROVIDER_BIN", fake_provider_bin)
        .env("AFDESK_MIGRATIONS_DIR", migrations_dir())
        .env("HOME", &home_dir)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            token_path.to_str().expect("token path"),
            "--data-dir",
            data_dir.to_str().expect("data dir"),
            "--lock-home",
            lock_home.to_str().expect("lock home"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("server stdout");
    let mut srv = ChildServer { child, port: 0 };
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before printing ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready line");
    srv.port = ready["port"].as_u64().expect("ready port") as u16;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let stream = TcpStream::connect(("127.0.0.1", srv.port)).await;
        if stream.is_ok() {
            let (st, _) = http_req(srv.port, Method::GET, "/api/health", None).await;
            if st == StatusCode::OK {
                break;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "server did not become healthy on port {}",
            srv.port
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    srv
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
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
    let payload = body
        .map(|v| serde_json::to_vec(&v).expect("encode json"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("build request");
    let res = sender.send_request(req).await.expect("send request");
    let status = res.status();
    let raw = res
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let json = if raw.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&raw)
            .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&raw).to_string() }))
    };
    (status, json)
}

async fn wait_for_session_turn(port: u16, sid: &str) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (st, snap) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let status = snap["turns"]
            .as_array()
            .and_then(|turns| turns.first())
            .and_then(|turn| turn["status"].as_str());
        if matches!(status, Some("completed" | "failed")) {
            return snap;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "session {sid} turn timed out: {snap}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn extract_settings_arg(args: &[String]) -> Option<&str> {
    args.windows(2)
        .find(|w| w[0] == "--settings")
        .map(|w| w[1].as_str())
}

#[test]
fn claude_isolation_args_separate_session_bot_and_af_worker() {
    let root = unique_temp_dir("scope-sep");
    let ws = root.join("workspace");
    fs::create_dir_all(&ws).expect("create workspace");

    let instructions = TurnInstructions::empty();
    let env = AccountRuntimeEnv::default();

    let session_transport = SupportedProvider::Claude
        .try_launch(&TurnRequest {
            prompt: "inspect workspace",
            resume_token: None,
            model: Some("claude-sonnet-5-5"),
            effort: None,
            instructions: &instructions,
            handoff_context: None,
            permission: ResolvedPermission::from_parts(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::Supervised,
                false,
            ),
            isolation: IsolationScope::Session,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: Some(ws.as_path()),
        })
        .expect("valid session launch");
    let session_args = &session_transport.spawn_spec().args;
    for flag in CLAUDE_SESSION_ISOLATION_ARGS {
        assert!(
            session_args.iter().any(|a| a == flag),
            "Session missing {flag}: {session_args:?}"
        );
    }
    assert!(
        extract_settings_arg(session_args).is_some(),
        "Session with cwd must emit --settings: {session_args:?}"
    );
    assert!(
        !session_args.iter().any(|a| a == "--setting-sources"),
        "Session must stay separate from Bot --setting-sources: {session_args:?}"
    );
    assert!(
        !session_args.iter().any(|a| a == "--no-session-persistence"),
        "Session must stay separate from Bot --no-session-persistence: {session_args:?}"
    );

    let bot_transport = SupportedProvider::Claude
        .try_launch(&TurnRequest {
            prompt: "bot pass",
            resume_token: None,
            model: Some("claude-sonnet-5-5"),
            effort: None,
            instructions: &instructions,
            handoff_context: None,
            permission: ResolvedPermission::for_bot(ToolProfile::NoTools),
            isolation: IsolationScope::Bot,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: Some(ws.as_path()),
        })
        .expect("bot launch");
    let bot_args = &bot_transport.spawn_spec().args;
    assert_eq!(
        SupportedProvider::Claude.isolation_binding_args(IsolationScope::Bot),
        vec![
            "--strict-mcp-config",
            "--disable-slash-commands",
            "--no-chrome",
            "--setting-sources",
            "",
            "--no-session-persistence",
        ]
    );
    for pair in CLAUDE_BOT_ISOLATION_ARGS.chunks_exact(2) {
        assert!(
            bot_args.windows(2).any(|w| w == pair),
            "Bot missing {:?}: {bot_args:?}",
            pair
        );
    }
    assert!(
        bot_args.iter().any(|a| a == "--no-session-persistence"),
        "Bot missing --no-session-persistence: {bot_args:?}"
    );
    assert!(
        extract_settings_arg(bot_args).is_none(),
        "Bot isolation must stay separated from Session --settings: {bot_args:?}"
    );

    let af_worker_transport = ClaudeAdapter.launch(&TurnRequest {
        prompt: "af worker",
        resume_token: None,
        model: None,
        effort: None,
        instructions: &instructions,
        handoff_context: None,
        permission: ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::Supervised,
            false,
        ),
        isolation: IsolationScope::AfWorker,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: Some(ws.as_path()),
    });
    let af_args = &af_worker_transport.spawn_spec().args;
    for flag in CLAUDE_AF_WORKER_ISOLATION_ARGS {
        assert!(af_args.iter().any(|a| a == flag));
    }
    assert!(extract_settings_arg(af_args).is_none());
    assert!(!af_args.iter().any(|a| a == "--no-session-persistence"));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn claude_session_settings_json_is_deterministic_and_enforces_sandbox_and_deny_rules() {
    let root = unique_temp_dir("settings-json");
    let ws = root.join("workspace");
    let fake_home = root.join("synthetic-home");
    fs::create_dir_all(&ws).expect("workspace");
    fs::create_dir_all(&fake_home).expect("synthetic home");

    let mut env_map = BTreeMap::new();
    env_map.insert("HOME".to_string(), fake_home.display().to_string());
    let account_env = AccountRuntimeEnv {
        env: env_map,
        env_remove: Vec::new(),
    };
    let instructions = TurnInstructions::empty();

    let s1 = build_claude_session_isolation_settings_json(Some(fake_home.as_path()))
        .expect("settings json 1");
    let s2 = build_claude_session_isolation_settings_json(Some(fake_home.as_path()))
        .expect("settings json 2");
    assert_eq!(s1, s2, "isolation settings JSON must be deterministic");

    for policy in [
        TurnPermissionPolicy::Supervised,
        TurnPermissionPolicy::WorkspaceAutoEdit,
        TurnPermissionPolicy::FullBypass,
        TurnPermissionPolicy::ReadOnly,
        TurnPermissionPolicy::UnattendedReject,
    ] {
        let profile = match policy {
            TurnPermissionPolicy::ReadOnly => ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::UnattendedReject => ToolProfile::NoTools,
            TurnPermissionPolicy::Supervised
            | TurnPermissionPolicy::WorkspaceAutoEdit
            | TurnPermissionPolicy::FullBypass
            | TurnPermissionPolicy::BotWorkspaceWrite => ToolProfile::WriteWorker,
        };
        let transport = SupportedProvider::Claude
            .try_launch(&TurnRequest {
                prompt: "check policy",
                resume_token: None,
                model: None,
                effort: None,
                instructions: &instructions,
                handoff_context: None,
                permission: ResolvedPermission::from_parts(profile, policy, false),
                isolation: IsolationScope::Session,
                account_env: &account_env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                attachments: &[],
                extra_readable_dirs: &[],
                cwd: Some(ws.as_path()),
            })
            .expect("launch with policy");
        let raw_settings = extract_settings_arg(&transport.spawn_spec().args)
            .expect("session launch must carry --settings");
        assert_eq!(raw_settings, s1);

        let parsed: Value = serde_json::from_str(raw_settings).expect("valid settings JSON");
        assert_eq!(parsed["sandbox"]["enabled"], json!(true));
        assert_eq!(parsed["sandbox"]["failIfUnavailable"], json!(true));
        assert_eq!(parsed["sandbox"]["autoAllowBashIfSandboxed"], json!(false));
        assert_eq!(parsed["sandbox"]["allowUnsandboxedCommands"], json!(false));
        assert_eq!(
            parsed["permissions"]["blockReadsOutsideWorkingDirectories"],
            json!(true)
        );
        assert_eq!(
            parsed["permissions"]["blockWritesOutsideWorkingDirectories"],
            json!(true)
        );

        let deny_read = parsed["sandbox"]["filesystem"]["denyRead"]
            .as_array()
            .expect("denyRead array");
        for pat in CLAUDE_SANDBOX_DENY_READ_PATTERNS {
            assert!(
                deny_read.iter().any(|v| v.as_str() == Some(pat)),
                "missing denyRead pattern {pat} in {deny_read:?}"
            );
        }
        let canon_fake_home = fs::canonicalize(&fake_home).expect("canon fake home");
        let expected_synth_ssh = canon_fake_home.join(".ssh").display().to_string();
        assert!(
            deny_read
                .iter()
                .any(|v| v.as_str() == Some(expected_synth_ssh.as_str())),
            "missing canonical synthetic home .ssh denyRead {expected_synth_ssh}: {deny_read:?}"
        );

        let perm_deny = parsed["permissions"]["deny"]
            .as_array()
            .expect("permissions.deny array");
        assert!(
            perm_deny
                .iter()
                .any(|v| v.as_str() == Some("Read(~/.ssh/**)"))
        );
        assert!(
            perm_deny
                .iter()
                .any(|v| v.as_str() == Some("Edit(~/.ssh/**)"))
        );
    }

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn claude_session_try_launch_rejects_blocked_and_symlink_escape_paths_fail_closed() {
    let root = unique_temp_dir("fail-closed");
    let ws = root.join("workspace");
    let nested_ws = ws.join("nested");
    let outside = root.join("outside-secret");
    let sibling_project = root.join("sibling-project");
    let att_dir = root.join("data/chat-attachments/sessions/s1");
    let fake_home = root.join("fake-home");
    let fake_ssh = fake_home.join(".ssh");
    fs::create_dir_all(&nested_ws).expect("nested ws");
    fs::create_dir_all(&outside).expect("outside");
    fs::create_dir_all(&sibling_project).expect("sibling");
    fs::create_dir_all(&att_dir).expect("att dir");
    fs::create_dir_all(&fake_ssh).expect("fake ssh");

    let outside_file = outside.join("secret.txt");
    fs::write(&outside_file, "SYNTHETIC_OUTSIDE_SECRET").expect("outside secret");
    let dummy_key = fake_ssh.join("id_dummy");
    fs::write(&dummy_key, "DUMMY_KEY_MATERIAL").expect("dummy key");
    let valid_att_file = att_dir.join("note.txt");
    fs::write(&valid_att_file, "valid attachment").expect("valid att");

    let escape_dir_link = ws.join("escape-dir");
    symlink(&outside, &escape_dir_link).expect("symlink escape dir");
    let escape_file_link = ws.join("escape-file.txt");
    symlink(&outside_file, &escape_file_link).expect("symlink escape file");
    let nested_escape_dir = ws.join("nested-escape");
    symlink(&outside, &nested_escape_dir).expect("nested symlink");
    let nested_target = nested_escape_dir.join("sub");
    fs::create_dir_all(outside.join("sub")).expect("outside sub");
    let ws_file = ws.join("not-a-dir.txt");
    fs::write(&ws_file, "file").expect("ws file");

    let mut env_map = BTreeMap::new();
    env_map.insert("HOME".to_string(), fake_home.display().to_string());
    let env = AccountRuntimeEnv {
        env: env_map,
        env_remove: Vec::new(),
    };
    let instructions = TurnInstructions::empty();
    let perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        false,
    );

    let ok_launch = SupportedProvider::Claude.try_launch(&TurnRequest {
        prompt: "read valid attachment and sibling project",
        resume_token: None,
        model: None,
        effort: None,
        instructions: &instructions,
        handoff_context: None,
        permission: perm,
        isolation: IsolationScope::Session,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        attachments: &[SavedChatAttachment {
            id: "att-1".to_string(),
            name: "note.txt".to_string(),
            mime_type: "text/plain".to_string(),
            size_bytes: 16,
            path: valid_att_file.clone(),
            is_image: false,
        }],
        extra_readable_dirs: std::slice::from_ref(&sibling_project),
        cwd: Some(ws.as_path()),
    });
    assert!(ok_launch.is_ok(), "valid paths must pass: {ok_launch:?}");

    let missing_cwd = root.join("does-not-exist");
    let rel_cwd = PathBuf::from("relative-ws");
    let parent_traversal = ws.join("../outside-secret");
    let bad_cwds: Vec<(&str, &Path)> = vec![
        ("symlink cwd", escape_dir_link.as_path()),
        ("blocked .ssh cwd", fake_ssh.as_path()),
        ("synthetic HOME root cwd", fake_home.as_path()),
        ("missing cwd", missing_cwd.as_path()),
        ("file as cwd", ws_file.as_path()),
        ("relative cwd", rel_cwd.as_path()),
        ("parent traversal cwd", parent_traversal.as_path()),
        ("root / cwd", Path::new("/")),
    ];
    for (label, bad_cwd) in bad_cwds {
        let err = SupportedProvider::Claude
            .try_launch(&TurnRequest {
                prompt: "check",
                resume_token: None,
                model: None,
                effort: None,
                instructions: &instructions,
                handoff_context: None,
                permission: perm,
                isolation: IsolationScope::Session,
                account_env: &env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                attachments: &[],
                extra_readable_dirs: &[],
                cwd: Some(bad_cwd),
            })
            .expect_err(&format!("{label} must fail closed"));
        assert!(
            matches!(err, ProviderError::IsolationRejected { .. }),
            "expected IsolationRejected for {label}, got {err:?}"
        );
    }

    let bad_extra_dirs: Vec<(&str, PathBuf)> = vec![
        ("symlink extra_dir", escape_dir_link.clone()),
        ("nested symlink ancestor extra_dir", nested_target),
        ("blocked .ssh extra_dir", fake_ssh.clone()),
        ("synthetic HOME extra_dir", fake_home.clone()),
        ("parent traversal extra_dir", ws.join("../outside-secret")),
        ("missing extra_dir", root.join("no-such-dir")),
    ];
    for (label, bad_dir) in bad_extra_dirs {
        let err = SupportedProvider::Claude
            .try_launch(&TurnRequest {
                prompt: "check",
                resume_token: None,
                model: None,
                effort: None,
                instructions: &instructions,
                handoff_context: None,
                permission: perm,
                isolation: IsolationScope::Session,
                account_env: &env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                attachments: &[],
                extra_readable_dirs: std::slice::from_ref(&bad_dir),
                cwd: Some(ws.as_path()),
            })
            .expect_err(&format!("{label} must fail closed"));
        assert!(
            matches!(err, ProviderError::IsolationRejected { .. }),
            "expected IsolationRejected for {label}, got {err:?}"
        );
    }

    let bad_attachments: Vec<(&str, PathBuf)> = vec![
        ("symlink attachment", escape_file_link),
        (
            "attachment inside symlink dir",
            escape_dir_link.join("secret.txt"),
        ),
        ("blocked .ssh attachment", dummy_key),
        (
            "parent traversal attachment",
            ws.join("../outside-secret/secret.txt"),
        ),
        ("missing attachment", ws.join("missing.txt")),
    ];
    for (label, bad_att) in bad_attachments {
        let err = SupportedProvider::Claude
            .try_launch(&TurnRequest {
                prompt: "check",
                resume_token: None,
                model: None,
                effort: None,
                instructions: &instructions,
                handoff_context: None,
                permission: perm,
                isolation: IsolationScope::Session,
                account_env: &env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                attachments: &[SavedChatAttachment {
                    id: "att-bad".to_string(),
                    name: "bad.txt".to_string(),
                    mime_type: "text/plain".to_string(),
                    size_bytes: 10,
                    path: bad_att,
                    is_image: false,
                }],
                extra_readable_dirs: &[],
                cwd: Some(ws.as_path()),
            })
            .expect_err(&format!("{label} must fail closed"));
        assert!(
            matches!(err, ProviderError::IsolationRejected { .. }),
            "expected IsolationRejected for {label}, got {err:?}"
        );
    }

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn isolated_server_passes_claude_session_settings_and_refuses_bad_paths_without_spawning_cli()
{
    let root = unique_temp_dir("server-e2e");
    let ws = root.join("workspace");
    let outside = root.join("outside-secret");
    fs::create_dir_all(&ws).expect("ws");
    fs::create_dir_all(&outside).expect("outside");
    let outside_file = outside.join("secret.txt");
    fs::write(&outside_file, "SYNTHETIC_OUTSIDE_SECRET").expect("write outside");
    let escape_cwd = ws.join("escape-cwd");
    symlink(&outside, &escape_cwd).expect("symlink escape cwd");

    let mode_file = root.join("cli-mode.txt");
    let log_file = root.join("cli-argv.json");
    let spawn_count_file = root.join("cli-spawns.txt");
    fs::write(&mode_file, "ok").expect("mode ok");
    fs::write(&spawn_count_file, "").expect("init spawns");

    let fake_claude = root.join("bin/claude");
    let script = r#"#!/usr/bin/env python3
import json, os, sys

with open(__SPAWNS__, "a", encoding="utf-8") as f:
    f.write("spawn\n")

mode = open(__MODE__, "r", encoding="utf-8").read().strip()
argv = sys.argv[1:]
settings_val = None
if "--settings" in argv:
    idx = argv.index("--settings")
    if idx + 1 < len(argv):
        settings_val = json.loads(argv[idx + 1])

with open(__LOG__, "w", encoding="utf-8") as f:
    json.dump({"argv": argv, "settings": settings_val, "cwd": os.getcwd()}, f)

if mode == "sandbox_unavailable":
    err = {
        "type": "system",
        "subtype": "error",
        "reason": "sandbox_required_unavailable",
        "message": "Error: sandbox required but unavailable: missing bwrap"
    }
    print(json.dumps(err))
    sys.stderr.write("Error: sandbox required but unavailable\n  Refusing to start without a working sandbox (see sandbox.failIfUnavailable).\n")
    sys.exit(1)

print(json.dumps({"type": "result", "subtype": "success", "result": "sandbox ok", "session_id": "cl-iso-1"}))
"#
    .replace(
        "__SPAWNS__",
        &serde_json::to_string(&spawn_count_file.display().to_string()).unwrap(),
    )
    .replace(
        "__MODE__",
        &serde_json::to_string(&mode_file.display().to_string()).unwrap(),
    )
    .replace(
        "__LOG__",
        &serde_json::to_string(&log_file.display().to_string()).unwrap(),
    );
    write_executable(&fake_claude, &script);

    let srv = spawn_server_subprocess(&root, &fake_claude).await;

    let (st, created) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "role": "worker",
            "cwd": ws.to_str().unwrap(),
            "title": "Valid isolated Claude session"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid_ok = created["sessionId"].as_str().expect("sid").to_string();
    let (st_msg, msg_resp) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid_ok}/messages"),
        Some(json!({ "text": "check workspace" })),
    )
    .await;
    assert_eq!(st_msg, StatusCode::OK, "{msg_resp}");
    let snap_ok = wait_for_session_turn(srv.port, &sid_ok).await;
    assert_eq!(
        snap_ok["turns"][0]["status"],
        json!("completed"),
        "{snap_ok}"
    );

    let logged: Value =
        serde_json::from_str(&fs::read_to_string(&log_file).expect("read log")).expect("parse log");
    assert_eq!(logged["settings"]["sandbox"]["enabled"], json!(true));
    assert_eq!(
        logged["settings"]["sandbox"]["failIfUnavailable"],
        json!(true)
    );
    assert_eq!(
        logged["settings"]["sandbox"]["allowUnsandboxedCommands"],
        json!(false)
    );
    assert_eq!(
        logged["settings"]["permissions"]["blockReadsOutsideWorkingDirectories"],
        json!(true)
    );
    assert_eq!(
        logged["settings"]["permissions"]["blockWritesOutsideWorkingDirectories"],
        json!(true)
    );
    let spawns_after_ok = fs::read_to_string(&spawn_count_file).expect("spawns");
    assert_eq!(spawns_after_ok.lines().count(), 1);

    fs::write(&mode_file, "sandbox_unavailable").expect("set unavailable mode");
    let (st_msg2, msg_resp2) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid_ok}/messages"),
        Some(json!({ "text": "retry when sandbox missing" })),
    )
    .await;
    assert_eq!(st_msg2, StatusCode::OK, "{msg_resp2}");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let snap_unavail = loop {
        let (st_s, snap) = http_req(
            srv.port,
            Method::GET,
            &format!("/api/sessions/{sid_ok}/snapshot"),
            None,
        )
        .await;
        assert_eq!(st_s, StatusCode::OK);
        if snap["turns"]
            .as_array()
            .is_some_and(|t| t.len() >= 2 && t[1]["status"] == "failed")
        {
            break snap;
        }
        assert!(tokio::time::Instant::now() < deadline, "{snap}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    assert_eq!(snap_unavail["turns"][1]["status"], json!("failed"));
    let spawns_after_unavail = fs::read_to_string(&spawn_count_file).expect("spawns");
    assert_eq!(
        spawns_after_unavail.lines().count(),
        2,
        "must NOT retry unsandboxed when sandbox is unavailable"
    );

    let (st_bad, bad_created) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "role": "worker",
            "cwd": escape_cwd.to_str().unwrap(),
            "title": "Symlink escape session"
        })),
    )
    .await;
    assert_eq!(st_bad, StatusCode::CREATED, "{bad_created}");
    let sid_bad = bad_created["sessionId"]
        .as_str()
        .expect("bad sid")
        .to_string();
    let (st_bad_msg, bad_msg_resp) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid_bad}/messages"),
        Some(json!({ "text": "attempt launch on symlink cwd" })),
    )
    .await;
    assert_eq!(st_bad_msg, StatusCode::OK, "{bad_msg_resp}");
    let snap_bad = wait_for_session_turn(srv.port, &sid_bad).await;
    assert_eq!(
        snap_bad["turns"][0]["status"],
        json!("failed"),
        "{snap_bad}"
    );
    assert!(
        snap_bad
            .to_string()
            .contains("claude_isolation_path_rejected")
            || snap_bad.to_string().contains("symlink"),
        "expected isolation refusal detail in snapshot: {snap_bad}"
    );
    let spawns_after_bad = fs::read_to_string(&spawn_count_file).expect("spawns");
    assert_eq!(
        spawns_after_bad.lines().count(),
        2,
        "host-side validation failure MUST fail closed without spawning CLI"
    );

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}
