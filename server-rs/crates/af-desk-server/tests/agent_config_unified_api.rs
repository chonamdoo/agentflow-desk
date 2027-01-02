#![forbid(unsafe_code)]

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::agent_instructions::{
    DEFAULT_AGENTFLOW_INSTRUCTIONS_MD, DEFAULT_RESPONSE_STYLE_PROMPT_MD,
    wrap_cli_sync_managed_section,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server;
use bytes::Bytes;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

#[path = "support/shared_mcp_servers.rs"]
mod shared_mcp_servers;

const TEST_TOKEN: &str = "agent-config-unified-test-token-0123456789abcdef0123456789";
const ISOLATED_ENV_KEY: &str = "AF_AGENT_CONFIG_TEST_ISOLATED";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn run_with_isolated_home(test_name: &str) -> bool {
    if std::env::var(ISOLATED_ENV_KEY).ok().as_deref() == Some("1") {
        return false;
    }
    let home = unique_temp_dir("isolated-home");
    let exe = std::env::current_exe().expect("current_exe");
    let out = Command::new(exe)
        .args(["--exact", test_name, "--nocapture"])
        .env("HOME", &home)
        .env(ISOLATED_ENV_KEY, "1")
        .output()
        .expect("spawn isolated test");
    let _ = fs::remove_dir_all(&home);
    assert!(
        out.status.success(),
        "isolated test `{test_name}` failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    true
}

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-agentcfg-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn test_config(data_dir: PathBuf, lock_dir: PathBuf) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-unified-test".to_string(),
        host_mode: HostMode::Normal,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-agentcfg-test".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    }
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
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("encode json"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(HOST, format!("127.0.0.1:{port}"))
        .header(AUTHORIZATION, format!("Bearer {TEST_TOKEN}"));
    if !bytes.is_empty() {
        builder = builder.header(CONTENT_TYPE, "application/json");
    }
    let req = builder
        .body(Full::new(Bytes::from(bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

#[tokio::test]
async fn unified_instructions_crud_files_diff_and_sync_cli() {
    if run_with_isolated_home("unified_instructions_crud_files_diff_and_sync_cli") {
        return;
    }
    let root = unique_temp_dir("crud-sync");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = PathBuf::from(std::env::var("HOME").expect("HOME"));
    let proj_dir = root.join("project");
    let outside_dir = root.join("outside");

    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(home_dir.join(".claude")).expect("mkdir .claude");
    fs::create_dir_all(home_dir.join(".codex")).expect("mkdir .codex");
    fs::create_dir_all(&proj_dir).expect("mkdir proj");
    fs::create_dir_all(&outside_dir).expect("mkdir outside");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, created_proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "UnifiedProj", "path": proj_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create project: {created_proj}");
    let pid = created_proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, global_list) = http_req(port, Method::GET, "/api/agent-config/files", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(global_list["autoMemoryDir"], Value::Null);
    let global_files = global_list["files"].as_array().expect("files");
    assert_eq!(global_files[0]["root"], "agentflow");
    assert_eq!(global_files[0]["path"], "INSTRUCTIONS.md");
    assert_eq!(global_files[0]["role"], "primary");
    assert_eq!(global_files[0]["scope"], "user");
    assert_eq!(global_files[0]["exists"], false);
    assert_eq!(global_files[0]["isDefault"], false);
    assert!(
        global_files
            .iter()
            .skip(1)
            .all(|f| f["role"] == "legacy" || f["role"] == "settings")
    );

    let (st, missing_global) = http_req(
        port,
        Method::GET,
        "/api/agent-config/file?root=agentflow&path=INSTRUCTIONS.md",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(missing_global["exists"], false);
    assert_eq!(missing_global["isDefault"], false);
    assert_eq!(missing_global["content"], "");
    assert_eq!(DEFAULT_AGENTFLOW_INSTRUCTIONS_MD, "");
    let default_sha = missing_global["sha256"]
        .as_str()
        .expect("empty sha256")
        .to_string();
    assert!(DEFAULT_RESPONSE_STYLE_PROMPT_MD.contains("## 기본 응답 말투 (쉬운 설명 · 간결체)"));
    assert!(DEFAULT_RESPONSE_STYLE_PROMPT_MD.contains("ASD-STE100"));
    assert!(DEFAULT_RESPONSE_STYLE_PROMPT_MD.contains("ELI5"));
    assert!(!DEFAULT_RESPONSE_STYLE_PROMPT_MD.contains("10 Core Checks"));
    assert!(!DEFAULT_RESPONSE_STYLE_PROMPT_MD.contains("8 Design Principles"));
    assert!(!DEFAULT_RESPONSE_STYLE_PROMPT_MD.contains("Single Responsibility Principle (SRP)"));

    let (st, default_diff_same) = http_req(
        port,
        Method::POST,
        "/api/agent-config/diff",
        Some(json!({
            "root": "agentflow",
            "path": "INSTRUCTIONS.md",
            "content": ""
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(default_diff_same["changed"], false);
    assert_eq!(default_diff_same["isDefault"], false);
    assert_eq!(default_diff_same["diff"], "");

    let (st, default_diff_edit) = http_req(
        port,
        Method::POST,
        "/api/agent-config/diff",
        Some(json!({
            "root": "agentflow",
            "path": "INSTRUCTIONS.md",
            "content": "Extra team rule\n"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(default_diff_edit["changed"], true);
    assert_eq!(default_diff_edit["isDefault"], false);
    assert!(
        default_diff_edit["diff"]
            .as_str()
            .expect("diff")
            .contains("+Extra team rule")
    );

    let (st, default_sync) = http_req(
        port,
        Method::POST,
        "/api/agent-config/sync-cli",
        Some(json!({ "targets": ["claude"] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "default sync-cli: {default_sync}");
    assert_eq!(default_sync["ok"], true);
    let default_synced_claude =
        fs::read_to_string(home_dir.join(".claude/CLAUDE.md")).expect("read default synced");
    assert_eq!(
        default_synced_claude,
        wrap_cli_sync_managed_section(DEFAULT_RESPONSE_STYLE_PROMPT_MD)
    );
    assert!(default_synced_claude.contains("기본 응답 말투 (쉬운 설명 · 간결체)"));
    assert!(default_synced_claude.contains("ASD-STE100"));
    assert!(default_synced_claude.contains("ELI5"));
    assert!(!default_synced_claude.contains("10 Core Checks"));
    assert!(!default_synced_claude.contains("Single Responsibility Principle (SRP)"));

    let (st, default_sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": pid,
            "role": "agent",
            "title": "Default Instructions Session",
            "provider": "claude"
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "create default session: {default_sess}"
    );
    let default_sid = default_sess["sessionId"]
        .as_str()
        .expect("default sessionId")
        .to_string();
    let (st, default_loaded) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{default_sid}/agent-config/loaded"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let default_loaded_files = default_loaded["files"].as_array().expect("loaded files");
    assert!(default_loaded_files.iter().any(|f| {
        f["root"] == "agentflow"
            && f["role"] == "response_style"
            && f["name"] == "응답 말투 (쉬운 설명 · 간결체)"
            && f["isDefault"] == true
    }));
    assert!(
        !default_loaded_files
            .iter()
            .any(|f| f["root"] == "agentflow" && f["role"] == "primary" && f["scope"] == "user")
    );

    let (st, put_global) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/file",
        Some(json!({
            "root": "agentflow",
            "path": "INSTRUCTIONS.md",
            "content": "Always run tests before finishing.\n",
            "expectedSha256": default_sha
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "put global: {put_global}");
    assert_eq!(put_global["ok"], true);
    let global_sha = put_global["sha256"].as_str().expect("sha256").to_string();
    assert_eq!(
        fs::read_to_string(data_dir.join("INSTRUCTIONS.md")).expect("read global file"),
        "Always run tests before finishing.\n"
    );

    let (st, read_global) = http_req(
        port,
        Method::GET,
        "/api/agent-config/file?root=agentflow&path=INSTRUCTIONS.md",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(read_global["exists"], true);
    assert_eq!(read_global["isDefault"], false);
    assert_eq!(
        read_global["content"],
        "Always run tests before finishing.\n"
    );
    assert_eq!(read_global["sha256"], global_sha);

    let (st, conflict_put) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/file",
        Some(json!({
            "root": "agentflow",
            "path": "INSTRUCTIONS.md",
            "content": "Stale overwrite",
            "expectedSha256": "0000000000000000000000000000000000000000000000000000000000000000"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(conflict_put["error"]["code"], "file_changed");

    let (st, exists_post) = http_req(
        port,
        Method::POST,
        "/api/agent-config/file",
        Some(json!({
            "root": "agentflow",
            "path": "INSTRUCTIONS.md",
            "content": "Duplicate create"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(exists_post["error"]["code"], "file_exists");

    let (st, put_proj) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/file",
        Some(json!({
            "root": "agentflow",
            "path": "INSTRUCTIONS.md",
            "projectId": pid,
            "content": "Keep API handlers stateless.\n"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "put project: {put_proj}");
    assert_eq!(
        fs::read_to_string(proj_dir.join(".agent-flow/INSTRUCTIONS.md"))
            .expect("read project file"),
        "Keep API handlers stateless.\n"
    );

    let (st, read_proj) = http_req(
        port,
        Method::GET,
        &format!("/api/agent-config/file?root=agentflow&projectId={pid}&path=INSTRUCTIONS.md"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(read_proj["exists"], true);
    assert_eq!(read_proj["content"], "Keep API handlers stateless.\n");

    let (st, proj_list) = http_req(
        port,
        Method::GET,
        &format!("/api/agent-config/files?projectId={pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let auto_mem = proj_list["autoMemoryDir"]
        .as_str()
        .expect("autoMemoryDir should be populated for projectId");
    assert!(auto_mem.ends_with("/memory"));
    let proj_files = proj_list["files"].as_array().expect("proj files");
    assert_eq!(proj_files[0]["root"], "agentflow");
    assert_eq!(proj_files[0]["role"], "primary");
    assert_eq!(proj_files[0]["scope"], "project");
    assert_eq!(proj_files[0]["exists"], true);
    assert_eq!(proj_files[0]["projectId"], pid);
    assert!(
        proj_files
            .iter()
            .any(|f| f["root"] == "project" && f["path"] == "CLAUDE.md" && f["role"] == "legacy")
    );
    assert!(
        proj_files
            .iter()
            .any(|f| f["root"] == "project" && f["path"] == "AGENTS.md" && f["role"] == "legacy")
    );

    let (st, diff_changed) = http_req(
        port,
        Method::POST,
        "/api/agent-config/diff",
        Some(json!({
            "root": "agentflow",
            "path": "INSTRUCTIONS.md",
            "projectId": pid,
            "content": "Keep API handlers stateless.\nVerify clippy before merge.\n"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "diff changed: {diff_changed}");
    assert_eq!(diff_changed["ok"], true);
    assert_eq!(diff_changed["changed"], true);
    let diff_text = diff_changed["diff"].as_str().expect("diff string");
    assert!(diff_text.contains("--- a/INSTRUCTIONS.md"));
    assert!(diff_text.contains("+Verify clippy before merge."));
    assert_eq!(diff_changed["additions"], 1);
    assert_eq!(diff_changed["deletions"], 0);

    let (st, diff_same) = http_req(
        port,
        Method::POST,
        "/api/agent-config/diff",
        Some(json!({
            "root": "agentflow",
            "path": "INSTRUCTIONS.md",
            "projectId": pid,
            "content": "Keep API handlers stateless.\n"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(diff_same["changed"], false);
    assert_eq!(diff_same["diff"], "");

    let outside_target = outside_dir.join("untouched.md");
    fs::write(&outside_target, "DO_NOT_OVERWRITE").expect("write outside");
    #[cfg(unix)]
    symlink(&outside_target, home_dir.join(".codex/AGENTS.md")).expect("symlink codex AGENTS.md");

    let (st, sync_resp) = http_req(
        port,
        Method::POST,
        "/api/agent-config/sync-cli",
        Some(json!({ "projectId": pid })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "sync-cli: {sync_resp}");
    assert_eq!(sync_resp["ok"], false);
    let outcomes = sync_resp["outcomes"].as_array().expect("outcomes");
    assert_eq!(outcomes.len(), 4);
    let claude_out = outcomes
        .iter()
        .find(|o| o["root"] == "claude")
        .expect("claude outcome");
    assert_eq!(claude_out["status"], "synced");
    let backup_path = claude_out["backupPath"]
        .as_str()
        .expect("backupPath should be created when overwriting existing CLI file");
    assert!(
        Path::new(backup_path).exists(),
        "backup file must exist at {backup_path}"
    );
    let backup_contents = fs::read_to_string(backup_path).expect("read backup file");
    assert_eq!(
        backup_contents,
        wrap_cli_sync_managed_section(DEFAULT_RESPONSE_STYLE_PROMPT_MD)
    );

    let synced_claude =
        fs::read_to_string(home_dir.join(".claude/CLAUDE.md")).expect("read synced claude");
    assert_eq!(
        synced_claude,
        wrap_cli_sync_managed_section(&format!(
            "{DEFAULT_RESPONSE_STYLE_PROMPT_MD}\n\nAlways run tests before finishing.\n"
        ))
    );
    assert!(!synced_claude.contains("[Global Instructions]"));
    assert!(!synced_claude.contains("[Project Instructions]"));
    assert!(!synced_claude.contains("Keep API handlers stateless."));

    let (st, sync_unchanged) = http_req(
        port,
        Method::POST,
        "/api/agent-config/sync-cli",
        Some(json!({ "projectId": pid, "targets": ["claude"] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "sync-cli unchanged: {sync_unchanged}");
    assert_eq!(sync_unchanged["ok"], true);
    let unchanged_out = &sync_unchanged["outcomes"][0];
    assert_eq!(unchanged_out["status"], "unchanged");
    assert!(unchanged_out.get("backupPath").is_none() || unchanged_out["backupPath"].is_null());

    let codex_out = outcomes
        .iter()
        .find(|o| o["root"] == "codex")
        .expect("codex outcome");
    assert_eq!(codex_out["status"], "error");
    assert_eq!(
        fs::read_to_string(&outside_target).expect("outside untouched"),
        "DO_NOT_OVERWRITE"
    );

    for root in ["agy", "grok"] {
        let outcome = outcomes.iter().find(|o| o["root"] == root).unwrap();
        assert_eq!(outcome["status"], "skipped", "{outcome}");
    }

    let (st, del_proj) = http_req(
        port,
        Method::DELETE,
        &format!("/api/agent-config/file?root=agentflow&projectId={pid}&path=INSTRUCTIONS.md"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(del_proj["ok"], true);
    assert_eq!(del_proj["deleted"], true);
    assert!(!proj_dir.join(".agent-flow/INSTRUCTIONS.md").exists());
    assert!(data_dir.join("INSTRUCTIONS.md").exists());

    let (st, del_global) = http_req(
        port,
        Method::DELETE,
        "/api/agent-config/file?root=agentflow&path=INSTRUCTIONS.md",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(del_global["deleted"], true);
    assert!(!data_dir.join("INSTRUCTIONS.md").exists());

    let (st, settings_get) = http_req(port, Method::GET, "/api/settings", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        settings_get["responseStyle"],
        json!({ "preset": "default", "customText": "" })
    );

    let (st, bad_preset) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "responseStyle": { "preset": "invalid_preset" } })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "bad preset: {bad_preset}");

    let (st, set_none) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "responseStyle": { "preset": "none" } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "set none: {set_none}");
    assert_eq!(set_none["responseStyle"]["preset"], "none");

    let (st, clean_sync) = http_req(
        port,
        Method::POST,
        "/api/agent-config/sync-cli",
        Some(json!({ "targets": ["claude"] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "clean sync: {clean_sync}");
    assert_eq!(clean_sync["ok"], true);
    assert_eq!(clean_sync["outcomes"][0]["status"], "cleaned");
    assert!(!home_dir.join(".claude/CLAUDE.md").exists());

    let (st, empty_sync) = http_req(
        port,
        Method::POST,
        "/api/agent-config/sync-cli",
        Some(json!({ "targets": ["claude"] })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "empty sync: {empty_sync}");
    assert_eq!(empty_sync["error"]["code"], "instructions_not_found");

    fs::write(
        home_dir.join(".claude/CLAUDE.md"),
        format!(
            "User local note.\n\n{}",
            wrap_cli_sync_managed_section(DEFAULT_RESPONSE_STYLE_PROMPT_MD)
        ),
    )
    .expect("write mixed local + managed claude md");
    let (st, partial_clean) = http_req(
        port,
        Method::POST,
        "/api/agent-config/sync-cli",
        Some(json!({ "targets": ["claude"] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "partial clean: {partial_clean}");
    assert_eq!(partial_clean["outcomes"][0]["status"], "cleaned");
    assert_eq!(
        fs::read_to_string(home_dir.join(".claude/CLAUDE.md")).expect("read preserved local"),
        "User local note.\n"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn loaded_session_hooks_skills_and_mcp_stubs_return_real_results() {
    if run_with_isolated_home("loaded_session_hooks_skills_and_mcp_stubs_return_real_results") {
        return;
    }
    let root = unique_temp_dir("loaded-mcp");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = PathBuf::from(std::env::var("HOME").expect("HOME"));
    let proj_dir = root.join("project");

    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(home_dir.join(".claude")).expect("mkdir .claude");
    fs::create_dir_all(proj_dir.join(".agent-flow")).expect("mkdir .agent-flow");
    fs::create_dir_all(home_dir.join(".claude/skills/audit-skill")).expect("mkdir user skill");
    fs::create_dir_all(proj_dir.join(".claude/skills/lint-guard")).expect("mkdir proj skill");

    fs::write(
        data_dir.join("INSTRUCTIONS.md"),
        "Global instructions rule.\n",
    )
    .expect("write global instructions");
    fs::write(
        proj_dir.join(".agent-flow/INSTRUCTIONS.md"),
        "Project instructions rule.\n",
    )
    .expect("write project instructions");
    fs::write(
        home_dir.join(".claude/settings.json"),
        json!({
            "hooks": {
                "PreToolUse": [
                    {
                        "matcher": "Bash",
                        "hooks": [{ "type": "command", "command": "echo pre-tool" }]
                    }
                ]
            },
            "skillOverrides": {
                "audit-skill": "name-only"
            }
        })
        .to_string(),
    )
    .expect("write settings.json");
    fs::write(
        proj_dir.join(".claude/settings.local.json"),
        json!({
            "disableAllHooks": true,
            "skillOverrides": {
                "lint-guard": "off"
            }
        })
        .to_string(),
    )
    .expect("write settings.local.json");
    fs::write(
        proj_dir.join(".claude/skills/lint-guard/SKILL.md"),
        "---\nname: lint-guard\ndescription: Guard lint checks\n---\n# lint-guard\n",
    )
    .expect("write proj SKILL.md");
    fs::write(
        home_dir.join(".claude/skills/audit-skill/SKILL.md"),
        "---\nname: audit-skill\ndescription: Audit repo checks\n---\n# audit-skill\n",
    )
    .expect("write user SKILL.md");
    fs::write(
        proj_dir.join(".mcp.json"),
        json!({
            "mcpServers": {
                "local-tools": {
                    "type": "stdio",
                    "command": "node",
                    "args": ["server.js"]
                }
            }
        })
        .to_string(),
    )
    .expect("write .mcp.json");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, proj_resp) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "LoadedProj", "path": proj_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = proj_resp["project"]["id"]
        .as_str()
        .expect("pid")
        .to_string();

    let (st, sess_resp) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": pid,
            "role": "agent",
            "title": "Config Inspection",
            "provider": "claude"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create session: {sess_resp}");
    let sid = sess_resp["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();

    let (st, loaded) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid}/agent-config/loaded"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "loaded: {loaded}");
    assert_eq!(loaded["sessionId"], sid);
    assert_eq!(loaded["provider"], "claude");
    assert!(
        loaded["cwd"].as_str().is_some_and(|s| !s.is_empty()),
        "loaded.cwd missing: {loaded}"
    );
    assert!(loaded["memory"].as_array().expect("memory").len() >= 2);
    assert!(loaded["subagents"].as_array().is_some());
    assert_eq!(
        loaded["hooks"]["sources"]
            .as_array()
            .expect("hooks.sources")
            .len(),
        3
    );
    assert_eq!(
        loaded["hooks"]["hooks"]
            .as_array()
            .expect("hooks.hooks")
            .len(),
        1
    );
    assert_eq!(
        loaded["hooks"]["disabledBy"],
        proj_dir
            .join(".claude/settings.local.json")
            .display()
            .to_string()
    );
    assert_eq!(loaded["skills"].as_array().expect("skills").len(), 2);
    assert_eq!(
        loaded["mcpServers"].as_array().expect("mcpServers").len(),
        1
    );
    assert_eq!(loaded["mcpServers"][0]["name"], "local-tools");
    assert_eq!(loaded["mcpServers"][0]["spec"]["type"], "stdio");

    let (st, codex_sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": pid,
            "role": "agent",
            "title": "Codex Inspection",
            "provider": "codex"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let codex_sid = codex_sess["sessionId"].as_str().expect("codex sid");
    let (st, codex_loaded) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{codex_sid}/agent-config/loaded"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(codex_loaded["hooks"].is_object(), "{codex_loaded}");
    assert_eq!(codex_loaded["hooks"]["hooks"], json!([]));
    assert!(
        codex_loaded["hooks"]["sources"]
            .as_array()
            .expect("codex hook sources")
            .iter()
            .all(|s| s["provider"] == "codex"),
        "codex loaded hooks must contain only codex sources: {codex_loaded}"
    );

    let (st, hooks_global) = http_req(port, Method::GET, "/api/agent-config/hooks", None).await;
    assert_eq!(st, StatusCode::OK);
    let global_sources = hooks_global["sources"].as_array().expect("global sources");
    let claude_global_sources: Vec<&Value> = global_sources
        .iter()
        .filter(|s| s["provider"] == "claude")
        .collect();
    assert_eq!(claude_global_sources.len(), 1);
    assert!(global_sources.iter().any(|s| s["provider"] == "codex"));
    assert!(global_sources.iter().any(|s| s["provider"] == "agy"));
    assert!(global_sources.iter().any(|s| s["provider"] == "grok"));
    assert_eq!(
        hooks_global["hooks"]
            .as_array()
            .expect("global hooks")
            .len(),
        1
    );

    let (st, hooks_resp) = http_req(
        port,
        Method::GET,
        &format!("/api/agent-config/hooks?projectId={pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let sources = hooks_resp["sources"].as_array().expect("hooks sources");
    let claude_sources: Vec<&Value> = sources
        .iter()
        .filter(|s| s["provider"] == "claude")
        .collect();
    assert_eq!(claude_sources.len(), 3);
    assert!(
        claude_sources
            .iter()
            .any(|s| s["scope"] == "local" && s["disableAllHooks"] == true)
    );
    let hooks = hooks_resp["hooks"].as_array().expect("hooks entries");
    assert_eq!(hooks.len(), 1);
    assert_eq!(hooks[0]["event"], "PreToolUse");
    assert_eq!(hooks[0]["handler"]["type"], "command");
    assert_eq!(hooks[0]["handler"]["command"], "echo pre-tool");

    let (st, skills_resp) = http_req(
        port,
        Method::GET,
        &format!("/api/agent-config/skills?projectId={pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let skills = skills_resp["skills"].as_array().expect("skills array");
    assert_eq!(skills.len(), 2);
    let lint_skill = skills
        .iter()
        .find(|s| s["name"] == "lint-guard")
        .expect("lint-guard");
    assert_eq!(lint_skill["enabled"], false);
    assert_eq!(lint_skill["file"]["root"], "project");
    assert_eq!(
        lint_skill["file"]["path"],
        ".claude/skills/lint-guard/SKILL.md"
    );
    let audit_skill = skills
        .iter()
        .find(|s| s["name"] == "audit-skill")
        .expect("audit-skill");
    assert_eq!(audit_skill["enabled"], true);
    assert_eq!(audit_skill["visibility"], "name-only");

    let (st, created_skill) = http_req(
        port,
        Method::POST,
        "/api/agent-config/file",
        Some(json!({
            "root": "project",
            "projectId": pid,
            "path": ".claude/skills/release-notes/SKILL.md",
            "content": "---\nname: release-notes\ndescription: Summarize PRs\n---\n# release-notes\n"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "create project skill: {created_skill}");

    let (st, created_user_skill) = http_req(
        port,
        Method::POST,
        "/api/agent-config/file",
        Some(json!({
            "root": "home",
            "path": ".claude/skills/personal-check/SKILL.md",
            "content": "---\nname: personal-check\ndescription: User check\n---\n# personal-check\n"
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "create home skill: {created_user_skill}"
    );

    let (st, files_with_skills) = http_req(
        port,
        Method::GET,
        &format!("/api/agent-config/files?projectId={pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let file_rows = files_with_skills["files"].as_array().expect("files");
    assert!(file_rows.iter().any(|f| {
        f["kind"] == "skill"
            && f["root"] == "project"
            && f["path"] == ".claude/skills/release-notes/SKILL.md"
            && f["exists"] == true
    }));
    assert!(file_rows.iter().any(|f| {
        f["kind"] == "skill"
            && f["root"] == "home"
            && f["path"] == ".claude/skills/personal-check/SKILL.md"
            && f["exists"] == true
    }));

    let (st, read_skill) = http_req(
        port,
        Method::GET,
        &format!("/api/agent-config/file?root=project&projectId={pid}&path=.claude%2Fskills%2Frelease-notes%2FSKILL.md"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "read created skill: {read_skill}");
    assert_eq!(read_skill["exists"], true);
    assert!(
        read_skill["content"]
            .as_str()
            .is_some_and(|c| c.contains("release-notes"))
    );

    let initial_mcp = json!({
        "servers": {
            "filesystem": {
                "type": "stdio",
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"],
                "enabled": true
            }
        }
    });
    let (st, mcp_put) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/mcp",
        Some(initial_mcp),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "put mcp: {mcp_put}");

    let (st, mcp_diff_add) = http_req(
        port,
        Method::POST,
        "/api/agent-config/mcp/diff",
        Some(json!({
            "name": "docs-http",
            "spec": {
                "type": "http",
                "url": "https://mcp.example.com/mcp",
                "enabled": true
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "mcp diff: {mcp_diff_add}");
    assert_eq!(mcp_diff_add["changed"], true);
    let mcp_diff_text = mcp_diff_add["diff"].as_str().expect("mcp diff text");
    assert!(mcp_diff_text.contains("agent-config-mcp.json"));
    assert!(mcp_diff_text.contains("docs-http"));

    let (st, mcp_diff_same) = http_req(
        port,
        Method::POST,
        "/api/agent-config/mcp/diff",
        Some(json!({
            "servers": {
                "filesystem": {
                    "type": "stdio",
                    "command": "npx",
                    "args": ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"],
                    "enabled": true
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mcp_diff_same["changed"], false);
    assert_eq!(mcp_diff_same["diff"], "");

    let (st, mcp_test_saved) = http_req(
        port,
        Method::POST,
        "/api/agent-config/mcp/test",
        Some(json!({ "name": "filesystem" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mcp_test_saved["ok"], true);
    assert_eq!(mcp_test_saved["valid"], true);
    assert_eq!(mcp_test_saved["transport"], "stdio");

    let (st, mcp_test_http_ok) = http_req(
        port,
        Method::POST,
        "/api/agent-config/mcp/test",
        Some(json!({
            "name": "remote",
            "spec": {
                "type": "streamable-http",
                "url": "https://api.example.com/mcp",
                "headers": { "Authorization": "Bearer ${TOKEN}" }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mcp_test_http_ok["ok"], true);
    assert_eq!(mcp_test_http_ok["valid"], true);

    let (st, mcp_test_bad_stdio) = http_req(
        port,
        Method::POST,
        "/api/agent-config/mcp/test",
        Some(json!({
            "name": "broken-stdio",
            "spec": { "type": "stdio", "command": "   ", "args": [123] }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mcp_test_bad_stdio["ok"], false);
    assert_eq!(mcp_test_bad_stdio["valid"], false);
    assert!(
        mcp_test_bad_stdio["errors"]
            .as_array()
            .expect("errors")
            .len()
            >= 2
    );

    let (st, mcp_test_bad_url) = http_req(
        port,
        Method::POST,
        "/api/agent-config/mcp/test",
        Some(json!({
            "name": "broken-url",
            "spec": { "type": "http", "url": "ftp://invalid.example.com/mcp" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mcp_test_bad_url["ok"], false);
    assert_eq!(mcp_test_bad_url["valid"], false);

    let (st, mcp_test_missing) = http_req(
        port,
        Method::POST,
        "/api/agent-config/mcp/test",
        Some(json!({ "name": "does-not-exist" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(mcp_test_missing["error"]["code"], "server_not_found");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn agentflow_root_enforces_forbidden_paths_and_rejects_symlinks() {
    if run_with_isolated_home("agentflow_root_enforces_forbidden_paths_and_rejects_symlinks") {
        return;
    }
    let root = unique_temp_dir("sec-guards");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let proj_dir = root.join("project");
    let outside_dir = root.join("outside");

    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(proj_dir.join(".agent-flow/runtime")).expect("mkdir runtime");
    fs::create_dir_all(&outside_dir).expect("mkdir outside");

    fs::write(
        data_dir.join("remote-access.json"),
        r#"{"enabled":false,"devices":[]}"#,
    )
    .expect("write remote-access");
    fs::write(proj_dir.join(".credentials.json"), r#"{"token":"secret"}"#).expect("write cred");
    fs::write(proj_dir.join(".env"), "API_KEY=secret\n").expect("write .env");
    fs::write(
        proj_dir.join(".agent-flow/runtime/state.json"),
        r#"{"state":"secret"}"#,
    )
    .expect("write state");
    fs::write(outside_dir.join("secret.md"), "SECRET_OUTSIDE").expect("write outside");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, proj_resp) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "GuardProj", "path": proj_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = proj_resp["project"]["id"]
        .as_str()
        .expect("pid")
        .to_string();

    for forbidden in [".credentials.json", ".env", "remote-access.json"] {
        let (st_get, body_get) = http_req(
            port,
            Method::GET,
            &format!("/api/agent-config/file?root=agentflow&path={forbidden}"),
            None,
        )
        .await;
        assert_eq!(st_get, StatusCode::FORBIDDEN);
        assert_eq!(body_get["error"]["code"], "forbidden_file");

        let (st_proj, body_proj) = http_req(
            port,
            Method::GET,
            &format!("/api/agent-config/file?root=project&projectId={pid}&path={forbidden}"),
            None,
        )
        .await;
        if forbidden != "remote-access.json" {
            assert_eq!(st_proj, StatusCode::FORBIDDEN, "{body_proj}");
            assert_eq!(body_proj["error"]["code"], "forbidden_file");
        }
    }

    for invalid_rel in [
        "remote-access.json",
        "desk.db",
        "../secret.md",
        "sub/INSTRUCTIONS.md",
    ] {
        let enc: String = url::form_urlencoded::byte_serialize(invalid_rel.as_bytes()).collect();
        let (st, _) = http_req(
            port,
            Method::GET,
            &format!("/api/agent-config/file?root=agentflow&path={enc}"),
            None,
        )
        .await;
        assert!(matches!(
            st,
            StatusCode::BAD_REQUEST | StatusCode::FORBIDDEN
        ));
    }

    #[cfg(unix)]
    {
        symlink(
            outside_dir.join("secret.md"),
            data_dir.join("INSTRUCTIONS.md"),
        )
        .expect("symlink global INSTRUCTIONS.md");

        let (st_get, _) = http_req(
            port,
            Method::GET,
            "/api/agent-config/file?root=agentflow&path=INSTRUCTIONS.md",
            None,
        )
        .await;
        assert_eq!(st_get, StatusCode::BAD_REQUEST);

        let (st_put, _) = http_req(
            port,
            Method::PUT,
            "/api/agent-config/file",
            Some(json!({
                "root": "agentflow",
                "path": "INSTRUCTIONS.md",
                "content": "OVERWRITTEN"
            })),
        )
        .await;
        assert_eq!(st_put, StatusCode::BAD_REQUEST);
        assert_eq!(
            fs::read_to_string(outside_dir.join("secret.md")).expect("outside untouched"),
            "SECRET_OUTSIDE"
        );

        let (st_sync, body_sync) = http_req(
            port,
            Method::POST,
            "/api/agent-config/sync-cli",
            Some(json!({})),
        )
        .await;
        assert_eq!(st_sync, StatusCode::BAD_REQUEST);
        assert_eq!(body_sync["error"]["code"], "invalid_path");
    }

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn project_claude_and_codex_roots_reject_symlinks_on_get_put_delete_and_diff() {
    if run_with_isolated_home(
        "project_claude_and_codex_roots_reject_symlinks_on_get_put_delete_and_diff",
    ) {
        return;
    }
    let root = unique_temp_dir("root-symlinks");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = PathBuf::from(std::env::var("HOME").expect("HOME"));
    let proj_dir = root.join("project");
    let outside_dir = root.join("outside");

    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(home_dir.join(".claude")).expect("mkdir .claude");
    fs::create_dir_all(&proj_dir).expect("mkdir proj");
    fs::create_dir_all(&outside_dir).expect("mkdir outside");

    fs::write(proj_dir.join("AGENTS.md"), "KEEP_PROJECT_AGENTS\n").expect("write AGENTS.md");
    symlink(proj_dir.join("AGENTS.md"), proj_dir.join("CLAUDE.md"))
        .expect("symlink project CLAUDE.md -> AGENTS.md");

    fs::create_dir_all(proj_dir.join("real_sub")).expect("mkdir real_sub");
    fs::write(proj_dir.join("real_sub/note.md"), "KEEP_SUB_NOTE\n").expect("write note.md");
    symlink(proj_dir.join("real_sub"), proj_dir.join("link_sub"))
        .expect("symlink project link_sub -> real_sub");

    fs::write(home_dir.join(".claude/real.md"), "KEEP_CLAUDE_REAL\n").expect("write real.md");
    symlink(
        home_dir.join(".claude/real.md"),
        home_dir.join(".claude/CLAUDE.md"),
    )
    .expect("symlink ~/.claude/CLAUDE.md -> real.md");

    fs::create_dir_all(outside_dir.join("codex_real")).expect("mkdir codex_real");
    fs::write(outside_dir.join("codex_real/AGENTS.md"), "KEEP_CODEX\n")
        .expect("write codex AGENTS.md");
    symlink(outside_dir.join("codex_real"), home_dir.join(".codex"))
        .expect("symlink ~/.codex -> outside/codex_real");

    let sym_proj_real = outside_dir.join("proj_real");
    fs::create_dir_all(&sym_proj_real).expect("mkdir proj_real");
    fs::write(sym_proj_real.join("CLAUDE.md"), "KEEP_SYM_PROJ\n").expect("write sym proj CLAUDE");
    let sym_proj_link = root.join("sym_project");
    symlink(&sym_proj_real, &sym_proj_link).expect("symlink sym_project -> proj_real");

    let srv = spawn_server(test_config(data_dir, lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, proj_resp) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "SymlinkProj", "path": proj_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = proj_resp["project"]["id"]
        .as_str()
        .expect("pid")
        .to_string();

    let (st, sym_proj_resp) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "SymlinkBaseProj", "path": sym_proj_link.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let sym_pid = sym_proj_resp["project"]["id"]
        .as_str()
        .expect("sym_pid")
        .to_string();

    for (root_name, rel, query_pid) in [
        ("project", "CLAUDE.md", Some(pid.as_str())),
        ("project", "link_sub/note.md", Some(pid.as_str())),
        ("project", "CLAUDE.md", Some(sym_pid.as_str())),
        ("claude", "CLAUDE.md", None),
        ("codex", "AGENTS.md", None),
    ] {
        let qs = match query_pid {
            Some(p) => format!("root={root_name}&projectId={p}&path={rel}"),
            None => format!("root={root_name}&path={rel}"),
        };
        let (st_get, body_get) = http_req(
            port,
            Method::GET,
            &format!("/api/agent-config/file?{qs}"),
            None,
        )
        .await;
        assert_eq!(st_get, StatusCode::BAD_REQUEST, "GET {qs}: {body_get}");
        assert_eq!(body_get["error"]["code"], "invalid_path");

        let (st_put, body_put) = http_req(
            port,
            Method::PUT,
            "/api/agent-config/file",
            Some(json!({
                "root": root_name,
                "projectId": query_pid,
                "path": rel,
                "content": "HIJACKED\n"
            })),
        )
        .await;
        assert_eq!(st_put, StatusCode::BAD_REQUEST, "PUT {qs}: {body_put}");
        assert_eq!(body_put["error"]["code"], "invalid_path");

        let (st_diff, body_diff) = http_req(
            port,
            Method::POST,
            "/api/agent-config/diff",
            Some(json!({
                "root": root_name,
                "projectId": query_pid,
                "path": rel,
                "content": "HIJACKED\n"
            })),
        )
        .await;
        assert_eq!(st_diff, StatusCode::BAD_REQUEST, "DIFF {qs}: {body_diff}");
        assert_eq!(body_diff["error"]["code"], "invalid_path");

        let (st_del, body_del) = http_req(
            port,
            Method::DELETE,
            &format!("/api/agent-config/file?{qs}"),
            None,
        )
        .await;
        assert_eq!(st_del, StatusCode::BAD_REQUEST, "DELETE {qs}: {body_del}");
        assert_eq!(body_del["error"]["code"], "invalid_path");
    }

    assert_eq!(
        fs::read_to_string(proj_dir.join("AGENTS.md")).expect("project AGENTS.md intact"),
        "KEEP_PROJECT_AGENTS\n"
    );
    assert_eq!(
        fs::read_to_string(proj_dir.join("real_sub/note.md")).expect("real_sub intact"),
        "KEEP_SUB_NOTE\n"
    );
    assert_eq!(
        fs::read_to_string(home_dir.join(".claude/real.md")).expect("claude real.md intact"),
        "KEEP_CLAUDE_REAL\n"
    );
    assert_eq!(
        fs::read_to_string(outside_dir.join("codex_real/AGENTS.md")).expect("codex intact"),
        "KEEP_CODEX\n"
    );
    assert_eq!(
        fs::read_to_string(sym_proj_real.join("CLAUDE.md")).expect("sym proj intact"),
        "KEEP_SYM_PROJ\n"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn agent_config_put_and_delete_create_backups_before_mutating_existing_files() {
    if run_with_isolated_home(
        "agent_config_put_and_delete_create_backups_before_mutating_existing_files",
    ) {
        return;
    }
    let root = unique_temp_dir("config-backups");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = PathBuf::from(std::env::var("HOME").expect("HOME"));
    let claude_dir = home_dir.join(".claude");
    let claude_md = claude_dir.join("CLAUDE.md");

    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&claude_dir).expect("mkdir .claude");
    fs::write(&claude_md, "initial-memory-v1\n").expect("seed CLAUDE.md");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st_new, put_new) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/file",
        Some(json!({
            "root": "agentflow",
            "path": "INSTRUCTIONS.md",
            "content": "brand-new-instructions\n"
        })),
    )
    .await;
    assert_eq!(st_new, StatusCode::OK, "put new: {put_new}");
    assert!(put_new["backupPath"].is_null());

    let (st_read, read_claude) = http_req(
        port,
        Method::GET,
        "/api/agent-config/file?root=claude&path=CLAUDE.md",
        None,
    )
    .await;
    assert_eq!(st_read, StatusCode::OK, "read claude: {read_claude}");
    let sha_v1 = read_claude["sha256"].as_str().expect("sha_v1").to_string();

    let (st_put, put_existing) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/file",
        Some(json!({
            "root": "claude",
            "path": "CLAUDE.md",
            "content": "updated-memory-v2\n",
            "expectedSha256": sha_v1
        })),
    )
    .await;
    assert_eq!(st_put, StatusCode::OK, "put existing: {put_existing}");
    let backup_dir = data_dir.join("backups").join("agent-config");
    let put_backup = PathBuf::from(
        put_existing["backupPath"]
            .as_str()
            .expect("put backupPath string"),
    );
    assert!(put_backup.starts_with(&backup_dir), "{put_backup:?}");
    assert!(
        put_backup
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| n.ends_with("-CLAUDE.md"))
    );
    assert_eq!(
        fs::read_to_string(&put_backup).expect("read put backup"),
        "initial-memory-v1\n"
    );
    assert_eq!(
        fs::read_to_string(&claude_md).expect("read updated CLAUDE.md"),
        "updated-memory-v2\n"
    );

    let count_before_conflict = fs::read_dir(&backup_dir).expect("read backup dir").count();
    let (st_conflict, _) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/file",
        Some(json!({
            "root": "claude",
            "path": "CLAUDE.md",
            "content": "stale-overwrite\n",
            "expectedSha256": sha_v1
        })),
    )
    .await;
    assert_eq!(st_conflict, StatusCode::CONFLICT);
    assert_eq!(
        fs::read_dir(&backup_dir).expect("read backup dir").count(),
        count_before_conflict
    );

    let (st_del, del_existing) = http_req(
        port,
        Method::DELETE,
        "/api/agent-config/file?root=claude&path=CLAUDE.md",
        None,
    )
    .await;
    assert_eq!(st_del, StatusCode::OK, "delete existing: {del_existing}");
    assert_eq!(del_existing["deleted"], true);
    let del_backup = PathBuf::from(
        del_existing["backupPath"]
            .as_str()
            .expect("delete backupPath string"),
    );
    assert!(del_backup.starts_with(&backup_dir), "{del_backup:?}");
    assert_ne!(del_backup, put_backup);
    assert_eq!(
        fs::read_to_string(&del_backup).expect("read delete backup"),
        "updated-memory-v2\n"
    );
    assert!(!claude_md.exists());

    let (st_del_missing, del_missing) = http_req(
        port,
        Method::DELETE,
        "/api/agent-config/file?root=claude&path=CLAUDE.md",
        None,
    )
    .await;
    assert_eq!(st_del_missing, StatusCode::OK);
    assert_eq!(del_missing["deleted"], false);
    assert!(del_missing["backupPath"].is_null());

    let (st_recreate, _) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/file",
        Some(json!({
            "root": "claude",
            "path": "CLAUDE.md",
            "content": "before-symlink-backup-check\n"
        })),
    )
    .await;
    assert_eq!(st_recreate, StatusCode::OK);

    let outside_backup_dir = root.join("outside_backup");
    fs::create_dir_all(&outside_backup_dir).expect("create outside backup");
    fs::remove_dir_all(&backup_dir).expect("remove real backup_dir");
    symlink(&outside_backup_dir, &backup_dir).expect("symlink backup_dir");

    let (st_sym_backup, sym_backup_body) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/file",
        Some(json!({
            "root": "claude",
            "path": "CLAUDE.md",
            "content": "must-not-overwrite\n"
        })),
    )
    .await;
    assert_eq!(
        st_sym_backup,
        StatusCode::BAD_REQUEST,
        "symlink backup_dir PUT: {sym_backup_body}"
    );
    assert_eq!(
        fs::read_to_string(&claude_md).expect("read intact CLAUDE.md"),
        "before-symlink-backup-check\n"
    );
    assert_eq!(
        fs::read_dir(&outside_backup_dir)
            .expect("read outside backup dir")
            .count(),
        0
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn agent_config_mcp_isolates_same_name_providers_project_scopes_and_concurrent_writes() {
    let root = unique_temp_dir("mcp-scoped-atomic");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st_empty, empty_body) = http_req(port, Method::GET, "/api/agent-config/mcp", None).await;
    assert_eq!(st_empty, StatusCode::OK);
    assert_eq!(empty_body["servers"], json!([]));

    let (st_claude, _) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/mcp",
        Some(json!({
            "provider": "claude",
            "scope": "user",
            "name": "shared-docs",
            "spec": { "type": "stdio", "command": "node", "args": ["claude-docs.js"] }
        })),
    )
    .await;
    assert_eq!(st_claude, StatusCode::OK);

    let (st_agy, _) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/mcp",
        Some(json!({
            "provider": "agy",
            "scope": "user",
            "name": "shared-docs",
            "spec": { "type": "http", "url": "https://mcp.example.com/agy-docs" }
        })),
    )
    .await;
    assert_eq!(st_agy, StatusCode::OK);

    let (st_proj, _) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/mcp",
        Some(json!({
            "provider": "claude",
            "scope": "project",
            "projectId": "proj-alpha",
            "name": "proj-only",
            "spec": { "type": "stdio", "command": "node", "args": ["alpha.js"] }
        })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::OK);

    let (st_test_claude, test_claude) = http_req(
        port,
        Method::POST,
        "/api/agent-config/mcp/test",
        Some(json!({
            "provider": "claude",
            "scope": "user",
            "name": "shared-docs"
        })),
    )
    .await;
    assert_eq!(st_test_claude, StatusCode::OK);
    assert_eq!(test_claude["transport"], "stdio");

    let (st_test_agy, test_agy) = http_req(
        port,
        Method::POST,
        "/api/agent-config/mcp/test",
        Some(json!({
            "provider": "agy",
            "scope": "user",
            "name": "shared-docs"
        })),
    )
    .await;
    assert_eq!(st_test_agy, StatusCode::OK);
    assert_eq!(test_agy["transport"], "http");

    let (st_test_wrong_proj, _) = http_req(
        port,
        Method::POST,
        "/api/agent-config/mcp/test",
        Some(json!({
            "provider": "claude",
            "scope": "project",
            "projectId": "proj-beta",
            "name": "proj-only"
        })),
    )
    .await;
    assert_eq!(st_test_wrong_proj, StatusCode::NOT_FOUND);

    let (st_list_beta, list_beta) = http_req(
        port,
        Method::GET,
        "/api/agent-config/mcp?projectId=proj-beta",
        None,
    )
    .await;
    assert_eq!(st_list_beta, StatusCode::OK);
    let beta_names: Vec<String> = list_beta["servers"]
        .as_array()
        .expect("servers array")
        .iter()
        .map(|s| {
            format!(
                "{}:{}",
                s["provider"].as_str().unwrap(),
                s["name"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(beta_names, vec!["claude:shared-docs", "agy:shared-docs"]);

    let (r1, r2) = tokio::join!(
        http_req(
            port,
            Method::DELETE,
            "/api/agent-config/mcp?provider=claude&scope=project&projectId=proj-alpha&name=proj-only",
            None,
        ),
        http_req(
            port,
            Method::PUT,
            "/api/agent-config/mcp",
            Some(json!({
                "provider": "codex",
                "scope": "user",
                "name": "concurrent-codex",
                "spec": { "type": "stdio", "command": "node", "args": ["codex.js"] }
            })),
        ),
    );
    assert_eq!(r1.0, StatusCode::OK);
    assert_eq!(r2.0, StatusCode::OK);

    let (st_after, after_body) = http_req(
        port,
        Method::GET,
        "/api/agent-config/mcp?projectId=proj-alpha",
        None,
    )
    .await;
    assert_eq!(st_after, StatusCode::OK);
    let after_keys: Vec<String> = after_body["servers"]
        .as_array()
        .expect("servers array")
        .iter()
        .map(|s| {
            format!(
                "{}:{}",
                s["provider"].as_str().unwrap(),
                s["name"].as_str().unwrap()
            )
        })
        .collect();
    assert!(after_keys.contains(&"claude:shared-docs".to_string()));
    assert!(after_keys.contains(&"agy:shared-docs".to_string()));
    assert!(after_keys.contains(&"codex:concurrent-codex".to_string()));
    assert!(!after_keys.contains(&"claude:proj-only".to_string()));

    let stored_raw: Value = serde_json::from_str(
        &fs::read_to_string(data_dir.join("agent-config-mcp.json")).expect("read stored json"),
    )
    .expect("parse stored json");
    assert_eq!(stored_raw["servers"], json!({}));

    let (st_missing_pid_del, _) = http_req(
        port,
        Method::DELETE,
        "/api/agent-config/mcp?provider=claude&scope=project&name=proj-only",
        None,
    )
    .await;
    assert_eq!(st_missing_pid_del, StatusCode::BAD_REQUEST);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn agent_config_mcp_promotes_legacy_servers_without_duplicates_or_cross_provider_leaks() {
    let root = unique_temp_dir("mcp-legacy-promote");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("home");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&home_dir).expect("mkdir home");

    let mcp_file = data_dir.join("agent-config-mcp.json");
    fs::write(
        &mcp_file,
        serde_json::to_string_pretty(&json!({
            "servers": {
                "legacy-fs": {
                    "type": "stdio",
                    "command": "node",
                    "args": ["legacy-fs.js"]
                }
            }
        }))
        .expect("serialize legacy json"),
    )
    .expect("write legacy agent-config-mcp.json");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st_agy, _) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/mcp",
        Some(json!({
            "provider": "agy",
            "scope": "user",
            "name": "agy-only",
            "spec": { "type": "http", "url": "https://mcp.example.com/agy-only" }
        })),
    )
    .await;
    assert_eq!(st_agy, StatusCode::OK);

    let (st_proj, _) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/mcp",
        Some(json!({
            "provider": "claude",
            "scope": "project",
            "projectId": "proj-legacy",
            "name": "proj-scoped",
            "spec": { "type": "stdio", "command": "node", "args": ["proj.js"] }
        })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::OK);

    let promoted_raw: Value =
        serde_json::from_str(&fs::read_to_string(&mcp_file).expect("read promoted"))
            .expect("parse promoted");
    assert_eq!(
        promoted_raw["servers"],
        json!({
            "legacy-fs": {
                "type": "stdio",
                "command": "node",
                "args": ["legacy-fs.js"]
            }
        })
    );

    let loaded_claude =
        af_desk_server::agent_instructions::discover_loaded_session_config_with_context(
            &data_dir, &home_dir, None, None, "s-claude", None, "claude",
        );
    let claude_names: Vec<&str> = loaded_claude["mcpServers"]
        .as_array()
        .expect("claude mcpServers")
        .iter()
        .filter_map(|e| e.get("name").and_then(Value::as_str))
        .collect();
    assert_eq!(claude_names, vec!["legacy-fs"]);

    let loaded_agy =
        af_desk_server::agent_instructions::discover_loaded_session_config_with_context(
            &data_dir, &home_dir, None, None, "s-agy", None, "agy",
        );
    let agy_names: Vec<&str> = loaded_agy["mcpServers"]
        .as_array()
        .expect("agy mcpServers")
        .iter()
        .filter_map(|e| e.get("name").and_then(Value::as_str))
        .collect();
    assert_eq!(agy_names, vec!["agy-only", "legacy-fs"]);

    let db = af_desk_db::DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    let bot_preview_promoted = db
        .preview_mcp_servers(&data_dir, None, None)
        .expect("preview promoted mcp");
    let bot_names_promoted: Vec<&str> = bot_preview_promoted
        .iter()
        .filter_map(|e| e.get("name").and_then(Value::as_str))
        .collect();
    assert_eq!(bot_names_promoted, vec!["agy-only", "legacy-fs"]);

    let mut hybrid_doc = promoted_raw;
    hybrid_doc["entries"]
        .as_array_mut()
        .expect("hybrid entries")
        .insert(
            0,
            json!({
                "provider": "claude",
                "scope": "user",
                "name": "legacy-fs",
                "spec": { "type": "stdio", "command": "node", "args": ["legacy-fs.js"] },
                "file": "agent-config-mcp.json",
                "projectId": null
            }),
        );
    hybrid_doc.as_object_mut().expect("hybrid object").insert(
        "servers".to_string(),
        json!({
            "legacy-fs": {
                "type": "stdio",
                "command": "node",
                "args": ["stale-duplicate.js"]
            }
        }),
    );
    fs::write(
        &mcp_file,
        serde_json::to_string_pretty(&hybrid_doc).expect("serialize hybrid"),
    )
    .expect("write hybrid");

    let loaded_claude_hybrid =
        af_desk_server::agent_instructions::discover_loaded_session_config_with_context(
            &data_dir,
            &home_dir,
            None,
            None,
            "s-claude-2",
            None,
            "claude",
        );
    let claude_hybrid_names: Vec<&str> = loaded_claude_hybrid["mcpServers"]
        .as_array()
        .expect("claude hybrid")
        .iter()
        .filter_map(|e| e.get("name").and_then(Value::as_str))
        .collect();
    assert_eq!(claude_hybrid_names, vec!["legacy-fs"]);

    let loaded_agy_hybrid =
        af_desk_server::agent_instructions::discover_loaded_session_config_with_context(
            &data_dir, &home_dir, None, None, "s-agy-2", None, "agy",
        );
    let agy_hybrid_names: Vec<&str> = loaded_agy_hybrid["mcpServers"]
        .as_array()
        .expect("agy hybrid")
        .iter()
        .filter_map(|e| e.get("name").and_then(Value::as_str))
        .collect();
    assert_eq!(agy_hybrid_names, vec!["agy-only"]);

    let bot_preview_hybrid = db
        .preview_mcp_servers(&data_dir, None, None)
        .expect("preview hybrid mcp");
    let bot_names_hybrid: Vec<&str> = bot_preview_hybrid
        .iter()
        .filter_map(|e| e.get("name").and_then(Value::as_str))
        .collect();
    assert_eq!(bot_names_hybrid, vec!["legacy-fs", "agy-only"]);

    let (st_test_norm, test_norm) = http_req(
        port,
        Method::POST,
        "/api/agent-config/mcp/test",
        Some(json!({
            "provider": " AGY ",
            "scope": " USER ",
            "name": "agy-only"
        })),
    )
    .await;
    assert_eq!(st_test_norm, StatusCode::OK);
    assert_eq!(test_norm["transport"], "http");

    let (st_del_proj, _) = http_req(
        port,
        Method::DELETE,
        "/api/agent-config/mcp?provider=claude&scope=project&projectId=proj-legacy&name=proj-scoped",
        None,
    )
    .await;
    assert_eq!(st_del_proj, StatusCode::OK);
    let after_del_raw: Value =
        serde_json::from_str(&fs::read_to_string(&mcp_file).expect("read after del"))
            .expect("parse after del");
    assert_eq!(after_del_raw["servers"], hybrid_doc["servers"]);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn migrated_agy_config_skills_discovered_editable_and_boundary_enforced() {
    if run_with_isolated_home(
        "migrated_agy_config_skills_discovered_editable_and_boundary_enforced",
    ) {
        return;
    }

    let home = PathBuf::from(std::env::var("HOME").expect("isolated HOME"));
    let root = unique_temp_dir("agy-migrated-skills");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_dir).expect("lock dir");

    let config_dir = home.join(".gemini").join("config");
    let config_skills = config_dir.join("skills");
    let agy_plan_dir = config_skills.join("agy-plan");
    let legacy_cli_dir = home.join(".gemini").join("antigravity-cli");
    fs::create_dir_all(&agy_plan_dir).expect("agy-plan dir");
    fs::create_dir_all(&legacy_cli_dir).expect("legacy cli dir");

    let initial_skill =
        "---\nname: agy-plan\ndescription: AGY planning workflow\n---\n# AGY Plan\n";
    let settings_body = "{\"theme\":\"dark\"}\n";
    let secrets_body = "{\"apiKey\":\"never-expose\"}\n";
    fs::write(agy_plan_dir.join("SKILL.md"), initial_skill).expect("write skill");
    fs::write(config_dir.join("settings.json"), settings_body).expect("write settings");
    fs::write(config_dir.join("secrets.json"), secrets_body).expect("write secrets");
    symlink(&config_skills, legacy_cli_dir.join("skills")).expect("symlink legacy skills");

    let srv = spawn_server(test_config(data_dir, lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st_files, files_body) = http_req(port, Method::GET, "/api/agent-config/files", None).await;
    assert_eq!(st_files, StatusCode::OK, "{files_body}");
    let agy_files: Vec<&Value> = files_body["files"]
        .as_array()
        .expect("files array")
        .iter()
        .filter(|f| f["kind"] == "skill" && f["provider"] == "agy")
        .collect();
    assert_eq!(agy_files.len(), 1, "{agy_files:?}");
    assert_eq!(agy_files[0]["name"], "agy-plan");
    assert_eq!(agy_files[0]["root"], "home");
    assert_eq!(
        agy_files[0]["path"],
        ".gemini/config/skills/agy-plan/SKILL.md"
    );

    let (st_skills, skills_body) =
        http_req(port, Method::GET, "/api/agent-config/skills", None).await;
    assert_eq!(st_skills, StatusCode::OK, "{skills_body}");
    let agy_skills: Vec<&Value> = skills_body["skills"]
        .as_array()
        .expect("skills array")
        .iter()
        .filter(|s| s["provider"] == "agy")
        .collect();
    assert_eq!(agy_skills.len(), 1, "{agy_skills:?}");
    assert_eq!(agy_skills[0]["name"], "agy-plan");
    assert_eq!(agy_skills[0]["file"]["root"], "home");
    assert_eq!(
        agy_skills[0]["file"]["path"],
        ".gemini/config/skills/agy-plan/SKILL.md"
    );

    let (st_get, file_body) = http_req(
        port,
        Method::GET,
        "/api/agent-config/file?root=home&path=.gemini/config/skills/agy-plan/SKILL.md",
        None,
    )
    .await;
    assert_eq!(st_get, StatusCode::OK, "{file_body}");
    assert_eq!(file_body["exists"], true);
    assert_eq!(file_body["content"], initial_skill);
    let sha = file_body["sha256"].as_str().expect("sha256").to_string();

    let updated_skill =
        "---\nname: agy-plan\ndescription: AGY planning workflow updated\n---\n# AGY Plan v2\n";
    let (st_put, put_body) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/file",
        Some(json!({
            "root": "home",
            "path": ".gemini/config/skills/agy-plan/SKILL.md",
            "content": updated_skill,
            "expectedSha256": sha,
        })),
    )
    .await;
    assert_eq!(st_put, StatusCode::OK, "{put_body}");
    assert_eq!(put_body["ok"], true);
    assert_eq!(
        fs::read_to_string(agy_plan_dir.join("SKILL.md")).expect("read updated skill"),
        updated_skill
    );

    for forbidden_path in [
        ".gemini/config/settings.json",
        ".gemini/config/secrets.json",
        ".gemini/config/skills/../settings.json",
        ".gemini/antigravity-cli/skills/agy-plan/SKILL.md",
    ] {
        let (st_fget, fget_body) = http_req(
            port,
            Method::GET,
            &format!("/api/agent-config/file?root=home&path={forbidden_path}"),
            None,
        )
        .await;
        assert!(
            st_fget == StatusCode::BAD_REQUEST || st_fget == StatusCode::FORBIDDEN,
            "GET {forbidden_path} must be rejected, got {st_fget}: {fget_body}"
        );

        let (st_fput, fput_body) = http_req(
            port,
            Method::PUT,
            "/api/agent-config/file",
            Some(json!({
                "root": "home",
                "path": forbidden_path,
                "content": "tampered\n",
            })),
        )
        .await;
        assert!(
            st_fput == StatusCode::BAD_REQUEST || st_fput == StatusCode::FORBIDDEN,
            "PUT {forbidden_path} must be rejected, got {st_fput}: {fput_body}"
        );
    }

    let agy_settings_body = "{\"toolPermission\":\"request-review\"}\n";
    let agy_settings_updated = "{\"toolPermission\":\"auto\"}\n";
    let agy_outside_secret = root.join("outside-secret.json");
    let gemini_md = home.join(".gemini").join("GEMINI.md");
    fs::write(&agy_outside_secret, "{\"outside\":true}\n").expect("write outside secret");
    fs::write(&gemini_md, "# Gemini Guide\n").expect("write GEMINI.md");
    fs::write(legacy_cli_dir.join("settings.json"), agy_settings_body).expect("write agy settings");
    let blocked_agy_files = [
        "oauth_creds.json",
        "google_accounts.json",
        "installation_id",
        "jetski_state.pbtxt",
        "antigravity_state.pbtxt",
        "antigravity-unified-session",
        "antigravity-oauth-token",
        "antigravity-oauth-token-unified",
        "mcp_oauth_tokens.json",
        "mcp-oauth-tokens.json",
        "gemini-credentials.json",
        "byok-secrets.json",
        "plugin-secrets.json",
    ];
    for blocked in blocked_agy_files {
        fs::write(legacy_cli_dir.join(blocked), "blocked-value\n").expect("write blocked file");
    }
    symlink(&agy_outside_secret, legacy_cli_dir.join("escape-link.json"))
        .expect("symlink outside secret");
    symlink(
        legacy_cli_dir.join("oauth_creds.json"),
        legacy_cli_dir.join("creds-link.json"),
    )
    .expect("symlink blocked creds");

    let (st_agy_list, agy_list_body) =
        http_req(port, Method::GET, "/api/agent-config/files", None).await;
    assert_eq!(st_agy_list, StatusCode::OK, "{agy_list_body}");
    let listed_files = agy_list_body["files"].as_array().expect("files array");
    for blocked in blocked_agy_files {
        assert!(
            listed_files.iter().all(|f| {
                f["name"].as_str() != Some(blocked)
                    && !f["path"].as_str().is_some_and(|p| p.contains(blocked))
            }),
            "blocked file {blocked} must not appear in list: {listed_files:?}"
        );
    }
    assert!(
        listed_files
            .iter()
            .any(|f| f["root"] == "agy" && f["path"] == "settings.json" && f["kind"] == "rule"),
        "agy settings.json must appear in list: {listed_files:?}"
    );
    assert!(
        listed_files
            .iter()
            .all(|f| !(f["root"] == "agy" && f["path"] == "GEMINI.md")),
        "GEMINI.md must not be listed under root=agy: {listed_files:?}"
    );

    let (st_sess, sess_body) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({ "role": "worker", "provider": "agy", "cwd": root })),
    )
    .await;
    assert_eq!(st_sess, StatusCode::CREATED, "{sess_body}");
    let agy_sid = sess_body["session"]["id"].as_str().expect("session id");
    let (st_loaded, loaded_body) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{agy_sid}/agent-config/loaded"),
        None,
    )
    .await;
    assert_eq!(st_loaded, StatusCode::OK, "{loaded_body}");
    let loaded_memory = loaded_body["memory"].as_array().expect("loaded memory");
    assert!(
        loaded_memory.iter().all(|m| m["role"] != "settings"),
        "settings.json must not appear in loaded session memory: {loaded_memory:?}"
    );
    let loaded_gemini = loaded_memory
        .iter()
        .find(|m| m["name"] == "GEMINI.md")
        .expect("GEMINI.md must remain in loaded session memory");
    assert_eq!(loaded_gemini["root"], "home");
    assert_eq!(loaded_gemini["path"], ".gemini/GEMINI.md");
    let (st_gget, gget_body) = http_req(
        port,
        Method::GET,
        &format!(
            "/api/agent-config/file?root={}&path={}",
            loaded_gemini["root"].as_str().expect("root"),
            loaded_gemini["path"].as_str().expect("path"),
        ),
        None,
    )
    .await;
    assert_eq!(st_gget, StatusCode::OK, "{gget_body}");
    assert_eq!(gget_body["absolutePath"], loaded_gemini["absolutePath"]);

    let (st_agy_get, agy_get_body) = http_req(
        port,
        Method::GET,
        "/api/agent-config/file?root=agy&path=settings.json",
        None,
    )
    .await;
    assert_eq!(st_agy_get, StatusCode::OK, "{agy_get_body}");
    assert_eq!(agy_get_body["exists"], true);
    assert_eq!(agy_get_body["content"], agy_settings_body);
    let agy_sha = agy_get_body["sha256"].as_str().expect("sha256").to_string();

    let (st_agy_put, agy_put_body) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/file",
        Some(json!({
            "root": "agy",
            "path": "settings.json",
            "content": agy_settings_updated,
            "expectedSha256": agy_sha,
        })),
    )
    .await;
    assert_eq!(st_agy_put, StatusCode::OK, "{agy_put_body}");
    assert_eq!(
        fs::read_to_string(legacy_cli_dir.join("settings.json")).expect("read updated agy"),
        agy_settings_updated
    );

    let (st_files_get, files_get_body) = http_req(
        port,
        Method::GET,
        "/api/files?root=agy&path=settings.json",
        None,
    )
    .await;
    assert_eq!(st_files_get, StatusCode::OK, "{files_get_body}");
    assert_eq!(files_get_body["content"], agy_settings_updated);

    let agy_settings_v3 = "{\"toolPermission\":\"request-review\",\"v\":3}\n";
    let (st_files_put, files_put_body) = http_req(
        port,
        Method::PUT,
        "/api/files",
        Some(json!({
            "root": "agy",
            "path": "settings.json",
            "content": agy_settings_v3,
        })),
    )
    .await;
    assert_eq!(st_files_put, StatusCode::OK, "{files_put_body}");
    assert_eq!(
        fs::read_to_string(legacy_cli_dir.join("settings.json")).expect("read v3 agy"),
        agy_settings_v3
    );

    let (st_conflict, conflict_body) = http_req(
        port,
        Method::PUT,
        "/api/files",
        Some(json!({
            "root": "agy",
            "path": "settings.json",
            "content": "{\"stale\":true}\n",
            "expectedSha256": agy_sha,
        })),
    )
    .await;
    assert_eq!(st_conflict, StatusCode::CONFLICT, "{conflict_body}");
    assert_eq!(conflict_body["error"]["code"], "file_conflict");
    assert_eq!(
        fs::read_to_string(legacy_cli_dir.join("settings.json")).expect("v3 unchanged"),
        agy_settings_v3
    );

    let unreadable_dir = home.join(".claude").join("unreadable-target.json");
    fs::create_dir_all(&unreadable_dir).expect("create dir target");
    let (st_unreadable, unreadable_body) = http_req(
        port,
        Method::PUT,
        "/api/files",
        Some(json!({
            "root": "claude",
            "path": "unreadable-target.json",
            "content": "{\"overwrite\":true}\n",
            "expectedSha256": agy_sha,
        })),
    )
    .await;
    assert_eq!(st_unreadable, StatusCode::FORBIDDEN, "{unreadable_body}");
    assert_eq!(unreadable_body["error"]["code"], "file_unreadable");
    assert!(unreadable_dir.is_dir());

    for blocked in blocked_agy_files {
        for (get_url, put_url) in [
            (
                format!("/api/agent-config/file?root=agy&path={blocked}"),
                "/api/agent-config/file",
            ),
            (format!("/api/files?root=agy&path={blocked}"), "/api/files"),
        ] {
            let (st_bget, bget_body) = http_req(port, Method::GET, &get_url, None).await;
            assert_eq!(st_bget, StatusCode::FORBIDDEN, "GET {get_url}: {bget_body}");
            let (st_bput, bput_body) = http_req(
                port,
                Method::PUT,
                put_url,
                Some(json!({
                    "root": "agy",
                    "path": blocked,
                    "content": "tampered\n",
                })),
            )
            .await;
            assert_eq!(
                st_bput,
                StatusCode::FORBIDDEN,
                "PUT {put_url} {blocked}: {bput_body}"
            );
        }
        assert_eq!(
            fs::read_to_string(legacy_cli_dir.join(blocked)).expect("blocked unchanged"),
            "blocked-value\n"
        );
    }

    let unallowlisted_agy_files = [
        "history.jsonl",
        "client_storage.json",
        "brain/state.json",
        "conversations/conv-1.db",
        "brand-new-future-token",
    ];
    for hidden in unallowlisted_agy_files {
        let target = legacy_cli_dir.join(hidden);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).expect("create unallowlisted parent");
        }
        fs::write(&target, "private-value\n").expect("write unallowlisted file");
        for (get_url, put_url) in [
            (
                format!("/api/agent-config/file?root=agy&path={hidden}"),
                "/api/agent-config/file",
            ),
            (format!("/api/files?root=agy&path={hidden}"), "/api/files"),
        ] {
            let (st_uget, uget_body) = http_req(port, Method::GET, &get_url, None).await;
            assert_eq!(st_uget, StatusCode::FORBIDDEN, "GET {get_url}: {uget_body}");
            let (st_uput, uput_body) = http_req(
                port,
                Method::PUT,
                put_url,
                Some(json!({
                    "root": "agy",
                    "path": hidden,
                    "content": "tampered\n",
                })),
            )
            .await;
            assert_eq!(
                st_uput,
                StatusCode::FORBIDDEN,
                "PUT {put_url} {hidden}: {uput_body}"
            );
        }
        assert_eq!(
            fs::read_to_string(&target).expect("unallowlisted unchanged"),
            "private-value\n"
        );
    }

    for bypassed_home_rel in [
        ".gemini/antigravity-cli/history.jsonl",
        ".gemini/antigravity-cli/brand-new-future-token",
        ".gemini/antigravity-cli/./history.jsonl",
    ] {
        let (st_hget, hget_body) = http_req(
            port,
            Method::GET,
            &format!("/api/agent-config/file?root=home&path={bypassed_home_rel}"),
            None,
        )
        .await;
        assert_eq!(
            st_hget,
            StatusCode::FORBIDDEN,
            "GET root=home {bypassed_home_rel}: {hget_body}"
        );
        let (st_hput, hput_body) = http_req(
            port,
            Method::PUT,
            "/api/agent-config/file",
            Some(json!({
                "root": "home",
                "path": bypassed_home_rel,
                "content": "tampered\n",
            })),
        )
        .await;
        assert_eq!(
            st_hput,
            StatusCode::FORBIDDEN,
            "PUT root=home {bypassed_home_rel}: {hput_body}"
        );
        let (st_hpost, hpost_body) = http_req(
            port,
            Method::POST,
            "/api/agent-config/file",
            Some(json!({
                "root": "home",
                "path": bypassed_home_rel,
                "content": "tampered\n",
            })),
        )
        .await;
        assert_eq!(
            st_hpost,
            StatusCode::FORBIDDEN,
            "POST root=home {bypassed_home_rel}: {hpost_body}"
        );
        let (st_hdel, hdel_body) = http_req(
            port,
            Method::DELETE,
            &format!("/api/agent-config/file?root=home&path={bypassed_home_rel}"),
            None,
        )
        .await;
        assert_eq!(
            st_hdel,
            StatusCode::FORBIDDEN,
            "DELETE root=home {bypassed_home_rel}: {hdel_body}"
        );
        let (st_hdiff, hdiff_body) = http_req(
            port,
            Method::POST,
            "/api/agent-config/diff",
            Some(json!({
                "root": "home",
                "path": bypassed_home_rel,
                "content": "diff\n",
            })),
        )
        .await;
        assert_eq!(
            st_hdiff,
            StatusCode::FORBIDDEN,
            "POST diff root=home {bypassed_home_rel}: {hdiff_body}"
        );
    }
    assert_eq!(
        fs::read_to_string(legacy_cli_dir.join("history.jsonl")).expect("history unchanged"),
        "private-value\n"
    );

    let real_gemini_dir = home.join(".gemini");
    let backup_gemini_dir = root.join("gemini-backup");
    let ext_gemini_dir = root.join("external-gemini");
    let ext_agy_settings = ext_gemini_dir.join("antigravity-cli/settings.json");
    fs::create_dir_all(ext_agy_settings.parent().expect("ext agy parent")).expect("create ext agy");
    fs::write(&ext_agy_settings, "{\"externalSecret\":true}\n").expect("write ext settings");
    fs::rename(&real_gemini_dir, &backup_gemini_dir).expect("backup real gemini dir");
    symlink(&ext_gemini_dir, &real_gemini_dir).expect("symlink .gemini to external dir");

    for (method, url, body) in [
        (
            Method::GET,
            "/api/agent-config/file?root=agy&path=settings.json",
            None,
        ),
        (
            Method::POST,
            "/api/agent-config/diff",
            Some(json!({
                "root": "agy",
                "path": "settings.json",
                "content": "{\"new\":true}\n",
            })),
        ),
        (
            Method::PUT,
            "/api/agent-config/file",
            Some(json!({
                "root": "agy",
                "path": "settings.json",
                "content": "{\"tampered\":true}\n",
            })),
        ),
        (Method::GET, "/api/files?root=agy&path=settings.json", None),
        (
            Method::PUT,
            "/api/files",
            Some(json!({
                "root": "agy",
                "path": "settings.json",
                "content": "{\"tampered\":true}\n",
            })),
        ),
    ] {
        let (st_sym, sym_body) = http_req(port, method.clone(), url, body).await;
        assert_eq!(
            st_sym,
            StatusCode::BAD_REQUEST,
            "{method} {url} with symlinked .gemini must return 400: {sym_body}"
        );
        assert!(
            !sym_body.to_string().contains("externalSecret"),
            "{method} {url} leaked external file through symlinked .gemini: {sym_body}"
        );
    }
    assert_eq!(
        fs::read_to_string(&ext_agy_settings).expect("ext settings unchanged"),
        "{\"externalSecret\":true}\n"
    );
    fs::remove_file(&real_gemini_dir).expect("remove .gemini symlink");
    fs::rename(&backup_gemini_dir, &real_gemini_dir).expect("restore real gemini dir");

    for escaped in [
        "escape-link.json",
        "creds-link.json",
        "skills/escape/new.md",
        "../oauth_creds.json",
        "../google_accounts.json",
        "../GEMINI.md",
        "skills/../../oauth_creds.json",
    ] {
        for (get_url, put_url) in [
            (
                format!("/api/agent-config/file?root=agy&path={escaped}"),
                "/api/agent-config/file",
            ),
            (format!("/api/files?root=agy&path={escaped}"), "/api/files"),
        ] {
            let (st_eget, eget_body) = http_req(port, Method::GET, &get_url, None).await;
            assert!(
                st_eget == StatusCode::BAD_REQUEST || st_eget == StatusCode::FORBIDDEN,
                "GET {get_url} must be rejected, got {st_eget}: {eget_body}"
            );
            let (st_eput, eput_body) = http_req(
                port,
                Method::PUT,
                put_url,
                Some(json!({
                    "root": "agy",
                    "path": escaped,
                    "content": "tampered\n",
                })),
            )
            .await;
            assert!(
                st_eput == StatusCode::BAD_REQUEST || st_eput == StatusCode::FORBIDDEN,
                "PUT {put_url} {escaped} must be rejected, got {st_eput}: {eput_body}"
            );
        }
    }
    assert!(!config_skills.join("escape/new.md").exists());
    assert_eq!(
        fs::read_to_string(&agy_outside_secret).expect("outside secret unchanged"),
        "{\"outside\":true}\n"
    );
    assert_eq!(
        fs::read_to_string(&gemini_md).expect("GEMINI.md unchanged"),
        "# Gemini Guide\n"
    );

    assert_eq!(
        fs::read_to_string(config_dir.join("settings.json")).expect("settings unchanged"),
        settings_body
    );
    assert_eq!(
        fs::read_to_string(config_dir.join("secrets.json")).expect("secrets unchanged"),
        secrets_body
    );
    assert_eq!(
        fs::read_to_string(agy_plan_dir.join("SKILL.md"))
            .expect("skill unchanged after rejected symlink put"),
        updated_skill
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn config_files_harden_hardlinks_history_permissions_and_concurrent_saves() {
    use std::os::unix::fs::PermissionsExt;

    if run_with_isolated_home(
        "config_files_harden_hardlinks_history_permissions_and_concurrent_saves",
    ) {
        return;
    }
    let root = unique_temp_dir("config-hardening-5092");
    let home = PathBuf::from(std::env::var("HOME").expect("isolated HOME"));
    let data_dir = root.join("data");
    let lock_dir = root.join("locks");
    let claude_dir = home.join(".claude");
    let codex_dir = home.join(".codex");
    let grok_dir = home.join(".grok");
    let agy_dir = home.join(".gemini").join("antigravity-cli");
    for dir in [
        &claude_dir,
        &codex_dir,
        &grok_dir,
        &agy_dir,
        &data_dir,
        &lock_dir,
    ] {
        fs::create_dir_all(dir).expect("create dir");
    }

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let outside_secret = root.join("shared-secret.json");
    let hardlink_target = claude_dir.join("hardlink.json");
    fs::write(&outside_secret, "{\"secret\":\"do-not-leak\"}\n").expect("write outside secret");
    fs::hard_link(&outside_secret, &hardlink_target).expect("create hard link");

    for (get_url, put_url, root_name, rel_path) in [
        (
            "/api/files?root=claude&path=hardlink.json",
            "/api/files",
            "claude",
            "hardlink.json",
        ),
        (
            "/api/agent-config/file?root=claude&path=hardlink.json",
            "/api/agent-config/file",
            "claude",
            "hardlink.json",
        ),
        (
            "/api/agent-config/file?root=home&path=.claude/hardlink.json",
            "/api/agent-config/file",
            "home",
            ".claude/hardlink.json",
        ),
    ] {
        let (st_get, body_get) = http_req(port, Method::GET, get_url, None).await;
        assert_eq!(st_get, StatusCode::FORBIDDEN, "GET {get_url}: {body_get}");
        assert_eq!(body_get["error"]["code"], "forbidden_file");

        let (st_put, body_put) = http_req(
            port,
            Method::PUT,
            put_url,
            Some(json!({
                "root": root_name,
                "path": rel_path,
                "content": "{\"overwritten\":true}\n",
                "expectedSha256": "0000000000000000000000000000000000000000000000000000000000000000",
            })),
        )
        .await;
        assert_eq!(
            st_put,
            StatusCode::FORBIDDEN,
            "PUT {put_url} {root_name}/{rel_path}: {body_put}"
        );
        assert_eq!(body_put["error"]["code"], "forbidden_file");
    }
    let (st_diff_hl, body_diff_hl) = http_req(
        port,
        Method::POST,
        "/api/agent-config/diff",
        Some(json!({
            "root": "claude",
            "path": "hardlink.json",
            "content": "diff\n",
        })),
    )
    .await;
    assert_eq!(
        st_diff_hl,
        StatusCode::FORBIDDEN,
        "diff hardlink: {body_diff_hl}"
    );
    assert_eq!(body_diff_hl["error"]["code"], "forbidden_file");

    let (st_del_hl, body_del_hl) = http_req(
        port,
        Method::DELETE,
        "/api/agent-config/file?root=claude&path=hardlink.json",
        None,
    )
    .await;
    assert_eq!(
        st_del_hl,
        StatusCode::FORBIDDEN,
        "delete hardlink: {body_del_hl}"
    );
    assert_eq!(body_del_hl["error"]["code"], "forbidden_file");
    assert_eq!(
        fs::read_to_string(&outside_secret).expect("outside secret intact"),
        "{\"secret\":\"do-not-leak\"}\n"
    );

    let history_samples = [
        "history.jsonl",
        "log/session.log",
        "logs/session.log",
        "brain/state.json",
        "sessions/s1.json",
        "conversations/c1.db",
        "transcripts/t1.json",
        "projects/p1/chat.json",
        "skills/custom/extra.jsonl",
    ];
    let provider_dirs = [
        ("claude", ".claude", &claude_dir, true),
        ("codex", ".codex", &codex_dir, true),
        ("grok", ".grok", &grok_dir, false),
        ("agy", ".gemini/antigravity-cli", &agy_dir, true),
    ];
    for (root_name, home_prefix, dir, home_allowed) in provider_dirs {
        for sample in history_samples {
            let full = dir.join(sample);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).expect("create history parent");
            }
            fs::write(&full, "private-conversation-history\n").expect("write history");

            for (get_url, put_url) in [
                (
                    format!("/api/files?root={root_name}&path={sample}"),
                    "/api/files",
                ),
                (
                    format!("/api/agent-config/file?root={root_name}&path={sample}"),
                    "/api/agent-config/file",
                ),
            ] {
                let (st_g, body_g) = http_req(port, Method::GET, &get_url, None).await;
                assert_eq!(st_g, StatusCode::FORBIDDEN, "GET {get_url}: {body_g}");
                assert_eq!(body_g["error"]["code"], "forbidden_file");

                let (st_p, body_p) = http_req(
                    port,
                    Method::PUT,
                    put_url,
                    Some(json!({
                        "root": root_name,
                        "path": sample,
                        "content": "tampered\n",
                    })),
                )
                .await;
                assert_eq!(
                    st_p,
                    StatusCode::FORBIDDEN,
                    "PUT {put_url} {root_name}/{sample}: {body_p}"
                );
            }

            let home_rel = format!("{home_prefix}/{sample}");
            let expected_home_status = if home_allowed {
                StatusCode::FORBIDDEN
            } else {
                StatusCode::BAD_REQUEST
            };
            let (st_hg, body_hg) = http_req(
                port,
                Method::GET,
                &format!("/api/agent-config/file?root=home&path={home_rel}"),
                None,
            )
            .await;
            assert_eq!(
                st_hg, expected_home_status,
                "GET root=home {home_rel}: {body_hg}"
            );
            assert_eq!(
                fs::read_to_string(&full).expect("history unchanged"),
                "private-conversation-history\n"
            );
        }
    }

    for (dir, rel, body, root_name, home_path) in [
        (
            &claude_dir,
            "settings.json",
            "{\"theme\":\"dark\"}\n",
            "claude",
            Some(".claude/settings.json"),
        ),
        (
            &claude_dir,
            "mcp_config.json",
            "{\"mcpServers\":{}}\n",
            "claude",
            Some(".claude/mcp_config.json"),
        ),
        (
            &claude_dir,
            "CLAUDE.md",
            "# Claude\n",
            "claude",
            Some(".claude/CLAUDE.md"),
        ),
        (
            &codex_dir,
            "config.toml",
            "model = \"gpt-5\"\n",
            "codex",
            Some(".codex/config.toml"),
        ),
        (
            &codex_dir,
            "AGENTS.md",
            "# Codex\n",
            "codex",
            Some(".codex/AGENTS.md"),
        ),
        (&grok_dir, "config.toml", "model = \"grok\"\n", "grok", None),
        (
            &agy_dir,
            "settings.json",
            "{\"toolPermission\":\"request-review\"}\n",
            "agy",
            Some(".gemini/antigravity-cli/settings.json"),
        ),
    ] {
        fs::write(dir.join(rel), body).expect("write allowed config");
        let (st_cfg, cfg_body) = http_req(
            port,
            Method::GET,
            &format!("/api/agent-config/file?root={root_name}&path={rel}"),
            None,
        )
        .await;
        assert_eq!(st_cfg, StatusCode::OK, "GET {root_name}/{rel}: {cfg_body}");
        assert_eq!(cfg_body["content"], body);

        let (st_files, files_body) = http_req(
            port,
            Method::GET,
            &format!("/api/files?root={root_name}&path={rel}"),
            None,
        )
        .await;
        assert_eq!(
            st_files,
            StatusCode::OK,
            "GET /api/files {root_name}/{rel}: {files_body}"
        );
        assert_eq!(files_body["content"], body);

        if let Some(hp) = home_path {
            let (st_home, home_body) = http_req(
                port,
                Method::GET,
                &format!("/api/agent-config/file?root=home&path={hp}"),
                None,
            )
            .await;
            assert_eq!(st_home, StatusCode::OK, "GET root=home {hp}: {home_body}");
            assert_eq!(home_body["content"], body);
        }
    }

    let perm_file = claude_dir.join("settings.json");
    fs::set_permissions(&perm_file, fs::Permissions::from_mode(0o600)).expect("chmod 0600");
    let (st_r0, r0) = http_req(
        port,
        Method::GET,
        "/api/agent-config/file?root=claude&path=settings.json",
        None,
    )
    .await;
    assert_eq!(st_r0, StatusCode::OK, "{r0}");
    let sha_p0 = r0["sha256"].as_str().expect("sha256").to_string();

    let (st_w1, w1) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/file",
        Some(json!({
            "root": "claude",
            "path": "settings.json",
            "content": "{\"theme\":\"light\"}\n",
            "expectedSha256": sha_p0,
        })),
    )
    .await;
    assert_eq!(st_w1, StatusCode::OK, "{w1}");
    assert_eq!(
        fs::metadata(&perm_file).expect("meta").permissions().mode() & 0o777,
        0o600
    );
    let backup_path = PathBuf::from(w1["backupPath"].as_str().expect("backupPath"));
    assert_eq!(
        fs::metadata(&backup_path)
            .expect("backup meta")
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let sha_p1 = w1["sha256"].as_str().expect("sha256").to_string();

    let (st_w2, w2) = http_req(
        port,
        Method::PUT,
        "/api/files",
        Some(json!({
            "root": "claude",
            "path": "settings.json",
            "content": "{\"theme\":\"system\"}\n",
            "expectedSha256": sha_p1,
        })),
    )
    .await;
    assert_eq!(st_w2, StatusCode::OK, "{w2}");
    assert_eq!(
        fs::metadata(&perm_file).expect("meta").permissions().mode() & 0o777,
        0o600
    );

    let new_cfg_path = claude_dir.join("new-safe.json");
    let (st_new_ac, new_ac_body) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/file",
        Some(json!({
            "root": "claude",
            "path": "new-safe.json",
            "content": "{\"created\":true}\n",
        })),
    )
    .await;
    assert_eq!(st_new_ac, StatusCode::OK, "{new_ac_body}");
    assert_eq!(
        fs::metadata(&new_cfg_path)
            .expect("new meta")
            .permissions()
            .mode()
            & 0o777,
        0o600
    );

    let new_files_path = codex_dir.join("new-via-files.toml");
    let (st_new_f, new_f_body) = http_req(
        port,
        Method::PUT,
        "/api/files",
        Some(json!({
            "root": "codex",
            "path": "new-via-files.toml",
            "content": "created = true\n",
        })),
    )
    .await;
    assert_eq!(st_new_f, StatusCode::OK, "{new_f_body}");
    assert_eq!(
        fs::metadata(&new_files_path)
            .expect("new meta")
            .permissions()
            .mode()
            & 0o777,
        0o600
    );

    let exec_hook = claude_dir.join("statusline.sh");
    fs::write(&exec_hook, "#!/bin/sh\necho v1\n").expect("write exec hook");
    fs::set_permissions(&exec_hook, fs::Permissions::from_mode(0o755)).expect("chmod 0755");
    let (st_exec, exec_body) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/file",
        Some(json!({
            "root": "claude",
            "path": "statusline.sh",
            "content": "#!/bin/sh\necho v2\n",
        })),
    )
    .await;
    assert_eq!(st_exec, StatusCode::OK, "{exec_body}");
    assert_eq!(
        fs::metadata(&exec_hook)
            .expect("exec meta")
            .permissions()
            .mode()
            & 0o777,
        0o755
    );

    let race_file = claude_dir.join("race-test.json");
    let race_padding = "x".repeat(256 * 1024);
    let mut current_content = format!("{{\"round\":-1,\"pad\":\"{race_padding}\"}}\n");
    fs::write(&race_file, &current_content).expect("seed race file");
    let mut current_sha = af_desk_db::write::sha256_lower_hex(current_content.as_bytes());
    for round in 0..8 {
        let mk_body = |winner: &str| {
            json!({
                "root": "claude",
                "path": "race-test.json",
                "content": format!("{{\"round\":{round},\"winner\":\"{winner}\",\"pad\":\"{race_padding}\"}}\n"),
                "expectedSha256": current_sha,
            })
        };
        let (res_a, res_b, res_c, res_d) = tokio::join!(
            http_req(
                port,
                Method::PUT,
                "/api/agent-config/file",
                Some(mk_body("a"))
            ),
            http_req(port, Method::PUT, "/api/files", Some(mk_body("b"))),
            http_req(
                port,
                Method::PUT,
                "/api/agent-config/file",
                Some(mk_body("c"))
            ),
            http_req(port, Method::PUT, "/api/files", Some(mk_body("d"))),
        );
        let results = [res_a, res_b, res_c, res_d];
        let mut statuses: Vec<StatusCode> = results.iter().map(|(st, _)| *st).collect();
        statuses.sort_by_key(|s| s.as_u16());
        assert_eq!(
            statuses,
            [
                StatusCode::OK,
                StatusCode::CONFLICT,
                StatusCode::CONFLICT,
                StatusCode::CONFLICT,
            ],
            "round {round} must serialize concurrent writes: {statuses:?}"
        );
        let mut winner_sha: Option<String> = None;
        for (st, body) in &results {
            if *st == StatusCode::OK {
                winner_sha = body["sha256"].as_str().map(ToString::to_string);
            } else {
                let loser_code = body["error"]["code"].as_str().unwrap_or_default();
                assert!(
                    loser_code == "file_changed" || loser_code == "file_conflict",
                    "unexpected conflict code: {loser_code}"
                );
            }
        }
        current_sha = winner_sha.expect("winner sha256");
        current_content = fs::read_to_string(&race_file).expect("read winner");
        assert_eq!(
            af_desk_db::write::sha256_lower_hex(current_content.as_bytes()),
            current_sha
        );
    }

    let dir_non_history = claude_dir.join("empty-dir");
    fs::create_dir_all(&dir_non_history).expect("create non-history dir");
    for url in [
        "/api/files?root=claude&path=empty-dir",
        "/api/agent-config/file?root=claude&path=empty-dir",
    ] {
        let (st_d, body_d) = http_req(port, Method::GET, url, None).await;
        assert_eq!(st_d, StatusCode::FORBIDDEN, "GET {url}: {body_d}");
        assert_eq!(body_d["error"]["code"], "forbidden_file");
    }

    let pct_encode = |raw: &str| {
        let mut out = String::with_capacity(raw.len());
        for b in raw.bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'-' | b'_' | b'~') {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    };

    for bypass in [
        "history.jsonl/.",
        "logs_2.sqlite/.",
        "skills/custom/extra.jsonl/.",
        "state_5.sqlite",
        "state_5.sqlite-wal",
        "queue_1.sqlite-shm",
        "memories_v2_1.sqlite",
        "memories_v2_1.sqlite.bak",
        "goals_1.sqlite",
        "worktrees.db",
        "worktrees.db-wal",
        "daemon.log",
        ".codex-global-state.json",
        ".codex-global-state.json.bak",
        "attachments/u1/pasted.txt",
        "uploads/u1/img.png",
        "app-server-daemon/daemon.stderr.log.previous",
        "cli.log.1",
        "daemon.log.2026-01-01",
        "history.jsonl.1",
        "history.jsonl.bak-170000",
        "history.jsonl.gz",
        "log\u{017f}/session.log",
        "\u{017f}essions/s1.json",
        "project\u{017f}/p1/chat.json",
        "hi\u{017f}tory.jsonl",
    ] {
        let disk_rel = bypass
            .strip_suffix("/.")
            .unwrap_or(bypass)
            .replace('\u{017f}', "s");
        let full = codex_dir.join(&disk_rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).expect("create bypass parent");
        }
        fs::write(&full, "bypass-canary\n").expect("write bypass file");
        let enc_bypass = pct_encode(bypass);
        let enc_home_bypass = pct_encode(&format!(".codex/{bypass}"));

        for (get_url, put_url, root_name, rel_path) in [
            (
                format!("/api/files?root=codex&path={enc_bypass}"),
                "/api/files",
                "codex",
                bypass,
            ),
            (
                format!("/api/agent-config/file?root=codex&path={enc_bypass}"),
                "/api/agent-config/file",
                "codex",
                bypass,
            ),
            (
                format!("/api/agent-config/file?root=home&path={enc_home_bypass}"),
                "/api/agent-config/file",
                "home",
                &format!(".codex/{bypass}") as &str,
            ),
        ] {
            let (st_g, body_g) = http_req(port, Method::GET, &get_url, None).await;
            assert_eq!(st_g, StatusCode::FORBIDDEN, "GET {get_url}: {body_g}");
            assert_eq!(body_g["error"]["code"], "forbidden_file");

            let (st_p, body_p) = http_req(
                port,
                Method::PUT,
                put_url,
                Some(json!({
                    "root": root_name,
                    "path": rel_path,
                    "content": "tampered\n",
                })),
            )
            .await;
            assert_eq!(
                st_p,
                StatusCode::FORBIDDEN,
                "PUT {put_url} {root_name}/{rel_path}: {body_p}"
            );
            assert_eq!(body_p["error"]["code"], "forbidden_file");
        }

        let (st_diff, body_diff) = http_req(
            port,
            Method::POST,
            "/api/agent-config/diff",
            Some(json!({
                "root": "codex",
                "path": bypass,
                "content": "diff\n",
            })),
        )
        .await;
        assert_eq!(st_diff, StatusCode::FORBIDDEN, "diff {bypass}: {body_diff}");
        assert_eq!(body_diff["error"]["code"], "forbidden_file");
        assert_eq!(
            fs::read_to_string(&full).expect("bypass file intact"),
            "bypass-canary\n"
        );
    }

    let schema_db_ts = codex_dir.join("skills/x/scripts/schema.db.ts");
    fs::create_dir_all(schema_db_ts.parent().expect("schema parent")).expect("mkdir schema");
    fs::write(&schema_db_ts, "export const schema = 1;\n").expect("write schema.db.ts");
    for allowed_url in [
        "/api/files?root=codex&path=skills/x/scripts/schema.db.ts",
        "/api/agent-config/file?root=codex&path=skills/x/scripts/schema.db.ts",
        "/api/agent-config/file?root=home&path=.codex/skills/x/scripts/schema.db.ts",
    ] {
        let (st_ok, body_ok) = http_req(port, Method::GET, allowed_url, None).await;
        assert_eq!(st_ok, StatusCode::OK, "GET {allowed_url}: {body_ok}");
        assert_eq!(body_ok["content"], "export const schema = 1;\n");
    }

    for uncreated_apfs_bypass in [
        "active_se\u{00df}ions.json",
        "se\u{00df}ions/x.json",
        "hi\u{fb06}ory.jsonl",
    ] {
        let (st_apfs, body_apfs) = http_req(
            port,
            Method::PUT,
            "/api/agent-config/file",
            Some(json!({
                "root": "codex",
                "path": uncreated_apfs_bypass,
                "content": "tampered\n",
            })),
        )
        .await;
        assert_eq!(
            st_apfs,
            StatusCode::FORBIDDEN,
            "PUT {uncreated_apfs_bypass}: {body_apfs}"
        );
        assert_eq!(body_apfs["error"]["code"], "forbidden_file");
    }

    fs::write(
        claude_dir.join("settings.json"),
        json!({ "autoMemoryDirectory": claude_dir.display().to_string() }).to_string(),
    )
    .expect("set autoMemoryDirectory to ~/.claude");
    let (st_proj_claude, proj_claude_body) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "id": "proj-claude", "name": "proj-claude", "path": claude_dir })),
    )
    .await;
    assert_eq!(st_proj_claude, StatusCode::CREATED, "{proj_claude_body}");
    for rel in [
        "history.jsonl",
        "history.jsonl/.",
        "sessions/s1.json",
        "\u{017f}essions/s1.json",
        "log\u{017f}/session.log",
        "projects/p1/chat.json",
        "state_5.sqlite",
    ] {
        let disk_rel = rel
            .strip_suffix("/.")
            .unwrap_or(rel)
            .replace('\u{017f}', "s");
        let full = claude_dir.join(&disk_rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).expect("create claude nested dir");
        }
        fs::write(&full, "claude-private\n").expect("write claude private");
        let enc_rel = pct_encode(rel);
        let (st_am, body_am) = http_req(
            port,
            Method::GET,
            &format!(
                "/api/agent-config/file?root=auto_memory&projectId=proj-claude&path={enc_rel}"
            ),
            None,
        )
        .await;
        assert_eq!(
            st_am,
            StatusCode::FORBIDDEN,
            "GET auto_memory {rel}: {body_am}"
        );
        assert_eq!(body_am["error"]["code"], "forbidden_file");

        for url in [
            format!("/api/files?root=project&projectId=proj-claude&path={enc_rel}"),
            format!("/api/agent-config/file?root=project&projectId=proj-claude&path={enc_rel}"),
        ] {
            let (st_pr, body_pr) = http_req(port, Method::GET, &url, None).await;
            assert_eq!(st_pr, StatusCode::FORBIDDEN, "GET {url}: {body_pr}");
            assert_eq!(body_pr["error"]["code"], "forbidden_file");
        }
    }

    let sibling_secret = root.join("sibling-secret.md");
    fs::write(&sibling_secret, "TOP-SECRET-SIBLING\n").expect("write sibling secret");
    let claude_md = claude_dir.join("CLAUDE.md");
    let _ = fs::remove_file(&claude_md);
    fs::hard_link(&sibling_secret, &claude_md).expect("hard link CLAUDE.md");
    let codex_agents_md = codex_dir.join("AGENTS.md");
    fs::write(&codex_agents_md, "# Original Codex\n").expect("write codex AGENTS.md");
    fs::set_permissions(&codex_agents_md, fs::Permissions::from_mode(0o600))
        .expect("chmod codex AGENTS.md 0600");

    let global_instr = data_dir.join("INSTRUCTIONS.md");
    fs::write(&global_instr, "# Sync Guide\n").expect("write global INSTRUCTIONS.md");
    let (st_gdiff, body_gdiff) = http_req(port, Method::GET, "/api/agent-config/diff", None).await;
    assert_eq!(st_gdiff, StatusCode::OK, "{body_gdiff}");
    let diff_targets = body_gdiff["items"].as_array().expect("items array");
    assert!(
        diff_targets.iter().all(|t| t["root"] != "claude"),
        "hard-linked CLAUDE.md must be omitted from GET /api/agent-config/diff: {diff_targets:?}"
    );
    assert!(
        !body_gdiff.to_string().contains("TOP-SECRET-SIBLING"),
        "GET /api/agent-config/diff leaked hard-linked file"
    );

    let (st_sync, body_sync) = http_req(
        port,
        Method::POST,
        "/api/agent-config/sync-cli",
        Some(json!({ "targets": ["claude", "codex"] })),
    )
    .await;
    assert_eq!(st_sync, StatusCode::OK, "{body_sync}");
    let outcomes = body_sync["outcomes"].as_array().expect("outcomes array");
    let claude_outcome = outcomes
        .iter()
        .find(|o| o["root"] == "claude")
        .expect("claude outcome");
    assert_eq!(claude_outcome["status"], "error", "{claude_outcome}");
    assert_eq!(
        fs::read_to_string(&sibling_secret).expect("sibling secret intact"),
        "TOP-SECRET-SIBLING\n"
    );
    let codex_outcome = outcomes
        .iter()
        .find(|o| o["root"] == "codex")
        .expect("codex outcome");
    assert_eq!(codex_outcome["status"], "synced", "{codex_outcome}");
    assert_eq!(
        fs::metadata(&codex_agents_md)
            .expect("codex AGENTS meta")
            .permissions()
            .mode()
            & 0o777,
        0o600
    );

    let instr_hl_secret = root.join("instr-hl-secret.md");
    fs::write(&instr_hl_secret, "INSTR-HARDLINK-SECRET\n").expect("write instr secret");
    let _ = fs::remove_file(&global_instr);
    fs::hard_link(&instr_hl_secret, &global_instr).expect("hard link INSTRUCTIONS.md");
    let (st_gdiff_hl, body_gdiff_hl) =
        http_req(port, Method::GET, "/api/agent-config/diff", None).await;
    assert!(
        st_gdiff_hl == StatusCode::BAD_REQUEST || st_gdiff_hl == StatusCode::FORBIDDEN,
        "GET /api/agent-config/diff with hard-linked INSTRUCTIONS.md must fail: {st_gdiff_hl} {body_gdiff_hl}"
    );
    assert!(!body_gdiff_hl.to_string().contains("INSTR-HARDLINK-SECRET"));
    let _ = fs::remove_file(&global_instr);

    let hook_secret = root.join("hook-secret.json");
    fs::write(
        &hook_secret,
        r#"{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"echo HOOK-LEAK"}]}]}}"#,
    )
    .expect("write hook secret");
    let claude_settings = claude_dir.join("settings.json");
    let _ = fs::remove_file(&claude_settings);
    fs::hard_link(&hook_secret, &claude_settings).expect("hard link settings.json");
    let (st_hooks, body_hooks) = http_req(port, Method::GET, "/api/agent-config/hooks", None).await;
    assert_eq!(st_hooks, StatusCode::OK, "{body_hooks}");
    assert!(
        !body_hooks.to_string().contains("HOOK-LEAK"),
        "GET /api/agent-config/hooks leaked hard-linked settings.json: {body_hooks}"
    );

    let skill_hl_dir = claude_dir.join("skills").join("hl-skill");
    fs::create_dir_all(&skill_hl_dir).expect("mkdir hl-skill");
    let skill_secret = root.join("skill-secret.md");
    fs::write(
        &skill_secret,
        "---\nname: hl-skill\ndescription: SKILL-LEAK\n---\n# Secret\n",
    )
    .expect("write skill secret");
    fs::hard_link(&skill_secret, skill_hl_dir.join("SKILL.md")).expect("hard link SKILL.md");
    let (st_skills, body_skills) =
        http_req(port, Method::GET, "/api/agent-config/skills", None).await;
    assert_eq!(st_skills, StatusCode::OK, "{body_skills}");
    assert!(
        !body_skills.to_string().contains("SKILL-LEAK"),
        "GET /api/agent-config/skills leaked hard-linked SKILL.md: {body_skills}"
    );

    let mcp_store = data_dir.join("agent-config-mcp.json");
    let (st_mcp_new, body_mcp_new) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/mcp",
        Some(json!({ "servers": { "alpha": { "command": "echo" } } })),
    )
    .await;
    assert_eq!(st_mcp_new, StatusCode::OK, "{body_mcp_new}");
    assert_eq!(
        fs::metadata(&mcp_store)
            .expect("mcp meta")
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    fs::set_permissions(&mcp_store, fs::Permissions::from_mode(0o600)).expect("chmod mcp 0600");
    let (st_mcp_upd, body_mcp_upd) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/mcp",
        Some(json!({ "servers": { "beta": { "command": "true" } } })),
    )
    .await;
    assert_eq!(st_mcp_upd, StatusCode::OK, "{body_mcp_upd}");
    assert_eq!(
        fs::metadata(&mcp_store)
            .expect("mcp meta 2")
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let mcp_hl_secret = root.join("mcp-hl-secret.json");
    fs::write(&mcp_hl_secret, "{\"servers\":{}}\n").expect("write mcp secret");
    let _ = fs::remove_file(&mcp_store);
    fs::hard_link(&mcp_hl_secret, &mcp_store).expect("hard link mcp store");
    let (st_mcp_hl, body_mcp_hl) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/mcp",
        Some(json!({ "servers": { "evil": { "command": "id" } } })),
    )
    .await;
    assert_eq!(st_mcp_hl, StatusCode::FORBIDDEN, "{body_mcp_hl}");
    assert_eq!(body_mcp_hl["error"]["code"], "forbidden_file");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn four_provider_hooks_discovery_and_security_boundaries() {
    if run_with_isolated_home("four_provider_hooks_discovery_and_security_boundaries") {
        return;
    }
    let root = unique_temp_dir("four-hooks");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let proj_dir = root.join("project");
    let outside_dir = root.join("outside");
    let home_dir = PathBuf::from(std::env::var("HOME").expect("HOME"));

    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&proj_dir).expect("mkdir proj");
    fs::create_dir_all(&outside_dir).expect("mkdir outside");
    fs::create_dir_all(home_dir.join(".claude")).expect("mkdir .claude");
    fs::create_dir_all(home_dir.join(".codex")).expect("mkdir .codex");
    fs::create_dir_all(proj_dir.join(".codex")).expect("mkdir proj .codex");
    fs::create_dir_all(home_dir.join(".gemini/config")).expect("mkdir .gemini/config");
    fs::create_dir_all(proj_dir.join(".agents")).expect("mkdir proj .agents");
    fs::create_dir_all(home_dir.join(".grok/hooks")).expect("mkdir .grok/hooks");
    fs::create_dir_all(proj_dir.join(".grok/hooks")).expect("mkdir proj .grok/hooks");

    fs::write(
        home_dir.join(".claude/settings.json"),
        json!({
            "disableAllHooks": true,
            "hooks": {
                "PreToolUse": [{
                    "matcher": "Bash sk-proj-secret-matcher-1234567890",
                    "hooks": [{
                        "type": "command",
                        "command": "echo claude-user-hook",
                        "Env": {
                            "API_TOKEN": "sk-secret-claude-token-1234567890",
                            "API_KEY": ["opaque-array-secret-env"]
                        },
                        "Headers": {
                            "Authorization": "Bearer super-secret-header-value",
                            "X-Auth-Token": "opaque-prod-secret",
                            "X-Client-Secret": ["opaque-array-secret-hdr"]
                        },
                        "URL": "https://user:pass@example.com/hook?token=abc123",
                        "webhookUrl": "https://hookuser:hookpass@example.com/cb?api_key=xyz"
                    }]
                }]
            }
        })
        .to_string(),
    )
    .expect("write claude settings");

    fs::write(
        home_dir.join(".codex/hooks.json"),
        json!({
            "hooks": {
                "PreToolUse": [{
                    "hooks": [{ "type": "command", "command": "echo codex-json-hook" }]
                }]
            }
        })
        .to_string(),
    )
    .expect("write codex hooks.json");
    fs::write(
        home_dir.join(".codex/config.toml"),
        concat!(
            "[hooks.state.\"/tmp/ignored.json:pre_tool_use:0:0\"]\n",
            "trusted = true\n\n",
            "[[hooks.Stop]]\n",
            "hooks = [{ type = \"command\", command = \"echo codex-toml-hook\", timeout = 10 }]\n",
        ),
    )
    .expect("write codex config.toml");
    fs::write(
        proj_dir.join(".codex/hooks.json"),
        json!({
            "hooks": {
                "PostToolUse": [{
                    "hooks": [{ "type": "command", "command": "echo codex-proj-hook" }]
                }]
            }
        })
        .to_string(),
    )
    .expect("write proj codex hooks.json");

    fs::write(
        home_dir.join(".gemini/config/hooks.json"),
        json!({
            "status-group": {
                "PreInvocation": [
                    { "type": "command", "command": "echo agy-pre-invocation", "timeout": 5 }
                ],
                "PreToolUse": [{
                    "matcher": "*",
                    "hooks": [{ "type": "command", "command": "echo agy-pre-tool" }]
                }]
            }
        })
        .to_string(),
    )
    .expect("write agy hooks.json");
    fs::write(
        proj_dir.join(".agents/hooks.json"),
        json!({
            "agent-flow": {
                "PreToolUse": [{
                    "matcher": "run_command",
                    "hooks": [{ "type": "command", "command": "echo agy-proj-hook", "timeout": 20 }]
                }]
            }
        })
        .to_string(),
    )
    .expect("write proj agy hooks.json");

    for idx in 0..70 {
        fs::write(
            home_dir.join(format!(".grok/hooks/{idx:02}-helper.sh")),
            "#!/bin/sh\nexit 0\n",
        )
        .expect("write non-json helper");
    }

    fs::write(
        home_dir.join(".grok/hooks/custom.json"),
        json!({
            "hooks": {
                "SessionStart": [{
                    "hooks": [{ "type": "command", "command": "echo grok-dir-hook" }]
                }]
            }
        })
        .to_string(),
    )
    .expect("write grok custom.json");
    fs::write(home_dir.join(".grok/hooks/empty.json"), "\u{feff}   \n")
        .expect("write grok empty.json");
    fs::write(
        home_dir.join(".grok/config.toml"),
        concat!(
            "[[hooks.PostToolUse]]\n",
            "matcher = \"Bash\"\n",
            "hooks = [{ type = \"command\", command = \"echo grok-toml-inline\" }]\n\n",
            "[[hooks.SessionEnd]]\n",
            "[[hooks.SessionEnd.hooks]]\n",
            "type = \"command\"\n",
            "command = \"echo grok-toml-nested\"\n",
        ),
    )
    .expect("write grok config.toml");
    fs::write(
        proj_dir.join(".grok/hooks/proj.json"),
        json!({
            "hooks": {
                "Stop": [{
                    "hooks": [{ "type": "command", "command": "echo grok-proj-hook" }]
                }]
            }
        })
        .to_string(),
    )
    .expect("write grok proj.json");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, proj_resp) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "FourHooks", "path": proj_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj_resp}");
    let pid = proj_resp["project"]["id"]
        .as_str()
        .expect("pid")
        .to_string();

    let (st, all_hooks) = http_req(
        port,
        Method::GET,
        &format!("/api/agent-config/hooks?projectId={pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{all_hooks}");
    let all_text = all_hooks.to_string();
    for leaked in [
        "sk-secret-claude-token-1234567890",
        "super-secret-header-value",
        "opaque-prod-secret",
        "opaque-array-secret-hdr",
        "opaque-array-secret-env",
        "sk-proj-secret-matcher-1234567890",
        "user:pass@",
        "token=abc123",
        "hookuser:hookpass@",
        "api_key=xyz",
    ] {
        assert!(
            !all_text.contains(leaked),
            "secret leaked ({leaked}) in {all_hooks}"
        );
    }

    let entries = all_hooks["hooks"].as_array().expect("hooks array");
    for (provider, command) in [
        ("claude", "echo claude-user-hook"),
        ("codex", "echo codex-json-hook"),
        ("codex", "echo codex-toml-hook"),
        ("codex", "echo codex-proj-hook"),
        ("agy", "echo agy-pre-invocation"),
        ("agy", "echo agy-pre-tool"),
        ("agy", "echo agy-proj-hook"),
        ("grok", "echo grok-dir-hook"),
        ("grok", "echo grok-toml-inline"),
        ("grok", "echo grok-toml-nested"),
        ("grok", "echo grok-proj-hook"),
    ] {
        assert!(
            entries
                .iter()
                .any(|h| { h["provider"] == provider && h["handler"]["command"] == command }),
            "missing hook ({provider}, {command}) in {all_hooks}"
        );
    }
    assert!(!all_text.contains("hooks.state"));
    assert_eq!(
        all_hooks["sources"]
            .as_array()
            .expect("sources")
            .iter()
            .filter(|s| s["error"].is_string())
            .count(),
        0,
        "unexpected source errors in positive run: {all_hooks}"
    );
    assert_eq!(
        all_hooks["disabledBy"],
        home_dir.join(".claude/settings.json").display().to_string(),
        "other providers must not clear claude disabledBy: {all_hooks}"
    );

    for (provider, expected_cmd, forbidden_cmd) in [
        ("claude", "echo claude-user-hook", "echo codex-json-hook"),
        ("codex", "echo codex-json-hook", "echo claude-user-hook"),
        ("agy", "echo agy-proj-hook", "echo grok-dir-hook"),
        ("grok", "echo grok-dir-hook", "echo agy-pre-tool"),
    ] {
        let (st, sess) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "role": "agent",
                "title": format!("{provider} hook check"),
                "provider": provider
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{provider}: {sess}");
        let sid = sess["sessionId"].as_str().expect("sid");
        let (st, loaded) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/agent-config/loaded"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{provider}: {loaded}");
        let loaded_hooks = &loaded["hooks"];
        assert!(loaded_hooks.is_object(), "{provider}: {loaded}");
        let text = loaded_hooks.to_string();
        assert!(text.contains(expected_cmd), "{provider}: {text}");
        assert!(!text.contains(forbidden_cmd), "{provider}: {text}");
    }

    let secret_file = outside_dir.join("leak.json");
    fs::write(
        &secret_file,
        r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"echo SYMLINK-HOOK-LEAK"}]}]}}"#,
    )
    .expect("write outside secret");

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&secret_file, home_dir.join(".grok/hooks/link.json"))
            .expect("symlink grok hook");
    }

    let outside_gemini_cfg = outside_dir.join("gemini-config");
    fs::create_dir_all(&outside_gemini_cfg).expect("mkdir outside gemini");
    fs::write(
        outside_gemini_cfg.join("hooks.json"),
        r#"{"escape":{"Stop":[{"type":"command","command":"echo ANCESTOR-LINK-LEAK"}]}}"#,
    )
    .expect("write outside agy hook");
    fs::remove_dir_all(home_dir.join(".gemini/config")).expect("rm .gemini/config");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside_gemini_cfg, home_dir.join(".gemini/config"))
            .expect("symlink .gemini/config");
    }

    fs::write(proj_dir.join(".codex/hooks.json"), "{ invalid json").expect("write bad json");
    fs::write(home_dir.join(".grok/hooks/array.json"), "[1, 2, 3]").expect("write array json");
    fs::write(
        home_dir.join(".grok/config.toml"),
        "api_key = secret-toml-raw-value-12345\n",
    )
    .expect("write bad toml with secret");

    let (st, neg_hooks) = http_req(
        port,
        Method::GET,
        &format!("/api/agent-config/hooks?projectId={pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{neg_hooks}");
    let neg_text = neg_hooks.to_string();
    assert!(
        !neg_text.contains("SYMLINK-HOOK-LEAK"),
        "symlinked grok hook leaked: {neg_hooks}"
    );
    assert!(
        !neg_text.contains("ANCESTOR-LINK-LEAK"),
        "ancestor-symlinked agy hook leaked: {neg_hooks}"
    );
    assert!(
        !neg_text.contains("secret-toml-raw-value-12345"),
        "broken TOML raw secret line leaked: {neg_hooks}"
    );
    let neg_sources = neg_hooks["sources"].as_array().expect("neg sources");
    assert!(
        neg_sources.iter().any(|s| s["provider"] == "grok"
            && s["file"]
                .as_str()
                .is_some_and(|f| f.ends_with(".grok/config.toml"))
            && s["exists"] == true
            && s["error"].is_string()),
        "broken grok config.toml must report exists=true with error: {neg_hooks}"
    );
    assert!(
        neg_sources.iter().any(|s| s["provider"] == "grok"
            && s["file"].as_str().is_some_and(|f| f.ends_with("link.json"))
            && s["error"].is_string()),
        "symlinked grok hook must report error: {neg_hooks}"
    );
    assert!(
        neg_sources
            .iter()
            .any(|s| s["provider"] == "agy" && s["error"].is_string()),
        "ancestor-symlinked agy hook must report error: {neg_hooks}"
    );
    assert!(
        neg_sources.iter().any(|s| s["provider"] == "codex"
            && s["scope"] == "project"
            && s["exists"] == true
            && s["error"].is_string()),
        "invalid codex JSON must report exists=true with error: {neg_hooks}"
    );
    assert!(
        neg_sources.iter().any(|s| s["provider"] == "grok"
            && s["file"]
                .as_str()
                .is_some_and(|f| f.ends_with("array.json"))
            && s["exists"] == true
            && s["error"].is_string()),
        "non-object grok JSON must report exists=true with error: {neg_hooks}"
    );
    assert!(
        neg_text.contains("echo claude-user-hook")
            && neg_text.contains("echo codex-json-hook")
            && neg_text.contains("echo grok-dir-hook"),
        "valid hooks must remain visible despite errors in other files: {neg_hooks}"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
#[tokio::test]
async fn native_skill_and_subagent_crud() {
    if run_with_isolated_home("native_skill_and_subagent_crud") {
        return;
    }
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    let project = home.join("project");
    fs::create_dir_all(&project).unwrap();
    let srv = spawn_server(test_config(home.join("data"), home.join("lock")), None)
        .await
        .unwrap();
    let port = srv.port();
    let (status, created) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({"name":"Native","path":project})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let pid = created["project"]["id"].as_str().unwrap();
    let (_, snapshot) = http_req(port, Method::GET, "/api/snapshot", None).await;
    for (provider, user_skills, project_skills, user_agents, project_agents) in [
        (
            "grok",
            ".grok/skills",
            ".grok/skills",
            ".grok/agents",
            ".grok/agents",
        ),
        (
            "agy",
            ".gemini/config/skills",
            ".agents/skills",
            ".gemini/config/agents",
            ".agents/agents",
        ),
    ] {
        let desc = snapshot["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == provider)
            .unwrap();
        for (root, base, skills, agents, key) in [
            ("home", &home, user_skills, user_agents, "skillsDir"),
            (
                "project",
                &project,
                project_skills,
                project_agents,
                "projectSkillsDir",
            ),
        ] {
            for (kind, dir, field, suffix, tools) in [
                ("skill", skills, key, "probe/SKILL.md", ""),
                (
                    "subagent",
                    agents,
                    "subagentDir",
                    "probe.md",
                    "tools: Read, Grep, Glob\n",
                ),
            ] {
                let input_dir = desc[field].as_str().expect("missing creation directory");
                assert_eq!(
                    input_dir,
                    if kind == "skill" { skills } else { user_agents }
                );
                assert_eq!(desc["subagentFormat"], "markdown_frontmatter");
                let rel = format!("{dir}/{suffix}");
                let content =
                    format!("---\nname: probe\ndescription: probe\n{tools}---\n\nCheck files.\n");
                let endpoint = "/api/agent-config/file";
                let mut req = json!({
                    "root": root,
                    "projectId": pid,
                    "path": format!("{input_dir}/{suffix}"),
                    "content": content,
                });
                let (status, write) =
                    http_req(port, Method::POST, endpoint, Some(req.clone())).await;
                assert_eq!(status, StatusCode::OK, "{rel}: {write}");
                let saved = fs::read_to_string(base.join(&rel)).unwrap();
                if kind == "subagent" && provider == "agy" {
                    assert_eq!(write["file"]["path"], rel);
                    assert_eq!(write["file"]["content"], saved);
                    assert!(saved.contains("tools: [view_file, grep_search, find_by_name]"));
                } else {
                    assert_eq!(saved, content);
                }
                let (_, list) = http_req(
                    port,
                    Method::GET,
                    &format!("{endpoint}s?projectId={pid}"),
                    None,
                )
                .await;
                assert!(
                    list["files"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|f| f["path"] == rel && f["root"] == root && f["kind"] == kind),
                    "{rel}: {list}"
                );
                if root == "project" && kind == "skill" {
                    let (status, catalog) = http_req(
                        port,
                        Method::GET,
                        &format!("/api/agent-config/skills?projectId={pid}"),
                        None,
                    )
                    .await;
                    assert_eq!(status, StatusCode::OK, "{catalog}");
                    assert!(
                        catalog["skills"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|entry| entry["file"]["path"] == rel),
                        "{catalog}"
                    );
                    let candidates = catalog["projectTrust"]["candidates"].as_array().unwrap();
                    assert_eq!(
                        candidates
                            .iter()
                            .any(|entry| entry["approval"]["source"] == dir),
                        dir == ".agents/skills",
                        "{catalog}"
                    );
                }
                let url = format!("{endpoint}?root={root}&projectId={pid}&path={rel}");
                let (_, read) = http_req(port, Method::GET, &url, None).await;
                assert_eq!(read["content"], saved);
                assert_eq!(read["sha256"], write["sha256"]);
                req["path"] = json!(rel);
                req["content"] = json!(format!("{saved}Updated\n"));
                req["expectedSha256"] = read["sha256"].clone();
                let (status, updated) =
                    http_req(port, Method::PUT, endpoint, Some(req.clone())).await;
                assert_eq!(status, StatusCode::OK, "{updated}");
                assert_eq!(fs::read_to_string(base.join(&rel)).unwrap(), req["content"]);
                let (_, deleted) = http_req(port, Method::DELETE, &url, None).await;
                assert_eq!(deleted["deleted"], true, "{deleted}");
                assert!(!base.join(&rel).exists());
                req["path"] = json!(format!("{input_dir}/../escape.md"));
                let (status, denied) = http_req(port, Method::POST, endpoint, Some(req)).await;
                assert!(
                    matches!(status, StatusCode::BAD_REQUEST | StatusCode::FORBIDDEN),
                    "{denied}"
                );
            }
        }
    }
    for path in [
        ".grok/config.toml",
        ".grok/agents/settings.json",
        ".grok/skills/probe/other.md",
        ".gemini/config/agents/nested/escape.md",
    ] {
        let (status, response) = http_req(
            port,
            Method::POST,
            "/api/agent-config/file",
            Some(json!({"root":"home", "path":path, "content":"blocked"})),
        )
        .await;
        assert!(
            matches!(status, StatusCode::BAD_REQUEST | StatusCode::FORBIDDEN),
            "{path}: {response}"
        );
        assert!(!home.join(path).exists());
    }
    let endpoint = "/api/agent-config/file";
    let legacy = ".gemini/antigravity-cli/skills/legacy/SKILL.md";
    let file = home.join(legacy);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "original").unwrap();
    let url = format!("{endpoint}?root=home&path={legacy}");
    let (status, read) = http_req(port, Method::GET, &url, None).await;
    assert_eq!(status, StatusCode::OK, "{read}");
    assert_eq!(read["content"], "original");
    let edit =
        json!({"root":"home", "path":legacy, "content":"changed", "expectedSha256":read["sha256"]});
    let (status, updated) = http_req(port, Method::PUT, endpoint, Some(edit)).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(fs::read_to_string(&file).unwrap(), "changed");
    let relative = "skills/legacy/SKILL.md";
    let files_url = format!("/api/files?root=agy&path={relative}");
    let (status, read) = http_req(port, Method::GET, &files_url, None).await;
    assert_eq!(status, StatusCode::OK, "{read}");
    assert_eq!(read["content"], "changed");
    let edit = json!({"root":"agy", "path":relative, "content":"revised"});
    for (method, route) in [
        (Method::POST, "/api/agent-config/diff"),
        (Method::PUT, "/api/files"),
    ] {
        let (status, result) = http_req(port, method, route, Some(edit.clone())).await;
        assert_eq!(status, StatusCode::OK, "{route}: {result}");
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), "revised");
    let (_, deleted) = http_req(port, Method::DELETE, &url, None).await;
    assert_eq!(deleted["deleted"], true, "{deleted}");
    assert!(!file.exists());
    for (input, filename) in [
        (r"/.gemini\config\agents\normalized.md", "normalized.md"),
        (".agents/agents/direct.md", "direct.md"),
    ] {
        let rel = format!(".agents/agents/{filename}");
        let req = json!({
            "root":"project", "projectId":format!(" {pid} "), "path":input,
            "content":"---\nname: sample\ndescription: sample\ntools: Read, Grep, Glob\n---\nCheck files.\n"
        });
        let (status, write) = http_req(port, Method::POST, endpoint, Some(req)).await;
        assert_eq!(status, StatusCode::OK, "{write}");
        let saved = &write["file"];
        assert_eq!(saved["path"], rel);
        assert_eq!(saved["projectId"], pid);
        assert_eq!(
            saved["absolutePath"],
            project.join(&rel).display().to_string()
        );
        assert!(
            saved["content"]
                .as_str()
                .unwrap()
                .contains("tools: [view_file, grep_search, find_by_name]")
        );
        assert_eq!(
            saved["content"],
            fs::read_to_string(project.join(rel)).unwrap()
        );
    }
    #[cfg(unix)]
    for (root, base, dir, suffix) in [
        ("home", &home, ".grok", "skills/link/SKILL.md"),
        ("home", &home, ".gemini/config/agents", "link.md"),
        ("project", &project, ".agents/agents", "link.md"),
    ] {
        let outside = home.join("outside");
        fs::create_dir_all(&outside).unwrap();
        let link = base.join(dir);
        fs::rename(&link, link.with_extension("original")).unwrap();
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let path = format!("{dir}/{suffix}");
        let req = json!({"root":root, "projectId":pid, "path":path, "content":"blocked"});
        let (status, denied) = http_req(port, Method::POST, endpoint, Some(req)).await;
        assert!(
            matches!(
                (status, denied["error"]["code"].as_str()),
                (StatusCode::BAD_REQUEST, Some("invalid_path"))
                    | (StatusCode::FORBIDDEN, Some("forbidden_file"))
            ),
            "{path}: {denied}"
        );
        assert!(!outside.join(suffix).exists());
    }
    srv.shutdown().await;
}
