use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

pub const HOST_TOKEN: &str = "tool-approval-journey-token-0123456789abcdef";

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

const FAKE_CLI: &str = r#"#!/usr/bin/env python3
import json, os, sys

root = __ROOT__
argv = sys.argv[1:]
name = os.path.basename(sys.argv[0])


def send(value):
    sys.stdout.write(json.dumps(value, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def planned():
    with open(os.path.join(root, "steps.json"), encoding="utf-8") as source:
        return json.load(source)


def settle(step, allowed):
    word = "ran" if allowed else "refused"
    with open(os.path.join(root, word + "-" + step["id"]), "w", encoding="utf-8") as out:
        out.write(step["tool"])
    return step["id"] + ":" + word


def run_claude():
    if argv[:2] == ["auth", "status"]:
        send({
            "loggedIn": True,
            "authMethod": "claude.ai",
            "apiProvider": "firstParty",
            "apiKeySource": "none",
            "subscriptionType": "max",
            "accountId": "acct-tool-approval-synthetic",
            "orgId": "org-tool-approval-synthetic",
        })
        return
    if "--version" in argv:
        print("claude 2.1.100 (Claude Code)")
        return
    if "--input-format" not in argv:
        send({"models": [{"value": "claude-sonnet-4-6", "displayName": "Sonnet 4.6"}]})
        return
    sys.stdin.readline()
    done = []
    for step in planned():
        send({
            "type": "control_request",
            "request_id": step["id"],
            "request": {
                "subtype": "can_use_tool",
                "tool_name": step["tool"],
                "input": step["input"],
            },
        })
        raw = sys.stdin.readline()
        if not raw:
            return
        reply = json.loads(raw).get("response", {}).get("response", {})
        done.append(settle(step, reply.get("behavior") == "allow"))
    summary = ",".join(done)
    send({
        "type": "assistant",
        "message": {
            "id": "msg_tool_approval",
            "model": "claude-sonnet-4-6",
            "content": [{"type": "text", "text": summary}],
        },
    })
    send({
        "type": "result",
        "subtype": "success",
        "result": summary,
        "session_id": "cl-tool-approval-1",
    })


def run_agy():
    if argv[:1] != ["acp"]:
        print("agy 1.0.0-fake")
        return
    session = "agy-tool-approval-1"
    modes = [{"id": "default", "name": "Default"}, {"id": "plan", "name": "Plan"}]
    for raw in sys.stdin:
        if not raw.strip():
            continue
        message = json.loads(raw)
        method = message.get("method")
        reply = {"jsonrpc": "2.0", "id": message.get("id")}
        if method == "initialize":
            send({**reply, "result": {"protocolVersion": 1}})
        elif method in ("session/new", "session/load"):
            send({**reply, "result": {
                "sessionId": session,
                "modes": {"currentModeId": "default", "availableModes": modes},
                "models": {
                    "currentModelId": "gemini-4-neon",
                    "availableModels": [{"modelId": "gemini-4-neon"}],
                },
                "configOptions": [],
            }})
        elif method == "session/prompt":
            done = []
            for number, step in enumerate(planned(), start=100):
                send({
                    "jsonrpc": "2.0",
                    "id": number,
                    "method": "session/request_permission",
                    "params": {
                        "sessionId": session,
                        "toolCall": {
                            "toolCallId": step["id"],
                            "title": step["tool"],
                            "kind": step["kind"],
                            "rawInput": step["input"],
                        },
                        "options": [
                            {"optionId": "allow-once", "kind": "allow_once"},
                            {"optionId": "reject-once", "kind": "reject_once"},
                        ],
                    },
                })
                answer = sys.stdin.readline()
                if not answer:
                    return
                outcome = json.loads(answer).get("result", {}).get("outcome", {})
                done.append(settle(step, outcome.get("optionId") == "allow-once"))
            send({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": session,
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": ",".join(done)},
                    },
                },
            })
            send({**reply, "result": {"stopReason": "end_turn"}})
        elif "id" in message and method:
            send({**reply, "result": {"configOptions": []}})
            if method == "session/close":
                return


run_claude() if name == "claude" else run_agy()
"#;

pub struct ApprovalServer {
    root: PathBuf,
    child: Mutex<Option<Child>>,
}

