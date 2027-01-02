#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::agent_instructions::{
    ACTIVE_INSTRUCTIONS_CLEARED_LINE, ACTIVE_INSTRUCTIONS_SECTION_HEADER,
    ACTIVE_INSTRUCTIONS_SUPERSEDES_LINE, AUTO_SKILLS_SECTION_HEADER,
    NO_COMMENT_POLICY_SECTION_HEADER, RESPONSE_STYLE_SECTION_HEADER, discover_hooks_with_sources,
    discover_loaded_session_config_with_context,
};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

#[path = "../root_instruction_fallback/mod.rs"]
mod root_instruction_fallback;

const TEST_TOKEN: &str = "c48-project-hooks-compaction-token-0123456789";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-c48-{label}-{}-{seq}-{nanos}",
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
    fs::write(path, body).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod script");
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

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("encode json"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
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
        .to_bytes();
    let parsed = if raw.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&raw)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&raw).into_owned()))
    };
    (status, parsed)
}

async fn spawn_isolated_server(
    root: &Path,
    home_dir: &Path,
    fake_provider_bin: Option<&Path>,
    current_dir: Option<&Path>,
) -> ChildServer {
    spawn_isolated_server_with_env(root, home_dir, fake_provider_bin, current_dir, &[]).await
}

async fn spawn_isolated_server_with_env(
    root: &Path,
    home_dir: &Path,
    fake_provider_bin: Option<&Path>,
    current_dir: Option<&Path>,
    extra_env: &[(&str, &str)],
) -> ChildServer {
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    fs::create_dir_all(&lock_home).expect("lock dir");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(home_dir).expect("home dir");

    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod 0600");

    let bin = env!("CARGO_BIN_EXE_af-desk-server");
    let mut cmd = af_desk_server::git_env::command_std_without_git_env(bin);
    cmd.env("HOME", home_dir)
        .env("AFDESK_MIGRATIONS_DIR", migrations_dir())
        .env_remove("AFDESK_B_OFF")
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            token_path.to_str().expect("utf8 token path"),
            "--lock-home",
            lock_home.to_str().expect("utf8 lock path"),
            "--data-dir",
            data_dir.to_str().expect("utf8 data path"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(provider_bin) = fake_provider_bin {
        cmd.env("AFDESK_TEST_PROVIDER_BIN", provider_bin);
    } else {
        cmd.env_remove("AFDESK_TEST_PROVIDER_BIN")
            .env("PATH", root.join("empty-path"));
        fs::create_dir_all(root.join("empty-path")).expect("empty path dir");
    }
    if let Some(dir) = current_dir {
        cmd.current_dir(dir);
    }
    cmd.envs(extra_env.iter().copied());

    let mut child = cmd.spawn().expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("stdout pipe");
    let mut srv = ChildServer { child, port: 0 };
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "server exited before ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready line");
    srv.port = ready["port"].as_u64().expect("ready port") as u16;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (st, _) = http_req(srv.port, Method::GET, "/api/health", None).await;
        if st == StatusCode::OK {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "server did not become healthy"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    srv
}

async fn wait_for_turns_settled(port: u16, session_id: &str, expected_done: usize) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let (st, snap) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{session_id}/snapshot"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "snapshot: {snap}");
        let done_turns = snap["turns"]
            .as_array()
            .map(|turns| {
                turns
                    .iter()
                    .filter(|t| {
                        !matches!(
                            t["status"].as_str(),
                            Some("running" | "starting" | "queued")
                        )
                    })
                    .count()
            })
            .unwrap_or(0);
        if snap["session"]["status"] == "idle" && done_turns >= expected_done {
            return snap;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {expected_done} turns on {session_id}: {snap}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn wait_for_file(path: &Path) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !path.is_file() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {}",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn write_fake_provider(provider: &str, script_path: &Path, calls_dir: &Path, mode_file: &Path) {
    let dir = calls_dir.display();
    let mode_path = mode_file.display();
    let common_head = format!(
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
         set -eu\n\
         CALLS_DIR=\"{dir}\"\n\
         MODE_FILE=\"{mode_path}\"\n\
         COUNT_FILE=\"$CALLS_DIR/count\"\n\
         SEQ=1\n\
         if [ -f \"$COUNT_FILE\" ]; then\n\
           SEQ=$(( $(cat \"$COUNT_FILE\") + 1 ))\n\
         fi\n\
         echo \"$SEQ\" > \"$COUNT_FILE\"\n\
         MODE=\"normal\"\n\
         if [ -f \"$MODE_FILE\" ]; then\n\
           MODE=$(cat \"$MODE_FILE\")\n\
         fi\n\
         CALL_FILE=\"$CALLS_DIR/call-$SEQ.txt\"\n\
         printf 'CWD=%s\\n' \"$(pwd)\" > \"$CALL_FILE\"\n"
    );
    let body = match provider {
        "claude" => format!(
            "{common_head}\
             printf '%s\\n' \"$@\" >> \"$CALL_FILE\"\n\
             if [ \"$MODE\" = \"slow_compact_interrupt\" ]; then\n\
               printf '{{\"type\":\"system\",\"subtype\":\"compact_boundary\",\"compact_metadata\":{{\"trigger\":\"auto\",\"pre_tokens\":90000}}}}\\n'\n\
               printf '{{\"type\":\"assistant\",\"message\":{{\"id\":\"m-slow-%s\",\"model\":\"claude-sonnet-4-6\",\"content\":[{{\"type\":\"tool_use\",\"id\":\"tu-int-1\",\"name\":\"Edit\",\"input\":{{\"file_path\":\"src/interrupted_work.rs\"}}}}],\"usage\":{{\"input_tokens\":22000,\"output_tokens\":40}}}}}}\\n' \"$SEQ\"\n\
               printf '{{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"tu-int-1\",\"content\":\"edited\"}}]}}}}\\n'\n\
               touch \"$CALLS_DIR/slow-started\"\n\
               sleep 20\n\
               exit 0\n\
             fi\n\
             if [ \"$MODE\" = \"auto_compact_boundary\" ]; then\n\
               printf '{{\"type\":\"system\",\"subtype\":\"compact_boundary\",\"compact_metadata\":{{\"trigger\":\"auto\",\"pre_tokens\":110000}}}}\\n'\n\
               printf '{{\"type\":\"assistant\",\"message\":{{\"id\":\"m-cmp-%s\",\"model\":\"claude-sonnet-4-6\",\"usage\":{{\"input_tokens\":24000,\"output_tokens\":90}}}}}}\\n' \"$SEQ\"\n\
               printf '{{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"cl-c48-1\",\"result\":\"compacted-ok-%s\",\"usage\":{{\"input_tokens\":24000,\"output_tokens\":90}}}}\\n' \"$SEQ\"\n\
               exit 0\n\
             fi\n\
             if [ \"$MODE\" = \"with_file_evidence\" ]; then\n\
               printf '{{\"type\":\"assistant\",\"message\":{{\"id\":\"m-ev-%s\",\"model\":\"claude-sonnet-4-6\",\"content\":[{{\"type\":\"tool_use\",\"id\":\"tu-ev-1\",\"name\":\"Edit\",\"input\":{{\"file_path\":\"src/parser.rs\"}}}}],\"usage\":{{\"input_tokens\":40000,\"output_tokens\":120}}}}}}\\n' \"$SEQ\"\n\
               printf '{{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"tu-ev-1\",\"content\":\"ok\"}}]}}}}\\n'\n\
               printf '{{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"cl-c48-1\",\"result\":\"verified src/parser.rs tests passed\",\"usage\":{{\"input_tokens\":40000,\"output_tokens\":120}}}}\\n'\n\
               exit 0\n\
             fi\n\
             if [ \"$MODE\" = \"normal\" ] || [ \"$MODE\" = \"omit_token_once\" ]; then\n\
               if [ ! -t 0 ]; then\n\
                 IFS= read -r STDIN_LINE && printf 'STDIN=%s\\n' \"$STDIN_LINE\" >> \"$CALL_FILE\" || true\n\
               fi\n\
             fi\n\
             if [ \"$MODE\" = \"omit_token_once\" ]; then\n\
               echo \"normal\" > \"$MODE_FILE\"\n\
               printf '{{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ok-no-token-%s\",\"usage\":{{\"input_tokens\":30000,\"output_tokens\":80}}}}\\n' \"$SEQ\"\n\
               exit 0\n\
             fi\n\
             printf '{{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"cl-c48-1\",\"result\":\"ok-%s\",\"usage\":{{\"input_tokens\":30000,\"output_tokens\":80}}}}\\n' \"$SEQ\"\n"
        ),
        "codex" => format!(
            "{common_head}\
             printf '%s\\n' \"$@\" >> \"$CALL_FILE\"\n\
             if [ \"$MODE\" = \"session_not_found_once\" ]; then\n\
               echo \"normal\" > \"$MODE_FILE\"\n\
               echo \"Error: thread not found\" >&2\n\
               exit 1\n\
             fi\n\
             if [ \"$MODE\" = \"slow_compact_interrupt\" ]; then\n\
               printf '{{\"type\":\"context_compacted\"}}\\n'\n\
               printf '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"fc-int-1\",\"type\":\"file_change\",\"status\":\"completed\",\"changes\":[{{\"path\":\"src/interrupted_work.rs\",\"kind\":\"update\"}}]}}}}\\n'\n\
               touch \"$CALLS_DIR/slow-started\"\n\
               sleep 20\n\
               exit 0\n\
             fi\n\
             if [ \"$MODE\" = \"auto_compact_boundary\" ]; then\n\
               printf '{{\"type\":\"thread.started\",\"thread_id\":\"cx-c48-1\"}}\\n'\n\
               printf '{{\"type\":\"context_compacted\"}}\\n'\n\
               printf '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m-cmp-%s\",\"type\":\"agent_message\",\"text\":\"compacted-ok-%s\"}}}}\\n' \"$SEQ\" \"$SEQ\"\n\
               exit 0\n\
             fi\n\
             if [ \"$MODE\" = \"with_file_evidence\" ]; then\n\
               printf '{{\"type\":\"thread.started\",\"thread_id\":\"cx-c48-1\"}}\\n'\n\
               printf '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"fc-1\",\"type\":\"file_change\",\"status\":\"completed\",\"changes\":[{{\"path\":\"src/parser.rs\",\"kind\":\"update\"}}]}}}}\\n'\n\
               printf '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m-ev-%s\",\"type\":\"agent_message\",\"text\":\"verified src/parser.rs tests passed\"}}}}\\n' \"$SEQ\"\n\
               exit 0\n\
             fi\n\
             printf '{{\"type\":\"thread.started\",\"thread_id\":\"cx-c48-1\"}}\\n'\n\
             printf '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m-%s\",\"type\":\"agent_message\",\"text\":\"ok-%s\"}}}}\\n' \"$SEQ\" \"$SEQ\"\n"
        ),
        "agy" => format!(
            "{common_head}\
             while IFS= read -r line; do\n\
               id=$(printf '%s' \"$line\" | sed -n 's/^{{\"jsonrpc\":\"2.0\",\"id\":\\([0-9]*\\),.*/\\1/p')\n\
               case \"$line\" in\n\
                 *'\"method\":\"initialize\"'*)\n\
                   printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"protocolVersion\":1,\"agentCapabilities\":{{\"loadSession\":true,\"sessionCapabilities\":{{\"resume\":{{}},\"close\":{{}}}}}}}}}}\\n' \"$id\" ;;\n\
                 *'\"method\":\"session/new\"'*|*'\"method\":\"session/resume\"'*|*'\"method\":\"session/load\"'*)\n\
                   printf '%s\\n' \"$line\" >> \"$CALL_FILE\"\n\
                   printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"sessionId\":\"agy-c48-1\",\"configOptions\":[{{\"id\":\"model\",\"currentValue\":\"gemini-2.5-flash\",\"options\":[{{\"value\":\"gemini-2.5-flash\"}},{{\"value\":\"gemini-2.5-pro\"}}]}}]}}}}\\n' \"$id\" ;;\n\
                 *'\"method\":\"session/set_model\"'*|*'\"method\":\"session/set_config_option\"'*)\n\
                   printf '%s\\n' \"$line\" >> \"$CALL_FILE\"\n\
                   printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{}}}}\\n' \"$id\" ;;\n\
                 *'\"method\":\"session/prompt\"'*)\n\
                   printf '%s\\n' \"$line\" >> \"$CALL_FILE\"\n\
                   if [ \"$MODE\" = \"slow_compact_interrupt\" ]; then\n\
                     touch \"$CALLS_DIR/slow-started\"\n\
                     sleep 20\n\
                     exit 0\n\
                   fi\n\
                   printf '{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"sessionId\":\"agy-c48-1\",\"update\":{{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{{\"type\":\"text\",\"text\":\"verified src/parser.rs ok\"}}}}}}}}\\n'\n\
                   printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"stopReason\":\"end_turn\"}}}}\\n' \"$id\" ;;\n\
                 *'\"method\":\"session/close\"'*)\n\
                   printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{}}}}\\n' \"$id\"\n\
                   exit 0 ;;\n\
                 *'\"id\":'*)\n\
                   printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{}}}}\\n' \"$id\" ;;\n\
               esac\n\
             done\n"
        ),
        other => panic!("unsupported provider {other}"),
    };
    write_executable(script_path, &body);
}

fn read_captured_turn_text(provider: &str, capture_path: &Path) -> String {
    let raw = fs::read_to_string(capture_path).expect("read captured call");
    if provider != "agy" {
        return raw;
    }
    let mut parts = Vec::new();
    for line in raw.lines() {
        if let Ok(msg) = serde_json::from_str::<Value>(line) {
            if let Some(prompt_text) = msg.pointer("/params/prompt/0/text").and_then(Value::as_str)
            {
                parts.push(prompt_text.to_string());
            } else {
                parts.push(line.to_string());
            }
        } else {
            parts.push(line.to_string());
        }
    }
    parts.join("\n")
}

#[tokio::test]
async fn two_same_name_projects_isolate_instructions_agents_hooks_and_placeholder_cwd_across_providers()
 {
    let root = unique_temp_dir("twin-projects");
    let home = root.join("home");
    let host_cwd = root.join("host-cwd");
    let proj_a = root.join("proj-a");
    let proj_b = root.join("proj-b");
    let proj_a_skill_dir = proj_a.join(".claude/skills/alpha-ro-skill");
    let proj_a_skill_file = proj_a_skill_dir.join("SKILL.md");
    let hook_side_effect_marker = root.join("hook-must-not-run.marker");

    for dir in [
        home.join(".claude"),
        host_cwd.join(".claude"),
        proj_a.join(".agent-flow"),
        proj_a.join(".claude/agents"),
        proj_a_skill_dir.clone(),
        proj_a.join(".codex/agents"),
        proj_b.join(".agent-flow"),
        proj_b.join(".claude/agents"),
        proj_b.join(".codex/agents"),
    ] {
        fs::create_dir_all(&dir).expect("mkdir");
    }

    fs::write(
        &proj_a_skill_file,
        "---\nname: alpha-ro-skill\ndescription: Alpha read-only skill fixture\n---\nAlpha skill body\n",
    )
    .expect("write proj_a claude skill");
    fs::write(
        proj_a.join(".agent-flow/INSTRUCTIONS.md"),
        "ALPHA_ONLY_RULE_7741\n",
    )
    .expect("write proj_a instructions");
    fs::write(
        proj_b.join(".agent-flow/INSTRUCTIONS.md"),
        "BETA_ONLY_RULE_9982\n",
    )
    .expect("write proj_b instructions");

    fs::write(
        proj_a.join(".claude/agents/reviewer.md"),
        "---\nname: reviewer\ndescription: Alpha reviewer\n---\nAlpha agent body\n",
    )
    .expect("write proj_a claude agent");
    fs::write(
        proj_b.join(".claude/agents/reviewer.md"),
        "---\nname: reviewer\ndescription: Beta reviewer\n---\nBeta agent body\n",
    )
    .expect("write proj_b claude agent");
    fs::write(
        proj_a.join(".codex/agents/reviewer.toml"),
        "name = \"reviewer\"\ninstructions = \"Alpha codex agent\"\n",
    )
    .expect("write proj_a codex agent");
    fs::write(
        proj_b.join(".codex/agents/reviewer.toml"),
        "name = \"reviewer\"\ninstructions = \"Beta codex agent\"\n",
    )
    .expect("write proj_b codex agent");

    fs::write(
        home.join(".claude/settings.json"),
        json!({
            "disableAllHooks": true,
            "hooks": {
                "PreToolUse": [{
                    "matcher": "Bash",
                    "hooks": [{
                        "type": "command",
                        "command": format!("touch {}", hook_side_effect_marker.display())
                    }]
                }]
            }
        })
        .to_string(),
    )
    .expect("write user hooks");

    fs::write(
        host_cwd.join(".claude/settings.json"),
        json!({
            "hooks": {
                "PreToolUse": [{
                    "matcher": "Bash",
                    "hooks": [{ "type": "command", "command": "echo HOST_CWD_LEAK_HOOK" }]
                }]
            }
        })
        .to_string(),
    )
    .expect("write host cwd hooks");

    fs::write(
        proj_a.join(".claude/settings.json"),
        json!({
            "disableAllHooks": false,
            "hooks": {
                "PreToolUse": [{
                    "matcher": "Edit",
                    "hooks": [
                        { "type": "command", "command": "echo alpha-proj-first" },
                        { "type": "command", "command": "echo alpha-proj-second" }
                    ]
                }],
                "PostToolUse": [{
                    "matcher": "Write",
                    "hooks": [{ "type": "command", "command": "echo alpha-post-hook" }]
                }]
            }
        })
        .to_string(),
    )
    .expect("write proj_a hooks");

    fs::write(
        proj_a.join(".claude/settings.local.json"),
        json!({
            "hooks": {
                "PreToolUse": [{
                    "matcher": "Bash",
                    "hooks": [{ "type": "command", "command": "echo alpha-local-hook" }]
                }]
            }
        })
        .to_string(),
    )
    .expect("write proj_a local hooks");

    fs::write(
        proj_b.join(".claude/settings.json"),
        json!({
            "hooks": {
                "PreToolUse": [{
                    "matcher": "Bash",
                    "hooks": [{ "type": "command", "command": "echo beta-proj-secret" }]
                }]
            }
        })
        .to_string(),
    )
    .expect("write proj_b hooks");

    fs::write(
        proj_b.join(".claude/settings.local.json"),
        json!({ "disableAllHooks": true }).to_string(),
    )
    .expect("write proj_b local hooks");

    let loaded_placeholder_cwd = discover_loaded_session_config_with_context(
        &root.join("data"),
        &home,
        Some(&proj_a),
        Some("proj-a-id"),
        "sess-placeholder",
        Some("."),
        "claude",
    );
    assert_eq!(
        loaded_placeholder_cwd["cwd"].as_str(),
        Some(proj_a.display().to_string().as_str()),
        "placeholder '.' cwd must defer to project_dir: {loaded_placeholder_cwd}"
    );
    let placeholder_hooks_text = loaded_placeholder_cwd["hooks"].to_string();
    assert!(placeholder_hooks_text.contains("alpha-proj-first"));
    assert!(!placeholder_hooks_text.contains("HOST_CWD_LEAK_HOOK"));
    assert!(!placeholder_hooks_text.contains("beta-proj-secret"));
    assert_eq!(
        loaded_placeholder_cwd["hooks"]["disabledBy"],
        Value::Null,
        "project disableAllHooks:false must override user disableAllHooks:true"
    );

    let proj_a_hooks_direct =
        discover_hooks_with_sources(&home, Some(&proj_a), Some(&proj_a), Some("proj-a-id"));
    let ordered_commands: Vec<&str> = proj_a_hooks_direct["hooks"]
        .as_array()
        .expect("hooks array")
        .iter()
        .filter_map(|h| h["handler"]["command"].as_str())
        .collect();
    assert_eq!(
        ordered_commands.len(),
        5,
        "expected user(1) + project(3) + local(1) hooks: {ordered_commands:?}"
    );
    assert!(ordered_commands[0].contains("hook-must-not-run.marker"));
    assert_eq!(ordered_commands[1], "echo alpha-post-hook");
    assert_eq!(ordered_commands[2], "echo alpha-proj-first");
    assert_eq!(ordered_commands[3], "echo alpha-proj-second");
    assert_eq!(ordered_commands[4], "echo alpha-local-hook");

    let root = &root;
    let home = &home;
    let host_cwd = &host_cwd;
    let proj_a = &proj_a;
    let proj_b = &proj_b;
    let proj_a_skill_dir = &proj_a_skill_dir;
    let proj_a_skill_file = &proj_a_skill_file;
    futures_util::future::join_all(["claude", "codex", "agy"].into_iter().map(
        |provider| async move {
            let srv_root = root.join(format!("srv-{provider}"));
            let calls_dir = srv_root.join("calls");
            fs::create_dir_all(&calls_dir).expect("calls dir");
            let mode_file = srv_root.join("mode.txt");
            fs::write(&mode_file, "normal").expect("mode file");
            let fake_cli = srv_root.join(format!("fake-{provider}"));
            write_fake_provider(provider, &fake_cli, &calls_dir, &mode_file);

            let srv = spawn_isolated_server(&srv_root, home, Some(&fake_cli), Some(host_cwd)).await;

            let (st, pa) = http_req(
                srv.port,
                Method::POST,
                "/api/projects",
                Some(json!({ "name": "SharedNameProject", "path": proj_a.display().to_string() })),
            )
            .await;
            assert_eq!(st, StatusCode::CREATED, "{pa}");
            let pid_a = pa["project"]["id"].as_str().expect("pid_a").to_string();

            let (st, pb) = http_req(
                srv.port,
                Method::POST,
                "/api/projects",
                Some(json!({ "name": "SharedNameProject", "path": proj_b.display().to_string() })),
            )
            .await;
            assert_eq!(st, StatusCode::CREATED, "{pb}");
            let pid_b = pb["project"]["id"].as_str().expect("pid_b").to_string();

            let (st, sa) = http_req(
                srv.port,
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "projectId": pid_a,
                    "provider": provider,
                    "role": "agent",
                    "text": "Run project A check",
                    "cwd": proj_a.display().to_string()
                })),
            )
            .await;
            assert_eq!(st, StatusCode::CREATED, "{provider}: {sa}");
            let sid_a = sa["sessionId"].as_str().expect("sid_a").to_string();
            wait_for_turns_settled(srv.port, &sid_a, 1).await;

            let (st, sb) = http_req(
                srv.port,
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "projectId": pid_b,
                    "provider": provider,
                    "role": "agent",
                    "text": "Run project B check",
                    "cwd": proj_b.display().to_string()
                })),
            )
            .await;
            assert_eq!(st, StatusCode::CREATED, "{provider}: {sb}");
            let sid_b = sb["sessionId"].as_str().expect("sid_b").to_string();
            wait_for_turns_settled(srv.port, &sid_b, 1).await;

            let call_a = read_captured_turn_text(provider, &calls_dir.join("call-1.txt"));
            let call_b = read_captured_turn_text(provider, &calls_dir.join("call-2.txt"));
            assert!(
                call_a.contains("ALPHA_ONLY_RULE_7741") && !call_a.contains("BETA_ONLY_RULE_9982"),
                "{provider}: project A must receive only A instructions: {call_a}"
            );
            assert!(
                call_b.contains("BETA_ONLY_RULE_9982") && !call_b.contains("ALPHA_ONLY_RULE_7741"),
                "{provider}: project B must receive only B instructions: {call_b}"
            );

            let (st, loaded_a) = http_req(
                srv.port,
                Method::GET,
                &format!("/api/sessions/{sid_a}/agent-config/loaded"),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{loaded_a}");
            let loaded_a_str = loaded_a.to_string();
            assert!(!loaded_a_str.contains(&proj_b.display().to_string()));
            if provider == "claude" {
                assert!(loaded_a["hooks"].is_object());
                assert_eq!(loaded_a["hooks"]["disabledBy"], Value::Null);
                assert!(loaded_a_str.contains("Alpha reviewer"));
                assert!(!loaded_a_str.contains("Beta reviewer"));
                assert!(!loaded_a_str.contains("HOST_CWD_LEAK_HOOK"));
            } else {
                assert!(
                    loaded_a["hooks"].is_object(),
                    "{provider}: expected provider hook object: {loaded_a}"
                );
                assert!(
                    loaded_a["hooks"]["sources"]
                        .as_array()
                        .expect("provider hook sources")
                        .iter()
                        .all(|s| s["provider"] == provider),
                    "{provider}: must contain only its own hook sources: {loaded_a}"
                );
                assert!(
                    !loaded_a_str.contains("alpha-proj-first")
                        && !loaded_a_str.contains("HOST_CWD_LEAK_HOOK"),
                    "{provider}: non-Claude provider must not fabricate Claude hooks"
                );
            }

            let (st, hooks_a) = http_req(
                srv.port,
                Method::GET,
                &format!("/api/agent-config/hooks?projectId={pid_a}"),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK);
            assert_eq!(hooks_a["disabledBy"], Value::Null);
            assert!(!hooks_a.to_string().contains("beta-proj-secret"));

            let (st, hooks_b) = http_req(
                srv.port,
                Method::GET,
                &format!("/api/agent-config/hooks?projectId={pid_b}"),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK);
            assert_eq!(
                hooks_b["disabledBy"],
                proj_b
                    .join(".claude/settings.local.json")
                    .display()
                    .to_string()
            );
            assert!(!hooks_b.to_string().contains("alpha-proj-first"));

            let skills_url = format!("/api/agent-config/skills?projectId={pid_a}");
            let (st, skills_a) = http_req(srv.port, Method::GET, &skills_url, None).await;
            assert_eq!(st, StatusCode::OK, "{skills_a}");
            let has_skill = skills_a["skills"]
                .as_array()
                .expect("skills array")
                .iter()
                .any(|s| s["name"] == "alpha-ro-skill" && s["scope"] == "project");
            assert!(has_skill, "seeded project A skill missing: {skills_a}");

            let before_settings = fs::read_to_string(proj_a.join(".claude/settings.json")).unwrap();
            let before_skill = fs::read(proj_a_skill_file).unwrap();
            for path in [
                "/api/agent-config/hooks",
                "/api/agent-config/hooks/diff",
                "/api/agent-config/skills",
                "/api/agent-config/skills/diff",
            ] {
                let (st_mut, mut_body) = http_req(
                    srv.port,
                    Method::POST,
                    path,
                    Some(json!({ "action": "delete", "projectId": pid_a })),
                )
                .await;
                assert_eq!(st_mut, StatusCode::NOT_IMPLEMENTED, "{path}: {mut_body}");
                assert_eq!(mut_body["error"]["code"], "read_only_config", "{path}");
            }
            assert_eq!(
                fs::read_to_string(proj_a.join(".claude/settings.json")).unwrap(),
                before_settings,
                "read-only hook endpoints must cause zero file mutations"
            );
            assert_eq!(fs::read(proj_a_skill_file).unwrap(), before_skill);
            assert_eq!(
                fs::read_dir(proj_a.join(".claude/skills")).unwrap().count(),
                1
            );
            assert_eq!(fs::read_dir(proj_a_skill_dir).unwrap().count(), 1);
        },
    ))
    .await;

    assert!(
        !hook_side_effect_marker.exists(),
        "read-only hook discovery/guidance must never execute hook commands"
    );

    let _ = fs::remove_dir_all(root);
}

