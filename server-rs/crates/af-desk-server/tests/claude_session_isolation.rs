#![forbid(unsafe_code)]
#![deny(clippy::wildcard_enum_match_arm)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::chat_attachments::SavedChatAttachment;
use af_desk_server::providers::claude::{
    CLAUDE_AF_WORKER_ISOLATION_ARGS, CLAUDE_BOT_ISOLATION_ARGS, CLAUDE_SESSION_ISOLATION_ARGS,
    ClaudeAdapter,
};
use af_desk_server::providers::claude_isolation::{
    CLAUDE_SANDBOX_DENY_READ_PATTERNS, build_claude_session_isolation_settings_json,
    build_claude_session_isolation_settings_json_for_env, ensure_no_disallowed_symlinks,
    is_disallowed_cwd_root, resolve_effective_claude_config_dir_with,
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

async fn spawn_server_subprocess(
    root: &Path,
    fake_provider_bin: &Path,
    class_b_off: bool,
    inherited_claude_config_dir: Option<&Path>,
) -> ChildServer {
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
    let mut cmd = af_desk_server::git_env::command_std_without_git_env(bin);
    cmd.env("AFDESK_TEST_PROVIDER_BIN", fake_provider_bin)
        .env("AFDESK_MIGRATIONS_DIR", migrations_dir())
        .env("HOME", &home_dir);
    match inherited_claude_config_dir {
        Some(cfg) => {
            cmd.env("CLAUDE_CONFIG_DIR", cfg);
        }
        None => {
            cmd.env_remove("CLAUDE_CONFIG_DIR");
        }
    }
    if class_b_off {
        cmd.env("AFDESK_B_OFF", "1");
    } else {
        cmd.env_remove("AFDESK_B_OFF");
        cmd.env_remove("AF_B_OFF");
    }
    cmd.args([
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
            service_tier: None,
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
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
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
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: ResolvedPermission::for_bot(ToolProfile::NoTools),
            isolation: IsolationScope::Bot,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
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
    for pair in CLAUDE_BOT_ISOLATION_ARGS.as_chunks::<2>().0 {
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
        service_tier: None,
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
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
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
    let cfg_dir = root.join("cfg-dir");
    fs::create_dir_all(&ws).expect("workspace");
    fs::create_dir_all(&fake_home).expect("synthetic home");
    fs::create_dir_all(&cfg_dir).expect("cfg dir");

    let mut env_map = BTreeMap::new();
    env_map.insert("HOME".to_string(), fake_home.display().to_string());
    env_map.insert(
        "CLAUDE_CONFIG_DIR".to_string(),
        cfg_dir.display().to_string(),
    );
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
                service_tier: None,
                instructions: &instructions,
                handoff_context: None,
                permission: ResolvedPermission::from_parts(profile, policy, false),
                isolation: IsolationScope::Session,
                account_env: &account_env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                lsp_bridge_mcp: None,
                inline_report_mcp: None,
                fallback_todo_mcp: None,
                secret_request_mcp: None,
                skill_mcp: None,
                external_mcp: None,
                attachments: &[],
                extra_readable_dirs: &[],
                cwd: Some(ws.as_path()),
            })
            .expect("launch with policy");
        let raw_settings = extract_settings_arg(&transport.spawn_spec().args)
            .expect("session launch must carry --settings");

        let parsed: Value = serde_json::from_str(raw_settings).expect("valid settings JSON");
        assert_eq!(parsed["sandbox"]["enabled"], json!(true));
        assert_eq!(parsed["sandbox"]["failIfUnavailable"], json!(true));
        assert_eq!(parsed["sandbox"]["autoAllowBashIfSandboxed"], json!(false));
        assert_eq!(parsed["sandbox"]["allowUnsandboxedCommands"], json!(false));
        assert_eq!(parsed["sandbox"]["filesystem"]["disabled"], json!(false));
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
        for provider in SupportedProvider::ALL
            .into_iter()
            .filter(|provider| *provider != SupportedProvider::Claude)
        {
            for dir in provider.descriptor().settings_dirs() {
                let pat = format!("~/{dir}");
                assert!(
                    deny_read.iter().any(|v| v.as_str() == Some(pat.as_str())),
                    "missing denyRead pattern {pat} in {deny_read:?}"
                );
            }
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
        assert!(
            deny_read
                .iter()
                .any(|v| v.as_str() == Some("~/.claude/.credentials.json"))
        );
        assert!(
            deny_read
                .iter()
                .any(|v| v.as_str() == Some("~/.claude.json"))
        );
        let canon_cfg = fs::canonicalize(&cfg_dir).expect("canon cfg dir");
        let expected_cfg_cred = canon_cfg.join(".credentials.json").display().to_string();
        assert!(
            deny_read
                .iter()
                .any(|v| v.as_str() == Some(expected_cfg_cred.as_str())),
            "missing CLAUDE_CONFIG_DIR .credentials.json in denyRead: {deny_read:?}"
        );
        let expected_cfg_read = format!("Read(/{})", expected_cfg_cred);
        assert!(
            perm_deny
                .iter()
                .any(|v| v.as_str() == Some(expected_cfg_read.as_str())),
            "missing CLAUDE_CONFIG_DIR .credentials.json in permissions.deny: {perm_deny:?}"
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

    let ok_launch = SupportedProvider::Claude
        .try_launch(&TurnRequest {
            prompt: "read valid attachment and sibling project",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: perm,
            isolation: IsolationScope::Session,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: &[SavedChatAttachment {
                id: "att-1".to_string(),
                name: "note.txt".to_string(),
                mime_type: "text/plain".to_string(),
                size_bytes: 16,
                path: valid_att_file.clone(),
                is_image: false,
                image_number: None,
            }],
            extra_readable_dirs: std::slice::from_ref(&sibling_project),
            cwd: Some(ws.as_path()),
        })
        .expect("valid paths must pass");
    let canon_att_dir = fs::canonicalize(&att_dir).expect("canon att dir");
    let canon_sibling = fs::canonicalize(&sibling_project).expect("canon sibling");
    let ok_args = &ok_launch.spawn_spec().args;
    assert!(
        ok_args
            .windows(2)
            .any(|w| w[0] == "--add-dir" && w[1] == canon_att_dir.display().to_string()),
        "valid launch must pass canonical attachment parent dir in --add-dir: {ok_args:?}"
    );
    assert!(
        ok_args
            .windows(2)
            .any(|w| w[0] == "--add-dir" && w[1] == canon_sibling.display().to_string()),
        "valid launch must pass canonical extra_readable_dir in --add-dir: {ok_args:?}"
    );

    let trailing_slash_cwd = PathBuf::from(format!("{}/", escape_dir_link.display()));
    let trailing_dot_cwd = escape_dir_link.join(".");
    let depth2_ws_dir = ws
        .join("sub_depth")
        .join("link_here")
        .join("deep_a")
        .join("deep_b");
    fs::create_dir_all(ws.join("sub_depth")).expect("sub_depth");
    symlink(&outside, ws.join("sub_depth/link_here")).expect("depth2 symlink");
    fs::create_dir_all(outside.join("deep_a/deep_b")).expect("deep target");
    let home_upload = fake_home.join("upload.txt");
    fs::write(&home_upload, "synthetic home upload").expect("home upload");

    let missing_cwd = root.join("does-not-exist");
    let rel_cwd = PathBuf::from("relative-ws");
    let parent_traversal = ws.join("../outside-secret");
    #[cfg(target_os = "macos")]
    let macos_bad_cwds: Vec<(&str, PathBuf)> = {
        let mut extra = vec![
            ("lowercase /system cwd", PathBuf::from("/system")),
            ("lowercase /library cwd", PathBuf::from("/library")),
            ("uppercase /PRIVATE/ETC cwd", PathBuf::from("/PRIVATE/ETC")),
            ("uppercase /PRIVATE/TMP cwd", PathBuf::from("/PRIVATE/TMP")),
            (
                "uppercase /PRIVATE/VAR/TMP cwd",
                PathBuf::from("/PRIVATE/VAR/TMP"),
            ),
            ("uppercase /VAR/TMP cwd", PathBuf::from("/VAR/TMP")),
        ];
        let canon_escape = fs::canonicalize(escape_dir_link.parent().unwrap())
            .expect("canon parent")
            .join("escape-dir/");
        if let Some(rest) = canon_escape
            .to_str()
            .and_then(|s| s.strip_prefix("/private"))
        {
            extra.push((
                "uppercase /PRIVATE symlink trailing slash cwd",
                PathBuf::from(format!("/PRIVATE{rest}")),
            ));
        }
        let canon_fake_home = fs::canonicalize(&fake_home).expect("canon fake home");
        if let Some(rest) = canon_fake_home
            .to_str()
            .and_then(|s| s.strip_prefix("/private"))
        {
            extra.push((
                "mixed-case synthetic HOME cwd",
                PathBuf::from(format!("/PRIVATE{rest}")),
            ));
        }
        extra
    };
    #[cfg(not(target_os = "macos"))]
    let macos_bad_cwds: Vec<(&str, PathBuf)> = Vec::new();
    let bad_cwds: Vec<(&str, PathBuf)> = vec![
        ("symlink cwd", escape_dir_link.clone()),
        ("trailing slash symlink cwd", trailing_slash_cwd.clone()),
        ("trailing dot symlink cwd", trailing_dot_cwd.clone()),
        ("depth >= 2 ancestor symlink cwd", depth2_ws_dir.clone()),
        ("blocked .ssh cwd", fake_ssh.clone()),
        ("synthetic HOME root cwd", fake_home.clone()),
        ("missing cwd", missing_cwd),
        ("file as cwd", ws_file),
        ("relative cwd", rel_cwd),
        ("parent traversal cwd", parent_traversal),
        ("root / cwd", PathBuf::from("/")),
        ("structural /Users cwd", PathBuf::from("/Users")),
        ("structural /home cwd", PathBuf::from("/home")),
        (
            "structural /Users/<single> cwd",
            PathBuf::from("/Users/synthetic-user"),
        ),
        (
            "structural /home/<single> cwd",
            PathBuf::from("/home/synthetic-user"),
        ),
        (
            "structural case-folded /users/<single> cwd",
            PathBuf::from("/users/Synthetic-User"),
        ),
    ]
    .into_iter()
    .chain(macos_bad_cwds)
    .collect();
    for (label, bad_cwd) in &bad_cwds {
        let err = SupportedProvider::Claude
            .try_launch(&TurnRequest {
                prompt: "check",
                resume_token: None,
                model: None,
                effort: None,
                service_tier: None,
                instructions: &instructions,
                handoff_context: None,
                permission: perm,
                isolation: IsolationScope::Session,
                account_env: &env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                lsp_bridge_mcp: None,
                inline_report_mcp: None,
                fallback_todo_mcp: None,
                secret_request_mcp: None,
                skill_mcp: None,
                external_mcp: None,
                attachments: &[],
                extra_readable_dirs: &[],
                cwd: Some(bad_cwd.as_path()),
            })
            .expect_err(&format!("{label} must fail closed"));
        assert!(
            matches!(err, ProviderError::IsolationRejected { .. }),
            "expected IsolationRejected for {label}, got {err:?}"
        );
    }

    assert!(is_disallowed_cwd_root(Path::new("/Users")));
    assert!(is_disallowed_cwd_root(Path::new("/home")));
    assert!(is_disallowed_cwd_root(Path::new("/Users/synthetic-user")));
    assert!(is_disallowed_cwd_root(Path::new("/home/synthetic-user")));
    assert!(!is_disallowed_cwd_root(Path::new(
        "/Users/synthetic-user/ws"
    )));

    let err_non_temp_sym = ensure_no_disallowed_symlinks(
        Path::new("/nonexistent-non-temp-root/sub/leaf"),
        "synthetic-non-temp",
    )
    .expect_err("non-temp missing component must fail closed");
    assert!(matches!(
        err_non_temp_sym,
        ProviderError::IsolationRejected { .. }
    ));

    let bad_extra_dirs: Vec<(&str, PathBuf)> = vec![
        ("symlink extra_dir", escape_dir_link.clone()),
        ("trailing slash symlink extra_dir", trailing_slash_cwd),
        ("trailing dot symlink extra_dir", trailing_dot_cwd),
        ("nested symlink ancestor extra_dir", nested_target),
        ("depth >= 2 ancestor symlink extra_dir", depth2_ws_dir),
        ("blocked .ssh extra_dir", fake_ssh.clone()),
        ("synthetic HOME extra_dir", fake_home),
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
                service_tier: None,
                instructions: &instructions,
                handoff_context: None,
                permission: perm,
                isolation: IsolationScope::Session,
                account_env: &env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                lsp_bridge_mcp: None,
                inline_report_mcp: None,
                fallback_todo_mcp: None,
                secret_request_mcp: None,
                skill_mcp: None,
                external_mcp: None,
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

    let mut bad_attachments: Vec<(&str, PathBuf)> = vec![
        ("symlink attachment", escape_file_link),
        (
            "attachment inside symlink dir",
            escape_dir_link.join("secret.txt"),
        ),
        (
            "depth >= 2 ancestor symlink attachment",
            ws.join("sub_depth/link_here/deep_a/subfile.txt"),
        ),
        ("blocked .ssh attachment", dummy_key),
        ("synthetic HOME parent attachment", home_upload),
        (
            "disallowed /tmp parent attachment",
            PathBuf::from("/tmp/upload.txt"),
        ),
        (
            "disallowed /private/tmp parent attachment",
            PathBuf::from("/private/tmp/upload.txt"),
        ),
        (
            "disallowed / parent attachment",
            PathBuf::from("/upload.txt"),
        ),
        (
            "disallowed /Users/<single> parent attachment",
            PathBuf::from("/Users/synthetic-user/upload.txt"),
        ),
        (
            "parent traversal attachment",
            ws.join("../outside-secret/secret.txt"),
        ),
        ("missing attachment", ws.join("missing.txt")),
    ];
    #[cfg(target_os = "macos")]
    {
        bad_attachments.push((
            "uppercase /PRIVATE/ETC attachment",
            PathBuf::from("/PRIVATE/ETC/hosts"),
        ));
    }
    #[cfg(unix)]
    let hardlink_att = att_dir.join("hardlink-secret.txt");
    #[cfg(unix)]
    {
        fs::hard_link(&outside_file, &hardlink_att).expect("create hardlink");
        bad_attachments.push(("unix hardlink attachment", hardlink_att.clone()));
    }
    for (label, bad_att) in bad_attachments {
        let err = SupportedProvider::Claude
            .try_launch(&TurnRequest {
                prompt: "check",
                resume_token: None,
                model: None,
                effort: None,
                service_tier: None,
                instructions: &instructions,
                handoff_context: None,
                permission: perm,
                isolation: IsolationScope::Session,
                account_env: &env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                lsp_bridge_mcp: None,
                inline_report_mcp: None,
                fallback_todo_mcp: None,
                secret_request_mcp: None,
                skill_mcp: None,
                external_mcp: None,
                attachments: &[SavedChatAttachment {
                    id: "att-bad".to_string(),
                    name: "bad.txt".to_string(),
                    mime_type: "text/plain".to_string(),
                    size_bytes: 10,
                    path: bad_att,
                    is_image: false,
                    image_number: None,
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

    #[cfg(unix)]
    let _ = fs::remove_file(&hardlink_att);

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn isolated_server_passes_claude_session_settings_and_refuses_bad_paths_without_spawning_cli()
{
    for class_b_off in [false, true] {
        let label = if class_b_off {
            "server-e2e-boff"
        } else {
            "server-e2e"
        };
        let root = unique_temp_dir(label);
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

        let srv = spawn_server_subprocess(&root, &fake_claude, class_b_off, None).await;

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

        let logged: Value = serde_json::from_str(&fs::read_to_string(&log_file).expect("read log"))
            .expect("parse log");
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
            logged["settings"]["sandbox"]["filesystem"]["disabled"],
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
}

#[test]
fn claude_config_dir_effective_env_precedence_matches_command_from_spec() {
    let root = unique_temp_dir("cfg-precedence");
    let inherited_cfg = root.join("inherited-cfg");
    let override_cfg = root.join("override-cfg");
    let fake_home = root.join("fake-home");
    fs::create_dir_all(&inherited_cfg).expect("inherited cfg");
    fs::create_dir_all(&override_cfg).expect("override cfg");
    fs::create_dir_all(&fake_home).expect("fake home");
    let canon_inherited = fs::canonicalize(&inherited_cfg).expect("canon inherited");
    let canon_override = fs::canonicalize(&override_cfg).expect("canon override");
    let inherited_str = inherited_cfg.to_string_lossy().to_string();
    let override_str = override_cfg.to_string_lossy().to_string();

    let empty_env = AccountRuntimeEnv::default();
    let resolved_inherited =
        resolve_effective_claude_config_dir_with(&empty_env, Some(&inherited_str), false)
            .expect("inherited resolves");
    assert_eq!(
        resolved_inherited.as_deref(),
        Some(canon_inherited.as_path())
    );
    let inherited_json = build_claude_session_isolation_settings_json_for_env(
        Some(fake_home.as_path()),
        resolved_inherited.as_deref(),
    )
    .expect("inherited json");
    let inherited_val: Value = serde_json::from_str(&inherited_json).expect("parse inherited json");
    assert_eq!(
        inherited_val["sandbox"]["filesystem"]["disabled"],
        json!(false)
    );
    let expected_inherited_cred = canon_inherited
        .join(".credentials.json")
        .display()
        .to_string();
    assert!(
        inherited_val["sandbox"]["filesystem"]["denyRead"]
            .as_array()
            .expect("denyRead")
            .iter()
            .any(|v| v.as_str() == Some(expected_inherited_cred.as_str()))
    );
    assert!(
        inherited_val["permissions"]["deny"]
            .as_array()
            .expect("perm deny")
            .iter()
            .any(|v| v.as_str() == Some(format!("Read(/{expected_inherited_cred})").as_str()))
    );

    let mut override_map = BTreeMap::new();
    override_map.insert("CLAUDE_CONFIG_DIR".to_string(), override_str);
    let override_and_remove = AccountRuntimeEnv {
        env: override_map,
        env_remove: vec!["CLAUDE_CONFIG_DIR".to_string()],
    };
    let resolved_override =
        resolve_effective_claude_config_dir_with(&override_and_remove, Some(&inherited_str), false)
            .expect("override resolves");
    assert_eq!(resolved_override.as_deref(), Some(canon_override.as_path()));
    let override_json = build_claude_session_isolation_settings_json_for_env(
        Some(fake_home.as_path()),
        resolved_override.as_deref(),
    )
    .expect("override json");
    let override_val: Value = serde_json::from_str(&override_json).expect("parse override json");
    let expected_override_cred = canon_override
        .join(".credentials.json")
        .display()
        .to_string();
    assert!(
        override_val["sandbox"]["filesystem"]["denyRead"]
            .as_array()
            .expect("denyRead")
            .iter()
            .any(|v| v.as_str() == Some(expected_override_cred.as_str()))
    );
    assert!(
        !override_val["sandbox"]["filesystem"]["denyRead"]
            .as_array()
            .expect("denyRead")
            .iter()
            .any(|v| v.as_str() == Some(expected_inherited_cred.as_str()))
    );

    let removed_only = AccountRuntimeEnv {
        env: BTreeMap::new(),
        env_remove: vec!["CLAUDE_CONFIG_DIR".to_string()],
    };
    assert_eq!(
        resolve_effective_claude_config_dir_with(&removed_only, Some(&inherited_str), false)
            .expect("removed resolves"),
        None
    );

    let mut empty_override_map = BTreeMap::new();
    empty_override_map.insert("CLAUDE_CONFIG_DIR".to_string(), "   ".to_string());
    let empty_override = AccountRuntimeEnv {
        env: empty_override_map,
        env_remove: Vec::new(),
    };
    assert_eq!(
        resolve_effective_claude_config_dir_with(&empty_override, Some(&inherited_str), false)
            .expect("empty override resolves"),
        None
    );

    assert_eq!(
        resolve_effective_claude_config_dir_with(&empty_env, Some(&inherited_str), true)
            .expect("isolated env clears inherited"),
        None
    );

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn isolated_server_enforces_filesystem_disabled_false_over_conflicting_user_settings_and_inherited_claude_config_dir()
 {
    let root = unique_temp_dir("inherited-cfg-e2e");
    let ws = root.join("workspace");
    let inherited_cfg = root.join("inherited-claude-cfg");
    let home_claude_dir = root.join("home/.claude");
    fs::create_dir_all(&ws).expect("ws");
    fs::create_dir_all(&inherited_cfg).expect("inherited cfg");
    fs::create_dir_all(&home_claude_dir).expect("home .claude");

    let conflicting_user_settings = json!({
        "sandbox": {
            "filesystem": {
                "disabled": true
            }
        }
    });
    fs::write(
        home_claude_dir.join("settings.json"),
        serde_json::to_string(&conflicting_user_settings).unwrap(),
    )
    .expect("write conflicting home settings");
    fs::write(
        inherited_cfg.join("settings.json"),
        serde_json::to_string(&conflicting_user_settings).unwrap(),
    )
    .expect("write conflicting cfg settings");

    let log_file = root.join("cli-argv.json");
    let fake_claude = root.join("bin/claude");
    let script = r#"#!/usr/bin/env python3
import json, os, sys

argv = sys.argv[1:]
settings_val = None
if "--settings" in argv:
    idx = argv.index("--settings")
    if idx + 1 < len(argv):
        settings_val = json.loads(argv[idx + 1])

with open(__LOG__, "w", encoding="utf-8") as f:
    json.dump({"argv": argv, "settings": settings_val, "claude_config_dir": os.environ.get("CLAUDE_CONFIG_DIR")}, f)

print(json.dumps({"type": "result", "subtype": "success", "result": "inherited cfg ok", "session_id": "cl-inh-1"}))
"#
    .replace(
        "__LOG__",
        &serde_json::to_string(&log_file.display().to_string()).unwrap(),
    );
    write_executable(&fake_claude, &script);

    let srv = spawn_server_subprocess(&root, &fake_claude, false, Some(&inherited_cfg)).await;
    let (st, created) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "role": "worker",
            "cwd": ws.to_str().unwrap(),
            "title": "Inherited CLAUDE_CONFIG_DIR session"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    let (st_msg, msg_resp) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "verify inherited config dir and disabled false" })),
    )
    .await;
    assert_eq!(st_msg, StatusCode::OK, "{msg_resp}");
    let snap = wait_for_session_turn(srv.port, &sid).await;
    assert_eq!(snap["turns"][0]["status"], json!("completed"), "{snap}");

    let logged: Value =
        serde_json::from_str(&fs::read_to_string(&log_file).expect("read log")).expect("parse log");
    assert_eq!(
        logged["settings"]["sandbox"]["filesystem"]["disabled"],
        json!(false)
    );
    let canon_inherited = fs::canonicalize(&inherited_cfg).expect("canon inherited cfg");
    let expected_cred = canon_inherited
        .join(".credentials.json")
        .display()
        .to_string();
    assert!(
        logged["settings"]["sandbox"]["filesystem"]["denyRead"]
            .as_array()
            .expect("denyRead")
            .iter()
            .any(|v| v.as_str() == Some(expected_cred.as_str())),
        "inherited CLAUDE_CONFIG_DIR .credentials.json must be in denyRead: {}",
        logged["settings"]
    );
    assert!(
        logged["settings"]["permissions"]["deny"]
            .as_array()
            .expect("permissions.deny")
            .iter()
            .any(|v| v.as_str() == Some(format!("Read(/{expected_cred})").as_str())),
        "inherited CLAUDE_CONFIG_DIR .credentials.json Read rule must be in permissions.deny: {}",
        logged["settings"]
    );
    assert!(
        logged["settings"]["permissions"]["deny"]
            .as_array()
            .expect("permissions.deny")
            .iter()
            .any(|v| v.as_str() == Some(format!("Edit(/{expected_cred})").as_str())),
        "inherited CLAUDE_CONFIG_DIR .credentials.json Edit rule must be in permissions.deny: {}",
        logged["settings"]
    );

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

async fn wait_for_session_turn_count(port: u16, sid: &str, expected_turns: usize) -> Value {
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
        let turns = snap["turns"].as_array();
        if let Some(turns) = turns
            && turns.len() == expected_turns
            && turns
                .iter()
                .all(|turn| matches!(turn["status"].as_str(), Some("completed" | "failed")))
        {
            return snap;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "session {sid} did not finish {expected_turns} turns: {snap}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn latest_turn_not_in<'a>(snap: &'a Value, seen_ids: &[String]) -> &'a Value {
    let turns = snap["turns"].as_array().expect("turns array");
    let matching: Vec<&Value> = turns
        .iter()
        .filter(|turn| {
            turn["id"]
                .as_str()
                .is_some_and(|id| !seen_ids.iter().any(|seen| seen == id))
        })
        .collect();
    assert_eq!(matching.len(), 1, "expected 1 new turn in {snap}");
    matching[0]
}

fn turn_ids(snap: &Value) -> Vec<String> {
    snap["turns"]
        .as_array()
        .expect("turns array")
        .iter()
        .filter_map(|turn| turn["id"].as_str().map(str::to_string))
        .collect()
}

fn assert_resume_args_invariant(argv: &[String], expected_resume_id: &str) {
    let resume_positions: Vec<usize> = argv
        .iter()
        .enumerate()
        .filter_map(|(idx, arg)| (arg == "--resume").then_some(idx))
        .collect();
    assert_eq!(
        resume_positions.len(),
        1,
        "expected exactly one --resume flag in {argv:?}"
    );
    assert_eq!(
        argv.get(resume_positions[0] + 1).map(String::as_str),
        Some(expected_resume_id),
        "expected --resume {expected_resume_id} in {argv:?}"
    );
    for forbidden in [
        "--fork-session",
        "--allow-account-switch",
        "--continue",
        "--resume=",
        "-r",
        "-c",
    ] {
        assert!(
            !argv.iter().any(|arg| {
                if forbidden.ends_with('=') {
                    arg.starts_with(forbidden)
                } else {
                    arg == forbidden || arg.starts_with(&format!("{forbidden}="))
                }
            }),
            "forbidden flag {forbidden} appeared in {argv:?}"
        );
    }
}

#[tokio::test]
async fn missing_resume_class_b_guides_only_exact_match_and_preserves_resume_state() {
    const RESUME_ID: &str = "11111111-2222-4333-8444-555555555555";
    const OTHER_ID: &str = "99999999-2222-4333-8444-555555555555";
    const EXPECTED_GUIDANCE: &str = "현재 실행 환경에서 이어 갈 Claude 대화 기록을 찾지 못했습니다.\n원래 계정에서 이 대화를 다시 열거나, 현재 계정으로 새 대화를 직접 시작해주세요.\n기존 대화와 재개 ID는 바꾸지 않았고 자동 재시도는 하지 않았습니다.";

    struct FakeClaudeState<'a> {
        mode_file: &'a Path,
        log_file: &'a Path,
        spawns_file: &'a Path,
    }

    fn write_fake_claude(root: &Path, state: &FakeClaudeState<'_>) -> PathBuf {
        let fake_claude = root.join("bin/claude");
        let script = r#"#!/usr/bin/env python3
import json, sys

with open(__SPAWNS__, "a", encoding="utf-8") as f:
    f.write("spawn\n")

mode = open(__MODE__, "r", encoding="utf-8").read().strip()
argv = sys.argv[1:]
with open(__LOG__, "w", encoding="utf-8") as f:
    json.dump({"argv": argv}, f)

if mode == "ok_seed":
    print(json.dumps({"type": "result", "subtype": "success", "result": "seed ok", "session_id": __RESUME_ID__}))
elif mode == "ok_resume":
    print(json.dumps({"type": "result", "subtype": "success", "result": "resume ok", "session_id": __RESUME_ID__}))
elif mode == "missing_exact":
    sys.stderr.write(f"No conversation found with session ID: {__RESUME_ID__}\n")
    sys.exit(1)
elif mode == "missing_exact_cli_error":
    print(json.dumps({
        "type": "result",
        "is_error": True,
        "startup_failure_reason": "resume_target_not_found",
        "result": f"No conversation found with session ID: {__RESUME_ID__}"
    }))
    sys.stderr.write(f"No conversation found with session ID: {__RESUME_ID__}\n")
    sys.exit(1)
elif mode == "missing_other_id":
    sys.stderr.write(f"No conversation found with session ID: {__OTHER_ID__}\n")
    sys.exit(1)
elif mode == "stdout_other_error":
    print(json.dumps({"type": "result", "is_error": True, "result": "API Error: 500 upstream unavailable"}))
    sys.stderr.write(f"No conversation found with session ID: {__RESUME_ID__}\n")
    sys.exit(1)
elif mode == "other_stderr":
    sys.stderr.write("Unexpected flag --unknown-option passed to provider CLI\n")
    sys.exit(1)
else:
    sys.stderr.write(f"unexpected mode: {mode}\n")
    sys.exit(2)
"#
        .replace(
            "__SPAWNS__",
            &serde_json::to_string(&state.spawns_file.display().to_string()).unwrap(),
        )
        .replace(
            "__MODE__",
            &serde_json::to_string(&state.mode_file.display().to_string()).unwrap(),
        )
        .replace(
            "__LOG__",
            &serde_json::to_string(&state.log_file.display().to_string()).unwrap(),
        )
        .replace("__RESUME_ID__", &serde_json::to_string(RESUME_ID).unwrap())
        .replace("__OTHER_ID__", &serde_json::to_string(OTHER_ID).unwrap());
        write_executable(&fake_claude, &script);
        fake_claude
    }

    async fn send_turn_and_read(
        port: u16,
        sid: &str,
        state: &FakeClaudeState<'_>,
        mode: &str,
        prompt: &str,
        expected_turns: usize,
    ) -> (Value, Vec<String>, usize) {
        let before_spawns = fs::read_to_string(state.spawns_file)
            .unwrap_or_default()
            .lines()
            .count();
        fs::write(state.mode_file, mode).expect("write mode");
        let (st_msg, msg_resp) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": prompt })),
        )
        .await;
        assert_eq!(st_msg, StatusCode::OK, "{msg_resp}");
        let snap = wait_for_session_turn_count(port, sid, expected_turns).await;
        let after_spawns = fs::read_to_string(state.spawns_file)
            .unwrap_or_default()
            .lines()
            .count();
        let logged: Value =
            serde_json::from_str(&fs::read_to_string(state.log_file).expect("read log"))
                .expect("parse log");
        let argv = logged["argv"]
            .as_array()
            .expect("argv array")
            .iter()
            .map(|v| v.as_str().expect("argv str").to_string())
            .collect();
        (snap, argv, after_spawns - before_spawns)
    }

    let root = unique_temp_dir("missing-resume-on");
    let ws = root.join("workspace");
    fs::create_dir_all(&ws).expect("ws");
    let mode_file = root.join("mode.txt");
    let log_file = root.join("argv.json");
    let spawns_file = root.join("spawns.txt");
    fs::write(&spawns_file, "").expect("init spawns");
    let state = FakeClaudeState {
        mode_file: &mode_file,
        log_file: &log_file,
        spawns_file: &spawns_file,
    };
    let fake_claude = write_fake_claude(&root, &state);
    let srv = spawn_server_subprocess(&root, &fake_claude, false, None).await;

    let (st, created) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "role": "worker",
            "cwd": ws.to_str().unwrap(),
            "title": "Missing resume guidance test"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let (snap1, _argv1, delta1) =
        send_turn_and_read(srv.port, &sid, &state, "ok_seed", "seed turn", 1).await;
    assert_eq!(delta1, 1);
    assert_eq!(snap1["session"]["resumeToken"], json!(RESUME_ID), "{snap1}");
    let seen1 = turn_ids(&snap1);

    let (snap2, argv2, delta2) = send_turn_and_read(
        srv.port,
        &sid,
        &state,
        "missing_exact",
        "turn 2 exact missing",
        2,
    )
    .await;
    assert_eq!(delta2, 1, "must not auto-retry missing resume");
    assert_resume_args_invariant(&argv2, RESUME_ID);
    assert_eq!(snap2["session"]["resumeToken"], json!(RESUME_ID), "{snap2}");
    let t2 = latest_turn_not_in(&snap2, &seen1);
    assert_eq!(t2["status"], json!("failed"), "{t2}");
    assert_eq!(t2["error"]["code"], json!("cli_exit_nonzero"), "{t2}");
    assert_eq!(t2["error"]["message"], json!(EXPECTED_GUIDANCE), "{t2}");
    let seen2 = turn_ids(&snap2);

    let (snap3, argv3, delta3) = send_turn_and_read(
        srv.port,
        &sid,
        &state,
        "missing_other_id",
        "turn 3 wrong id",
        3,
    )
    .await;
    assert_eq!(delta3, 1);
    assert_resume_args_invariant(&argv3, RESUME_ID);
    assert_eq!(snap3["session"]["resumeToken"], json!(RESUME_ID), "{snap3}");
    let t3 = latest_turn_not_in(&snap3, &seen2);
    assert_eq!(t3["status"], json!("failed"), "{t3}");
    assert_eq!(t3["error"]["code"], json!("cli_exit_nonzero"), "{t3}");
    assert_eq!(
        t3["error"]["message"],
        json!(format!("No conversation found with session ID: {OTHER_ID}")),
        "{t3}"
    );
    let seen3 = turn_ids(&snap3);

    let (snap4, argv4, delta4) = send_turn_and_read(
        srv.port,
        &sid,
        &state,
        "stdout_other_error",
        "turn 4 stdout error",
        4,
    )
    .await;
    assert_eq!(delta4, 1);
    assert_resume_args_invariant(&argv4, RESUME_ID);
    assert_eq!(snap4["session"]["resumeToken"], json!(RESUME_ID), "{snap4}");
    let t4 = latest_turn_not_in(&snap4, &seen3);
    assert_eq!(t4["status"], json!("failed"), "{t4}");
    assert_eq!(t4["error"]["code"], json!("cli_error"), "{t4}");
    assert!(
        t4["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("API Error: 500 upstream unavailable")
                && !m.contains("이어 갈 Claude 대화 기록을 찾지 못했습니다")),
        "{t4}"
    );
    let seen4 = turn_ids(&snap4);

    let (snap5, argv5, delta5) = send_turn_and_read(
        srv.port,
        &sid,
        &state,
        "other_stderr",
        "turn 5 other stderr",
        5,
    )
    .await;
    assert_eq!(delta5, 1);
    assert_resume_args_invariant(&argv5, RESUME_ID);
    assert_eq!(snap5["session"]["resumeToken"], json!(RESUME_ID), "{snap5}");
    let t5 = latest_turn_not_in(&snap5, &seen4);
    assert_eq!(t5["status"], json!("failed"), "{t5}");
    assert_eq!(t5["error"]["code"], json!("cli_exit_nonzero"), "{t5}");
    assert_eq!(
        t5["error"]["message"],
        json!("Unexpected flag --unknown-option passed to provider CLI"),
        "{t5}"
    );
    let seen5 = turn_ids(&snap5);

    let (snap6, argv6, delta6) = send_turn_and_read(
        srv.port,
        &sid,
        &state,
        "missing_exact_cli_error",
        "turn 6 exact missing cli_error",
        6,
    )
    .await;
    assert_eq!(delta6, 1, "must not auto-retry missing resume cli_error");
    assert_resume_args_invariant(&argv6, RESUME_ID);
    assert_eq!(snap6["session"]["resumeToken"], json!(RESUME_ID), "{snap6}");
    let t6 = latest_turn_not_in(&snap6, &seen5);
    assert_eq!(t6["status"], json!("failed"), "{t6}");
    assert_eq!(t6["error"]["code"], json!("cli_error"), "{t6}");
    assert_eq!(t6["error"]["message"], json!(EXPECTED_GUIDANCE), "{t6}");
    let seen6 = turn_ids(&snap6);

    let (snap7, argv7, delta7) =
        send_turn_and_read(srv.port, &sid, &state, "ok_resume", "turn 7 resume ok", 7).await;
    assert_eq!(delta7, 1);
    assert_resume_args_invariant(&argv7, RESUME_ID);
    assert_eq!(snap7["session"]["resumeToken"], json!(RESUME_ID), "{snap7}");
    let t7 = latest_turn_not_in(&snap7, &seen6);
    assert_eq!(t7["status"], json!("completed"), "{t7}");

    drop(srv);
    let _ = fs::remove_dir_all(&root);

    let root_off = unique_temp_dir("missing-resume-off");
    let ws_off = root_off.join("workspace");
    fs::create_dir_all(&ws_off).expect("ws off");
    let mode_off = root_off.join("mode.txt");
    let log_off = root_off.join("argv.json");
    let spawns_off = root_off.join("spawns.txt");
    fs::write(&spawns_off, "").expect("init spawns off");
    let state_off = FakeClaudeState {
        mode_file: &mode_off,
        log_file: &log_off,
        spawns_file: &spawns_off,
    };
    let fake_claude_off = write_fake_claude(&root_off, &state_off);
    let srv_off = spawn_server_subprocess(&root_off, &fake_claude_off, true, None).await;

    let (st_off, created_off) = http_req(
        srv_off.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "role": "worker",
            "cwd": ws_off.to_str().unwrap(),
            "title": "Missing resume class B off test"
        })),
    )
    .await;
    assert_eq!(st_off, StatusCode::CREATED, "{created_off}");
    let sid_off = created_off["sessionId"]
        .as_str()
        .expect("sid off")
        .to_string();

    let (snap_off1, _, delta_off1) = send_turn_and_read(
        srv_off.port,
        &sid_off,
        &state_off,
        "ok_seed",
        "seed turn off",
        1,
    )
    .await;
    assert_eq!(delta_off1, 1);
    assert_eq!(
        snap_off1["session"]["resumeToken"],
        json!(RESUME_ID),
        "{snap_off1}"
    );
    let seen_off1 = turn_ids(&snap_off1);

    let (snap_off2, argv_off2, delta_off2) = send_turn_and_read(
        srv_off.port,
        &sid_off,
        &state_off,
        "missing_exact",
        "turn 2 exact missing off",
        2,
    )
    .await;
    assert_eq!(delta_off2, 1);
    assert_resume_args_invariant(&argv_off2, RESUME_ID);
    assert_eq!(
        snap_off2["session"]["resumeToken"],
        json!(RESUME_ID),
        "{snap_off2}"
    );
    let t_off2 = latest_turn_not_in(&snap_off2, &seen_off1);
    assert_eq!(t_off2["status"], json!("failed"), "{t_off2}");
    assert_eq!(
        t_off2["error"]["code"],
        json!("cli_exit_nonzero"),
        "{t_off2}"
    );
    assert_eq!(
        t_off2["error"]["message"],
        json!(format!(
            "No conversation found with session ID: {RESUME_ID}"
        )),
        "{t_off2}"
    );

    drop(srv_off);
    let _ = fs::remove_dir_all(&root_off);
}