impl ApprovalServer {
    pub fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "af-tool-approval-journey-{}-{nanos}-{seq}",
            std::process::id()
        ));
        let bin = root.join("bin");
        for dir in ["bin", "data", "lock-home", "state-root", "workspace"] {
            fs::create_dir_all(root.join(dir)).expect("create journey dirs");
        }
        let script = FAKE_CLI.replace("__ROOT__", &json!(root.display().to_string()).to_string());
        for name in ["claude", "agy"] {
            let path = bin.join(name);
            fs::write(&path, &script).expect("write fake provider");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        let settings = json!({
            "setupCompleted": true,
            "setup": { "completed": true },
            "providers": {
                "claude": { "path": bin.join("claude").display().to_string() },
                "agy": { "path": bin.join("agy").display().to_string() },
                "allowlist": [
                    { "provider": "claude", "model": "claude-sonnet-4-6", "account": "default" },
                    { "provider": "agy", "model": "gemini-4-neon", "account": "default" }
                ]
            }
        });
        fs::write(root.join("data/settings.json"), settings.to_string()).expect("write settings");
        Self {
            root,
            child: Mutex::new(None),
        }
    }

    pub fn workspace(&self) -> PathBuf {
        self.root.join("workspace")
    }

    pub fn plan(&self, steps: &Value) {
        fs::write(self.root.join("steps.json"), steps.to_string()).expect("write steps");
    }

    pub fn ran(&self, request: &str) -> bool {
        self.root.join(format!("ran-{request}")).is_file()
    }

    pub fn refused(&self, request: &str) -> bool {
        self.root.join(format!("refused-{request}")).is_file()
    }

    pub fn start(&self, port: u16, approval_ttl_ms: u64) -> String {
        let data = self.root.join("data");
        let home = self.root.join("lock-home");
        let bin = self.root.join("bin");
        let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_string());
        let mut child = Command::new(crate::test_server_bin::af_desk_server_bin())
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            .arg("--data-dir")
            .arg(&data)
            .arg("--lock-home")
            .arg(&home)
            .arg("--migrations-dir")
            .arg(crate::test_server_bin::migrations_dir())
            .env("AFDESK_TOKEN", HOST_TOKEN)
            .env("AFDESK_HOME", &data)
            .env("AF_DESK_HOME", &data)
            .env("HOME", &home)
            .env_remove("AF_BIN")
            .env_remove("AGY_HOME")
            .env("AFDESK_TOOL_APPROVAL_TTL_MS", approval_ttl_ms.to_string())
            .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
            .env("AFDESK_TEST_DISCOVERY_BIN_CLAUDE", bin.join("claude"))
            .env("AFDESK_TEST_DISCOVERY_BIN_CODEX", self.root.join("absent"))
            .env("AFDESK_TEST_DISCOVERY_BIN_AGY", bin.join("agy"))
            .env("AGENT_FLOW_STATE_ROOT", self.root.join("state-root"))
            .env("PATH", format!("{}:{path}", bin.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn af-desk-server");
        let stdout = child.stdout.take().expect("server stdout");
        *self.child.lock().expect("server slot") = Some(child);
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        reader.read_line(&mut line).expect("read ready line");
        let ready: Value = serde_json::from_str(line.trim()).expect("parse ready line");
        assert_eq!(ready["ready"], json!(true), "server not ready: {ready}");
        let port = ready["port"].as_u64().expect("ready port");
        std::thread::spawn(move || {
            let mut sink = String::new();
            while reader.read_line(&mut sink).unwrap_or(0) > 0 {
                sink.clear();
            }
        });
        format!("http://127.0.0.1:{port}")
    }

    pub fn set_provider(&self, approval_id: &str, provider: &str) -> Result<(), String> {
        let done = Command::new("sqlite3")
            .args(["-cmd", ".timeout 5000"])
            .arg(self.root.join("data/agentflow.db"))
            .arg(format!(
                "UPDATE session_tool_approvals SET provider = '{provider}' \
                 WHERE approval_id = '{approval_id}'; SELECT changes();"
            ))
            .output()
            .map_err(|e| format!("spawn sqlite3: {e}"))?;
        let changed = String::from_utf8_lossy(&done.stdout);
        if done.status.success() && changed.trim() == "1" {
            return Ok(());
        }
        Err(format!(
            "rename the provider of {approval_id}: {changed} {}",
            String::from_utf8_lossy(&done.stderr)
        ))
    }

    pub fn stop(&self) {
        let child = self.child.lock().ok().and_then(|mut slot| slot.take());
        if let Some(mut child) = child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    pub fn cleanup(&self) {
        self.stop();
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[derive(Clone)]
pub struct Api {
    pub base: String,
    pub token: String,
}

impl Api {
    pub fn owner(base: &str) -> Self {
        Self {
            base: base.to_string(),
            token: HOST_TOKEN.to_string(),
        }
    }

    pub fn call(&self, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
        let addr = self.base.strip_prefix("http://").expect("http base url");
        let mut stream = TcpStream::connect(addr).expect("connect server");
        stream
            .set_read_timeout(Some(Duration::from_secs(15)))
            .expect("set timeout");
        let payload = body.map(Value::to_string).unwrap_or_default();
        let auth = if self.token.is_empty() {
            String::new()
        } else {
            format!("Authorization: Bearer {}\r\n", self.token)
        };
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n{auth}\
             Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
            payload.len()
        )
        .expect("write request");
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).expect("read response");
        let split = raw
            .windows(4)
            .position(|part| part == b"\r\n\r\n")
            .expect("split response");
        let head = String::from_utf8_lossy(&raw[..split]).to_ascii_lowercase();
        let status = head
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse().ok())
            .expect("parse status");
        let body = &raw[split + 4..];
        let decoded = if head.contains("transfer-encoding: chunked") {
            dechunk(body)
        } else {
            body.to_vec()
        };
        (
            status,
            serde_json::from_slice(&decoded).unwrap_or(Value::Null),
        )
    }

    pub fn ok(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
        let (status, value) = self.call(method, path, body);
        if (200..300).contains(&status) {
            Ok(value)
        } else {
            Err(format!("{method} {path} answered {status}: {value}"))
        }
    }

    pub fn create_project(&self, folder: &Path) -> Result<String, String> {
        let made = self.ok(
            "POST",
            "/api/projects",
            Some(
                &json!({ "name": "tool-approval-workspace", "path": folder.display().to_string() }),
            ),
        )?;
        made["project"]["id"]
            .as_str()
            .or_else(|| made["id"].as_str())
            .map(str::to_owned)
            .ok_or_else(|| format!("no project id in {made}"))
    }

    pub fn create_session(
        &self,
        project: &str,
        folder: &Path,
        provider: &str,
        model: &str,
    ) -> Result<String, String> {
        let made = self.ok(
            "POST",
            "/api/sessions",
            Some(&json!({
                "projectId": project,
                "provider": provider,
                "model": model,
                "role": "worker",
                "autonomy": "supervised",
                "title": format!("도구 승인 {provider}"),
                "cwd": folder.display().to_string(),
            })),
        )?;
        made["sessionId"]
            .as_str()
            .or_else(|| made["session"]["id"].as_str())
            .map(str::to_owned)
            .ok_or_else(|| format!("no session id in {made}"))
    }

    pub fn say(&self, session: &str, text: &str) -> Result<(), String> {
        self.ok(
            "POST",
            &format!("/api/sessions/{session}/messages"),
            Some(&json!({ "text": text })),
        )
        .map(|_| ())
    }

    pub fn approval(&self, session: &str, request: &str) -> Result<Option<Value>, String> {
        let listed = self.ok(
            "GET",
            &format!("/api/sessions/{session}/tool-approvals"),
            None,
        )?;
        let command = format!("printf {request}");
        Ok(listed["approvals"]
            .as_array()
            .and_then(|rows| {
                rows.iter()
                    .find(|row| row["toolInput"]["command"] == command.as_str())
            })
            .cloned())
    }

    pub fn turn_over(&self, session: &str) -> Result<bool, String> {
        let snap = self.ok("GET", &format!("/api/sessions/{session}"), None)?;
        Ok(snap["turns"]
            .as_array()
            .and_then(|turns| turns.last())
            .is_none_or(|turn| {
                matches!(
                    turn["status"].as_str(),
                    Some("completed" | "failed" | "cancelled" | "interrupted")
                )
            }))
    }

    pub fn view_only_device(&self) -> Result<Self, String> {
        let pair = self.ok(
            "POST",
            "/api/network/mobile-pair",
            Some(&json!({ "scope": "mobile:readonly", "allowLoopback": true })),
        )?;
        let anonymous = Self {
            base: self.base.clone(),
            token: String::new(),
        };
        let device = anonymous.ok(
            "POST",
            "/api/auth/pair/exchange",
            Some(&json!({
                "code": pair["code"],
                "env": pair["environmentId"],
                "deviceName": "tool-approval-viewer",
                "platform": "macos",
            })),
        )?;
        device["sessionToken"]
            .as_str()
            .map(|token| Self {
                base: self.base.clone(),
                token: token.to_string(),
            })
            .ok_or_else(|| format!("no device token in {device}"))
    }
}

fn dechunk(mut rest: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(end) = rest.windows(2).position(|part| part == b"\r\n") {
        let size = std::str::from_utf8(&rest[..end])
            .ok()
            .and_then(|hex| usize::from_str_radix(hex.trim(), 16).ok())
            .unwrap_or(0);
        let from = end + 2;
        if size == 0 || rest.len() < from + size {
            break;
        }
        out.extend_from_slice(&rest[from..from + size]);
        rest = rest.get(from + size + 2..).unwrap_or_default();
    }
    out
}
