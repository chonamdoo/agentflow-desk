#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::drivers::TestProviderExecEnv;
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::setup_status::SetupProbeEnv;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "g54-slash-e2e-test-token-0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempRootGuard(PathBuf);

impl Drop for TempRootGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct G54Harness {
    root: PathBuf,
    bin_dir: PathBuf,
    data_dir: PathBuf,
    repo_dir: PathBuf,
    server: Option<RunningServer>,
    _guard: TempRootGuard,
}

impl G54Harness {
    async fn start() -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("af-g54-e2e-{}-{seq}-{nanos}", std::process::id()));
        let (lock_home, data_dir, home_dir, bin_dir, repo_dir) = (
            root.join("lock"),
            root.join("data"),
            root.join("home"),
            root.join("bin"),
            root.join("repo"),
        );
        for dir in [&lock_home, &data_dir, &home_dir, &bin_dir, &repo_dir] {
            fs::create_dir_all(dir).expect("create temp subdir");
        }
        let path_val = format!("{}:/usr/bin:/bin", bin_dir.display());
        let mut child_env = BTreeMap::new();
        child_env.insert("PATH".to_string(), path_val);
        child_env.insert("HOME".to_string(), home_dir.display().to_string());
        child_env.insert(
            "AFDESK_DATA_DIR".to_string(),
            data_dir.display().to_string(),
        );

        let cfg = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TEST_TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "0.2.0-g54-e2e".to_string(),
            instance_id: format!("g54-e2e-{seq}"),
            attach_port: None,
            headless_host: true,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let server =
            spawn_server_with_isolated_discovery(cfg, home_dir.clone(), bin_dir.clone(), true)
                .await
                .expect("spawn server");
        server.set_test_setup_probe_env(
            Some(SetupProbeEnv::for_isolated_path(
                bin_dir.clone(),
                home_dir.clone(),
                Duration::from_millis(600),
            )),
            Some(Duration::from_secs(60)),
        );
        server.set_test_provider_exec_env(Some(TestProviderExecEnv {
            bin_dir: bin_dir.clone(),
            home_dir,
            child_env,
            stripped_env_prefixes: Vec::new(),
        }));
        Self {
            root: root.clone(),
            bin_dir,
            data_dir,
            repo_dir,
            server: Some(server),
            _guard: TempRootGuard(root),
        }
    }

    fn server(&self) -> &RunningServer {
        self.server.as_ref().expect("server active")
    }

    async fn shutdown(mut self) {
        if let Some(srv) = self.server.take() {
            srv.shutdown().await;
        }
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let port = self.server().port();
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let payload = body
            .map(|v| serde_json::to_vec(&v).expect("json"))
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
        let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        (status, parsed)
    }

    async fn wait_for_session_terminal(&self, sid: &str) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let (st, snap) = self
                .request(Method::GET, &format!("/api/sessions/{sid}/snapshot"), None)
                .await;
            assert_eq!(st, StatusCode::OK);
            let status = snap["session"]["status"].as_str().unwrap_or("");
            if status != "running" && status != "starting" && self.server().active_turn_count() == 0
            {
                return snap;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timeout session {sid}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, body).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod script");
}

fn write_skill(root: &Path, rel_dir: &str, name: &str, description: &str, body: &str) {
    let dir = root.join(rel_dir).join(name);
    fs::create_dir_all(&dir).expect("create skill dir");
    fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: {description}\n---\n\n{body}\n"),
    )
    .expect("write SKILL.md");
}

fn write_command(root: &Path, name: &str, description: &str, body: &str) {
    let dir = root.join(".claude").join("commands");
    fs::create_dir_all(&dir).expect("create commands dir");
    fs::write(
        dir.join(format!("{name}.md")),
        format!("---\ndescription: {description}\n---\n\n{body}\n"),
    )
    .expect("write command md");
}

fn install_recording_claude(bin_dir: &Path, args_log: &Path) {
    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
printf '===INVOCATION===\n' >> "{log}"
for arg in "$@"; do
  printf '%s\n' "$arg" >> "{log}"
done
printf '%s\n' '{{"type":"result","result":"g54 fake claude reply","session_id":"claude-g54-1"}}'
"#,
        log = args_log.display()
    );
    write_executable(&bin_dir.join("claude"), &script);
}