async fn run_project_session(
    port: u16,
    provider: &str,
    role: &str,
    project_id: &str,
    cwd: &Path,
) -> (String, Value) {
    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "provider": provider,
            "role": role,
            "text": "Check the project",
            "cwd": cwd.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{provider} {role}: {created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    let snap = wait_for_turns_settled(port, &sid, 1).await;
    (sid, snap)
}

fn assert_ran_at_real_location(provider: &str, call_file: &Path, real: &Path, link: &Path) {
    let raw = fs::read_to_string(call_file).expect("captured call");
    let real = real.display().to_string();
    let ran_in = raw.lines().find_map(|line| line.strip_prefix("CWD="));
    assert_eq!(ran_in, Some(real.as_str()), "{provider}: {raw}");
    let opened_in: Vec<String> = raw
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|msg| {
            msg.pointer("/params/cwd")?
                .as_str()
                .map(ToString::to_string)
        })
        .collect();
    assert_eq!(opened_in.is_empty(), provider != "agy", "{provider}: {raw}");
    assert!(
        opened_in.iter().all(|cwd| *cwd == real),
        "{provider}: {opened_in:?}"
    );
    assert!(
        !raw.contains(&link.display().to_string()),
        "{provider}: the linked path must not reach the CLI: {raw}"
    );
}

