#![forbid(unsafe_code)]

use super::provider_models;

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_desk_server::skill_mcp::{SKILL_MCP_INDEX_RULE, SKILL_MCP_SERVER_NAME};
use af_skill_bundle::registry::find_reviewed_release;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use uuid::Uuid;

const TEST_TOKEN: &str = "room-skill-mcp-e2e-token-0123456789abcdef";
const TURN_TIMEOUT: Duration = Duration::from_secs(12);

struct TempDirGuard {
    root: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let root = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).expect("create temp root");
        Self { root }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct SubprocessServerGuard {
    child: Child,
    port: u16,
}

impl Drop for SubprocessServerGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write executable");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod 755");
    }
}

fn create_fake_af_skill_mcp_bin(dir: &Path) -> PathBuf {
    let bin = dir.join("fake-af");
    let script = r#"#!/usr/bin/env python3
import sys

args = sys.argv[1:]
if args == ["skill", "mcp", "--help"]:
    print("Usage: af skill mcp (--run <uuidv7> | --worktree <id> | --pin-manifest <path>)")
    sys.exit(0)

sys.stderr.write("unsupported args\n")
sys.exit(2)
"#;
    write_executable(&bin, script);
    bin
}

fn create_capturing_fake_claude(dir: &Path, capture_json: &Path) -> PathBuf {
    let bin = dir.join("fake-claude");
    let script = format!(
        r#"#!/usr/bin/env python3
import json
import sys
from pathlib import Path

if sys.argv[-1] == "-":
    sys.argv[-1] = (sys.stdin.read() or sys.exit('fake cli: empty input'))
elif "-p" in sys.argv and "--input-format" not in sys.argv and "--" not in sys.argv and all(a.startswith("--") for a in sys.argv[sys.argv.index("-p") + 1:][:1]):
    sys.argv.insert(sys.argv.index("-p") + 1, (sys.stdin.read() or sys.exit('fake cli: empty input')))
args = sys.argv[1:]
instructions = ""
mcp_servers = {{}}
allowed_tools = []
prompt = ""
i = 0
while i < len(args):
    a = args[i]
    if a == "--append-system-prompt" and i + 1 < len(args):
        instructions = args[i + 1]
        i += 2
        continue
    if a == "--mcp-config" and i + 1 < len(args):
        cfg_path = Path(args[i + 1])
        if cfg_path.is_file():
            cfg = json.loads(cfg_path.read_text(encoding="utf-8"))
            mcp_servers.update(cfg.get("mcpServers", {{}}))
        i += 2
        continue
    if a == "--allowedTools" and i + 1 < len(args):
        allowed_tools.append(args[i + 1])
        i += 2
        continue
    if a == "-p" and i + 1 < len(args):
        prompt = args[i + 1]
        i += 2
        continue
    i += 1
if not prompt and args and not args[-1].startswith("-"):
    prompt = args[-1]

manifest_exists = False
manifest_skills = []
af_skills = mcp_servers.get("af_skills")
if isinstance(af_skills, dict):
    sargs = af_skills.get("args", [])
    if "--pin-manifest" in sargs:
        idx = sargs.index("--pin-manifest")
        if idx + 1 < len(sargs):
            mp = Path(sargs[idx + 1])
            if mp.is_file():
                manifest_exists = True
                manifest = json.loads(mp.read_text(encoding="utf-8"))
                manifest_skills = [entry.get("name") for entry in manifest.get("skills", [])]

if "QUEUE_SKILL_TEST" in prompt:
    import time
    gate = Path({cap:?}).parent
    (gate / "ready").touch()
    for _ in range(500):
        if (gate / "release").exists():
            break
        time.sleep(0.02)
Path({cap:?}).write_text(
    json.dumps({{
        "argv": args,
        "prompt": prompt,
        "instructions": instructions,
        "mcpServers": mcp_servers,
        "allowedTools": allowed_tools,
        "manifestExistsDuringTurn": manifest_exists,
        "manifestSkills": manifest_skills,
    }}),
    encoding="utf-8",
)
print(json.dumps({{"type": "system", "subtype": "init", "session_id": "cl-room-e2e-1"}}))
reply = "ROOM_SKILL_MCP_OK"
if "REWRITE_OWNER_REQUEST" in prompt:
    instruction = "Summarize the task." if "/skill codebase-design" in prompt else "Apply codebase-design to the new module."
    reply = "<rewritten_prompt>" + instruction + " REWRITTEN_TASK</rewritten_prompt>"
print(json.dumps({{"type": "assistant", "message": {{"content": [{{"type": "text", "text": reply}}]}}}}))
print(json.dumps({{"type": "result", "subtype": "success", "result": reply}}))
"#,
        cap = capture_json.display().to_string()
    );
    write_executable(&bin, &script);
    bin
}