#[tokio::test]
async fn home_commands_skill_pinning_and_side_chat_work_end_to_end() {
    let harness = G54Harness::start().await;
    let args_log = harness.root.join("claude_args.log");
    install_recording_claude(&harness.bin_dir, &args_log);

    write_skill(
        &harness.data_dir,
        "skills",
        "g54-demo-skill",
        "Inspect workspace changes carefully",
        "ALWAYS_INCLUDE_THIS_G54_MARKER",
    );

    let (cmd_st, cmd_json) = harness
        .request(Method::GET, "/api/commands?provider=claude", None)
        .await;
    assert_eq!(cmd_st, StatusCode::OK, "GET /api/commands: {cmd_json}");
    let global_cmds = cmd_json.as_array().expect("commands array");
    assert!(
        global_cmds
            .iter()
            .any(|c| c["name"] == "g54-demo-skill" && c["kind"] == "skill"),
        "expected g54-demo-skill in global commands: {cmd_json}"
    );
    assert!(
        !global_cmds
            .iter()
            .any(|c| c["name"] == "mandatory-coding-principles"),
        "system mandatory coding skill must stay hidden from /api/commands"
    );

    write_command(
        &harness.repo_dir,
        "project-check",
        "Run project check",
        "Verify project build",
    );
    write_skill(
        &harness.repo_dir,
        ".agents/skills",
        "repo-local-skill",
        "Repo local workflow skill",
        "Follow repo local workflow",
    );

    let (proj_st, proj_json) = harness
        .request(
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "G54 Repo",
                "path": harness.repo_dir.display().to_string(),
                "provider": "claude",
            })),
        )
        .await;
    assert_eq!(
        proj_st,
        StatusCode::CREATED,
        "POST /api/projects: {proj_json}"
    );
    let project_id = proj_json["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (proj_cmd_st, proj_cmd_json) = harness
        .request(
            Method::GET,
            &format!("/api/projects/{project_id}/commands"),
            None,
        )
        .await;
    assert_eq!(proj_cmd_st, StatusCode::OK);
    let proj_cmds = proj_cmd_json.as_array().expect("project commands");
    assert!(
        proj_cmds
            .iter()
            .any(|c| c["name"] == "project-check" && c["kind"] == "command"),
        "expected .claude/commands entry: {proj_cmd_json}"
    );
    assert!(
        !proj_cmds
            .iter()
            .any(|c| c["name"] == "repo-local-skill" && c["kind"] == "skill"),
        "unapproved .agents/skills entry must stay hidden before approval: {proj_cmd_json}"
    );
    assert!(
        proj_cmds
            .iter()
            .any(|c| c["name"] == "g54-demo-skill" && c["kind"] == "skill"),
        "expected data_dir skill in project commands: {proj_cmd_json}"
    );

    let (cfg_st, cfg_json) = harness
        .request(
            Method::GET,
            &format!("/api/agent-config/skills?projectId={project_id}"),
            None,
        )
        .await;
    assert_eq!(cfg_st, StatusCode::OK, "{cfg_json}");
    let approval = cfg_json["projectTrust"]["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .find(|c| c["approval"]["slug"] == "repo-local-skill")
        .expect("repo-local-skill candidate")["approval"]
        .clone();
    let (patch_st, patch_json) = harness
        .request(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "projects": {
                    (&project_id): {
                        "approvedSkills": [approval],
                        "approvedSkillsVersion": 0
                    }
                }
            })),
        )
        .await;
    assert_eq!(patch_st, StatusCode::OK, "{patch_json}");

    let (proj_cmd_st, proj_cmd_json) = harness
        .request(
            Method::GET,
            &format!("/api/projects/{project_id}/commands"),
            None,
        )
        .await;
    assert_eq!(proj_cmd_st, StatusCode::OK);
    let proj_cmds = proj_cmd_json.as_array().expect("project commands");
    assert!(
        proj_cmds
            .iter()
            .any(|c| c["name"] == "repo-local-skill" && c["kind"] == "skill"),
        "expected approved .agents/skills entry: {proj_cmd_json}"
    );

    let (proj_files_st, proj_files_json) = harness
        .request(
            Method::GET,
            &format!("/api/projects/{project_id}/files"),
            None,
        )
        .await;
    assert_eq!(proj_files_st, StatusCode::OK);
    let file_entries = proj_files_json["entries"]
        .as_array()
        .expect("project file entries");
    assert!(
        file_entries
            .iter()
            .any(|e| e["path"] == ".agents" && e["kind"] == "dir" && e["sizeBytes"].is_number()),
        "directories in /files must emit kind='dir' and sizeBytes: {proj_files_json}"
    );
    assert!(
        file_entries.iter().any(|e| {
            e["path"] == ".claude/commands/project-check.md"
                && e["kind"] == "file"
                && e["sizeBytes"].is_number()
        }),
        "files in /files must emit kind='file' and sizeBytes: {proj_files_json}"
    );

    let (orch_st, orch_json) = harness
        .request(
            Method::POST,
            "/api/orchestration/orchestrator/messages",
            Some(json!({
                "text": "/skill:g54-demo-skill inspect recent status",
                "provider": "claude",
            })),
        )
        .await;
    assert_eq!(
        orch_st,
        StatusCode::OK,
        "orchestrator message failed: {orch_json}"
    );
    let parent_sid = orch_json["sessionId"]
        .as_str()
        .expect("orchestrator sessionId")
        .to_string();
    let parent_snap = harness.wait_for_session_terminal(&parent_sid).await;
    assert_eq!(parent_snap["session"]["status"], "idle");

    let log_after_orch = fs::read_to_string(&args_log).expect("read args log");
    assert!(
        log_after_orch.contains("ALWAYS_INCLUDE_THIS_G54_MARKER"),
        "pinned /skill:g54-demo-skill body must reach CLI prompt: {log_after_orch}"
    );

    let (sess_cmd_st, sess_cmd_json) = harness
        .request(
            Method::GET,
            &format!("/api/sessions/{parent_sid}/commands"),
            None,
        )
        .await;
    assert_eq!(sess_cmd_st, StatusCode::OK);
    let sess_cmds = sess_cmd_json.as_array().expect("session commands");
    assert!(
        sess_cmds.iter().any(|c| c["name"] == "g54-demo-skill"),
        "orchestrator session commands must include global skills: {sess_cmds:?}"
    );

    let parent_turns_before = parent_snap["turns"].as_array().expect("turns").len();
    let parent_items_before = parent_snap["items"].as_array().expect("items").len();

    let (side_st, side_json) = harness
        .request(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/side-chat"),
            Some(json!({ "question": "why did the first turn check status?" })),
        )
        .await;
    assert_eq!(
        side_st,
        StatusCode::CREATED,
        "POST /side-chat failed: {side_json}"
    );
    let child_sid = side_json["sessionId"]
        .as_str()
        .expect("child sessionId")
        .to_string();
    assert_eq!(side_json["session"]["autonomy"], "read_only");
    assert!(side_json["session"]["worktreePath"].is_null());
    assert_eq!(
        side_json["session"]["forkedFrom"]["sessionId"],
        Value::String(parent_sid.clone())
    );
    assert_eq!(side_json["session"]["forkedFrom"]["kind"], "side_chat");

    let child_snap = harness.wait_for_session_terminal(&child_sid).await;
    assert_eq!(child_snap["session"]["status"], "idle");

    let (parent_after_st, parent_after_snap) = harness
        .request(
            Method::GET,
            &format!("/api/sessions/{parent_sid}/snapshot"),
            None,
        )
        .await;
    assert_eq!(parent_after_st, StatusCode::OK);
    assert_eq!(
        parent_after_snap["turns"].as_array().expect("turns").len(),
        parent_turns_before
    );
    assert_eq!(
        parent_after_snap["items"].as_array().expect("items").len(),
        parent_items_before
    );

    let full_log = fs::read_to_string(&args_log).expect("read args log after side chat");
    assert!(
        full_log.contains("[Previous Conversation Handoff]"),
        "side chat turn prompt must include [Previous Conversation Handoff]: {full_log}"
    );
    assert!(
        full_log.contains("g54 fake claude reply"),
        "side chat context must include parent assistant reply: {full_log}"
    );
    assert!(
        full_log.contains("mcp__afdesk_side_chat__deliver_to_parent"),
        "side chat turn must attach deliver_to_parent MCP tool: {full_log}"
    );

    let (mcp_deny_st, mcp_deny_json) = harness
        .request(
            Method::POST,
            "/mcp",
            Some(json!({
                "jsonrpc": "2.0",
                "id": 91,
                "method": "tools/call",
                "params": {
                    "name": "deliver_to_parent",
                    "arguments": { "message": "host token must be denied" }
                }
            })),
        )
        .await;
    assert_eq!(mcp_deny_st, StatusCode::OK, "POST /mcp: {mcp_deny_json}");
    assert_eq!(
        mcp_deny_json["result"]["structuredContent"]["error"]["code"],
        "mcp_tool_not_allowed_for_scope",
        "install token must not invoke deliver_to_parent: {mcp_deny_json}"
    );

    let (cmd_sess_st, cmd_sess_json) = harness
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "projectId": project_id,
                "cwd": harness.repo_dir.display().to_string(),
            })),
        )
        .await;
    assert_eq!(
        cmd_sess_st,
        StatusCode::CREATED,
        "POST /api/sessions: {cmd_sess_json}"
    );
    let cmd_sid = cmd_sess_json["sessionId"]
        .as_str()
        .expect("project sessionId")
        .to_string();
    let (cmd_msg_st, cmd_msg_json) = harness
        .request(
            Method::POST,
            &format!("/api/sessions/{cmd_sid}/messages"),
            Some(json!({ "text": "/project-check run now" })),
        )
        .await;
    assert_eq!(
        cmd_msg_st,
        StatusCode::OK,
        "POST /sessions/:id/messages: {cmd_msg_json}"
    );
    let cmd_snap = harness.wait_for_session_terminal(&cmd_sid).await;
    assert_eq!(cmd_snap["session"]["status"], "idle");
    let after_cmd_log = fs::read_to_string(&args_log).expect("read args log after slash cmd");
    assert!(
        after_cmd_log.contains("[Slash Command: /project-check]"),
        "host-expanded slash command header must reach isolated claude CLI: {after_cmd_log}"
    );
    assert!(
        after_cmd_log.contains("Verify project build"),
        "host-expanded slash command body must reach isolated claude CLI even with --disable-slash-commands: {after_cmd_log}"
    );
    assert!(
        after_cmd_log.contains("--disable-slash-commands"),
        "expected claude isolation flag to stay enabled: {after_cmd_log}"
    );

    harness.shutdown().await;
}