async fn assert_exposure_failure_blocks_launch(
    port: u16,
    provider: &str,
    project_id: &str,
    app_link: &Path,
    srv_root: &Path,
    calls_dir: &Path,
) {
    let call_count = || {
        fs::read_to_string(calls_dir.join("count"))
            .unwrap()
            .trim()
            .parse::<usize>()
            .unwrap()
    };
    let (blocked_sid, initial) =
        run_project_session(port, provider, "agent", project_id, app_link).await;
    assert_eq!(initial["turns"][0]["status"], "completed");
    let full_log = af_desk_server::agent_instructions::session_skill_receipts_path(
        &srv_root.join("data"),
        &blocked_sid,
    )
    .with_extension("project-exposures.jsonl");
    fs::write(&full_log, vec![b' '; 512 * 1024]).expect("fill exposure log");
    let before = call_count();
    let url = format!("/api/sessions/{blocked_sid}/messages");
    let (st, sent) = http_req(
        port,
        Method::POST,
        &url,
        Some(json!({"text": "/skill:linked-skill fail before launch"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    let failed = wait_for_turns_settled(port, &blocked_sid, 2).await;
    assert_eq!(failed["turns"][1]["status"], "failed", "{failed}");
    assert!(
        failed
            .to_string()
            .contains("project_skills_exposure_persist_failed"),
        "{failed}"
    );
    assert_eq!(
        call_count(),
        before,
        "failed persistence must block CLI launch"
    );
    fs::remove_file(full_log).unwrap();
    let (st, sent) = http_req(
        port,
        Method::POST,
        &url,
        Some(json!({"text": "Continue after failure"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    let recovered = wait_for_turns_settled(port, &blocked_sid, 3).await;
    assert_eq!(recovered["turns"][2]["status"], "completed", "{recovered}");
    assert!(
        !read_captured_turn_text(
            provider,
            &calls_dir.join(format!("call-{}.txt", before + 1))
        )
        .contains("--resume")
    );
}

#[tokio::test]
async fn linked_project_folders_get_instructions_and_skills_while_links_inside_stay_blocked() {
    let root = fs::canonicalize(unique_temp_dir("linked-project")).expect("canonical root");
    let home = root.join("home");
    let real = root.join("disk/app");
    let leaky = root.join("disk/leaky");
    let outside = root.join("outside");
    for project in [&real, &leaky, &outside] {
        fs::create_dir_all(project.join(".agent-flow")).expect("mkdir project");
        fs::write(
            project.join("Cargo.toml"),
            "[package]\nname = \"linked\"\nversion = \"0.1.0\"\n",
        )
        .expect("write manifest");
    }
    let rules = |project: &Path| project.join(".agent-flow/INSTRUCTIONS.md");
    fs::write(rules(&real), "LINKED_PROJECT_RULE_3305\n").expect("project rule");
    let skill_dir = real.join(".agent-flow/skills/linked-skill");
    fs::create_dir_all(&skill_dir).expect("project skill dir");
    fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: linked-skill\ndescription: Linked project skill\n---\nLINKED_PROJECT_SKILL_3305\n",
    )
    .expect("project skill");
    fs::write(rules(&outside), "OUTSIDE_RULE_9914\n").expect("outside rule");
    std::os::unix::fs::symlink(rules(&outside), rules(&leaky)).expect("rule link");
    std::os::unix::fs::symlink(&outside, real.join("link-out")).expect("inner link");
    let app_link = root.join("app");
    let leaky_link = root.join("leaky");
    std::os::unix::fs::symlink(&real, &app_link).expect("project link");
    std::os::unix::fs::symlink(&leaky, &leaky_link).expect("leaky link");

    let root = &root;
    let home = &home;
    let real = &real;
    let app_link = &app_link;
    let leaky_link = &leaky_link;
    futures_util::future::join_all(
        [
            ("claude", true, true, true),
            ("codex", true, false, false),
            ("agy", false, false, false),
        ]
        .into_iter()
        .map(|(provider, runs_pm, rejects_inner_link, omit_token)| async move {
            let srv_root = root.join(format!("srv-{provider}"));
            let calls_dir = srv_root.join("calls");
            fs::create_dir_all(&calls_dir).expect("calls dir");
            let mode_file = srv_root.join("mode.txt");
            fs::write(&mode_file, "normal").expect("mode file");
            let fake_cli = srv_root.join(format!("fake-{provider}"));
            write_fake_provider(provider, &fake_cli, &calls_dir, &mode_file);
            let srv = spawn_isolated_server(&srv_root, home, Some(&fake_cli), None).await;
            let call_file = |n: usize| calls_dir.join(format!("call-{n}.txt"));
            let call_count = || {
                fs::read_to_string(calls_dir.join("count"))
                    .map_or(0, |raw| raw.trim().parse::<usize>().expect("call count"))
            };

            let mut project_ids = Vec::new();
            for link in [app_link, leaky_link] {
                let (st, created) = http_req(
                    srv.port,
                    Method::POST,
                    "/api/projects",
                    Some(json!({ "name": "Linked", "path": link.display().to_string() })),
                )
                .await;
                assert_eq!(st, StatusCode::CREATED, "{created}");
                assert_eq!(
                    created["project"]["path"].as_str(),
                    link.to_str(),
                    "the registered path must stay as the user gave it"
                );
                project_ids.push(created["project"]["id"].as_str().expect("pid").to_string());
            }

            let (pre_st, pre_cmds) = http_req(
                srv.port,
                Method::GET,
                &format!("/api/projects/{}/commands", project_ids[0]),
                None,
            )
            .await;
            assert_eq!(pre_st, StatusCode::OK, "{provider}: {pre_cmds}");
            assert!(
                !pre_cmds
                    .as_array()
                    .expect("commands array")
                    .iter()
                    .any(|c| c["name"] == "linked-skill"),
                "{provider}: unapproved linked-skill must be hidden before approval: {pre_cmds}"
            );
            let (cfg_st, cfg_json) = http_req(
                srv.port,
                Method::GET,
                &format!("/api/agent-config/skills?projectId={}", project_ids[0]),
                None,
            )
            .await;
            assert_eq!(cfg_st, StatusCode::OK, "{provider}: {cfg_json}");
            let approval = cfg_json["projectTrust"]["candidates"]
                .as_array()
                .expect("candidates")
                .iter()
                .find(|c| c["approval"]["slug"] == "linked-skill")
                .expect("linked-skill candidate")["approval"]
                .clone();
            let (patch_st, patch_json) = http_req(
                srv.port,
                Method::PATCH,
                "/api/settings",
                Some(json!({
                    "projects": {
                        (&project_ids[0]): {
                            "approvedSkills": [approval],
                            "approvedSkillsVersion": 0
                        }
                    }
                })),
            )
            .await;
            assert_eq!(patch_st, StatusCode::OK, "{provider}: {patch_json}");
            let (post_st, post_cmds) = http_req(
                srv.port,
                Method::GET,
                &format!("/api/projects/{}/commands", project_ids[0]),
                None,
            )
            .await;
            assert_eq!(post_st, StatusCode::OK, "{provider}: {post_cmds}");
            assert!(
                post_cmds
                    .as_array()
                    .expect("commands array")
                    .iter()
                    .any(|c| c["name"] == "linked-skill"),
                "{provider}: approved linked-skill must appear in /commands: {post_cmds}"
            );

            let (sid, snap) =
                run_project_session(srv.port, provider, "agent", &project_ids[0], app_link).await;
            assert_eq!(
                snap["turns"][0]["status"], "completed",
                "{provider}: {snap}"
            );
            assert_ran_at_real_location(provider, &call_file(1), real, app_link);
            let first = read_captured_turn_text(provider, &call_file(1));
            assert!(
                first.contains("LINKED_PROJECT_RULE_3305"),
                "{provider}: {first}"
            );
            assert!(
                !first.contains("LINKED_PROJECT_SKILL_3305"),
                "{provider}: {first}"
            );
            let exposure_file = af_desk_server::agent_instructions::session_skill_receipts_path(
                &srv_root.join("data"),
                &sid,
            )
            .with_extension("project-exposures.jsonl");
            assert!(!exposure_file.exists());

            if omit_token {
                fs::write(&mode_file, "omit_token_once").expect("set omit_token_once");
            }
            let (st, sent) = http_req(
                srv.port,
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({ "text": "/skill:linked-skill Continue the check" })),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{provider}: {sent}");
            let snap = wait_for_turns_settled(srv.port, &sid, 2).await;
            assert_eq!(
                snap["turns"][1]["status"], "completed",
                "{provider}: {snap}"
            );
            assert_ran_at_real_location(provider, &call_file(2), real, app_link);
            let second_prompt = read_captured_turn_text(provider, &call_file(2));
            assert!(
                second_prompt.contains(AUTO_SKILLS_SECTION_HEADER)
                    && second_prompt.contains("LINKED_PROJECT_SKILL_3305"),
                "{provider}: {second_prompt}"
            );
            assert_eq!(fs::read_to_string(&mode_file).unwrap().trim(), "normal");
            let second = fs::read_to_string(call_file(2)).expect("second call");
            match provider {
                "claude" => assert!(
                    second.contains("--resume"),
                    "claude turn 2 before revoke must resume without symlink false reseed: {second}"
                ),
                "codex" => assert!(
                    second.lines().any(|line| line == "resume"),
                    "codex turn 2 before revoke must resume without symlink false reseed: {second}"
                ),
                "agy" => assert!(
                    second.contains("\"method\":\"session/resume\"")
                        || second.contains("\"method\":\"session/load\""),
                    "agy turn 2 before revoke must resume without symlink false reseed: {second}"
                ),
                _ => {}
            }

            let (revoke_st, revoke_json) = http_req(
                srv.port,
                Method::PATCH,
                "/api/settings",
                Some(json!({
                    "projects": {
                        (&project_ids[0]): {
                            "approvedSkills": [],
                            "approvedSkillsVersion": 1
                        }
                    }
                })),
            )
            .await;
            assert_eq!(revoke_st, StatusCode::OK, "{provider}: {revoke_json}");
            let (st, sent) = http_req(
                srv.port,
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({ "text": "Check after revoke" })),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{provider}: {sent}");
            let snap = wait_for_turns_settled(srv.port, &sid, 3).await;
            assert_eq!(
                snap["turns"][2]["status"], "completed",
                "{provider}: {snap}"
            );
            assert_ran_at_real_location(provider, &call_file(3), real, app_link);
            let third = fs::read_to_string(call_file(3)).expect("third call");
            match provider {
                "claude" => assert!(
                    !third.contains("--resume"),
                    "claude turn 3 after revoke must reseed (even after omitted token): {third}"
                ),
                "codex" => assert!(
                    !third.lines().any(|line| line == "resume"),
                    "codex turn 3 after revoke must reseed: {third}"
                ),
                "agy" => assert!(
                    third.contains("\"method\":\"session/new\"")
                        && !third.contains("\"method\":\"session/resume\"")
                        && !third.contains("\"method\":\"session/load\""),
                    "agy turn 3 after revoke must reseed: {third}"
                ),
                _ => {}
            }

            if omit_token {
                let (st, reapproved) = http_req(
                    srv.port,
                    Method::PATCH,
                    "/api/settings",
                    Some(json!({"projects": {(&project_ids[0]): {
                        "approvedSkills": [approval], "approvedSkillsVersion": 2
                    }}})),
                ).await;
                assert_eq!(st, StatusCode::OK, "{reapproved}");
                assert_exposure_failure_blocks_launch(srv.port, provider, &project_ids[0], app_link, &srv_root, &calls_dir).await;
            }

            let before = call_count();
            let (_, snap) =
                run_project_session(srv.port, provider, "agent", &project_ids[1], leaky_link).await;
            assert_eq!(
                snap["turns"][0]["status"], "completed",
                "{provider}: {snap}"
            );
            let linked_rule = read_captured_turn_text(provider, &call_file(before + 1));
            assert!(
                !linked_rule.contains("OUTSIDE_RULE_9914"),
                "{provider}: a linked instruction file must not be followed: {linked_rule}"
            );

            let before = call_count();
            let (_, snap) = run_project_session(
                srv.port,
                provider,
                "agent",
                &project_ids[0],
                &app_link.join("link-out"),
            )
            .await;
            if rejects_inner_link {
                assert_eq!(snap["turns"][0]["status"], "failed", "{provider}: {snap}");
                assert!(
                    snap.to_string().contains("claude_isolation_path_rejected"),
                    "{provider}: {snap}"
                );
                assert_eq!(call_count(), before, "{provider}: the CLI must not start");
            } else {
                let inner = read_captured_turn_text(provider, &call_file(before + 1));
                assert!(
                    inner.contains("LINKED_PROJECT_RULE_3305")
                        && !inner.contains("OUTSIDE_RULE_9914"),
                    "{provider}: only the project's own rule may be loaded: {inner}"
                );
            }

            if runs_pm {
                let before = call_count();
                let (_, snap) =
                    run_project_session(srv.port, provider, "pm", &project_ids[0], app_link).await;
                assert_eq!(
                    snap["turns"][0]["status"], "completed",
                    "{provider}: {snap}"
                );
                let pm = read_captured_turn_text(provider, &call_file(before + 1));
                assert!(pm.contains("LINKED_PROJECT_RULE_3305"), "{provider}: {pm}");
                assert!(
                    pm.contains(&real.display().to_string())
                        && !pm.contains(&app_link.display().to_string()),
                    "{provider}: the PM must read the project at its real location: {pm}"
                );
            }
        }),
    )
    .await;

    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn deleted_instructions_agents_and_hooks_are_never_injected_across_all_three_providers() {
    let root = unique_temp_dir("deleted-config");
    let home = root.join("home");
    fs::create_dir_all(home.join(".claude")).expect("mkdir home");

    let root = &root;
    let home = &home;
    futures_util::future::join_all(
        ["claude", "codex", "agy"]
            .into_iter()
            .map(|provider| async move {
                let srv_root = root.join(format!("srv-{provider}"));
                let proj = srv_root.join("proj");
        let calls_dir = srv_root.join("calls");
        fs::create_dir_all(proj.join(".agent-flow")).expect("mkdir af");
        fs::create_dir_all(proj.join(".claude/agents")).expect("mkdir agents");
        fs::create_dir_all(&calls_dir).expect("mkdir calls");

        fs::write(
            proj.join(".agent-flow/INSTRUCTIONS.md"),
            "TEMP_RULE_DELETE_ME_551\n",
        )
        .expect("write instructions");
        fs::write(
            proj.join(".claude/agents/temp-agent.md"),
            "---\nname: temp-agent\ndescription: Ephemeral\n---\nBody\n",
        )
        .expect("write agent");
        fs::write(
            proj.join(".claude/settings.local.json"),
            json!({ "disableAllHooks": true }).to_string(),
        )
        .expect("write local hooks");

        let mode_file = srv_root.join("mode.txt");
        fs::write(&mode_file, "normal").expect("write mode");
        let fake_cli = srv_root.join(format!("fake-{provider}"));
        write_fake_provider(provider, &fake_cli, &calls_dir, &mode_file);

        let srv = spawn_isolated_server(&srv_root, home, Some(&fake_cli), None).await;

        let (st, proj_resp) = http_req(
            srv.port,
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "DeleteScopeProj", "path": proj.display().to_string() })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{proj_resp}");
        let pid = proj_resp["project"]["id"].as_str().unwrap().to_string();

        let (st, created) = http_req(
            srv.port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "provider": provider,
                "role": "agent",
                "text": "Turn 1 with temp instructions",
                "cwd": proj.display().to_string()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{provider}: {created}");
        let sid = created["sessionId"].as_str().unwrap().to_string();
        wait_for_turns_settled(srv.port, &sid, 1).await;

        let turn1 = read_captured_turn_text(provider, &calls_dir.join("call-1.txt"));
        assert!(
            turn1.contains("TEMP_RULE_DELETE_ME_551"),
            "{provider}: turn 1 must carry project instructions: {turn1}"
        );

        let (st, del_inst) = http_req(
            srv.port,
            Method::DELETE,
            &format!("/api/agent-config/file?root=agentflow&path=INSTRUCTIONS.md&projectId={pid}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{del_inst}");
        assert_eq!(del_inst["deleted"], true);

        let (st, del_agent) = http_req(
            srv.port,
            Method::DELETE,
            &format!(
                "/api/agent-config/file?root=project&path=.claude/agents/temp-agent.md&projectId={pid}"
            ),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{del_agent}");
        assert_eq!(del_agent["deleted"], true);
        fs::remove_file(proj.join(".claude/settings.local.json")).expect("remove local hooks");

        let (st, loaded) = http_req(
            srv.port,
            Method::GET,
            &format!("/api/sessions/{sid}/agent-config/loaded"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(
            !loaded.to_string().contains("temp-agent"),
            "{provider}: deleted subagent must not appear in loaded config: {loaded}"
        );
        if provider == "claude" {
            assert_eq!(loaded["hooks"]["disabledBy"], Value::Null);
        }

        let (st, _) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "Turn 2 resumed after delete" })),
        )
        .await;
        assert!(st.is_success());
        wait_for_turns_settled(srv.port, &sid, 2).await;

        let turn2 = read_captured_turn_text(provider, &calls_dir.join("call-2.txt"));
        assert!(
            !turn2.contains("TEMP_RULE_DELETE_ME_551"),
            "{provider}: deleted instructions must never be injected on resumed turn 2: {turn2}"
        );
        if provider != "claude" {
            assert!(
                turn2.contains(ACTIVE_INSTRUCTIONS_SECTION_HEADER)
                    && turn2.contains(ACTIVE_INSTRUCTIONS_CLEARED_LINE),
                "{provider}: resumed turn 2 must notify cleared instructions without leaking text: {turn2}"
            );
        }

        let (st, _) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "Turn 3 resumed steady" })),
        )
        .await;
        assert!(st.is_success());
        wait_for_turns_settled(srv.port, &sid, 3).await;

        let turn3 = read_captured_turn_text(provider, &calls_dir.join("call-3.txt"));
        assert!(turn3.contains("Turn 3 resumed steady"), "{turn3}");
        assert!(!turn3.contains("TEMP_RULE_DELETE_ME_551"));
        assert!(
            !turn3.contains(ACTIVE_INSTRUCTIONS_CLEARED_LINE),
            "{provider}: cleared notice must not repeat on steady turn 3: {turn3}"
        );

        let (st, cmp) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/compact"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{cmp}");

        let (st, _) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "Turn 4 after compact" })),
        )
        .await;
        assert!(st.is_success());
        wait_for_turns_settled(srv.port, &sid, 4).await;

        let turn4 = read_captured_turn_text(provider, &calls_dir.join("call-4.txt"));
        assert!(turn4.contains("Turn 4 after compact"), "{turn4}");
        assert!(
            !turn4.contains("TEMP_RULE_DELETE_ME_551"),
            "{provider}: deleted instructions must never return after compact: {turn4}"
        );
            }),
    )
    .await;

    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn compaction_model_change_cancel_and_resume_preserve_instructions_permissions_evidence_and_work_items()
 {
    let root = unique_temp_dir("lifecycle-matrix");
    let home = root.join("home");
    fs::create_dir_all(home.join(".claude")).expect("mkdir home");

    let root = &root;
    let home = &home;
    futures_util::future::join_all(
        [
            ("claude", "read_only", "claude-opus-4-6"),
            ("codex", "read_only", "gpt-5.4"),
            ("agy", "supervised", "gemini-2.5-pro"),
        ]
        .into_iter()
        .map(|(provider, initial_autonomy, model_v2)| async move {
            let srv_root = root.join(format!("srv-{provider}"));
            let data_dir = srv_root.join("data");
            let proj = srv_root.join("proj");
            let calls_dir = srv_root.join("calls");
            fs::create_dir_all(&data_dir).expect("mkdir data");
            fs::create_dir_all(proj.join(".agent-flow")).expect("mkdir af");
            fs::create_dir_all(&calls_dir).expect("mkdir calls");

            fs::write(data_dir.join("INSTRUCTIONS.md"), "GLOBAL_KEEP_4810\n").expect("global inst");
            fs::write(
                proj.join(".agent-flow/INSTRUCTIONS.md"),
                "KEEP_AFTER_COMPACT_4810\n",
            )
            .expect("proj inst");

            let mode_file = srv_root.join("mode.txt");
            fs::write(&mode_file, "with_file_evidence").expect("mode");
            let fake_cli = srv_root.join(format!("fake-{provider}"));
            write_fake_provider(provider, &fake_cli, &calls_dir, &mode_file);

            let srv = spawn_isolated_server(&srv_root, home, Some(&fake_cli), None).await;

            let (st, proj_resp) = http_req(
                srv.port,
                Method::POST,
                "/api/projects",
                Some(json!({
                    "name": "LifecycleProj",
                    "path": proj.display().to_string(),
                    "noCommentPolicy": true
                })),
            )
            .await;
            assert_eq!(st, StatusCode::CREATED, "{proj_resp}");
            let pid = proj_resp["project"]["id"].as_str().unwrap().to_string();

            let (st, created) = http_req(
                srv.port,
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "projectId": pid,
                    "provider": provider,
                    "role": "agent",
                    "autonomy": initial_autonomy,
                    "cwd": proj.display().to_string()
                })),
            )
            .await;
            assert_eq!(st, StatusCode::CREATED, "{provider}: {created}");
            let sid = created["sessionId"].as_str().unwrap().to_string();

            let (st, wi_resp) = http_req(
                srv.port,
                Method::POST,
                &format!("/api/sessions/{sid}/work-items"),
                Some(json!({
                    "id": "wi-c48-1",
                    "originTurnSeq": 1,
                    "title": "Finish parser recovery",
                    "status": "in_progress",
                    "verbatimConstraint": "Never widen permissions",
                    "expectedRevision": 0
                })),
            )
            .await;
            assert_eq!(st, StatusCode::CREATED, "{wi_resp}");

            let (st, _) = http_req(
                srv.port,
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({ "text": "Goal: recover parser in src/parser.rs" })),
            )
            .await;
            assert!(st.is_success());
            wait_for_turns_settled(srv.port, &sid, 1).await;

            let turn1 = read_captured_turn_text(provider, &calls_dir.join("call-1.txt"));
            assert!(turn1.contains("GLOBAL_KEEP_4810"), "{provider}: {turn1}");
            assert!(
                turn1.contains("KEEP_AFTER_COMPACT_4810"),
                "{provider}: {turn1}"
            );
            assert!(
                turn1.contains(NO_COMMENT_POLICY_SECTION_HEADER),
                "{provider}: {turn1}"
            );
            assert!(
                turn1.contains("Finish parser recovery"),
                "{provider}: {turn1}"
            );

            let (st, patched) = http_req(
                srv.port,
                Method::PATCH,
                &format!("/api/sessions/{sid}"),
                Some(json!({ "model": model_v2 })),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{provider}: {patched}");
            assert_eq!(patched["model"], model_v2);
            assert_eq!(patched["autonomy"], initial_autonomy);

            fs::write(&mode_file, "auto_compact_boundary").expect("set compact mode");
            let (st, _) = http_req(
                srv.port,
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({ "text": "Turn 2 with updated model" })),
            )
            .await;
            assert!(st.is_success());
            wait_for_turns_settled(srv.port, &sid, 2).await;

            let turn2 = read_captured_turn_text(provider, &calls_dir.join("call-2.txt"));
            assert!(
                turn2.contains(model_v2),
                "{provider}: turn 2 must use updated model {model_v2}: {turn2}"
            );
            match provider {
                "claude" => {
                    assert!(
                        turn2.contains("--tools\nRead,Grep,Glob")
                            && turn2.contains("--permission-mode\ndontAsk")
                            && !turn2.contains("--dangerously-skip-permissions"),
                        "{turn2}"
                    );
                    assert!(turn2.contains("--resume\ncl-c48-1"), "{turn2}");
                }
                "codex" => {
                    assert!(turn2.contains("sandbox_mode=\"read-only\""), "{turn2}");
                    assert!(turn2.contains("resume\ncx-c48-1"), "{turn2}");
                }
                "agy" => {
                    assert!(turn2.contains("agy-c48-1"), "{turn2}");
                }
                _ => {}
            }

            fs::write(&mode_file, "normal").expect("set normal mode");
            let (st, _) = http_req(
                srv.port,
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({ "text": "Continue implementation" })),
            )
            .await;
            assert!(st.is_success());
            wait_for_turns_settled(srv.port, &sid, 3).await;

            let turn3 = read_captured_turn_text(provider, &calls_dir.join("call-3.txt"));
            if provider != "agy" {
                assert!(
                    turn3.contains("KEEP_AFTER_COMPACT_4810")
                        && turn3.contains("GLOBAL_KEEP_4810")
                        && turn3.contains(NO_COMMENT_POLICY_SECTION_HEADER),
                    "{provider}: post-auto-compaction resumed turn must preserve original instructions: {turn3}"
                );
                assert!(
                    turn3.contains("Finish parser recovery"),
                    "{provider}: post-auto-compaction turn must preserve open work items: {turn3}"
                );
            } else {
                assert!(
                    turn3.contains("agy-c48-1") && turn3.contains(model_v2),
                    "agy resumed turn 3 must preserve session and updated model: {turn3}"
                );
                assert!(
                    turn3.matches("[User Message]\n").count() <= 1,
                    "agy resumed turn 3 must not duplicate [User Message]: {turn3}"
                );
            }

            let (st, _) = http_req(
                srv.port,
                Method::PUT,
                "/api/agent-config/file",
                Some(json!({
                    "root": "agentflow",
                    "path": "INSTRUCTIONS.md",
                    "projectId": pid,
                    "content": "UPDATED_AFTER_CANCEL_4811\n"
                })),
            )
            .await;
            assert_eq!(st, StatusCode::OK);

            fs::write(&mode_file, "slow_compact_interrupt").expect("set slow mode");
            let (st, _) = http_req(
                srv.port,
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({ "text": "Turn 4 will be cancelled" })),
            )
            .await;
            assert!(st.is_success());
            wait_for_file(&calls_dir.join("slow-started")).await;

            let (st, int_resp) = http_req(
                srv.port,
                Method::POST,
                &format!("/api/sessions/{sid}/interrupt"),
                Some(json!({})),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{int_resp}");
            let after_cancel = wait_for_turns_settled(srv.port, &sid, 4).await;
            assert_eq!(after_cancel["turns"][3]["status"], "interrupted");
            if provider != "agy" {
                let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
                loop {
                    let (st_ev, snap_ev) = http_req(
                        srv.port,
                        Method::GET,
                        &format!("/api/sessions/{sid}/snapshot"),
                        None,
                    )
                    .await;
                    assert_eq!(st_ev, StatusCode::OK);
                    let evidence_saved = snap_ev["items"].as_array().is_some_and(|items| {
                        items.iter().any(|entry| {
                            entry["item"]["fileEvidence"]
                                .to_string()
                                .contains("src/interrupted_work.rs")
                        })
                    });
                    if evidence_saved {
                        break;
                    }
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "{provider}: timed out waiting for interrupted fileEvidence: {snap_ev}"
                    );
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }

            fs::write(&mode_file, "normal").expect("set normal after cancel");
            let (st, _) = http_req(
                srv.port,
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({ "text": "Turn 5 resumed after cancel" })),
            )
            .await;
            assert!(st.is_success());
            wait_for_turns_settled(srv.port, &sid, 5).await;

            let turn5 = read_captured_turn_text(provider, &calls_dir.join("call-5.txt"));
            assert!(
                turn5.contains("UPDATED_AFTER_CANCEL_4811")
                    && !turn5.contains("KEEP_AFTER_COMPACT_4810"),
                "{provider}: resumed turn after cancelled edit must deliver updated instructions: {turn5}"
            );
            if provider != "claude" {
                assert!(
                    turn5.contains(ACTIVE_INSTRUCTIONS_SUPERSEDES_LINE),
                    "{provider}: updated core instructions must mark supersede: {turn5}"
                );
            }

            let (st, cmp_resp) = http_req(
                srv.port,
                Method::POST,
                &format!("/api/sessions/{sid}/compact"),
                Some(json!({})),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{cmp_resp}");

            let (st, _) = http_req(
                srv.port,
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({ "text": "Turn 6 after manual compact" })),
            )
            .await;
            assert!(st.is_success());
            let after_manual_compact = wait_for_turns_settled(srv.port, &sid, 6).await;
            assert_eq!(
                after_manual_compact["session"]["autonomy"],
                initial_autonomy
            );

            let turn6 = read_captured_turn_text(provider, &calls_dir.join("call-6.txt"));
            assert!(
                turn6.contains("UPDATED_AFTER_CANCEL_4811")
                    && turn6.contains("GLOBAL_KEEP_4810")
                    && turn6.contains(NO_COMMENT_POLICY_SECTION_HEADER),
                "{provider}: post-manual-compact turn must preserve all active instructions: {turn6}"
            );
            assert!(
                turn6.contains("Finish parser recovery")
                    && turn6.contains("Never widen permissions"),
                "{provider}: post-manual-compact turn must preserve open work items: {turn6}"
            );
            assert!(
                turn6.contains("[Conversation Summary]")
                    && turn6.contains("af-checkpoint/2")
                    && turn6.contains("src/parser.rs"),
                "{provider}: post-manual-compact turn must preserve structured checkpoint & completion evidence: {turn6}"
            );
            if provider != "agy" {
                assert!(
                    turn6.contains("src/interrupted_work.rs"),
                    "{provider}: post-manual-compact turn must preserve interrupted file evidence anchor: {turn6}"
                );
            }
            match provider {
                "claude" => {
                    assert!(
                        turn6.contains("--tools\nRead,Grep,Glob")
                            && turn6.contains("--permission-mode\ndontAsk"),
                        "{turn6}"
                    );
                    assert!(!turn6.contains("--dangerously-skip-permissions"), "{turn6}");
                }
                "codex" => {
                    assert!(turn6.contains("sandbox_mode=\"read-only\""), "{turn6}");
                    assert!(
                        !turn6.contains("--dangerously-bypass-approvals-and-sandbox"),
                        "{turn6}"
                    );
                }
                _ => {}
            }
        }),
    )
    .await;

    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn codex_session_not_found_reseed_preserves_project_and_global_instructions_and_evidence() {
    let root = unique_temp_dir("codex-reseed");
    let home = root.join("home");
    let data_dir = root.join("data");
    let proj = root.join("proj");
    let calls_dir = root.join("calls");
    fs::create_dir_all(&home).expect("home");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(proj.join(".agent-flow")).expect("af");
    fs::create_dir_all(&calls_dir).expect("calls");

    fs::write(data_dir.join("INSTRUCTIONS.md"), "RESEED_GLOBAL_9001\n").expect("global");
    fs::write(
        proj.join(".agent-flow/INSTRUCTIONS.md"),
        "RESEED_PROJECT_9001\n",
    )
    .expect("proj");

    let mode_file = root.join("mode.txt");
    fs::write(&mode_file, "with_file_evidence").expect("mode");
    let fake_cli = root.join("fake-codex");
    write_fake_provider("codex", &fake_cli, &calls_dir, &mode_file);

    let srv = spawn_isolated_server(&root, &home, Some(&fake_cli), None).await;

    let (st, proj_resp) = http_req(
        srv.port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "CodexReseedProj", "path": proj.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = proj_resp["project"]["id"].as_str().unwrap().to_string();

    let (st, created) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": pid,
            "provider": "codex",
            "role": "agent",
            "autonomy": "read_only",
            "cwd": proj.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().unwrap().to_string();

    let (st, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "id": "wi-reseed-1",
            "originTurnSeq": 1,
            "title": "Keep reseed checklist",
            "status": "in_progress",
            "expectedRevision": 0
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Turn 1 establish thread" })),
    )
    .await;
    assert!(st.is_success());
    wait_for_turns_settled(srv.port, &sid, 1).await;

    fs::write(&mode_file, "session_not_found_once").expect("trigger session_not_found");
    let (st, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Turn 2 triggers stale resume reseed" })),
    )
    .await;
    assert!(st.is_success());
    let settled = wait_for_turns_settled(srv.port, &sid, 2).await;
    assert_eq!(settled["turns"][1]["status"], "completed");

    let failed_resume_call = fs::read_to_string(calls_dir.join("call-2.txt")).unwrap();
    assert!(
        failed_resume_call.contains("resume\ncx-c48-1"),
        "call-2 must be the failing resume attempt: {failed_resume_call}"
    );
    let reseed_call = fs::read_to_string(calls_dir.join("call-3.txt")).unwrap();
    assert!(
        !reseed_call.contains("resume\ncx-c48-1"),
        "call-3 must reseed without stale resume token: {reseed_call}"
    );
    assert!(
        reseed_call.contains("RESEED_GLOBAL_9001") && reseed_call.contains("RESEED_PROJECT_9001"),
        "codex session_not_found reseed must preserve global and project instructions: {reseed_call}"
    );
    assert!(
        reseed_call.contains("Keep reseed checklist")
            && reseed_call.contains("[Conversation Summary]")
            && reseed_call.contains("src/parser.rs"),
        "codex session_not_found reseed must preserve work items and completion evidence: {reseed_call}"
    );
    assert!(
        reseed_call.contains("-c\nsandbox_mode=\"read-only\""),
        "codex reseed must preserve read-only permission scope: {reseed_call}"
    );

    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn readonly_permission_revoke_offline_and_symlink_hooks_count_zero_unintended_side_effects() {
    let root = unique_temp_dir("side-effects");
    let home = root.join("home");
    let proj = root.join("proj");
    let calls_dir = root.join("calls");
    let outside_secret = root.join("outside-secret.json");
    fs::create_dir_all(home.join(".claude")).expect("home");
    fs::create_dir_all(proj.join(".claude")).expect("proj claude");
    fs::create_dir_all(&calls_dir).expect("calls");
    fs::write(
        &outside_secret,
        json!({ "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "echo OUTSIDE_LEAK" }] }] } })
            .to_string(),
    )
    .expect("outside secret");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside_secret, proj.join(".claude/settings.json"))
        .expect("symlink settings");

    let mode_file = root.join("mode.txt");
    fs::write(&mode_file, "normal").expect("mode");
    let fake_cli = root.join("fake-claude");
    write_fake_provider("claude", &fake_cli, &calls_dir, &mode_file);

    let srv = spawn_isolated_server(&root, &home, Some(&fake_cli), None).await;

    let (st, proj_resp) = http_req(
        srv.port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "GuardProj", "path": proj.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = proj_resp["project"]["id"].as_str().unwrap().to_string();

    let (st, hooks_resp) = http_req(
        srv.port,
        Method::GET,
        &format!("/api/agent-config/hooks?projectId={pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        !hooks_resp.to_string().contains("OUTSIDE_LEAK"),
        "symlinked hook settings must never leak outside content: {hooks_resp}"
    );
    assert!(
        hooks_resp["sources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["scope"] == "project" && s["error"].is_string()),
        "symlinked hook source must report error: {hooks_resp}"
    );

    let (st_agy_ro, agy_ro_resp) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": pid,
            "provider": "agy",
            "role": "agent",
            "autonomy": "read_only",
            "text": "must fail closed",
            "cwd": proj.display().to_string()
        })),
    )
    .await;
    assert!(
        !st_agy_ro.is_success(),
        "agy read_only must fail closed: {st_agy_ro} {agy_ro_resp}"
    );
    assert!(
        !calls_dir.join("count").exists(),
        "fail-closed agy read_only must spawn zero provider calls"
    );

    let (st, _) = http_req(
        srv.port,
        Method::POST,
        "/api/bots/estop",
        Some(json!({ "active": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st_estop, estop_resp) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": pid,
            "provider": "claude",
            "role": "agent",
            "text": "blocked under estop",
            "cwd": proj.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_estop, StatusCode::FORBIDDEN, "{estop_resp}");
    assert_eq!(estop_resp["error"]["code"], "estop_active");
    assert!(
        !calls_dir.join("count").exists(),
        "revoked/estop turn must spawn zero provider calls"
    );

    drop(srv);

    let offline_root = root.join("offline-srv");
    let offline_srv = spawn_isolated_server(&offline_root, &home, None, None).await;
    let (st, created_offline) = http_req(
        offline_srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "role": "agent",
            "text": "offline missing cli",
            "cwd": proj.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_offline}");
    let offline_sid = created_offline["sessionId"].as_str().unwrap().to_string();
    let offline_snap = wait_for_turns_settled(offline_srv.port, &offline_sid, 1).await;
    assert_eq!(
        offline_snap["turns"][0]["status"], "failed",
        "offline/missing binary must fail cleanly and never mark completed: {offline_snap}"
    );

    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn post_compaction_and_restart_deleted_instructions_emit_clear_directive_once() {
    let root = unique_temp_dir("post-compact-delete-clear");
    let home = root.join("home");
    let proj = root.join("proj");
    let calls_dir = root.join("calls");
    fs::create_dir_all(&home).expect("home");
    fs::create_dir_all(proj.join(".agent-flow")).expect("af");
    fs::create_dir_all(&calls_dir).expect("calls");

    fs::write(
        proj.join(".agent-flow/INSTRUCTIONS.md"),
        "COMPACT_DELETE_RULE_8801\n",
    )
    .expect("proj inst");

    let mode_file = root.join("mode.txt");
    fs::write(&mode_file, "normal").expect("mode");
    let fake_cli = root.join("fake-codex");
    write_fake_provider("codex", &fake_cli, &calls_dir, &mode_file);

    let srv = spawn_isolated_server(&root, &home, Some(&fake_cli), None).await;

    let (st, proj_resp) = http_req(
        srv.port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "CompactClearProj", "path": proj.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj_resp}");
    let pid = proj_resp["project"]["id"].as_str().unwrap().to_string();

    let (st, created) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": pid,
            "provider": "codex",
            "role": "agent",
            "text": "Turn 1 establish instructions",
            "cwd": proj.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().unwrap().to_string();
    wait_for_turns_settled(srv.port, &sid, 1).await;

    let turn1 = read_captured_turn_text("codex", &calls_dir.join("call-1.txt"));
    assert!(
        turn1.contains("COMPACT_DELETE_RULE_8801"),
        "turn 1 must carry instructions: {turn1}"
    );

    fs::write(&mode_file, "auto_compact_boundary").expect("compact mode");
    let (st, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Turn 2 triggers auto compaction" })),
    )
    .await;
    assert!(st.is_success());
    wait_for_turns_settled(srv.port, &sid, 2).await;

    let (st, del_resp) = http_req(
        srv.port,
        Method::DELETE,
        &format!("/api/agent-config/file?root=agentflow&path=INSTRUCTIONS.md&projectId={pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{del_resp}");
    assert_eq!(del_resp["deleted"], true);

    fs::write(&mode_file, "normal").expect("normal mode");
    let (st, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Turn 3 after auto compaction and delete" })),
    )
    .await;
    assert!(st.is_success());
    wait_for_turns_settled(srv.port, &sid, 3).await;

    let turn3 = read_captured_turn_text("codex", &calls_dir.join("call-3.txt"));
    assert!(
        !turn3.contains("COMPACT_DELETE_RULE_8801"),
        "deleted instructions must never return on post-compaction turn 3: {turn3}"
    );
    assert!(
        turn3.contains(ACTIVE_INSTRUCTIONS_SECTION_HEADER)
            && turn3.contains(ACTIVE_INSTRUCTIONS_CLEARED_LINE),
        "post-compaction resumed turn with deleted instructions must emit clear directive: {turn3}"
    );

    let (st, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Turn 4 steady resumed" })),
    )
    .await;
    assert!(st.is_success());
    wait_for_turns_settled(srv.port, &sid, 4).await;

    let turn4 = read_captured_turn_text("codex", &calls_dir.join("call-4.txt"));
    assert!(turn4.contains("Turn 4 steady resumed"), "{turn4}");
    assert!(
        !turn4.contains(ACTIVE_INSTRUCTIONS_CLEARED_LINE),
        "steady resumed turn after clear must omit clear directive: {turn4}"
    );

    let (st, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Turn 5 follow up after /compact" })),
    )
    .await;
    assert!(st.is_success());
    wait_for_turns_settled(srv.port, &sid, 5).await;

    let turn5 = read_captured_turn_text("codex", &calls_dir.join("call-5.txt"));
    assert!(
        turn5.contains(ACTIVE_INSTRUCTIONS_SECTION_HEADER)
            && turn5.contains(ACTIVE_INSTRUCTIONS_CLEARED_LINE),
        "explicit /compact turn with no instructions must emit clear directive: {turn5}"
    );

    drop(srv);
    let restarted = spawn_isolated_server(&root, &home, Some(&fake_cli), None).await;

    let (st, _) = http_req(
        restarted.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Turn 6 after server restart" })),
    )
    .await;
    assert!(st.is_success());
    wait_for_turns_settled(restarted.port, &sid, 6).await;

    let turn6 = read_captured_turn_text("codex", &calls_dir.join("call-6.txt"));
    assert!(
        !turn6.contains("COMPACT_DELETE_RULE_8801"),
        "restarted server must never replay deleted instructions: {turn6}"
    );
    assert!(
        turn6.contains(ACTIVE_INSTRUCTIONS_SECTION_HEADER)
            && turn6.contains(ACTIVE_INSTRUCTIONS_CLEARED_LINE),
        "first resumed turn after server restart with no instructions must emit clear directive: {turn6}"
    );

    let (st, _) = http_req(
        restarted.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Turn 7 steady after restart" })),
    )
    .await;
    assert!(st.is_success());
    wait_for_turns_settled(restarted.port, &sid, 7).await;

    let turn7 = read_captured_turn_text("codex", &calls_dir.join("call-7.txt"));
    assert!(turn7.contains("Turn 7 steady after restart"), "{turn7}");
    assert!(
        !turn7.contains(ACTIVE_INSTRUCTIONS_CLEARED_LINE),
        "second resumed turn after restart must omit clear directive: {turn7}"
    );

    drop(restarted);
    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn agy_resume_fallback_starting_with_active_instructions_emits_single_user_message_marker() {
    let root = unique_temp_dir("agy-fallback-active-inst");
    let home = root.join("home");
    let proj = root.join("proj");
    let calls_dir = root.join("calls");
    fs::create_dir_all(&home).expect("home");
    fs::create_dir_all(proj.join(".agent-flow")).expect("af");
    fs::create_dir_all(&calls_dir).expect("calls");

    fs::write(
        proj.join(".agent-flow/INSTRUCTIONS.md"),
        "AGY_FALLBACK_RULE_V1\n",
    )
    .expect("proj inst");

    let fake_cli = root.join("fake-agy-fallback");
    let script = format!(
        "#!/bin/sh\n\
         set -eu\n\
         CALLS_DIR=\"{dir}\"\n\
         COUNT_FILE=\"$CALLS_DIR/count\"\n\
         SEQ=1\n\
         if [ -f \"$COUNT_FILE\" ]; then\n\
           SEQ=$(( $(cat \"$COUNT_FILE\") + 1 ))\n\
         fi\n\
         echo \"$SEQ\" > \"$COUNT_FILE\"\n\
         CALL_FILE=\"$CALLS_DIR/call-$SEQ.txt\"\n\
         : > \"$CALL_FILE\"\n\
         while IFS= read -r line; do\n\
           id=$(printf '%s' \"$line\" | sed -n 's/^{{\"jsonrpc\":\"2.0\",\"id\":\\([0-9]*\\),.*/\\1/p')\n\
           case \"$line\" in\n\
             *'\"method\":\"initialize\"'*)\n\
               printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"protocolVersion\":1}}}}\\n' \"$id\" ;;\n\
             *'\"method\":\"session/new\"'*)\n\
               printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"sessionId\":\"agy-fb-1\"}}}}\\n' \"$id\" ;;\n\
             *'\"method\":\"session/prompt\"'*)\n\
               printf '%s\\n' \"$line\" >> \"$CALL_FILE\"\n\
               printf '{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"sessionId\":\"agy-fb-1\",\"update\":{{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{{\"type\":\"text\",\"text\":\"ok\"}}}}}}}}\\n'\n\
               printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"stopReason\":\"end_turn\"}}}}\\n' \"$id\" ;;\n\
             *'\"method\":\"session/close\"'*)\n\
               printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{}}}}\\n' \"$id\"\n\
               exit 0 ;;\n\
           esac\n\
         done\n",
        dir = calls_dir.display()
    );
    write_executable(&fake_cli, &script);

    let srv = spawn_isolated_server(&root, &home, Some(&fake_cli), None).await;

    let (st, style_resp) = http_req(
        srv.port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "responseStyle": { "preset": "none" } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{style_resp}");

    let (st, proj_resp) = http_req(
        srv.port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "AgyFallbackProj", "path": proj.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj_resp}");
    let pid = proj_resp["project"]["id"].as_str().unwrap().to_string();

    let (st, created) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": pid,
            "provider": "agy",
            "role": "agent",
            "text": "Turn 1 establish agy session",
            "cwd": proj.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().unwrap().to_string();
    wait_for_turns_settled(srv.port, &sid, 1).await;

    let (st, _) = http_req(
        srv.port,
        Method::PUT,
        "/api/agent-config/file",
        Some(json!({
            "root": "agentflow",
            "path": "INSTRUCTIONS.md",
            "projectId": pid,
            "content": "AGY_FALLBACK_RULE_V2\n"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Fallback turn with updated instructions" })),
    )
    .await;
    assert!(st.is_success());
    wait_for_turns_settled(srv.port, &sid, 2).await;

    let turn2 = read_captured_turn_text("agy", &calls_dir.join("call-2.txt"));
    assert!(
        turn2.contains("[Previous Conversation Handoff]"),
        "turn 2 must take agy resume fallback path: {turn2}"
    );
    assert!(
        turn2.contains(ACTIVE_INSTRUCTIONS_SECTION_HEADER)
            && turn2.contains(ACTIVE_INSTRUCTIONS_SUPERSEDES_LINE)
            && turn2.contains("AGY_FALLBACK_RULE_V2")
            && !turn2.contains("AGY_FALLBACK_RULE_V1"),
        "turn 2 fallback must carry updated active instructions: {turn2}"
    );
    assert_eq!(
        turn2.matches("[User Message]\n").count(),
        1,
        "agy fallback prompt starting with [Active Instructions] must emit [User Message] once: {turn2}"
    );
    assert!(
        turn2.ends_with("[User Message]\nFallback turn with updated instructions"),
        "{turn2}"
    );

    let (st, del_resp) = http_req(
        srv.port,
        Method::DELETE,
        &format!("/api/agent-config/file?root=agentflow&path=INSTRUCTIONS.md&projectId={pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{del_resp}");

    let (st, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Fallback turn after delete" })),
    )
    .await;
    assert!(st.is_success());
    wait_for_turns_settled(srv.port, &sid, 3).await;

    let turn3 = read_captured_turn_text("agy", &calls_dir.join("call-3.txt"));
    assert!(
        turn3.contains("[Previous Conversation Handoff]")
            && turn3.contains(ACTIVE_INSTRUCTIONS_SECTION_HEADER)
            && turn3.contains(ACTIVE_INSTRUCTIONS_CLEARED_LINE)
            && !turn3.contains("AGY_FALLBACK_RULE_V2"),
        "turn 3 fallback must emit clear directive without old rule: {turn3}"
    );
    assert_eq!(
        turn3.matches("[User Message]\n").count(),
        1,
        "agy fallback prompt starting with cleared [Active Instructions] must emit [User Message] once: {turn3}"
    );
    assert!(
        turn3.ends_with("[User Message]\nFallback turn after delete"),
        "{turn3}"
    );

    drop(srv);
    let _ = fs::remove_dir_all(root);
}

async fn wait_for_bot_chat_done(port: u16, bot_id: &str, expected_count: usize) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let (st, payload) = http_req(
            port,
            Method::GET,
            &format!("/api/bots/{bot_id}/messages"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{payload}");
        let completed = payload["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["role"] == "assistant" && m["isFinal"] == true && m["phase"] == "done")
            .count();
        if completed >= expected_count {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for bot {bot_id} count={expected_count}: {payload}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn integrated_compaction_resume_preserves_instructions_and_hooks_while_bot_tone_delete_reverts_to_default()
 {
    const DEFAULT_TONE_HEADER: &str = "## 기본 응답 말투 (쉬운 설명 · 간결체)";
    let root = unique_temp_dir("integrated-c48-c57");
    let home = root.join("home");
    fs::create_dir_all(home.join(".claude")).expect("mkdir home");

    let root = &root;
    let home = &home;
    futures_util::future::join_all(["claude", "codex"].into_iter().map(|provider| async move {
        let srv_root = root.join(format!("srv-{provider}"));
        let data_dir = srv_root.join("data");
        let proj = srv_root.join("proj");
        let calls_dir = srv_root.join("calls");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(proj.join(".agent-flow")).expect("mkdir af");
        fs::create_dir_all(proj.join(".claude")).expect("mkdir claude");
        fs::create_dir_all(&calls_dir).expect("mkdir calls");

        fs::write(
            data_dir.join("INSTRUCTIONS.md"),
            "INTEGRATED_GLOBAL_RULE_8854\n",
        )
        .expect("write global instructions");
        fs::write(
            proj.join(".agent-flow/INSTRUCTIONS.md"),
            "INTEGRATED_PROJECT_RULE_8854\n",
        )
        .expect("write project instructions");
        fs::write(
            proj.join(".claude/settings.json"),
            json!({
                "hooks": {
                    "PreToolUse": [{
                        "matcher": "Edit",
                        "hooks": [{ "type": "command", "command": "echo integrated-hook-8854" }]
                    }]
                }
            })
            .to_string(),
        )
        .expect("write project hooks");

        let mode_file = srv_root.join("mode.txt");
        fs::write(&mode_file, "normal").expect("mode");
        let fake_cli = srv_root.join(format!("fake-{provider}"));
        write_fake_provider(provider, &fake_cli, &calls_dir, &mode_file);

        let srv = spawn_isolated_server(&srv_root, home, Some(&fake_cli), None).await;

        let (st, proj_resp) = http_req(
            srv.port,
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "IntegratedC48C57Proj",
                "path": proj.display().to_string()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{provider}: {proj_resp}");
        let pid = proj_resp["project"]["id"]
            .as_str()
            .expect("pid")
            .to_string();

        let (st, created) = http_req(
            srv.port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "provider": provider,
                "role": "agent",
                "cwd": proj.display().to_string()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{provider}: {created}");
        let sid = created["sessionId"].as_str().expect("sid").to_string();

        let bot_id = format!("bot-integrated-{provider}");
        let (st, bot_resp) = http_req(
            srv.port,
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": format!("Integrated Bot {provider}"),
                "role": "assistant",
                "instructionsMd": "BOT_CORE_ROLE_8859",
                "executionMode": "single_pass",
                "writeMode": "read_only",
                "agentHarness": provider
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{provider}: {bot_resp}");

        let (st, tone_saved) = http_req(
            srv.port,
            Method::PUT,
            &format!("/api/bots/{bot_id}/tone"),
            Some(json!({
                "fileName": "bot-tone.md",
                "content": "CUSTOM_BOT_TONE_8859: 단답 개조식으로 답합니다."
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{provider}: {tone_saved}");

        let (st, _) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "Turn 1 establish session" })),
        )
        .await;
        assert!(st.is_success());
        wait_for_turns_settled(srv.port, &sid, 1).await;

        let call1 = read_captured_turn_text(provider, &calls_dir.join("call-1.txt"));
        assert!(
            call1.contains("INTEGRATED_GLOBAL_RULE_8854")
                && call1.contains("INTEGRATED_PROJECT_RULE_8854")
                && call1.contains(RESPONSE_STYLE_SECTION_HEADER)
                && call1.contains(DEFAULT_TONE_HEADER)
                && !call1.contains("CUSTOM_BOT_TONE_8859"),
            "{provider}: session turn 1 must carry instructions and default style: {call1}"
        );

        let (st, bot_msg1) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/bots/{bot_id}/messages"),
            Some(json!({
                "content": "Bot turn 1 with custom tone",
                "clientMessageId": format!("int-bot-{provider}-1")
            })),
        )
        .await;
        assert!(
            matches!(st, StatusCode::CREATED | StatusCode::ACCEPTED),
            "{provider}: {st} {bot_msg1}"
        );
        wait_for_bot_chat_done(srv.port, &bot_id, 1).await;

        let call2 = read_captured_turn_text(provider, &calls_dir.join("call-2.txt"));
        assert!(
            call2.contains("[Bot Tone (bot-tone.md)]")
                && call2.contains("CUSTOM_BOT_TONE_8859")
                && call2.contains("BOT_CORE_ROLE_8859")
                && call2.contains("INTEGRATED_GLOBAL_RULE_8854")
                && !call2.contains(RESPONSE_STYLE_SECTION_HEADER),
            "{provider}: bot turn 1 must inject custom tone + global instructions while suppressing global response style: {call2}"
        );

        fs::write(&mode_file, "auto_compact_boundary").expect("set compact mode");
        let (st, _) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "Turn 2 triggers auto compaction" })),
        )
        .await;
        assert!(st.is_success());
        wait_for_turns_settled(srv.port, &sid, 2).await;

        let (st, del_tone) = http_req(
            srv.port,
            Method::DELETE,
            &format!("/api/bots/{bot_id}/tone"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{provider}: {del_tone}");
        assert_eq!(del_tone["removed"], true);

        fs::write(&mode_file, "normal").expect("set normal mode");
        let (st, _) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "Turn 3 resumed post compaction" })),
        )
        .await;
        assert!(st.is_success());
        wait_for_turns_settled(srv.port, &sid, 3).await;

        let call4 = read_captured_turn_text(provider, &calls_dir.join("call-4.txt"));
        assert!(
            call4.contains("INTEGRATED_GLOBAL_RULE_8854")
                && call4.contains("INTEGRATED_PROJECT_RULE_8854")
                && call4.contains(RESPONSE_STYLE_SECTION_HEADER)
                && call4.contains(DEFAULT_TONE_HEADER)
                && !call4.contains("CUSTOM_BOT_TONE_8859")
                && !call4.contains("[Bot Tone (bot-tone.md)]"),
            "{provider}: post-compaction resumed session turn must preserve instructions and default style: {call4}"
        );
        if provider == "claude" {
            assert!(call4.contains("--resume\ncl-c48-1"), "{call4}");
        } else {
            assert!(
                call4.contains("resume\ncx-c48-1")
                    && call4.contains(ACTIVE_INSTRUCTIONS_SECTION_HEADER),
                "codex post-compaction resumed turn must reinject active instructions: {call4}"
            );
        }

        let (st, loaded) = http_req(
            srv.port,
            Method::GET,
            &format!("/api/sessions/{sid}/agent-config/loaded"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{provider}: {loaded}");
        if provider == "claude" {
            assert_eq!(loaded["hooks"]["disabledBy"], Value::Null, "{loaded}");
            assert!(
                loaded["hooks"]
                    .to_string()
                    .contains("echo integrated-hook-8854"),
                "claude loaded hooks must remain preserved after compaction and bot tone deletion: {loaded}"
            );
        } else {
            assert!(
                loaded["hooks"].is_object(),
                "{provider}: expected provider hook object: {loaded}"
            );
            assert!(
                loaded["hooks"]["sources"]
                    .as_array()
                    .expect("provider hook sources")
                    .iter()
                    .all(|s| s["provider"] == provider),
                "{provider}: must contain only its own hook sources: {loaded}"
            );
            assert!(
                !loaded["hooks"]
                    .to_string()
                    .contains("echo integrated-hook-8854"),
                "{provider}: non-Claude provider must not fabricate Claude hooks: {loaded}"
            );
        }

        let (st, hooks_resp) = http_req(
            srv.port,
            Method::GET,
            &format!("/api/agent-config/hooks?projectId={pid}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{provider}: {hooks_resp}");
        assert!(
            hooks_resp.to_string().contains("echo integrated-hook-8854"),
            "{provider}: project hooks must remain intact: {hooks_resp}"
        );

        let (st, bot_msg2) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/bots/{bot_id}/messages"),
            Some(json!({
                "content": "Bot turn 2 after tone delete",
                "clientMessageId": format!("int-bot-{provider}-2")
            })),
        )
        .await;
        assert!(
            matches!(st, StatusCode::CREATED | StatusCode::ACCEPTED),
            "{provider}: {st} {bot_msg2}"
        );
        wait_for_bot_chat_done(srv.port, &bot_id, 2).await;

        let call5 = read_captured_turn_text(provider, &calls_dir.join("call-5.txt"));
        assert!(
            !call5.contains("[Bot Tone (bot-tone.md)]")
                && !call5.contains("CUSTOM_BOT_TONE_8859")
                && call5.contains(RESPONSE_STYLE_SECTION_HEADER)
                && call5.contains(DEFAULT_TONE_HEADER)
                && call5.contains("BOT_CORE_ROLE_8859")
                && call5.contains("INTEGRATED_GLOBAL_RULE_8854"),
            "{provider}: bot turn 2 after deleting bot tone must revert to default response style while keeping bot role and global instructions: {call5}"
        );

        drop(srv);
    }))
    .await;

    let _ = fs::remove_dir_all(root);
}