async fn http_json_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let socket = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect to test server");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
        .await
        .expect("http1 handshake");
    tokio::spawn(conn);
    let payload = match body {
        Some(v) => Bytes::from(v.to_string()),
        None => Bytes::new(),
    };
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .body(Full::new(payload))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let val = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
    (status, val)
}

async fn spawn_real_desk_server(
    root: &Path,
    data_dir: &Path,
    fake_claude_bin: &Path,
    af_bin: &Path,
    extra_env: &[(&str, &str)],
) -> SubprocessServerGuard {
    let lock_home = root.join("lock-home");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(data_dir).expect("data dir");
    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod 0600");
    }
    let mut cmd =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.env("AFDESK_TEST_PROVIDER_BIN", fake_claude_bin)
        .env("AF_BIN", af_bin)
        .env("XDG_STATE_HOME", root.join("xdg-state"))
        .env("AGENT_FLOW_STATE_ROOT", root.join("xdg-state/agent-flow"))
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env(
            "AFDESK_MIGRATIONS_DIR",
            af_desk_db::test_support::migrations_dir(),
        )
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            token_path.to_str().expect("token path"),
            "--lock-home",
            lock_home.to_str().expect("lock path"),
            "--data-dir",
            data_dir.to_str().expect("data path"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready json");
    let port = ready["port"].as_u64().expect("ready port") as u16;
    let guard = SubprocessServerGuard { child, port };

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let (StatusCode::OK, _) =
            http_json_req(guard.port, Method::GET, "/api/health", None).await
        {
            return guard;
        }
        assert!(Instant::now() < deadline, "server did not become healthy");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn wait_for_room_completed(port: u16, room_id: &str) -> Value {
    let deadline = Instant::now() + TURN_TIMEOUT;
    loop {
        let (st, room) =
            http_json_req(port, Method::GET, &format!("/api/rooms/{room_id}"), None).await;
        assert_eq!(st, StatusCode::OK, "{room}");
        if room["state"].as_str() == Some("COMPLETED") {
            return room;
        }
        assert!(
            Instant::now() < deadline,
            "room {room_id} did not reach COMPLETED before timeout; last={room}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn install_pinned_design_skill(data_dir: &Path, bot_id: &str) {
    let migrations = af_desk_db::test_support::migrations_dir();
    let db = DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations)).expect("open db");
    let rel = find_reviewed_release("codebase-design", "1.0.0")
        .expect("reviewed releases")
        .expect("codebase-design@1.0.0 release");
    let bots_root = data_dir.join("bots");
    db.install_bot_skill_release(
        bot_id,
        &bots_root,
        "codebase-design",
        "1.0.0",
        &rel.release.tree.sha256,
    )
    .expect("install pinned codebase-design skill for bot");
}

async fn run_room_turn_and_capture(
    case_root: &Path,
    af_bin: &Path,
    tool_profile: &str,
    extra_env: &[(&str, &str)],
) -> Value {
    capture_room_request(case_root, af_bin, tool_profile, extra_env, None).await
}

async fn capture_room_request(
    case_root: &Path,
    af_bin: &Path,
    tool_profile: &str,
    extra_env: &[(&str, &str)],
    group_request: Option<&str>,
) -> Value {
    let data_dir = case_root.join("data");
    fs::create_dir_all(&data_dir).expect("create case data dir");
    let capture_path = case_root.join("capture.json");
    let fake_claude = create_capturing_fake_claude(case_root, &capture_path);

    let srv = spawn_real_desk_server(case_root, &data_dir, &fake_claude, af_bin, extra_env).await;
    provider_models::seed(&data_dir, &[("claude", "claude-test-model")]);
    let mut members = vec!["bot-room-skill-mcp"];
    if group_request.is_some() {
        members.push("bot-room-second");
    }
    for &bot_id in &members {
        let (st, bot) = http_json_req(
            srv.port,
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": bot_id,
                "role": "reviewer",
                "agentHarness": "claude",
                "model": "claude-test-model",
                "toolProfile": tool_profile,
                "instructionsMd": "Review changes using pinned skills."
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{bot}");

        install_pinned_design_skill(&data_dir, bot_id);
        if group_request.is_some() {
            let rel = find_reviewed_release("write-for-work", "1.0.0")
                .unwrap()
                .unwrap();
            let (status, _) = http_json_req(srv.port, Method::POST, &format!("/api/bots/{bot_id}/skills/install-release"),
            Some(json!({"id":"write-for-work","version":"1.0.0","expectedTreeSha256":rel.release.tree.sha256}))).await;
            assert!(status.is_success());
        }
    }

    let room_id = "room-skill-mcp-1";
    let (st, room) = http_json_req(
        srv.port,
        Method::POST,
        "/api/rooms",
        Some(json!({
            "roomId": room_id,
            "name": "Skill MCP Room",
            "mode": "pipeline",
            "memberBotIds": members
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{room}");

    let (st, sent) = http_json_req(
        srv.port,
        Method::POST,
        &format!("/api/rooms/{room_id}/messages"),
        Some(match group_request {
            Some(request) => json!({"content": request, "replyTarget":{"mode":"all"}}),
            None => json!({ "content": "Check red-green-refactor workflow." }),
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sent}");

    if group_request.is_some_and(|text| text.contains("QUEUE_SKILL_TEST")) {
        tokio::time::timeout(TURN_TIMEOUT, async {
            while !case_root.join("ready").exists() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        let (status, queued) = http_json_req(
            srv.port, Method::POST, &format!("/api/rooms/{room_id}/messages"),
            Some(json!({"sendMode":"queue","content":"NEXT_OWNER 스킬 없이 요약","replyTarget":{"mode":"bot","botId":"bot-room-second"}}))
        ).await;
        fs::write(case_root.join("release"), "").unwrap();
        assert_eq!(status, StatusCode::OK, "{queued}");
        assert_eq!(queued["queued"], true);
        tokio::time::timeout(TURN_TIMEOUT, async {
            while !fs::read_to_string(&capture_path)
                .unwrap_or_default()
                .contains("NEXT_OWNER")
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
    }
    let _ = wait_for_room_completed(srv.port, room_id).await;
    let raw = fs::read_to_string(&capture_path).expect("read fake claude capture");
    serde_json::from_str(&raw).expect("parse capture json")
}

#[tokio::test]
async fn queued_message_replaces_the_previous_skill_request() {
    let tmp = TempDirGuard::new("af-room-queue-skill");
    let captured = capture_room_request(
        &tmp.root,
        Path::new(env!("CARGO_BIN_EXE_fake_af_skill_mcp")),
        "read_only_explorer",
        &[],
        Some("/skill codebase-design QUEUE_SKILL_TEST"),
    )
    .await;
    let prompt = captured["prompt"].as_str().unwrap();
    assert!(prompt.contains("NEXT_OWNER"));
    assert!(!prompt.contains("<loaded-skill"));
    assert!(captured["mcpServers"].get(SKILL_MCP_SERVER_NAME).is_none());
}

#[tokio::test]
async fn rewritten_task_keeps_the_owners_skill_choice() {
    for (request, enabled) in [("/skill codebase-design", true), ("스킬 없이", false)] {
        let tmp = TempDirGuard::new("af-bot-rewrite-skill");
        let data = tmp.root.join("data");
        let capture = tmp.root.join("capture.json");
        let cli = create_capturing_fake_claude(&tmp.root, &capture);
        let server = spawn_real_desk_server(
            &tmp.root,
            &data,
            &cli,
            Path::new(env!("CARGO_BIN_EXE_fake_af_skill_mcp")),
            &[],
        )
        .await;
        provider_models::seed(&data, &[("claude", "claude-test-model")]);
        let (status, bot) = http_json_req(
            server.port,
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId":"bot-rewrite", "slug":"bot-rewrite", "displayName":"Rewrite",
                "agentHarness":"claude", "model":"claude-test-model",
                "executionMode":"rewrite_and_execute", "toolProfile":"read_only_explorer"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{bot}");
        install_pinned_design_skill(&data, "bot-rewrite");
        let (status, message) = http_json_req(
            server.port,
            Method::POST,
            "/api/bots/bot-rewrite/messages",
            Some(json!({"content":format!("{request} REWRITE_OWNER_REQUEST")})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{message}");
        let deadline = Instant::now() + TURN_TIMEOUT;
        loop {
            if let Some(pass) = fs::read(&capture)
                .ok()
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                && pass["prompt"]
                    .as_str()
                    .is_some_and(|p| p.contains("REWRITTEN_TASK"))
            {
                assert_eq!(
                    pass["mcpServers"].get(SKILL_MCP_SERVER_NAME).is_some(),
                    enabled,
                    "{request}"
                );
                assert_eq!(
                    pass["prompt"].as_str().unwrap().contains("<loaded-skill"),
                    enabled,
                    "{request}"
                );
                break;
            }
            assert!(
                Instant::now() < deadline,
                "missing second pass for {request}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
}

#[tokio::test]
async fn second_bot_loads_only_the_owners_requested_skill_once() {
    let tmp = TempDirGuard::new("af-room-owner-skill");
    let af = Path::new(env!("CARGO_BIN_EXE_fake_af_skill_mcp"));
    for (case, text, should_load) in [
        ("explicit", "/skill codebase-design 입력 검증", true),
        ("compact-decline", "스킬없이 업무 메일 초안 써 줘", false),
        ("neutral", "메일 왔어?", false),
        (
            "except",
            "/skill codebase-design Do not use write-for-work.",
            true,
        ),
        (
            "except-ko",
            "/skill codebase-design write-for-work 스킬 없이 진행",
            true,
        ),
        (
            "decline",
            "Do not use write-for-work. Draft an email.",
            false,
        ),
    ] {
        let captured = capture_room_request(
            &tmp.root.join(case),
            af,
            "read_only_explorer",
            &[],
            Some(text),
        )
        .await;
        let prompt = captured["prompt"].as_str().unwrap();
        assert!(
            prompt.contains("Review the shared room transcript"),
            "{case}: not second bot"
        );
        assert!(!prompt.contains("could not verify"));
        assert_eq!(
            prompt.matches("<loaded-skill name=").count(),
            usize::from(should_load),
            "{case}"
        );
        if should_load {
            let rel = find_reviewed_release("codebase-design", "1.0.0")
                .unwrap()
                .unwrap();
            assert!(prompt.contains(std::str::from_utf8(rel.raw_skill_md).unwrap()));
        }
        if case == "compact-decline" {
            assert!(captured["mcpServers"].get(SKILL_MCP_SERVER_NAME).is_none());
        }
        if case == "decline" || case.starts_with("except") {
            assert_eq!(captured["manifestSkills"], json!(["codebase-design"]));
            assert!(
                !captured["instructions"]
                    .as_str()
                    .unwrap()
                    .contains("write-for-work")
            );
        }
    }
}

#[tokio::test]
async fn room_bot_turn_attaches_skill_mcp_index_and_af_skills_server() {
    let tmp = TempDirGuard::new("af-room-skill-mcp-enabled");
    let fake_af = create_fake_af_skill_mcp_bin(&tmp.root);

    let capture = run_room_turn_and_capture(
        &tmp.root.join("enabled"),
        &fake_af,
        "read_only_explorer",
        &[],
    )
    .await;

    let instructions = capture["instructions"].as_str().unwrap_or("");
    assert!(
        instructions.contains("<<<skill-mcp codebase-design "),
        "room turn instructions must include compact <<<skill-mcp codebase-design ...>>> index: {instructions}"
    );
    assert!(
        instructions.contains(SKILL_MCP_INDEX_RULE),
        "room turn instructions must include SKILL_MCP_INDEX_RULE: {instructions}"
    );
    assert!(
        !instructions.contains("## Deep vs shallow"),
        "progressive skill MCP loading must not inline full codebase-design SKILL.md body: {instructions}"
    );
    assert!(
        !instructions
            .contains("Design **deep modules**: a lot of behaviour behind a small interface"),
        "progressive skill MCP loading must not inline codebase-design SKILL.md prose: {instructions}"
    );

    let af_skills = &capture["mcpServers"][SKILL_MCP_SERVER_NAME];
    assert!(
        af_skills.is_object(),
        "room turn must attach af_skills MCP server config: {}",
        capture["mcpServers"]
    );
    let args: Vec<&str> = af_skills["args"]
        .as_array()
        .expect("af_skills args array")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        args.get(0..3),
        Some(["skill", "mcp", "--pin-manifest"].as_slice()),
        "af_skills args must invoke `af skill mcp --pin-manifest`: {args:?}"
    );
    assert_eq!(
        capture["manifestExistsDuringTurn"],
        json!(true),
        "ActiveSkillMcpSession must keep pin-manifest alive until room turn completes"
    );
    assert_eq!(
        capture["manifestSkills"],
        json!(["codebase-design"]),
        "pin-manifest must contain pinned bot skill codebase-design"
    );

    let allowed_tools_joined = capture["allowedTools"]
        .as_array()
        .expect("allowedTools array")
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(",");
    assert!(
        allowed_tools_joined.contains("mcp__af_skills__skills_get"),
        "allowedTools must authorize af_skills MCP tools: {allowed_tools_joined}"
    );
}

#[tokio::test]
async fn room_bot_turn_omits_skill_mcp_when_afdesk_b_off_or_no_tools() {
    let tmp = TempDirGuard::new("af-room-skill-mcp-disabled");
    let fake_af = create_fake_af_skill_mcp_bin(&tmp.root);

    let class_b_off_capture = run_room_turn_and_capture(
        &tmp.root.join("class-b-off"),
        &fake_af,
        "read_only_explorer",
        &[("AFDESK_B_OFF", "1")],
    )
    .await;

    let class_b_instructions = class_b_off_capture["instructions"].as_str().unwrap_or("");
    assert!(
        !class_b_instructions.contains("<<<skill-mcp"),
        "AFDESK_B_OFF=1 must not inject <<<skill-mcp index in room turn: {class_b_instructions}"
    );
    assert!(
        class_b_off_capture["mcpServers"]
            .get(SKILL_MCP_SERVER_NAME)
            .is_none(),
        "AFDESK_B_OFF=1 must not attach af_skills MCP server: {}",
        class_b_off_capture["mcpServers"]
    );

    let no_tools_capture =
        run_room_turn_and_capture(&tmp.root.join("no-tools"), &fake_af, "no_tools", &[]).await;

    let no_tools_instructions = no_tools_capture["instructions"].as_str().unwrap_or("");
    assert!(
        !no_tools_instructions.contains("<<<skill-mcp"),
        "NoTools permission must not inject <<<skill-mcp index in room turn: {no_tools_instructions}"
    );
    assert!(
        no_tools_capture["mcpServers"]
            .get(SKILL_MCP_SERVER_NAME)
            .is_none(),
        "NoTools permission must not attach af_skills MCP server: {}",
        no_tools_capture["mcpServers"]
    );
}
