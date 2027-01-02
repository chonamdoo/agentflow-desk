#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_desk_db::{
    DeskDb, NewPmSwarmSlice, NewPmWorkTask, PmWorkPlanInput, SliceMode, SliceProvenance,
    UsageInitiatorKind, WORK_SESSION_PURPOSE, WorkCompletion, plan_slice_request_id,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::orchestration::fleet_projector::{FleetProjector, FleetProjectorConfig};
use af_desk_server::orchestration::wake_coalesce::{WakeCoalesceConfig, WakeCoalescer};
use af_desk_server::providers::drivers::TestProviderExecEnv;
use af_desk_server::providers::{SupportedProvider, read_only_supported};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::setup_status::SetupProbeEnv;
use af_desk_server::vault::{InMemoryKeyStore, MapEnvLookup, ServerVault};
use futures_util::StreamExt;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TEST_TOKEN: &str = "pm-work-tasks-e2e-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(40);

const SCRIPTED_PROVIDER: &str = r#"#!__PY__
import json, os, signal, subprocess, sys, time, urllib.request
log = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(sys.argv[0]))), "logs")
argv = sys.argv[1:]

def emit(obj):
    print(json.dumps(obj), flush=True)

if argv == ["--version"]:
    print("2.1.353 (Claude Code)", flush=True)
    sys.exit(0)
if argv[:2] == ["auth", "status"]:
    emit({"loggedIn": True, "authMethod": "claude.ai", "apiProvider": "firstParty", "apiKeySource": "none", "subscriptionType": "max"})
    sys.exit(0)
codex = "exec" in argv
if not codex and "-p" not in argv:
    sys.exit(0)
servers = {}
for i, arg in enumerate(argv):
    if arg == "--mcp-config" and i + 1 < len(argv):
        servers.update(json.load(open(argv[i + 1])).get("mcpServers", {}))
    if arg.startswith("mcp_servers.") and "=" in arg:
        key, value = arg.split("=", 1)
        _, name, prop = key.split(".", 2)
        if prop == "url":
            servers.setdefault(name, {})["url"] = json.loads(value)
        if prop == "bearer_token_env_var":
            servers.setdefault(name, {})["headers"] = {"Authorization": "Bearer " + os.environ[json.loads(value)]}
at = -1 if codex else argv.index("-p") + 1
if "--input-format" in argv and argv[argv.index("--input-format") + 1] == "stream-json":
    prompt = json.loads(sys.stdin.readline())["message"]["content"]
else:
    piped = argv[at] == "-" if codex else argv[at].startswith("--")
    prompt = sys.stdin.read() if piped else argv[at]
if not prompt:
    sys.exit("fake cli: empty input")
said = prompt.rsplit("\n[User Message]\n", 1)[-1]

def rpc(name, method, params):
    if name not in servers:
        return {"missing_server": name}
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
    headers = dict(servers[name].get("headers", {}))
    headers["Content-Type"] = "application/json"
    req = urllib.request.Request(servers[name]["url"], data=body, method="POST", headers=headers)
    try:
        return json.loads(urllib.request.urlopen(req, timeout=20).read().decode())
    except Exception as exc:
        return {"transport_error": str(exc)}

rule = {}
rules = os.path.join(log, "rules")
for name in sorted(os.listdir(rules)):
    if not name.endswith(".json"):
        continue
    path = os.path.join(rules, name)
    try:
        candidate = json.load(open(path))
        if candidate["when"] not in said:
            continue
        os.rename(path, path + ".used")
    except (FileNotFoundError, ValueError):
        continue
    rule = candidate
    break

sid = "%s-%d" % ("codex" if codex else "claude", os.getpid())
if codex:
    emit({"type": "thread.started", "thread_id": sid})
else:
    emit({"type": "system", "subtype": "init", "session_id": sid})
results = []
record = os.path.join(log, "turn-%020d-%d.json" % (time.time_ns(), os.getpid()))

def save(finished):
    turn = {"when": rule.get("when"), "finished": finished, "provider": "codex" if codex else "claude", "prompt": prompt, "results": results, "mcp": {name: server.get("url") for name, server in servers.items()}}
    tmp = os.path.join(log, ".turn-%d.tmp" % os.getpid())
    json.dump(turn, open(tmp, "w"))
    os.replace(tmp, record)

TEAMMATE = '''
import os, signal, sys, time
log, name = sys.argv[1], sys.argv[2]

def watch(role):
    def told(number, frame):
        open(os.path.join(log, "signal-%s-%s" % (name, role)), "a").write("%d " % number)
    for number in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(number, told)
    path = os.path.join(log, "pid-%s-%s" % (name, role))
    open(path + ".part", "w").write(str(os.getpid()))
    os.rename(path + ".part", path)
    deadline = time.time() + 90
    while os.path.isdir(log) and time.time() < deadline:
        time.sleep(0.05)
    os._exit(0)

if "loose" in sys.argv[3:]:
    middle = os.fork()
    if middle == 0:
        if os.fork() == 0:
            watch("loose")
        os._exit(0)
    os.waitpid(middle, 0)
watch("member")
'''

def start_teammate(name, roles):
    quiet = {"stdin": subprocess.DEVNULL, "stdout": subprocess.DEVNULL, "stderr": subprocess.DEVNULL}
    subprocess.Popen([sys.executable, "-c", TEAMMATE, log, name] + roles, start_new_session=True, **quiet)
    while not all(os.path.exists(os.path.join(log, "pid-%s-%s" % (name, role))) for role in roles):
        time.sleep(0.02)

for step in rule.get("steps", []):
    if "stubborn" in step:
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
    if "teammate" in step:
        start_teammate(step["teammate"], step["roles"])
    if "todos" in step:
        emit({"type": "assistant", "message": {"id": "todo-" + sid, "content": [{"type": "tool_use", "id": "tu-" + sid, "name": "TodoWrite", "input": {"todos": step["todos"]}}]}})
        emit({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "tu-" + sid, "is_error": False, "content": "Todos updated"}]}})
    for event in step.get("emit", []):
        emit(event)
    if "hold" in step:
        save(False)
        open(os.path.join(log, "ready-" + step["hold"]), "w").write("1")
        deadline = time.time() + 60
        while not os.path.exists(os.path.join(log, "go-" + step["hold"])) and time.time() < deadline:
            time.sleep(0.03)
    if "list" in step:
        results.append(rpc(step["list"], "tools/list", {}))
    if "tool" in step:
        results.append(rpc(step["server"], "tools/call", {"name": step["tool"], "arguments": step["arguments"]}))
save(True)
if rule.get("fail"):
    sys.stderr.write("synthetic failure\n")
    sys.exit(3)
text = rule.get("say", "ok")
if codex:
    if text:
        emit({"type": "item.completed", "item": {"type": "agent_message", "text": text}})
    emit({"type": "turn.completed", "usage": {"input_tokens": 1, "output_tokens": 1}})
else:
    if text:
        emit({"type": "assistant", "message": {"id": "m-" + sid, "content": [{"type": "text", "text": text}]}})
    emit({"type": "result", "subtype": "success", "session_id": sid, "result": text, "usage": rule.get("usage", {})})
"#;

#[cfg(target_os = "macos")]
const SANDBOXED_AGY: &str = r#"#!__PY__
import errno, json, socket, sys, urllib.error, urllib.request
if sys.argv[1:] == ["--version"]:
    print("1.6.7", flush=True)
if "acp" not in sys.argv:
    sys.exit(0)
responses = json.loads(r'''__RESPONSES__''')
servers = {}

def emit(obj):
    print(json.dumps(obj), flush=True)

def rpc(server, token, method, params):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
    headers = {"Content-Type": "application/json", "Authorization": token}
    req = urllib.request.Request(server["url"], data=body, method="POST", headers=headers)
    try:
        return json.loads(urllib.request.urlopen(req, timeout=20).read().decode())
    except urllib.error.HTTPError as exc:
        return {"http": exc.code}

def allowed(session_id, name, args):
    call = {"sessionUpdate": "tool_call", "toolCallId": "call-1", "name": name, "args": args, "status": "pending", "kind": "other", "title": "Run " + name, "rawInput": args}
    options = [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}, {"optionId": "deny", "name": "Deny", "kind": "reject_once"}]
    emit({"jsonrpc": "2.0", "id": "ask-" + name, "method": "session/request_permission", "params": {"sessionId": session_id, "toolCall": call, "options": options}})
    return json.loads(sys.stdin.readline())["result"]["outcome"].get("optionId")

def work(session_id):
    seen = {}
    try:
        socket.create_connection(("127.0.0.1", __DESK_PORT__), timeout=5).close()
        seen["desk"] = "open"
    except OSError as exc:
        seen["desk"] = errno.errorcode.get(exc.errno)
    server = servers.get("afdesk_work_items")
    if not server:
        return seen
    token = server["headers"][0]["value"]
    seen["url"] = server["url"]
    seen["tools"] = [tool["name"] for tool in rpc(server, token, "tools/list", {})["result"]["tools"]]
    seen["otherTool"] = rpc(server, token, "tools/call", {"name": "desk_snapshot", "arguments": {}})["error"]["data"]["code"]
    seen["otherToken"] = rpc(server, "Bearer __INSTALL_TOKEN__", "tools/list", {})
    result = {"title": "확인해 주세요", "content": "가" * 60000}
    seen["asked"] = {name: allowed(session_id, name, {"title": "t"}) for name in ["run_command", "mcp_afdesk_work_items_desk_snapshot", "mcp_afdesk_work_items_desk_session_work_submit_result"]}
    if seen["asked"]["mcp_afdesk_work_items_desk_session_work_submit_result"] != "allow":
        return seen
    seen["submitted"] = "result" in rpc(server, token, "tools/call", {"name": "desk_session_work_submit_result", "arguments": result})
    return seen

for line in sys.stdin:
    if not line.strip():
        continue
    msg = json.loads(line)
    method, params = msg.get("method"), msg.get("params", {})
    if method is None or "id" not in msg:
        continue
    result = responses.get(method, {})
    if method == "session/new":
        servers = {server["name"]: server for server in params["mcpServers"]}
    if method == "session/set_mode":
        result = {"modeId": params["modeId"]}
    if method == "session/set_config_option":
        result = {"configOptions": [{"id": params["configId"], "type": "select", "currentValue": params["value"]}]}
    if method == "session/prompt":
        text = json.dumps(work(params["sessionId"]))
        emit({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": params["sessionId"], "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}}})
        result = {"stopReason": "end_turn"}
    emit({"jsonrpc": "2.0", "id": msg["id"], "result": result})
    if method == "session/close":
        break
"#;

const FAKE_AF: &str = r#"#!/bin/sh
set -eu
root="${0%/*}"
if [ "$1" = scope ] && [ "$2" = exec ]; then
  while [ "$1" != -- ]; do shift; done
  shift
  case "$1" in "$root"/bin/*) exec "$@" ;; *) exit 2 ;; esac
fi
printf '%s human=%s\n' "$*" "${AF_HUMAN_SURFACE-unset}" >> "$root/af.log"
if [ -f "$root/hold-$1" ] && mv "$root/hold-$1" "$root/logs/ready-$1" 2>/dev/null; then
  while [ -d "$root/logs" ] && [ ! -f "$root/logs/go-$1" ]; do sleep 0.02; done
fi
case "${1:-}" in
  host) printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d' ;;
  state-root) printf '{"resolved":"%s/state-root","source":"env"}\n' "$root" ;;
  start)
    if [ -f "$root/full" ]; then
      printf '%s\n' 'af: at_capacity' >&2
      exit 2
    fi
    if [ -f "$root/refusal.json" ]; then
      cat "$root/refusal.json"
      exit 2
    fi
    if [ -f "$root/no-answer" ]; then exit 0; fi
    n=$(grep -c '^start ' "$root/af.log")
    printf '%s\000' "$@" > "$root/start-$n.argv"
    printf '{"run":"run-%s","branch":"af/run-%s","worktree":"%s/wt"}\n' "$n" "$n" "$root"
    ;;
  status)
    if [ "${2:-}" = "--all" ] && [ -f "$root/board.json" ]; then
      cat "$root/board.json"
    elif [ "${2:-}" = "--board" ] && [ -f "$root/project-board.json" ]; then
      cat "$root/project-board.json"
    elif [ "${2:-}" = "--project" ] && [ "${4:-}" = "--board" ] && [ -f "$root/project-board.json" ]; then
      cat "$root/project-board.json"
      printf '%s\n' "$3" >> "$root/board-polled.log"
    else
      printf '%s\n' '{"schema":"af-board/1","runs":[],"requests":[],"prs":[]}'
    fi
    ;;
  project)
    if [ "${2:-}" = "add" ]; then cat "$root/project-add.json"; fi
    ;;
  abort)
    if [ "${2:-}" = "--request" ] && [ -n "${3:-}" ]; then
      python3 - "$root" "$3" <<'PY'
import json, os, pathlib, sys
root = pathlib.Path(sys.argv[1])
req_id = sys.argv[2]
for name in ("project-board.json", "board.json"):
    path = root / name
    if not path.exists():
        continue
    data = json.loads(path.read_text())
    def patch(reqs):
        for r in reqs:
            if r.get("request_id") == req_id:
                r["state"] = "cancelled"
    if isinstance(data.get("requests"), list):
        patch(data["requests"])
    for proj in data.get("projects", []):
        if isinstance(proj.get("requests"), list):
            patch(proj["requests"])
        board = proj.get("board")
        if isinstance(board, dict) and isinstance(board.get("requests"), list):
            patch(board["requests"])
    pending = path.with_suffix(f".{os.getpid()}.abort-part")
    pending.write_text(json.dumps(data))
    pending.replace(path)
PY
    fi
    if [ -f "$root/timeout-abort-once" ]; then
      rm -f "$root/timeout-abort-once"
      exit 1
    fi
    ;;
  --version) printf '%s\n' 'af 2.5.0' ;;
  doctor)
    if [ -f "$root/doctor.json" ]; then
      cat "$root/doctor.json"
    elif [ -f "$root/slow-doctor.json" ]; then
      sleep 4
      cat "$root/slow-doctor.json"
    fi
    ;;
  decl)
    if [ -f "$root/decl-down" ]; then
      printf '%s\n' 'decl check crashed' >&2
      exit 1
    fi
    printf '%s\n' '{"ok":true,"expanded":{"nodes":[{"name":"work","kind":"agent_step"},{"name":"done","kind":"done","params":{"disposition":"pr"}}],"edges":[]},"errors":[]}'
    ;;
esac
"#;

fn write_exec(path: &Path, body: &str) {
    super::test_cache::write_executable(path, body);
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = af_desk_server::git_env::git_std_command()
        .args([
            "-c",
            "user.name=pm-work",
            "-c",
            "user.email=pm-work@example.com",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn python3_path() -> &'static str {
    static PY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PY.get_or_init(|| {
        let out = Command::new("python3")
            .args(["-c", "import sys; print(sys.executable)"])
            .output()
            .expect("spawn python3");
        assert!(
            out.status.success(),
            "python3 executable lookup failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        assert!(!path.is_empty(), "python3 returned empty executable path");
        path
    })
    .as_str()
}

const NEVER_ANSWERS: &str = "never answers";

#[derive(Default)]
struct Outbox {
    bodies: Mutex<Vec<Value>>,
    answer: Mutex<Option<(&'static str, &'static str)>>,
}

async fn spawn_fake_slack() -> (SocketAddr, Arc<Outbox>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind slack");
    let addr = listener.local_addr().expect("slack addr");
    let outbox = Arc::new(Outbox::default());
    let seen = Arc::clone(&outbox);
    tokio::spawn(async move {
        let mut unanswered = Vec::new();
        while let Ok((mut sock, _)) = listener.accept().await {
            let mut raw = Vec::new();
            let mut buf = [0u8; 8192];
            let body = loop {
                let n = sock.read(&mut buf).await.unwrap_or(0);
                raw.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&raw).into_owned();
                if let Some((_, body)) = text.split_once("\r\n\r\n")
                    && let Ok(body) = serde_json::from_str::<Value>(body)
                {
                    break Some(body);
                }
                if n == 0 {
                    break None;
                }
            };
            if let Some(body) = body {
                seen.bodies.lock().expect("bodies").push(body);
            }
            let (status, answer) = seen
                .answer
                .lock()
                .expect("answer")
                .unwrap_or(("200 OK", r#"{"ok":true,"ts":"1733600000.000100"}"#));
            if status == NEVER_ANSWERS {
                unanswered.push(sock);
                continue;
            }
            let _ = sock
                .write_all(
                    format!(
                        "HTTP/1.1 {status}\r\nlocation: http://connector.test.example/api/moved\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                        answer.len()
                    )
                    .as_bytes(),
                )
                .await;
        }
    });
    (addr, outbox)
}

struct Fx {
    root: PathBuf,
    server: Option<RunningServer>,
    slack: SocketAddr,
    keystore: Arc<InMemoryKeyStore>,
    outbox: Arc<Outbox>,
    process: Option<(Child, u16)>,
}

impl Drop for Fx {
    fn drop(&mut self) {
        self.kill_process();
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Fx {
    async fn start(label: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("af-pm-work-{label}-{}", uuid::Uuid::new_v4()));
        for dir in ["bin", "home", "lock", "data", "logs/rules", "wt"] {
            fs::create_dir_all(root.join(dir)).expect("mkdir");
        }
        let provider_script = SCRIPTED_PROVIDER.replace("__PY__", python3_path());
        for name in ["claude", "codex"] {
            write_exec(&root.join("bin").join(name), &provider_script);
        }
        let af = root.join("fake-af.sh");
        write_exec(&af, FAKE_AF);
        fs::write(
            root.join("data/tools.lock.json"),
            json!({ "schema": 1, "af": { "path": af.display().to_string() } }).to_string(),
        )
        .expect("tools lock");
        let (slack, outbox) = spawn_fake_slack().await;
        let mut fx = Self {
            root,
            server: None,
            slack,
            keystore: Arc::new(InMemoryKeyStore::new()),
            outbox,
            process: None,
        };
        fx.boot().await;
        fx
    }

    async fn boot(&mut self) {
        let (bin_dir, home_dir) = (self.root.join("bin"), self.root.join("home"));
        let data_dir = self.root.join("data");
        let config = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TEST_TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home: self.root.join("lock"),
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "0.0.0-pm-work".to_string(),
            instance_id: "pm-work".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let server =
            spawn_server_with_isolated_discovery(config, home_dir.clone(), bin_dir.clone(), true)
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
            home_dir: home_dir.clone(),
            child_env: BTreeMap::from([
                (
                    "PATH".to_string(),
                    format!("{}:/usr/bin:/bin", bin_dir.display()),
                ),
                ("HOME".to_string(), home_dir.display().to_string()),
            ]),
            stripped_env_prefixes: ["ANTHROPIC_", "OPENAI_", "CLAUDE_", "CODEX_", "AGY_"]
                .map(str::to_string)
                .to_vec(),
        }));
        let vault = Arc::new(ServerVault::with_backends(
            Some(data_dir),
            Arc::clone(&self.keystore) as Arc<_>,
            Arc::new(MapEnvLookup::empty()),
        ));
        let _ = vault.load_persisted();
        server.replace_test_vault(vault);
        server.set_connector_egress_override("connector.test.example:80", self.slack);
        server.set_test_pm_work_busy_interval(Some(Duration::from_millis(50)));
        self.server = Some(server);
    }

    async fn restart(&mut self) {
        self.server.take().expect("running").shutdown().await;
        self.boot().await;
    }

    fn kill_process(&mut self) {
        if let Some((mut process, _)) = self.process.take() {
            let _ = process.kill();
            let _ = process.wait();
        }
    }

    async fn restart_as_process(&mut self) {
        self.server.take().expect("running").shutdown().await;
        let token = self.root.join("token");
        fs::write(&token, TEST_TOKEN).expect("token");
        fs::set_permissions(&token, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .expect("token mode");
        let mut process = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ))
        .env_clear()
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", self.root.join("bin").display()),
        )
        .env("HOME", self.root.join("home"))
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_TEST_PROVIDER_BIN", self.root.join("bin/claude"))
        .env("AFDESK_VAULT_KEY", "0123456789abcdef".repeat(4))
        .env(
            "AFDESK_MIGRATIONS_DIR",
            af_desk_db::test_support::migrations_dir(),
        )
        .args(["--host", "127.0.0.1", "--port", "0", "--token-file"])
        .arg(&token)
        .arg("--lock-home")
        .arg(self.root.join("lock"))
        .arg("--data-dir")
        .arg(self.root.join("data"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("server process");
        let mut ready = String::new();
        BufReader::new(process.stdout.take().expect("stdout"))
            .read_line(&mut ready)
            .expect("ready line");
        let ready: Value = serde_json::from_str(ready.trim()).expect("ready json");
        let port = ready["port"].as_u64().expect("port") as u16;
        self.process = Some((process, port));
    }

    fn pid(&self, teammate: &str, role: &str) -> u32 {
        fs::read_to_string(self.root.join(format!("logs/pid-{teammate}-{role}")))
            .expect("pid file")
            .parse()
            .expect("pid")
    }

    fn signals(&self, teammate: &str, role: &str) -> String {
        fs::read_to_string(self.root.join(format!("logs/signal-{teammate}-{role}")))
            .unwrap_or_default()
    }

    fn port(&self) -> u16 {
        if let Some((_, port)) = &self.process {
            return *port;
        }
        self.server.as_ref().expect("running").port()
    }

    async fn call_as(
        &self,
        token: &str,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let stream = TcpStream::connect(("127.0.0.1", self.port()))
            .await
            .expect("connect");
        let (mut tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let payload = body.map(|value| value.to_string()).unwrap_or_default();
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.port()))
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(Full::new(bytes::Bytes::from(payload)))
            .expect("request");
        let response = tx.send_request(request).await.expect("send");
        let status = response.status();
        let raw = response
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
    }

    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.call_as(TEST_TOKEN, method, path, body).await
    }

    async fn ok(&self, method: Method, path: &str, body: Option<Value>) -> Value {
        let (status, value) = self.call(method, path, body).await;
        assert!(status.is_success(), "{path}: {status} {value}");
        value
    }

    async fn refused(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        want: (StatusCode, &str),
    ) -> Value {
        let (status, value) = self.call(method, path, body).await;
        assert_eq!(
            (status, value["error"]["code"].as_str()),
            (want.0, Some(want.1)),
            "{path}: {value}"
        );
        value
    }

    async fn hides(
        &self,
        token: &str,
        method: Method,
        path: &str,
        session_id: &str,
        body: Option<Value>,
    ) {
        let missing = "00000000-0000-4000-8000-000000000000";
        let (status, denied) = self
            .call_as(token, method.clone(), path, body.clone())
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {denied}");
        assert_eq!(
            denied["error"]["code"], "session_not_found",
            "{path}: {denied}"
        );
        let (status, absent) = self
            .call_as(token, method, &path.replace(session_id, missing), body)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {absent}");
        assert_eq!(
            denied.to_string().replace(session_id, missing),
            absent.to_string(),
            "{path}"
        );
    }

    async fn turn_on(&self) {
        self.ok(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "sessions": { "pmWorkTasks": true } })),
        )
        .await;
    }

    async fn project(&self, name: &str) -> Desk {
        let desk = self.project_without_permission(name).await;
        self.allow_project(&desk, "auto").await;
        desk
    }

    async fn allow_project(&self, desk: &Desk, autonomy: &str) {
        self.ok(
            Method::PATCH,
            &format!("/api/projects/{}", desk.project_id),
            Some(json!({ "autonomy": autonomy })),
        )
        .await;
    }

    async fn project_without_permission(&self, name: &str) -> Desk {
        let dir = self.root.join(name);
        fs::create_dir_all(dir.join("src")).expect("repo");
        git(&dir, &["init", "-q", "-b", "main"]);
        fs::write(dir.join("src/a.rs"), "fn a() {}\n").expect("seed");
        fs::create_dir_all(dir.join(".agent-flow")).expect("team dir");
        fs::write(
            dir.join(TEAM_YAML),
            "schema: 1\ncomposition:\n  id: core-stage1\n  version: 1\n",
        )
        .expect("default workflow");
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "seed"]);
        let created = self
            .ok(
                Method::POST,
                "/api/projects",
                Some(json!({ "name": name, "path": dir.display().to_string() })),
            )
            .await;
        let project_id = created["project"]["id"].as_str().expect("id").to_string();
        let role = self
            .ok(
                Method::POST,
                &format!("/api/orchestration/projects/{project_id}/pm"),
                Some(json!({ "provider": "claude" })),
            )
            .await;
        self.write_board(json!([{
            "id": project_id,
            "path": dir.display().to_string(),
            "cards": [],
            "runs": [],
        }]));
        Desk {
            pm: role["session"]["id"].as_str().expect("pm").to_string(),
            head: git(&dir, &["rev-parse", "HEAD"]),
            project_id,
            dir,
        }
    }

    fn rule(&self, when: &str, steps: Value) {
        self.rule_with(json!({ "when": when, "steps": steps }));
    }

    fn rule_with(&self, rule: Value) {
        let dir = self.root.join("logs/rules");
        let count = fs::read_dir(&dir).expect("rules").count();
        let part = dir.join(format!("{count:04}.part"));
        fs::write(&part, rule.to_string()).expect("rule");
        fs::rename(&part, dir.join(format!("{count:04}.json"))).expect("publish rule");
    }

    fn release(&self, hold: &str) {
        fs::write(self.root.join("logs").join(format!("go-{hold}")), "1").expect("release");
    }

    async fn held(&self, hold: &str) {
        let path = self.root.join("logs").join(format!("ready-{hold}"));
        tokio::time::timeout(TIMEOUT, async {
            while !path.exists() {
                tokio::time::sleep(POLL).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{hold} never started"));
    }

    fn turns(&self) -> Vec<Value> {
        let mut names: Vec<PathBuf> = fs::read_dir(self.root.join("logs"))
            .expect("logs")
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("turn-"))
            })
            .collect();
        names.sort();
        names
            .iter()
            .map(|path| serde_json::from_slice(&fs::read(path).expect("turn")).expect("turn json"))
            .collect()
    }

    async fn turn(&self, when: &str) -> Value {
        self.turn_matching(when, true).await
    }

    async fn turn_matching(&self, when: &str, finished: bool) -> Value {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                if let Some(turn) =
                    self.turns().into_iter().rev().find(|turn| {
                        turn["when"] == when && (!finished || turn["finished"] == true)
                    })
                {
                    return turn;
                }
                tokio::time::sleep(POLL).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("no turn for {when}"))
    }

    async fn turn_matching_prompt(&self, part: &str) -> Value {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let said = self.turns().into_iter().find(|turn| {
                    turn["finished"] == true
                        && turn["prompt"]
                            .as_str()
                            .is_some_and(|text| text.contains(part))
                });
                if let Some(turn) = said {
                    return turn;
                }
                tokio::time::sleep(POLL).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("nothing said {part}"))
    }

    fn af_calls(&self, verb: &str) -> Vec<String> {
        fs::read_to_string(self.root.join("af.log"))
            .unwrap_or_default()
            .lines()
            .filter(|line| line.starts_with(&format!("{verb} ")))
            .map(str::to_string)
            .collect()
    }

    fn board(&self, desk: &Desk, task_id: &str, run: &str, state: Value) {
        let mut entry = json!({
            "run": run,
            "origin": format!("card:{task_id}"),
            "desired": "live",
            "provider": "claude",
            "worktree": self.root.join("wt").display().to_string(),
        });
        for (key, value) in state.as_object().expect("state") {
            entry[key] = value.clone();
        }
        self.write_board(json!([{
            "id": desk.project_id,
            "path": desk.dir.display().to_string(),
            "cards": [{
                "key": format!("card:{task_id}"),
                "origin": format!("card:{task_id}"),
                "card_state": entry["card_state"],
                "run": run,
            }],
            "runs": [entry],
        }]));
    }

    fn write_board(&self, projects: Value) {
        let board = json!({ "schema": "af-board/1", "projects": projects, "global": {} });
        fs::write(self.root.join("board.part"), board.to_string()).expect("board");
        fs::rename(self.root.join("board.part"), self.root.join("board.json")).expect("board");
    }

    async fn say(&self, session_id: &str, text: &str) {
        self.ok(
            Method::POST,
            &format!("/api/sessions/{session_id}/messages"),
            Some(json!({ "text": text })),
        )
        .await;
    }

    fn db(&self) -> Arc<DeskDb> {
        let state = self.server.as_ref().expect("server").state();
        Arc::clone(state.db.as_ref().expect("db"))
    }

    fn gather_for(&self, window: Duration) {
        let server = self.server.as_ref().expect("server");
        server
            .orchestration()
            .coalescer
            .with_coalescer(|coalescer| {
                *coalescer = WakeCoalescer::new(WakeCoalesceConfig {
                    window,
                    ..WakeCoalesceConfig::default()
                });
            });
    }

    fn pm_wakes(&self, desk: &Desk) -> Vec<(String, String)> {
        self.db()
            .with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT t.status, COALESCE((SELECT json_extract(i.data, '$.input.text') \
                     FROM items i WHERE i.session_id = t.session_id AND i.turn_id = t.id \
                     AND i.kind = 'user_message'), t.error) FROM turns t \
                     WHERE t.session_id = ?1 AND t.kind = 'pm_wake' ORDER BY t.rowid",
                )?;
                let rows = stmt.query_map([&desk.pm], |r| Ok((r.get(0)?, r.get(1)?)))?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })
            .expect("pm wakes")
    }

    async fn settled_wakes(&self, desk: &Desk) -> Vec<(String, String)> {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        self.pm_wakes(desk)
    }

    async fn woken(&self, desk: &Desk, times: usize, status: &str) -> Vec<(String, String)> {
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        loop {
            let wakes = self.pm_wakes(desk);
            if wakes.len() >= times && wakes.iter().all(|(now, _)| now == status) {
                let settled = self.settled_wakes(desk).await;
                assert_eq!(settled.len(), times, "{settled:#?}");
                return settled;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the PM was not woken {times} times: {wakes:#?}"
            );
            tokio::time::sleep(POLL).await;
        }
    }

    async fn refuses_unstartable(&self, desk: &Desk, plan: &Value, unsupported: SupportedProvider) {
        let path = format!(
            "/api/projects/{}/swarm/batches/{}",
            desk.project_id,
            plan["data"]["plan_id"].as_str().expect("plan id")
        );
        let detail = self.ok(Method::GET, &path, None).await;
        let batches = format!("/api/projects/{}/swarm/batches", desk.project_id);
        let proposed = self.ok(Method::GET, &batches, None).await;
        for warnings in [
            &plan["data"]["warnings"],
            &proposed["batches"][0]["warnings"],
            &detail["warnings"],
        ] {
            let blocked = warnings
                .as_array()
                .expect("warnings")
                .iter()
                .filter(|row| row["code"] == "provider_mcp_unsupported")
                .collect::<Vec<_>>();
            assert_eq!(blocked.len(), 1, "{warnings}");
            assert!(
                blocked[0]["message"]
                    .as_str()
                    .expect("message")
                    .contains(unsupported.descriptor().display_name),
                "{warnings}"
            );
            assert_eq!(blocked[0].get("unblock"), Some(&Value::Null));
        }
        for item in detail["slices"].as_array().expect("slices") {
            let blocked = item["ref"] == "blocked";
            assert_eq!(item["startable"], !blocked, "{detail}");
            assert_eq!(
                item["blocked"]["code"].as_str(),
                blocked.then_some("provider_mcp_unsupported"),
                "{detail}"
            );
        }
        let sessions = session_count(&self.db());
        let (status, refused) = self.approve(desk, plan).await;
        assert_eq!(status, StatusCode::CONFLICT, "{refused}");
        assert_eq!(
            refused["error"]["code"], "provider_mcp_unsupported",
            "{refused}"
        );
        tokio::time::sleep(Duration::from_millis(400)).await;
        let view = self.tasks(desk).await;
        for task in view["tasks"].as_array().expect("tasks") {
            assert_eq!(task["reason"], "plan_not_approved", "{view:#}");
        }
        assert_eq!(session_count(&self.db()), sessions);
        assert!(self.af_calls("start").is_empty());
    }

    async fn tasks(&self, desk: &Desk) -> Value {
        self.ok(Method::GET, &desk.tasks_path(), None).await
    }

    async fn until(&self, desk: &Desk, what: &str, ready: impl Fn(&Value) -> bool) -> Value {
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        loop {
            let view = self.tasks(desk).await;
            if ready(&view) {
                return view;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out: {what}\n{view:#}\nlast turn: {:#}",
                self.turns().last().unwrap_or(&Value::Null)
            );
            tokio::time::sleep(POLL).await;
        }
    }

    async fn until_status(&self, desk: &Desk, wanted: &[(&str, &str, Option<&str>)]) -> Value {
        self.until(desk, &format!("{wanted:?}"), |view| {
            wanted.iter().all(|(slice, status, reason)| {
                let task = task(view, slice);
                task["status"] == *status && task["reason"].as_str() == *reason
            })
        })
        .await
    }

    async fn plan(&self, desk: &Desk, slices: Value) -> Value {
        let has_checks = slices.as_array().expect("slices").iter().any(|slice| {
            slice["completion"]
                .as_str()
                .is_none_or(|completion| completion == "checks")
        });
        let mut arguments = json!({ "slices": slices });
        if has_checks {
            arguments["baseOid"] = json!(desk.head);
        }
        self.rule(
            "나눠서 해 줘",
            json!([
                { "list": "afdesk_pm" },
                {
                    "server": "afdesk_pm",
                    "tool": "plan_slices",
                    "arguments": arguments,
                }
            ]),
        );
        self.say(&desk.pm, "나눠서 해 줘").await;
        let turn = self.turn("나눠서 해 줘").await;
        let planned = turn["results"][1]["result"]["structuredContent"].clone();
        fs::remove_file(self.last_turn_file()).expect("consume plan turn");
        planned
    }

    fn last_turn_file(&self) -> PathBuf {
        fs::read_dir(self.root.join("logs"))
            .expect("logs")
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("turn-"))
            })
            .max()
            .expect("turn file")
    }

    async fn approve(&self, desk: &Desk, plan: &Value) -> (StatusCode, Value) {
        let data = &plan["data"];
        self.call(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{}/approve",
                desk.project_id,
                data["plan_id"]
                    .as_str()
                    .unwrap_or_else(|| panic!("plan id: {plan}"))
            ),
            Some(json!({ "planSha": data["plan_sha"] })),
        )
        .await
    }

    async fn answer(&self, task: &Value, response: Value) -> (StatusCode, Value) {
        self.call(
            Method::POST,
            &format!(
                "/api/sessions/{}/respond",
                task["request"]["sessionId"].as_str().expect("session")
            ),
            Some(json!({ "requestId": task["request"]["id"], "response": response })),
        )
        .await
    }

    async fn inbox(&self, request_id: &str) -> Option<Value> {
        let inbox = self.ok(Method::GET, "/api/inbox", None).await;
        let rows = inbox.as_array().or_else(|| inbox["items"].as_array());
        rows.expect("inbox rows")
            .iter()
            .find(|row| row["id"] == request_id)
            .cloned()
    }

    async fn send_approval_status(&self, db: &DeskDb, request_id: &str) -> String {
        let listed = self
            .ok(Method::GET, "/api/bots/publisher/approvals", None)
            .await;
        let approval_id = listed["approvals"]
            .as_array()
            .expect("approvals")
            .iter()
            .find(|row| row["runId"] == request_id)
            .and_then(|row| row["approvalId"].as_str())
            .unwrap_or_else(|| panic!("no approval for {request_id}: {listed}"));
        db.load_outbound_send_approval(approval_id)
            .expect("load approval")
            .expect("send approval")
            .send_status
    }

    async fn telegram_channel(&self) {
        self.ok(
            Method::POST,
            "/api/connectors",
            Some(json!({
                "id": "team-telegram",
                "kind": "telegram",
                "label": "홍보 텔레그램",
                "accountLabel": "홍보 텔레그램",
                "apiBaseUrl": "http://connector.test.example/api",
                "rememberSecrets": true,
                "secrets": { "botToken": "123456789:synthetic-telegram-value" }
            })),
        )
        .await;
        self.ok(
            Method::PUT,
            "/api/connectors/bots/publisher/bindings/team-telegram",
            Some(json!({ "mode": "send_with_approval", "ownerOnlyChat": true })),
        )
        .await;
    }

    async fn send_channel(&self) {
        self.ok(
            Method::POST,
            "/api/connectors",
            Some(json!({
                "id": "team-channel",
                "kind": "slack",
                "label": "홍보 채널",
                "accountLabel": "홍보 채널",
                "apiBaseUrl": "http://connector.test.example/api",
                "rememberSecrets": true,
                "secrets": { "botToken": "synthetic-channel-value" }
            })),
        )
        .await;
        self.ok(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "publisher",
                "slug": "publisher",
                "displayName": "publisher",
                "agentHarness": "codex",
                "subagentConfig": { "mode": "off" }
            })),
        )
        .await;
        self.ok(
            Method::PUT,
            "/api/connectors/bots/publisher/bindings/team-channel",
            Some(json!({ "mode": "send_with_approval", "ownerOnlyChat": true })),
        )
        .await;
    }
}

struct Desk {
    project_id: String,
    pm: String,
    head: String,
    dir: PathBuf,
}

impl Desk {
    fn tasks_path(&self) -> String {
        format!("/api/sessions/{}/work-tasks", self.pm)
    }

    fn action(&self, task: &Value, action: &str) -> String {
        format!(
            "{}/{}/{action}",
            self.tasks_path(),
            task["id"].as_str().expect("task id")
        )
    }
}

fn task(view: &Value, slice: &str) -> Value {
    view["tasks"]
        .as_array()
        .expect("tasks")
        .iter()
        .find(|task| task["ref"] == slice)
        .unwrap_or_else(|| panic!("no {slice} in {view:#}"))
        .clone()
}

fn work_tool(name: &str, arguments: Value) -> Value {
    json!({
        "server": "afdesk_work_items",
        "tool": format!("desk_session_work_{name}"),
        "arguments": arguments,
    })
}

fn slice(name: &str, provider: &str, extra: Value) -> Value {
    let mut slice = json!({
        "ref": name,
        "task": format!("{name} 작업을 해요"),
        "title": name,
        "provider": provider,
        "model": if provider == "codex" { "gpt-5.5" } else { "claude-sonnet-4-5" },
    });
    for (key, value) in extra.as_object().expect("extra") {
        slice[key] = value.clone();
    }
    slice
}

fn four_slices() -> Value {
    json!([
        slice(
            "app",
            "claude",
            json!({
                "kind": "dev", "completion": "checks",
                "ownedPaths": ["src/a.rs"], "acceptanceCommand": "cargo test"
            })
        ),
        slice(
            "poster",
            "claude",
            json!({ "kind": "design", "completion": "human_choice" })
        ),
        slice("copy", "codex", json!({ "completion": "human_approval" })),
        slice(
            "post",
            "claude",
            json!({
                "kind": "ad", "completion": "human_approval", "dependsOn": ["poster", "copy"]
            })
        ),
    ])
}

#[tokio::test]
async fn one_conversation_plans_runs_reviews_restarts_and_publishes() {
    let mut fx = Fx::start("journey").await;
    fx.send_channel().await;
    let snapshot = fx.ok(Method::GET, "/api/snapshot", None).await;
    assert_eq!(
        snapshot["capabilities"]["items"]["sessions.pm_work_tasks"],
        json!({ "state": "available" }),
        "{snapshot}"
    );
    let settings_path = fx.root.join("data/settings.json");
    if settings_path.exists() {
        let raw: Value = serde_json::from_slice(&fs::read(&settings_path).expect("read settings"))
            .expect("json");
        assert!(
            raw.pointer("/sessions/pmWorkTasks").is_none(),
            "journey must not rely on pmWorkTasks opt-in: {raw}"
        );
    }
    let desk = fx.project("alpha").await;
    let mut request = format!("ws://127.0.0.1:{}/ws", fx.port())
        .into_client_request()
        .expect("ws request");
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {TEST_TOKEN}").parse().expect("header"),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(request).await.expect("ws");

    let posters = json!([
        { "title": "따뜻한 색", "format": "svg", "content": "<svg id='warm'/>" },
        { "title": "차가운 색", "format": "svg", "content": "<svg id='cool'/>" }
    ]);
    fx.rule_with(json!({
        "when": "# poster",
        "steps": [
            { "list": "afdesk_work_items" },
            { "todos": [
                { "content": "자료 읽기", "status": "completed", "activeForm": "자료 읽기" },
                { "content": "시안 그리기", "status": "in_progress", "activeForm": "시안 그리기" }
            ] },
            { "hold": "poster" },
            work_tool("submit_result", json!({ "title": "시안을 골라 주세요", "options": posters }))
        ],
        "say": "작업을 완료했어요",
    }));
    fx.rule(
        "# copy",
        json!([
            { "hold": "copy" },
            work_tool("ask_owner", json!({ "question": "말투는 어떻게 할까요?", "options": ["편하게", "정중하게"] }))
        ]),
    );

    let plan = fx.plan(&desk, four_slices()).await;
    assert_eq!(
        plan["data"]["accepted"].as_array().map(Vec::len),
        Some(4),
        "{plan}"
    );
    let before = fx
        .until_status(
            &desk,
            &[
                ("app", "not_started", Some("plan_not_approved")),
                ("poster", "not_started", Some("plan_not_approved")),
                ("copy", "not_started", Some("plan_not_approved")),
                ("post", "not_started", Some("plan_not_approved")),
            ],
        )
        .await;
    assert!(fx.af_calls("start").is_empty());
    assert!(
        before["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["sessionId"].is_null())
    );

    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    fx.held("poster").await;
    fx.held("copy").await;
    let running = fx
        .until_status(
            &desk,
            &[
                ("app", "running", None),
                ("poster", "running", None),
                ("copy", "running", None),
                ("post", "waiting", Some("dependency")),
            ],
        )
        .await;
    assert_eq!(fx.af_calls("start").len(), 1);
    assert!(fx.af_calls("start")[0].ends_with("human=unset"));
    assert_eq!(task(&running, "copy")["provider"], "codex");
    let waiting_for: Vec<&str> = running["tasks"][3]["waitingFor"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|other| other["ref"].as_str())
        .collect();
    assert_eq!(waiting_for, ["poster", "copy"]);
    let poster_now = fx
        .until(&desk, "poster todo", |view| {
            task(view, "poster")["todo"]["total"] == 2
        })
        .await;
    assert_eq!(
        task(&poster_now, "poster")["todo"],
        json!({ "done": 1, "total": 2 })
    );
    assert_eq!(task(&poster_now, "poster")["activity"], "시안 그리기");
    println!("work-tasks sample\n{poster_now:#}");

    let detail = fx
        .ok(Method::GET, &format!("/api/sessions/{}", desk.pm), None)
        .await;
    assert_eq!(detail["workTasks"]["schema"], "desk-work-tasks/1");
    assert_eq!(
        detail["workTasks"]["tasks"].as_array().map(Vec::len),
        Some(4)
    );
    let poster_session = task(&running, "poster")["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    let poster_detail = fx
        .ok(
            Method::GET,
            &format!("/api/sessions/{poster_session}"),
            None,
        )
        .await;
    assert_eq!(poster_detail["session"]["purpose"], "work_task");
    assert_eq!(poster_detail["session"]["parentSessionId"], desk.pm);
    assert!(poster_detail.get("workTasks").is_none());

    fx.release("poster");
    let review = fx
        .until_status(&desk, &[("poster", "needs_review", Some("result"))])
        .await;
    let poster = task(&review, "poster");
    let poster_turn = fx.turn("# poster").await;
    let tools: Vec<&str> = poster_turn["results"][0]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert!(
        tools.contains(&"desk_session_work_submit_result"),
        "{tools:?}"
    );
    assert!(
        !tools.iter().any(|tool| tool.contains("plan_slices")),
        "{tools:?}"
    );
    let request_id = poster["request"]["id"].as_str().unwrap().to_string();
    let row = fx.inbox(&request_id).await.expect("inbox row");
    assert_eq!(row["requestId"], request_id.as_str());
    let one = fx
        .ok(
            Method::GET,
            &format!("{}/{}", desk.tasks_path(), poster["id"].as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(
        one["request"]["content"]["options"][1]["content"],
        "<svg id='cool'/>"
    );
    println!("work-task detail sample\n{one:#}");

    fx.release("copy");
    let asked = fx
        .until_status(&desk, &[("copy", "needs_review", Some("question"))])
        .await;
    let (status, _) = fx
        .answer(
            &poster,
            json!({ "kind": "answer", "answers": { "choice": ["option-9"] } }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, chosen) = fx
        .answer(
            &poster,
            json!({ "kind": "answer", "answers": { "choice": ["option-2"] } }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{chosen}");
    fx.until_status(
        &desk,
        &[
            ("poster", "done", None),
            ("post", "waiting", Some("dependency")),
        ],
    )
    .await;
    let (status, twice) = fx
        .answer(
            &poster,
            json!({ "kind": "answer", "answers": { "choice": ["option-1"] } }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{twice}");
    assert!(
        fx.inbox(&request_id)
            .await
            .is_none_or(|row| row["status"] != "open" && row["status"] != "pending")
    );

    let app_id = task(&asked, "app")["id"].as_str().unwrap().to_string();
    fx.board(
        &desk,
        &app_id,
        "run-1",
        json!({ "card_state": "WAITING", "waiting": { "kind": "human" } }),
    );
    fx.until_status(&desk, &[("app", "needs_review", Some("run_needs_you"))])
        .await;
    fx.board(&desk, &app_id, "run-1", json!({ "card_state": "WORKING" }));
    fx.until_status(&desk, &[("app", "running", None)]).await;
    let app = task(&asked, "app");
    fx.ok(Method::POST, &desk.action(&app, "pause"), None).await;
    assert!(
        fx.af_calls("pause")[0].contains("run-1 human=1"),
        "{:?}",
        fx.af_calls("pause")
    );
    fx.until_status(
        &desk,
        &[
            ("app", "paused", Some("user")),
            ("copy", "needs_review", Some("question")),
        ],
    )
    .await;
    fx.ok(Method::POST, &desk.action(&app, "resume"), None)
        .await;
    assert_eq!(fx.af_calls("resume").len(), 1);

    fx.rule(
        "편하게",
        json!([
            { "hold": "rewrite" },
            work_tool("submit_result", json!({ "title": "끊긴 결과", "content": "끊긴 결과" }))
        ]),
    );
    let copy = task(&asked, "copy");
    let (status, answered) = fx
        .answer(
            &copy,
            json!({ "kind": "answer", "answers": { "answer": ["편하게"] } }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answered}");
    fx.held("rewrite").await;
    fx.until_status(&desk, &[("copy", "running", None)]).await;

    let paused = fx
        .ok(Method::POST, &desk.action(&copy, "pause"), None)
        .await;
    assert_eq!(paused["task"]["status"], "paused", "{paused}");
    assert_eq!(paused["task"]["reason"], "user");
    fx.until_status(&desk, &[("app", "running", None), ("poster", "done", None)])
        .await;
    fx.rule("이어서", json!([{ "hold": "again" }]));
    fx.ok(Method::POST, &desk.action(&copy, "resume"), None)
        .await;
    fx.held("again").await;

    let starts_before = fx.af_calls("start").len();
    let paused_again = task(&fx.tasks(&desk).await, "copy");
    fx.rule(
        "automatic notice from the server",
        json!([{ "hold": "after" }]),
    );
    fx.restart().await;
    fx.held("after").await;
    let after = fx
        .until_status(
            &desk,
            &[
                ("app", "running", None),
                ("poster", "done", None),
                ("copy", "running", None),
                ("post", "waiting", Some("dependency")),
            ],
        )
        .await;
    assert_eq!(fx.af_calls("start").len(), starts_before);
    fx.ok(Method::POST, &desk.action(&paused_again, "pause"), None)
        .await;
    let turns_before = fx.turns().len();
    fx.restart().await;
    fx.until_status(
        &desk,
        &[("app", "running", None), ("copy", "paused", Some("user"))],
    )
    .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(fx.turns().len(), turns_before);
    assert_eq!(fx.af_calls("start").len(), starts_before);
    assert_eq!(task(&after, "copy")["sessionId"], copy["sessionId"]);

    fx.rule(
        "더 짧게",
        json!([work_tool(
            "submit_result",
            json!({ "title": "문구를 확인해 주세요", "content": "봄맞이 할인, 이번 주까지" })
        )]),
    );
    let copy_session = copy["sessionId"].as_str().unwrap();
    fx.rule("금요일", json!([]));
    fx.say(
        copy_session,
        "금요일로 바꿔 줘\n게시하지 말고 검토용으로만 준비해 줘",
    )
    .await;
    fx.until_status(&desk, &[("copy", "needs_review", Some("no_result"))])
        .await;
    fx.say(copy_session, "더 짧게 써 줘").await;
    let review = fx
        .until_status(&desk, &[("copy", "needs_review", Some("result"))])
        .await;

    fx.rule("상황 알려 줘", json!([]));
    fx.say(&desk.pm, "상황 알려 줘").await;
    let pm_prompt = fx.turn("상황 알려 줘").await["prompt"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        pm_prompt.contains("status=needs_review reason=result"),
        "{pm_prompt}"
    );
    let earlier = pm_prompt.find("금요일로 바꿔 줘");
    let limit = pm_prompt.find("게시하지 말고 검토용으로만 준비해 줘");
    let latest = pm_prompt.find("owner_said_in_task=\"더 짧게 써 줘\"");
    assert!(
        matches!((earlier, limit, latest), (Some(a), Some(b), Some(c)) if a < b && b < c),
        "{pm_prompt}"
    );

    fx.rule(
        "# post",
        json!([
            work_tool("request_send", json!({ "recipients": ["C1"], "body": "x" })),
            work_tool(
                "request_send",
                json!({
                    "connectorId": "team-channel",
                    "recipients": ["C_PROMO"],
                    "body": "봄맞이 할인, 이번 주까지"
                })
            )
        ]),
    );
    let (status, answer) = fx
        .answer(
            &task(&review, "copy"),
            json!({ "kind": "approval", "decision": "allow_once" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let sending = fx
        .until_status(
            &desk,
            &[
                ("copy", "done", None),
                ("post", "needs_review", Some("send")),
            ],
        )
        .await;
    let post_turn = fx.turn("# post").await;
    assert!(
        post_turn["prompt"]
            .as_str()
            .unwrap()
            .contains("<svg id='cool'/>")
    );
    assert!(
        !post_turn["prompt"]
            .as_str()
            .unwrap()
            .contains("<svg id='warm'/>")
    );
    assert!(post_turn["results"][0].to_string().contains("team-channel"));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(fx.outbox.bodies.lock().unwrap().is_empty());
    let (status, sent) = fx
        .answer(
            &task(&sending, "post"),
            json!({ "kind": "approval", "decision": "allow_once" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    fx.until_status(&desk, &[("post", "done", None)]).await;
    assert_eq!(
        *fx.outbox.bodies.lock().unwrap(),
        [json!({ "channel": "C_PROMO", "text": "봄맞이 할인, 이번 주까지" })]
    );

    fx.board(
        &desk,
        &app_id,
        "run-1",
        json!({ "card_state": "DONE", "desired": "done", "completed_at": "2026-12-23T06:00:00.000Z" }),
    );
    let finished = fx.until_status(&desk, &[("app", "done", None)]).await;
    let pauses = fx.af_calls("pause").len();
    for action in ["pause", "resume"] {
        fx.refused(
            Method::POST,
            &desk.action(&task(&finished, "app"), action),
            None,
            (StatusCode::CONFLICT, "task_already_done"),
        )
        .await;
    }
    assert_eq!(fx.af_calls("pause").len(), pauses);
    fx.ok(
        Method::POST,
        &format!("/api/sessions/{}/archive", desk.pm),
        None,
    )
    .await;

    let mut frames = Vec::new();
    while let Ok(Some(Ok(frame))) =
        tokio::time::timeout(Duration::from_millis(300), ws.next()).await
    {
        if let Message::Text(text) = frame
            && let Ok(frame) = serde_json::from_str::<Value>(&text)
            && frame["type"] == "work_tasks"
        {
            frames.push(frame);
        }
    }
    assert!(frames.len() > 3, "{frames:?}");
    assert!(frames.iter().all(|frame| {
        frame["sessionId"] == desk.pm
            && frame["projectId"] == desk.project_id
            && frame["revision"]
                .as_str()
                .is_some_and(|revision| revision.len() == 16)
    }));
    println!("work_tasks frame sample\n{:#}", frames[0]);
}

#[tokio::test]
async fn the_flag_off_keeps_the_plan_tool_and_reads_as_before() {
    let fx = Fx::start("off").await;
    fx.ok(
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "pmWorkTasks": false } })),
    )
    .await;
    let desk = fx.project("alpha").await;
    let refused = fx.plan(&desk, four_slices()).await;
    assert_eq!(refused["error"]["code"], "invalid_params", "{refused}");
    fx.refused(
        Method::GET,
        &desk.tasks_path(),
        None,
        (StatusCode::SERVICE_UNAVAILABLE, "capability_unavailable"),
    )
    .await;
    let detail = fx
        .ok(Method::GET, &format!("/api/sessions/{}", desk.pm), None)
        .await;
    assert!(detail.get("workTasks").is_none());
    let plain = json!(["a", "b"].map(|name| json!({
        "ref": name,
        "task": format!("{name} 작업"),
        "ownedPaths": [format!("src/{name}.rs")],
        "acceptanceCommand": "cargo test",
        "provider": "claude",
        "model": "claude-sonnet-4-5",
    })));
    let plan = fx.plan(&desk, plain).await;
    assert_eq!(
        plan["data"]["accepted"].as_array().map(Vec::len),
        Some(2),
        "{plan}"
    );
    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(fx.af_calls("start").len(), 2, "{approved}");
}

fn seven_drafts() -> Value {
    Value::Array(
        (1..=7)
            .map(|n| {
                slice(
                    &format!("draft{n}"),
                    "claude",
                    json!({ "kind": "design", "completion": "human_approval" }),
                )
            })
            .collect(),
    )
}

fn count(view: &Value, status: &str, reason: Option<&str>) -> usize {
    view["tasks"]
        .as_array()
        .expect("tasks")
        .iter()
        .filter(|task| task["status"] == status && task["reason"].as_str() == reason)
        .count()
}

#[tokio::test]
async fn a_full_pool_waits_and_a_freed_slot_starts_the_next_task() {
    let fx = Fx::start("slots").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    for n in 1..=7 {
        fx.rule(
            &format!("# draft{n}"),
            json!([{ "hold": format!("draft{n}") }]),
        );
    }
    let plan = fx.plan(&desk, seven_drafts()).await;
    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    let full = fx
        .until(&desk, "six running, one waiting", |view| {
            count(view, "running", None) == 6 && count(view, "waiting", Some("slot")) == 1
        })
        .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let still = fx.tasks(&desk).await;
    assert_eq!(count(&still, "running", None), 6, "{still:#}");
    let running = full["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["status"] == "running")
        .unwrap()["ref"]
        .as_str()
        .unwrap()
        .to_string();
    fx.release(&running);
    let next = fx
        .until(&desk, "the seventh starts", |view| {
            count(view, "running", None) == 6 && count(view, "waiting", Some("slot")) == 0
        })
        .await;
    let finished = task(&next, &running);
    assert_eq!(finished["status"], "needs_review", "{finished:#}");
    assert_eq!(finished["reason"], "no_result");
    for n in 1..=7 {
        fx.release(&format!("draft{n}"));
    }
    fx.until(&desk, "nothing is complete without a person", |view| {
        count(view, "needs_review", Some("no_result")) == 7
    })
    .await;
}

#[tokio::test]
async fn stop_archive_other_projects_and_agents_are_all_refused() {
    let fx = Fx::start("refused").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let other = fx.project("beta").await;
    fx.rule(
        "# one",
        json!([
            work_tool("submit_result", json!({ "title": "보세요", "content": "첫 결과", "taskId": "other" })),
            work_tool("submit_result", json!({ "title": "보세요", "options": [
                { "title": "가", "content": "가" }, { "title": "나", "content": "나" }
            ] })),
            work_tool("submit_result", json!({ "title": "보세요", "content": "첫 결과" })),
            { "hold": "one" }
        ]),
    );
    fx.rule("# two", json!([{ "hold": "two" }]));
    let approval = |name: &str, extra: Value| {
        let mut fields = json!({ "completion": "human_approval" });
        for (key, value) in extra.as_object().expect("extra") {
            fields[key] = value.clone();
        }
        slice(name, "claude", fields)
    };
    for (slices, code) in [
        (json!([approval("one", json!({}))]), "plan_needs_two_tasks"),
        (
            json!([
                approval("one", json!({ "dependsOn": ["two"] })),
                approval("two", json!({ "dependsOn": ["one"] }))
            ]),
            "invalid_dependency",
        ),
        (
            json!([
                approval("one", json!({ "ownedPaths": ["src/a.rs"] })),
                approval("two", json!({}))
            ]),
            "invalid_params",
        ),
        (
            json!([
                approval("one", json!({ "completion": "self_report" })),
                approval("two", json!({}))
            ]),
            "invalid_params",
        ),
    ] {
        let refused = fx.plan(&desk, slices).await;
        assert_eq!(refused["error"]["code"], code, "{refused}");
    }
    assert!(
        fx.tasks(&desk).await["tasks"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let two = json!([
        slice("one", "claude", json!({ "completion": "human_approval" })),
        slice("two", "codex", json!({ "completion": "human_approval" })),
        slice(
            "three",
            "claude",
            json!({ "completion": "human_approval", "dependsOn": ["two"] })
        ),
    ]);
    let plan = fx.plan(&desk, two).await;
    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    fx.held("one").await;
    fx.held("two").await;
    let view = fx
        .until_status(
            &desk,
            &[
                ("one", "needs_review", Some("result")),
                ("two", "running", None),
            ],
        )
        .await;
    let (one, two) = (task(&view, "one"), task(&view, "two"));

    fx.refused(
        Method::GET,
        &format!("{}/{}", other.tasks_path(), one["id"].as_str().unwrap()),
        None,
        (StatusCode::NOT_FOUND, "work_task_not_found"),
    )
    .await;
    fx.refused(
        Method::POST,
        &other.action(&one, "pause"),
        None,
        (StatusCode::NOT_FOUND, "work_task_not_found"),
    )
    .await;
    fx.refused(
        Method::GET,
        &format!(
            "/api/sessions/{}/work-tasks",
            one["sessionId"].as_str().unwrap()
        ),
        None,
        (StatusCode::NOT_FOUND, "work_tasks_not_found"),
    )
    .await;

    let phone = fx.phone("mobile:standard", &other.project_id).await;
    let reader = fx.phone("mobile:readonly", &desk.project_id).await;
    for (method, path) in [
        (Method::GET, desk.tasks_path()),
        (
            Method::GET,
            format!("{}/{}", desk.tasks_path(), two["id"].as_str().unwrap()),
        ),
        (Method::POST, desk.action(&two, "pause")),
        (Method::POST, desk.action(&two, "resume")),
    ] {
        fx.hides(&phone, method, &path, &desk.pm, None).await;
    }
    let respond = format!(
        "/api/sessions/{}/respond",
        one["sessionId"].as_str().unwrap()
    );
    let allow = json!({ "requestId": one["request"]["id"], "response": { "kind": "approval", "decision": "allow_once" } });
    let (status, denied) = fx
        .call_as(&phone, Method::POST, &respond, Some(allow.clone()))
        .await;
    let code = denied["error"]["code"].as_str();
    assert!(
        [
            (StatusCode::FORBIDDEN, Some("project_forbidden")),
            (StatusCode::NOT_FOUND, Some("session_not_found")),
        ]
        .contains(&(status, code)),
        "{status} {denied}"
    );
    for (path, body) in [
        (&respond, Some(allow.clone())),
        (&desk.action(&two, "pause"), None),
    ] {
        let (status, denied) = fx.call_as(&reader, Method::POST, path, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{denied}");
    }
    let inbox_id = one["request"]["id"].as_str().unwrap();
    let (status, kept) = fx
        .call(
            Method::POST,
            &format!("/api/inbox/{inbox_id}/resolve"),
            Some(json!({ "resolution": "allow_once" })),
        )
        .await;
    assert!(status.is_client_error(), "{status} {kept}");

    let archive = format!("/api/sessions/{}/archive", desk.pm);
    fx.ok(
        Method::POST,
        "/api/bots/estop",
        Some(json!({ "reason": "synthetic stop" })),
    )
    .await;
    fx.until_status(
        &desk,
        &[
            ("one", "needs_review", Some("result")),
            ("three", "paused", Some("estop")),
        ],
    )
    .await;
    fx.refused(
        Method::POST,
        &desk.action(&task(&view, "three"), "resume"),
        None,
        (StatusCode::CONFLICT, "estop_active"),
    )
    .await;
    fx.ok(
        Method::POST,
        "/api/bots/estop",
        Some(json!({ "active": false })),
    )
    .await;
    fx.rule("이어서", json!([{ "hold": "two-again" }]));
    fx.ok(Method::POST, &desk.action(&two, "resume"), None)
        .await;
    fx.held("two-again").await;
    let resumed = fx.until_status(&desk, &[("two", "running", None)]).await;
    assert_eq!(task(&resumed, "two")["sessionId"], two["sessionId"]);
    fx.release("two-again");
    fx.release("one");
    fx.release("two");
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let stopped = fx.tasks(&desk).await;
    assert_eq!(task(&stopped, "three")["reason"], "estop", "{stopped:#}");
    let one_turn = fx.turn_matching("# one", false).await;
    let refused: Vec<bool> = one_turn["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|result| result["result"]["isError"] == true || result.get("error").is_some())
        .collect();
    assert_eq!(refused, [true, true, false], "{one_turn:#}");

    fx.ok(Method::POST, &archive, Some(json!({ "workTasks": "stop" })))
        .await;
    let shelved = fx.tasks(&desk).await;
    assert_eq!(count(&shelved, "done", None), 0, "{shelved:#}");
    assert_eq!(task(&shelved, "three")["reason"], "user", "{shelved:#}");
    assert!(fx.af_calls("start").is_empty());
}

impl Fx {
    async fn phone(&self, scope: &str, project_id: &str) -> String {
        let pair = self
            .ok(
                Method::POST,
                "/api/network/mobile-pair",
                Some(json!({
                    "allowLoopback": true,
                    "scope": scope,
                    "projectIds": [project_id],
                })),
            )
            .await;
        let device = self
            .ok(
                Method::POST,
                "/api/auth/pair/exchange",
                Some(json!({
                    "code": pair["code"],
                    "env": pair["environmentId"],
                    "deviceId": format!("phone-{scope}-{project_id}"),
                    "deviceName": "Phone",
                    "platform": "ios",
                })),
            )
            .await;
        device["sessionToken"].as_str().expect("token").to_string()
    }
}

#[tokio::test]
async fn a_phone_reads_and_decides_plans_only_in_its_projects() {
    let fx = Fx::start("phone").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let other = fx.project("beta").await;
    let plan = fx.plan(&desk, four_slices()).await;
    let plan_id = plan["data"]["plan_id"].as_str().expect("plan id");
    let batches = format!("/api/projects/{}/swarm/batches", desk.project_id);
    let phone = fx.phone("mobile:standard", &desk.project_id).await;

    for query in ["", "?state=proposed"] {
        let (status, listed) = fx
            .call_as(&phone, Method::GET, &format!("{batches}{query}"), None)
            .await;
        assert_eq!(status, StatusCode::OK, "{query}: {listed}");
        let batch = &listed["batches"][0];
        assert_eq!(batch["batchId"], plan_id, "{query}: {listed}");
        assert_eq!(
            batch["planSha"], plan["data"]["plan_sha"],
            "{query}: {listed}"
        );
        assert_eq!(
            batch["slices"].as_array().map(Vec::len),
            Some(4),
            "{query}: {listed}"
        );
    }
    let stranger = fx.phone("mobile:standard", &other.project_id).await;
    let reader = fx.phone("mobile:readonly", &desk.project_id).await;
    let read_only = (StatusCode::FORBIDDEN, Some("forbidden"));
    let unseen = (StatusCode::NOT_FOUND, Some("project_not_found"));
    for (token, decision, answer) in [
        (&reader, "approve", read_only),
        (&reader, "reject", read_only),
        (&stranger, "approve", unseen),
        (&stranger, "reject", unseen),
    ] {
        let (status, denied) = fx
            .call_as(
                token,
                Method::POST,
                &format!("{batches}/{plan_id}/{decision}"),
                Some(json!({ "planSha": plan["data"]["plan_sha"] })),
            )
            .await;
        assert_eq!(
            (status, denied["error"]["code"].as_str()),
            answer,
            "{decision}: {denied}"
        );
    }
    let kept = fx.ok(Method::GET, &batches, None).await;
    assert_eq!(kept["batches"][0]["batchId"], plan_id, "{kept}");
    assert_eq!(
        kept["batches"][0]["planSha"], plan["data"]["plan_sha"],
        "{kept}"
    );
    assert!(fx.af_calls("start").is_empty());
    let conversation = format!("/api/sessions/{}", desk.pm);
    let (status, own) = fx.call_as(&phone, Method::GET, &conversation, None).await;
    assert_eq!(status, StatusCode::OK, "{own}");
    assert_eq!(own["workTasks"]["sessionId"], desk.pm, "{own}");
    let (_, hidden) = fx
        .call_as(&stranger, Method::GET, &conversation, None)
        .await;
    assert!(hidden.get("workTasks").is_none(), "{hidden}");
    fx.hides(&stranger, Method::GET, &desk.tasks_path(), &desk.pm, None)
        .await;

    let reject = format!("{batches}/{plan_id}/reject");
    let seen = json!({ "planSha": plan["data"]["plan_sha"] });
    let (status, rejected) = fx.call_as(&phone, Method::POST, &reject, Some(seen)).await;
    assert_eq!(status, StatusCode::OK, "{rejected}");
    assert!(fx.af_calls("start").is_empty());

    fx.rule("# one", json!([{ "hold": "one" }]));
    let next = fx.plan(&desk, one_then_two()).await;
    let next_id = next["data"]["plan_id"].as_str().expect("plan id");
    let approve = format!("{batches}/{next_id}/approve");
    let seen = json!({ "planSha": next["data"]["plan_sha"] });
    let (status, approved) = fx
        .call_as(&phone, Method::POST, &approve, Some(seen.clone()))
        .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    fx.held("one").await;
    let (status, again) = fx.call_as(&phone, Method::POST, &approve, Some(seen)).await;
    assert_eq!(
        (status, again["error"]["code"].as_str()),
        (StatusCode::CONFLICT, Some("plan_already_consumed")),
        "{again}"
    );
    fx.until_status(
        &desk,
        &[
            ("one", "running", None),
            ("two", "waiting", Some("dependency")),
        ],
    )
    .await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let starts = fx
        .turns()
        .iter()
        .filter(|turn| {
            turn["prompt"]
                .as_str()
                .is_some_and(|prompt| prompt.contains("# one"))
        })
        .count();
    assert_eq!(starts, 1);
    fx.release("one");
}

#[tokio::test]
async fn a_revision_checks_the_plan_is_this_projects_before_reading_it() {
    let fx = Fx::start("revise").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let other = fx.project("beta").await;
    let plan = fx.plan(&other, one_then_two()).await;
    let plan_id = plan["data"]["plan_id"].as_str().expect("plan id");
    let phone = fx.phone("mobile:standard", &desk.project_id).await;
    let holder = fx.phone("mobile:standard", &other.project_id).await;
    let batch =
        |desk: &Desk, id: &str| format!("/api/projects/{}/swarm/batches/{id}", desk.project_id);
    let checked = json!({
        "planSha": plan["data"]["plan_sha"],
        "slices": [
            {
                "ref": "one", "task": "one 작업을 다시 해요",
                "ownedPaths": ["src/a.rs"], "acceptanceCommand": "cargo test",
                "provider": "claude", "model": "claude-sonnet-4-5",
            },
            {
                "ref": "two", "task": "two 작업을 다시 해요",
                "ownedPaths": ["src/b.rs"], "acceptanceCommand": "cargo test",
                "provider": "codex", "model": "gpt-5.5",
            },
        ],
    });
    let missing = "00000000-0000-4000-8000-000000000000";
    let mut refused = Vec::new();
    for enabled in [true, false] {
        if !enabled {
            let mut own = checked.clone();
            for slice in own["slices"].as_array_mut().expect("slices") {
                slice["ownedPaths"] = json!([]);
                slice["acceptanceCommand"] = json!("");
            }
            let (status, revised) = fx
                .call_as(&holder, Method::PATCH, &batch(&other, plan_id), Some(own))
                .await;
            assert_eq!(status, StatusCode::OK, "{revised}");
            assert_eq!(
                revised["previousPlanSha"], plan["data"]["plan_sha"],
                "{revised}"
            );
            fx.ok(
                Method::PATCH,
                "/api/settings",
                Some(json!({ "sessions": { "pmWorkTasks": false } })),
            )
            .await;
        }
        for token in [TEST_TOKEN, &phone] {
            for id in [plan_id, missing] {
                let path = batch(&desk, id);
                refused.push(
                    fx.call_as(token, Method::PATCH, &path, Some(checked.clone()))
                        .await,
                );
            }
        }
    }
    let (status, first) = refused[0].clone();
    assert_eq!(status, StatusCode::NOT_FOUND, "{first}");
    assert_eq!(first["error"]["code"], "plan_not_found", "{first}");
    assert_eq!(refused, vec![(status, first); 8]);
}

fn team(members: &[&str]) -> Value {
    let tasks: Vec<Value> = members
        .iter()
        .map(|id| json!({ "task_id": id, "run_id": format!("run-{id}"), "task_type": "local_agent" }))
        .collect();
    json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": tasks })
}

fn counts(running: u64, done: u64) -> Value {
    json!({
        "running": running, "waiting": 0, "blocked": 0, "done": done,
        "failed": 0, "cancelled": 0, "unconfirmed": 0,
    })
}

#[tokio::test]
async fn one_team_count_reaches_the_list_the_summary_and_the_notice_even_without_tasks() {
    let recorded: Value =
        serde_json::from_str(include_str!("../fixtures/recorded_teams.json")).expect("recording");
    let recorded = recorded["claude_agents"]["stream"]
        .as_array()
        .expect("stream")
        .clone();
    let at = |subtype: &str, mate: &str| {
        let is_row = |row: &Value| row["subtype"] == subtype && row["description"] == mate;
        recorded.iter().position(is_row).expect("recorded row") + 1
    };
    let both_started = at("task_started", "blue");
    let red_done = at("task_notification", "red");
    let result_at = recorded
        .iter()
        .position(|row| row["type"] == "result")
        .expect("recorded result");
    let usage = recorded[result_at]["usage"].clone();
    let late_red = recorded
        .iter()
        .find(|row| row["subtype"] == "task_progress" && row["task_id"] == recorded[5]["task_id"])
        .expect("recorded progress");

    let fx = Fx::start("team-counts").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let other = fx.project("beta").await;
    let conversation = format!("/api/sessions/{}", desk.pm);
    let mut request = format!("ws://127.0.0.1:{}/ws", fx.port())
        .into_client_request()
        .expect("ws request");
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {TEST_TOKEN}").parse().expect("header"),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(request).await.expect("ws");

    let alone = fx.tasks(&other).await;
    assert_eq!(
        alone["pm"],
        json!({
            "answerCount": 0, "latestAnswerAt": null,
            "children": counts(0, 0), "team": null, "unobserved": [],
        })
    );

    fx.rule_with(json!({
        "when": "둘로 나눠 세어 줘",
        "steps": [
            { "emit": recorded[..both_started] },
            { "hold": "started" },
            { "server": "afdesk_pm", "tool": "start_session", "arguments": {
                "requestId": "native-conflict", "provider": "claude", "model": "claude-sonnet-4-5",
                "ownedPaths": ["src/a.rs"], "prompt": "implement the change"
            }},
            { "server": "afdesk_pm", "tool": "plan_slices", "arguments": {
                "slices": [slice("duplicate", "claude", json!({"completion":"human_approval"}))]
            }},
            { "emit": recorded[both_started..red_done] },
            { "emit": [late_red] },
            { "hold": "red" },
            { "emit": recorded[red_done..result_at] },
        ],
        "usage": usage,
    }));
    fx.say(&desk.pm, "둘로 나눠 세어 줘").await;
    fx.held("started").await;
    let working = fx
        .until(&desk, "two teammates work", |view| {
            view["pm"]["children"] == counts(2, 0)
        })
        .await;
    assert_eq!(working["tasks"], json!([]), "{working}");
    assert_eq!(working["pm"]["team"]["state"], "running", "{working}");
    assert_eq!(working["pm"]["team"]["limitTokens"], 1_000_000, "{working}");
    fx.release("started");
    fx.held("red").await;
    let observed = fx.turn_matching("둘로 나눠 세어 줘", false).await;
    for index in [0, 1] {
        assert_eq!(
            observed["results"][index]["result"]["structuredContent"]["error"]["code"],
            "team_still_working",
            "{observed}"
        );
    }
    assert!(fx.af_calls("start").is_empty());
    assert!(
        fx.db()
            .list_pm_swarm_slices(&desk.project_id)
            .unwrap()
            .is_empty()
    );
    fx.until(&desk, "a finished teammate stays finished", |view| {
        view["pm"]["children"] == counts(1, 1)
    })
    .await;
    fx.release("red");
    let finished = fx
        .until(&desk, "the team finished", |view| {
            view["pm"]["team"]["state"] == "finished"
        })
        .await;
    let spent = |key: &str| usage[key].as_i64().expect("tokens");
    let used = spent("input_tokens")
        + spent("output_tokens")
        + spent("cache_creation_input_tokens")
        + spent("cache_read_input_tokens") / 10;
    assert_eq!(finished["pm"]["children"], counts(0, 2), "{finished}");
    assert_eq!(
        finished["pm"]["team"],
        json!({
            "state": "finished", "stopReason": null, "usedTokens": used,
            "limitTokens": 1_000_000, "usageComplete": false,
        })
    );
    let ledger = format!("/api/usage/sessions/{}", desk.pm);
    let ledger = fx.ok(Method::GET, &ledger, None).await;
    assert_eq!(ledger["usageComplete"], false, "{ledger}");
    let detail = fx.ok(Method::GET, &conversation, None).await;
    assert_eq!(detail["workTasks"], finished);
    let noticed = tokio::time::timeout(TIMEOUT, async {
        loop {
            let message = ws.next().await.expect("open socket").expect("message");
            if let Message::Text(text) = message
                && let Ok(frame) = serde_json::from_str::<Value>(&text)
                && frame["type"] == "work_tasks"
                && frame["revision"] == finished["revision"]
            {
                return frame;
            }
        }
    })
    .await
    .expect("the notice carries the revision of the list");
    assert_eq!(noticed["sessionId"], desk.pm, "{noticed}");
    assert!(
        ["pm", "children", "team", "tasks"]
            .iter()
            .all(|key| noticed.get(key).is_none()),
        "{noticed}"
    );

    fx.rule_with(json!({
        "when": "한 번 더 세어 줘",
        "steps": [
            { "emit": recorded[..both_started] },
            { "hold": "again" },
            { "emit": recorded[both_started..red_done] },
            { "emit": [team(&[])] },
        ],
    }));
    fx.say(&desk.pm, "한 번 더 세어 줘").await;
    fx.held("again").await;
    fx.until(&desk, "the same teammates are counted once", |view| {
        view["pm"]["children"] == counts(2, 0)
    })
    .await;
    fx.release("again");
    let summary = "- this conversation: team=finished teammates=\"done 2\"";
    let again = fx.turn("한 번 더 세어 줘").await;
    let prompt = again["prompt"].as_str().expect("prompt");
    assert!(prompt.contains(summary), "{prompt}");
    let ended = fx
        .until(&desk, "the second team finished", |view| {
            view["pm"]["team"]["state"] == "finished"
        })
        .await;
    let mut lost_blue = counts(0, 1);
    lost_blue["unconfirmed"] = json!(1);
    assert_eq!(ended["pm"]["children"], lost_blue, "{ended}");

    fx.rule_with(json!({
        "when": "# survey",
        "steps": [
            { "emit": recorded[..red_done] },
            { "hold": "survey" },
            { "emit": recorded[red_done..result_at] },
        ],
        "usage": usage,
    }));
    let plan = fx
        .plan(
            &desk,
            json!([
                slice(
                    "survey",
                    "claude",
                    json!({ "completion": "human_approval" })
                ),
                slice("plain", "claude", json!({ "completion": "human_approval" })),
            ]),
        )
        .await;
    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    fx.held("survey").await;
    let view = fx
        .until(&desk, "the task shows its team", |view| {
            task(view, "survey")["children"] == counts(1, 1)
        })
        .await;
    let survey = task(&view, "survey");
    assert_eq!(survey["team"]["state"], "running", "{survey}");
    assert_eq!(survey["unobserved"], json!([]), "{survey}");
    let plain = fx
        .until_status(&desk, &[("plain", "needs_review", Some("no_result"))])
        .await;
    let plain = task(&plain, "plain");
    assert_eq!(plain["children"], counts(0, 0), "{plain}");
    assert_eq!(plain["team"], Value::Null, "{plain}");
    assert_eq!(view["pm"]["team"], Value::Null, "{view}");
    assert_eq!(view["pm"]["children"], counts(0, 0), "{view}");
    let one = format!(
        "{}/{}",
        desk.tasks_path(),
        survey["id"].as_str().expect("task id")
    );
    let opened = fx.ok(Method::GET, &one, None).await;
    assert_eq!(opened["task"]["children"], survey["children"], "{opened}");
    let mates: Vec<(&str, &str)> = opened["childItems"]
        .as_array()
        .expect("teammates")
        .iter()
        .map(|mate| {
            (
                mate["title"].as_str().expect("title"),
                mate["status"].as_str().expect("status"),
            )
        })
        .collect();
    assert_eq!(mates, [("red", "completed"), ("blue", "in_progress")]);
    fx.rule("지금 어때", json!([]));
    fx.say(&desk.pm, "지금 어때").await;
    let asked = fx.turn("지금 어때").await;
    let prompt = asked["prompt"].as_str().expect("prompt");
    assert!(
        prompt.contains("team=running teammates=\"running 1, done 1\""),
        "{prompt}"
    );
    assert!(!prompt.contains("- this conversation: team="), "{prompt}");

    let stranger = fx.phone("mobile:standard", &other.project_id).await;
    for path in [&desk.tasks_path(), &one] {
        let (status, denied) = fx.call_as("wrong", Method::GET, path, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{denied}");
        fx.hides(&stranger, Method::GET, path, &desk.pm, None).await;
    }
    let reader = fx.phone("mobile:readonly", &desk.project_id).await;
    let (status, read) = fx.call_as(&reader, Method::GET, &one, None).await;
    assert_eq!(status, StatusCode::OK, "{read}");
    assert_eq!(read["childItems"], opened["childItems"], "{read}");
    for action in ["pause", "resume"] {
        let path = desk.action(&survey, action);
        let (status, denied) = fx.call_as(&reader, Method::POST, &path, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{denied}");
    }
    fx.refused(
        Method::GET,
        &one.replace(&desk.pm, &other.pm),
        None,
        (StatusCode::NOT_FOUND, "work_task_not_found"),
    )
    .await;

    fx.rule("안녕", json!([]));
    fx.say(&other.pm, "안녕").await;
    let hello = fx.turn("안녕").await;
    let prompt = hello["prompt"].as_str().expect("prompt");
    assert!(!prompt.contains("team="), "{prompt}");
    assert_eq!(
        fx.tasks(&other).await["pm"]["children"],
        alone["pm"]["children"]
    );
    fx.release("survey");
    let last = fx
        .until(&desk, "the task team finished", |view| {
            task(view, "survey")["team"]["state"] == "finished"
        })
        .await;
    let survey = task(&last, "survey");
    assert_eq!(survey["children"], counts(0, 2), "{survey}");
    assert_eq!(survey["team"]["usedTokens"], used, "{survey}");

    fx.rule(
        "같은 팀으로 다시 봐 줘",
        json!([
            { "emit": recorded[..both_started] },
            { "hold": "survey again" },
            { "emit": recorded[both_started..red_done] },
            { "emit": [team(&[])] },
        ]),
    );
    fx.say(
        survey["sessionId"].as_str().expect("session"),
        "같은 팀으로 다시 봐 줘",
    )
    .await;
    fx.held("survey again").await;
    fx.until(&desk, "one row for each teammate", |view| {
        task(view, "survey")["children"] == counts(2, 0)
    })
    .await;
    fx.release("survey again");
    fx.until(&desk, "a lost end does not undo a known one", |view| {
        task(view, "survey")["children"] == counts(0, 2)
    })
    .await;

    fx.rule_with(json!({
        "when": "한 번만 더 봐 줘",
        "steps": [{ "emit": recorded[..both_started] }],
        "fail": true,
    }));
    let survey_session = survey["sessionId"].as_str().expect("session");
    fx.say(survey_session, "한 번만 더 봐 줘").await;
    let team_is = |state: &'static str, reason: Option<&'static str>| {
        move |view: &Value| {
            let team = &task(view, "survey")["team"];
            team["state"] == state && team["stopReason"].as_str() == reason
        }
    };
    let broken = fx
        .until(&desk, "a failed team is stopped", team_is("stopped", None))
        .await;
    let broken = task(&broken, "survey");
    assert_eq!(broken["status"], "failed", "{broken}");
    let mut both_failed = counts(0, 0);
    both_failed["failed"] = json!(2);
    assert_eq!(broken["children"], both_failed, "{broken}");
    let db = fx.db();
    let change = |sql: &str| {
        let changed = db
            .with_conn(|conn| Ok(conn.execute(sql, [survey_session])?))
            .expect("change the last turn");
        assert_eq!(changed, 1, "{sql}");
    };
    let code: Option<String> = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT json_extract(error, '$.code') FROM turns \
                 WHERE session_id = ?1 AND status = 'failed'",
                [survey_session],
                |row| row.get(0),
            )?)
        })
        .expect("failed turn");
    assert_eq!(code.as_deref(), Some("cli_exit_nonzero"));
    change(
        "INSERT INTO session_cli_processes (session_id, turn_id, cli_pid, cli_pgid, \
         unverified_at, created_at, updated_at) SELECT session_id, id, 999999999, 999999999, \
         completed_at, completed_at, completed_at FROM turns \
         WHERE session_id = ?1 AND status = 'failed'",
    );
    fx.until(
        &desk,
        "an unchecked process is stopping",
        team_is("stopping", None),
    )
    .await;
    change("DELETE FROM session_cli_processes WHERE session_id = ?1");
    fx.until(
        &desk,
        "the process is known to be gone",
        team_is("stopped", None),
    )
    .await;
    change(
        "UPDATE turns SET status = 'interrupted', stop_reason = 'policy_stop', \
         error = json_set(error, '$.code', 'estop_active') \
         WHERE session_id = ?1 AND status = 'failed'",
    );
    fx.until(
        &desk,
        "the stop switch is named",
        team_is("stopped", Some("estop")),
    )
    .await;
    change(
        "UPDATE turns SET error = json_set(error, '$.code', 'host_boot_hold') \
         WHERE session_id = ?1 AND stop_reason = 'policy_stop'",
    );
    fx.until(
        &desk,
        "another hold is not the stop switch",
        team_is("stopped", None),
    )
    .await;
}

impl Fx {
    async fn agents(&self, session_id: &str, query: &str) -> Value {
        let path = format!("/api/sessions/{session_id}/agents?{query}");
        self.ok(Method::GET, &path, None).await
    }

    async fn until_agents(
        &self,
        session_id: &str,
        scope: &str,
        what: &str,
        ready: impl Fn(&Value) -> bool,
    ) -> Value {
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        loop {
            let view = self.agents(session_id, &format!("scope={scope}")).await;
            if ready(&view) {
                return view;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out: {what}\n{view:#}"
            );
            tokio::time::sleep(POLL).await;
        }
    }

    async fn every_agent(&self, session_id: &str, scope: &str, limit: usize) -> Vec<Value> {
        let mut items = Vec::new();
        let mut query = format!("scope={scope}&limit={limit}");
        loop {
            let page = self.agents(session_id, &query).await;
            let found = page["items"].as_array().expect("items");
            assert!(found.len() <= limit, "{page:#}");
            items.extend(found.iter().cloned());
            let Some(next) = page["nextCursor"].as_str() else {
                return items;
            };
            query = format!("scope={scope}&limit={limit}&cursor={next}");
        }
    }
}

fn agent_counts(shown: &[(&str, u64)]) -> Value {
    let mut all = counts(0, 0);
    for (status, count) in shown {
        all[*status] = json!(count);
    }
    let sum = |names: &[&str]| -> u64 {
        names
            .iter()
            .map(|name| all[*name].as_u64().expect("count"))
            .sum()
    };
    let active = sum(&["running", "waiting", "blocked"]);
    let past = sum(&["done", "failed", "cancelled", "unconfirmed"]);
    all["active"] = json!(active);
    all["past"] = json!(past);
    all["total"] = json!(active + past);
    all
}

async fn next_agents_frame(
    ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    revision: &Value,
) -> (Value, Vec<String>) {
    tokio::time::timeout(TIMEOUT, async {
        let mut sessions = Vec::new();
        loop {
            let message = ws.next().await.expect("open socket").expect("message");
            if let Message::Text(text) = message
                && let Ok(frame) = serde_json::from_str::<Value>(&text)
                && frame["type"] == "session_agents"
            {
                sessions.push(frame["sessionId"].as_str().expect("session").to_string());
                if frame["revision"] == *revision {
                    return (frame, sessions);
                }
            }
        }
    })
    .await
    .expect("the notice carries the revision of the list")
}

#[tokio::test]
async fn every_conversation_lists_its_agents_once_and_says_what_it_cannot_see() {
    let recorded: Value =
        serde_json::from_str(include_str!("../fixtures/recorded_teams.json")).expect("recording");
    let recorded = recorded["claude_agents"]["stream"]
        .as_array()
        .expect("stream")
        .clone();
    let at = |subtype: &str, mate: &str| {
        let is_row = |row: &Value| row["subtype"] == subtype && row["description"] == mate;
        recorded.iter().position(is_row).expect("recorded row") + 1
    };
    let both_started = at("task_started", "blue");
    let red_done = at("task_notification", "red");
    let blue_done = at("task_notification", "blue");
    let late_red = recorded
        .iter()
        .find(|row| row["subtype"] == "task_progress" && row["description"] == "red")
        .expect("recorded progress");

    let fx = Fx::start("session-agents").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let other = fx.project("beta").await;
    let chat_in = |desk: &Desk| {
        json!({
            "projectId": desk.project_id, "provider": "claude", "role": "worker",
            "cwd": desk.dir, "title": "대화",
        })
    };
    let chat = fx
        .ok(Method::POST, "/api/sessions", Some(chat_in(&desk)))
        .await;
    let chat = chat["sessionId"].as_str().expect("chat").to_string();
    let quiet = fx
        .ok(Method::POST, "/api/sessions", Some(chat_in(&desk)))
        .await;
    let quiet = quiet["sessionId"].as_str().expect("chat").to_string();
    fx.refused(
        Method::GET,
        &format!("/api/sessions/{chat}/work-tasks"),
        None,
        (StatusCode::NOT_FOUND, "work_tasks_not_found"),
    )
    .await;
    let empty = fx.agents(&quiet, "scope=past").await;
    assert_eq!(empty["observation"], "observed", "{empty}");
    assert_eq!(empty["counts"], agent_counts(&[]), "{empty}");
    assert_eq!(empty["taskCounts"], Value::Null, "{empty}");
    assert_eq!(empty["unobserved"], json!([]), "{empty}");

    let stranger = fx.phone("mobile:readonly", &other.project_id).await;
    let reader = fx.phone("mobile:readonly", &desk.project_id).await;
    let mut sockets = Vec::new();
    for token in [TEST_TOKEN, &reader, &stranger] {
        let mut request = format!("ws://127.0.0.1:{}/ws", fx.port())
            .into_client_request()
            .expect("ws request");
        request.headers_mut().insert(
            "authorization",
            format!("Bearer {token}").parse().expect("header"),
        );
        let (ws, _) = tokio_tungstenite::connect_async(request).await.expect("ws");
        sockets.push(ws);
    }

    fx.rule_with(json!({
        "when": "둘로 나눠 세어 줘",
        "steps": [
            { "emit": recorded[..both_started] },
            { "hold": "started" },
            { "emit": recorded[both_started..red_done] },
            { "emit": [late_red] },
            { "hold": "red" },
            { "emit": recorded[red_done..blue_done] },
        ],
    }));
    fx.say(&chat, "둘로 나눠 세어 줘").await;
    fx.held("started").await;
    let working = fx
        .until_agents(&chat, "active", "two teammates work", |view| {
            view["counts"] == agent_counts(&[("running", 2)])
        })
        .await;
    let first = fx.agents(&chat, "scope=active&limit=1").await;
    let stale = first["nextCursor"].as_str().expect("a second page");
    fx.release("started");
    fx.held("red").await;
    let one_done = [("running", 1), ("done", 1)];
    let halfway = fx
        .until_agents(&chat, "past", "red is over", |view| {
            view["counts"] == agent_counts(&one_done)
        })
        .await;
    assert_eq!(halfway["items"][0]["title"], "red", "{halfway}");
    assert_eq!(halfway["items"][0]["status"], "done", "{halfway}");
    let stale = format!("/api/sessions/{chat}/agents?scope=active&limit=1&cursor={stale}");
    let (status, refused) = fx.call(Method::GET, &stale, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["error"]["code"], "agents_cursor_stale", "{refused}");
    fx.release("red");
    let finished = fx
        .until_agents(&chat, "past", "both are over", |view| {
            view["counts"] == agent_counts(&[("done", 2)])
        })
        .await;
    let mate = &finished["items"][0];
    assert_eq!(mate["kind"], "teammate", "{mate}");
    assert_eq!(mate["parentKey"], Value::Null, "{mate}");
    assert_eq!(mate["target"]["type"], "teammate", "{mate}");
    assert_eq!(mate["target"]["sessionId"], chat, "{mate}");
    let thread = mate["target"]["threadId"].as_str().expect("thread");
    assert_eq!(mate["key"], format!("thread:{chat}:{thread}"), "{mate}");
    assert!(
        mate["startedAt"].is_string() && mate["endedAt"].is_string(),
        "{mate}"
    );
    for ws in &mut sockets[..2] {
        let (notice, _) = next_agents_frame(ws, &finished["revision"]).await;
        assert_eq!(notice["sessionId"], chat, "{notice}");
        assert_eq!(notice["projectId"], desk.project_id, "{notice}");
        assert!(
            ["items", "counts"]
                .iter()
                .all(|key| notice.get(key).is_none()),
            "{notice}"
        );
    }

    fx.rule_with(json!({
        "when": "한 번 더 세어 줘",
        "steps": [
            { "emit": recorded[..both_started] },
            { "hold": "again" },
            { "emit": recorded[both_started..blue_done] },
        ],
    }));
    fx.say(&chat, "한 번 더 세어 줘").await;
    fx.held("again").await;
    let again = fx
        .until_agents(&chat, "active", "the same teammates once", |view| {
            view["counts"] == agent_counts(&[("running", 2)])
        })
        .await;
    let keys = |view: &Value| -> Vec<String> {
        let mut keys: Vec<String> = view["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|item| item["key"].as_str().expect("key").to_string())
            .collect();
        keys.sort();
        keys
    };
    assert_eq!(keys(&again), keys(&working));
    fx.release("again");
    fx.until_agents(&chat, "past", "they are over again", |view| {
        view["counts"] == agent_counts(&[("done", 2)])
    })
    .await;

    fx.rule_with(json!({
        "when": "# survey",
        "steps": [
            { "emit": recorded[..red_done] },
            { "hold": "survey" },
            { "emit": recorded[red_done..blue_done] },
        ],
    }));
    fx.rule(
        "# plain",
        json!([work_tool(
            "ask_owner",
            json!({ "question": "어느 쪽이에요?" })
        )]),
    );
    let plan = fx
        .plan(
            &desk,
            json!([
                slice(
                    "survey",
                    "claude",
                    json!({ "completion": "human_approval" })
                ),
                slice("plain", "claude", json!({ "completion": "human_approval" })),
                slice(
                    "app",
                    "claude",
                    json!({
                        "kind": "dev", "completion": "checks",
                        "ownedPaths": ["src/a.rs"], "acceptanceCommand": "cargo test"
                    })
                ),
            ]),
        )
        .await;
    let waiting_plan = fx.agents(&desk.pm, "scope=active").await;
    assert_eq!(waiting_plan["taskCounts"], agent_counts(&[]));
    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    fx.held("survey").await;
    let started = fx
        .until(&desk, "the check task has a run", |view| {
            task(view, "app")["runId"].is_string()
        })
        .await;
    let app = task(&started, "app")["id"]
        .as_str()
        .expect("task id")
        .to_string();
    fx.board(
        &desk,
        &app,
        "run-1",
        json!({ "state": "finished", "card_state": "failed", "finished": true }),
    );
    let tasks_are = agent_counts(&[("running", 1), ("waiting", 1), ("failed", 1)]);
    let all_are = agent_counts(&[("running", 2), ("waiting", 1), ("done", 1), ("failed", 1)]);
    let board = fx
        .until_agents(&desk.pm, "active", "tasks and their teams", |view| {
            view["taskCounts"] == tasks_are && view["counts"] == all_are
        })
        .await;
    assert_eq!(board["observation"], "observed", "{board}");
    for limit in [1, 2, 100] {
        let mut seen = HashSet::new();
        for scope in ["active", "past"] {
            let items = fx.every_agent(&desk.pm, scope, limit).await;
            assert_eq!(
                json!(items.len()),
                board["counts"][scope],
                "{scope}/{limit}"
            );
            for item in items {
                let key = item["key"].as_str().expect("key").to_string();
                assert!(seen.insert(key), "counted twice: {item}");
            }
        }
        assert_eq!(json!(seen.len()), board["counts"]["total"], "{seen:?}");
    }
    let active = fx.every_agent(&desk.pm, "active", 100).await;
    let past = fx.every_agent(&desk.pm, "past", 100).await;
    let named = |title: &str| -> &Value {
        active
            .iter()
            .chain(&past)
            .find(|item| item["title"] == title)
            .unwrap_or_else(|| panic!("no {title}: {active:#?} {past:#?}"))
    };
    let survey = named("survey");
    let survey_id = task(&started, "survey")["id"].clone();
    let survey_session = survey["target"]["sessionId"].as_str().expect("session");
    assert_eq!(
        survey["key"],
        format!("task:{}:{}:1", desk.pm, survey_id.as_str().expect("id"))
    );
    for mate in ["red", "blue"] {
        assert_eq!(named(mate)["parentKey"], survey["key"]);
        assert_eq!(named(mate)["target"]["sessionId"], survey_session);
    }
    let question = named("plain");
    assert_eq!(question["status"], "waiting", "{question}");
    assert_eq!(question["reason"], "question", "{question}");
    let broken = named("app");
    assert_eq!(broken["status"], "failed", "{broken}");
    assert_eq!(broken["reason"], "run_failed", "{broken}");
    assert_eq!(
        broken["target"],
        json!({ "type": "run", "runId": "run-1" }),
        "{broken}"
    );
    let chat_past = fx.agents(&chat, "scope=past").await;
    assert_eq!(chat_past["counts"], agent_counts(&[("done", 2)]));
    for item in chat_past["items"].as_array().expect("items") {
        assert_eq!(item["target"]["sessionId"], chat, "{item}");
    }

    let first = fx.agents(&desk.pm, "scope=active&limit=1").await;
    let cursor = first["nextCursor"].as_str().expect("next");
    let list = format!("/api/sessions/{}/agents", desk.pm);
    let padded = cursor.replacen('.', ".0", 1);
    for path in [
        format!("{list}?cursor={padded}"),
        format!("{list}?scope=past&cursor={cursor}"),
        format!("/api/sessions/{chat}/agents?scope=active&cursor={cursor}"),
        format!("{list}?cursor=bad"),
    ] {
        fx.refused(
            Method::GET,
            &path,
            None,
            (StatusCode::BAD_REQUEST, "invalid_cursor"),
        )
        .await;
    }
    for query in ["scope=all", "limit=0", "limit=101"] {
        fx.refused(
            Method::GET,
            &format!("{list}?{query}"),
            None,
            (StatusCode::BAD_REQUEST, "invalid_request"),
        )
        .await;
    }

    let db = fx.db();
    let change = |sql: &str, session_id: &str| {
        let changed = db
            .with_conn(|conn| Ok(conn.execute(sql, [session_id])?))
            .expect("change the conversation");
        assert_eq!(changed, 1, "{sql}");
    };
    for (provider, observation) in [("ollama", "unsupported"), ("retired", "unobservable")] {
        change(
            &format!("UPDATE sessions SET provider = '{provider}' WHERE id = ?1"),
            &quiet,
        );
        let hidden = fx.agents(&quiet, "scope=active").await;
        assert_eq!(hidden["observation"], observation, "{hidden}");
        assert_eq!(hidden["counts"], Value::Null, "{hidden}");
        assert_eq!(hidden["unobserved"], json!(["children"]), "{hidden}");
    }
    change(
        "UPDATE sessions SET provider = 'retired' WHERE id = ?1",
        survey_session,
    );
    let partly = fx.agents(&desk.pm, "scope=active").await;
    assert_eq!(partly["observation"], "unobservable", "{partly}");
    assert_eq!(partly["counts"], Value::Null, "{partly}");
    assert_eq!(partly["unobserved"], json!(["taskChildren"]), "{partly}");
    assert_eq!(partly["taskCounts"], tasks_are, "{partly}");
    change(
        "UPDATE sessions SET provider = 'claude' WHERE id = ?1",
        survey_session,
    );
    fx.release("survey");

    fx.rule_with(json!({
        "when": "다른 일도 나눠 줘",
        "steps": [{ "emit": recorded[..blue_done] }],
    }));
    fx.say(&other.pm, "다른 일도 나눠 줘").await;
    let elsewhere = fx
        .until_agents(&other.pm, "past", "the other team is over", |view| {
            view["counts"] == agent_counts(&[("done", 2)])
        })
        .await;
    let (_, heard) = next_agents_frame(&mut sockets[2], &elsewhere["revision"]).await;
    assert!(heard.iter().all(|id| *id == other.pm), "{heard:?}");

    let loose_dir = fx.root.join("loose");
    fs::create_dir_all(&loose_dir).expect("loose dir");
    let loose = json!({
        "provider": "claude", "role": "worker", "cwd": loose_dir, "title": "프로젝트 없는 대화",
    });
    let loose = fx.ok(Method::POST, "/api/sessions", Some(loose)).await;
    let loose = loose["sessionId"].as_str().expect("chat").to_string();
    fx.rule_with(json!({
        "when": "혼자 온 일도 나눠 줘",
        "steps": [{ "emit": recorded[..blue_done] }],
    }));
    fx.say(&loose, "혼자 온 일도 나눠 줘").await;
    let spread = fx
        .until_agents(&loose, "past", "the loose team is over", |view| {
            view["counts"] == agent_counts(&[("done", 2)])
        })
        .await;
    assert_eq!(spread["projectId"], Value::Null, "{spread}");
    for ws in &mut sockets[..2] {
        let (notice, _) = next_agents_frame(ws, &spread["revision"]).await;
        assert_eq!(notice["sessionId"], loose, "{notice}");
        assert_eq!(notice["projectId"], Value::Null, "{notice}");
    }

    db.create_provider_account(&json!({
        "id": "acc-agents", "providerKind": "claude",
        "label": "owner@example.com", "authMode": "subscription_cli",
    }))
    .expect("account");
    let chat_path = format!("/api/sessions/{chat}/agents?scope=past");
    let loose_path = format!("/api/sessions/{loose}/agents?scope=past");
    for (path, session_id) in [(&chat_path, &chat), (&loose_path, &loose)] {
        change(
            "UPDATE sessions SET account_id = 'acc-agents' WHERE id = ?1",
            session_id,
        );
        let owned = fx.ok(Method::GET, path, None).await;
        assert_eq!(
            owned["items"][0]["accountLabel"], "owner@example.com",
            "{owned}"
        );
        let (status, read) = fx.call_as(&reader, Method::GET, path, None).await;
        assert_eq!(status, StatusCode::OK, "{read}");
        assert_eq!(read["revision"], owned["revision"], "{read}");
        assert!(read["items"][0].get("accountLabel").is_none(), "{read}");
        assert!(!read.to_string().contains("owner@example.com"), "{read}");
    }
    for (path, session_id) in [(&chat_path, &chat), (&list, &desk.pm)] {
        let (status, denied) = fx.call_as("wrong", Method::GET, path, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{denied}");
        fx.hides(&stranger, Method::GET, path, session_id, None)
            .await;
    }

    fx.ok(
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "pmWorkTasks": false } })),
    )
    .await;
    let without_tasks = fx.agents(&desk.pm, "scope=active").await;
    assert_eq!(without_tasks["taskCounts"], Value::Null, "{without_tasks}");
    assert_eq!(without_tasks["items"], json!([]), "{without_tasks}");
}

#[tokio::test]
async fn a_result_handed_in_without_its_team_is_told_and_not_counted() {
    let fx = Fx::start("team-missing").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let result = || {
        work_tool(
            "submit_result",
            json!({ "title": "결과", "content": "본문" }),
        )
    };
    let agent = json!({ "type": "assistant", "message": { "id": "m-agent", "content": [
        { "type": "tool_use", "id": "use-mate", "name": "Agent", "input": { "description": "자료 조사" } },
    ] } });
    let launched = json!({
        "type": "system", "subtype": "task_started", "task_id": "mate",
        "tool_use_id": "use-mate", "task_type": "local_agent",
    });
    let waiting = json!({ "type": "result", "subtype": "success", "result": "팀을 기다려요" });
    fx.rule_with(json!({
        "when": "# lost",
        "steps": [
            { "emit": [agent, launched, team(&["mate"])] },
            result(),
            { "hold": "lost" },
            { "emit": [team(&[])] },
        ],
        "say": "먼저 본 것만 적었어요",
        "usage": { "input_tokens": 12_000, "output_tokens": 345 },
    }));
    fx.rule_with(json!({
        "when": "# covered",
        "steps": [
            { "emit": [team(&["first", "second"]), waiting, team(&["second"]), team(&[])] },
            result(),
        ],
        "say": "두 팀원의 결과를 합쳤어요",
    }));
    let approval = || json!({ "completion": "human_approval" });
    let plan = fx
        .plan(
            &desk,
            json!([
                slice("lost", "claude", approval()),
                slice("covered", "claude", approval()),
            ]),
        )
        .await;
    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    fx.held("lost").await;

    let allow = || json!({ "kind": "approval", "decision": "allow_once" });
    let has_team = |snap: &Value| items_of(snap, "subagent").len() == 1;
    let early = fx
        .until(&desk, "the early result", |view| {
            task(view, "lost")["request"]["id"].is_string()
        })
        .await;
    let early = task(&early, "lost");
    let lost = early["sessionId"].as_str().expect("session").to_string();
    let snapshot = format!("/api/sessions/{lost}/snapshot");
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    while !has_team(&fx.ok(Method::GET, &snapshot, None).await) {
        assert!(tokio::time::Instant::now() < deadline, "no teammate item");
        tokio::time::sleep(POLL).await;
    }
    let (status, refused) = fx.answer(&early, allow()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["error"]["code"], "team_still_working", "{refused}");

    fx.release("lost");
    let ended = fx
        .until_status(
            &desk,
            &[
                ("lost", "needs_review", Some("no_result")),
                ("covered", "needs_review", Some("result")),
            ],
        )
        .await;
    let old_request = early["request"]["id"].as_str().expect("request");
    let row = fx.inbox(old_request).await;
    assert!(row.is_none_or(|row| row["status"] == "dismissed"));
    let snap = fx.ok(Method::GET, &snapshot, None).await;
    assert_eq!(snap["turns"][0]["status"], "completed", "{snap}");
    assert_eq!(
        items_of(&snap, "assistant_message")[0]["text"],
        "먼저 본 것만 적었어요"
    );
    let notices = items_of(&snap, "notice");
    assert_eq!(notices.len(), 1, "{snap}");
    assert_eq!(notices[0]["code"], "team_result_missing");
    assert_eq!(
        notices[0]["message"],
        "팀 결과가 빠졌을 수 있어요. 사용량은 약 12,345토큰이에요."
    );
    assert_eq!(notices[0]["data"]["usageComplete"], false);
    let answer_id = items_of(&snap, "assistant_message")[0]["id"].clone();
    let sent: Vec<Value> = fx
        .db()
        .with_conn(|conn| {
            let rows = conn
                .prepare(
                    "SELECT payload FROM events WHERE session_id = ?1 \
                     AND type IN ('agent.item.completed', 'agent.turn.completed') ORDER BY seq",
                )?
                .query_map([&lost], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .expect("events")
        .iter()
        .map(|payload| serde_json::from_str(payload).expect("event"))
        .collect();
    let place = |found: &dyn Fn(&Value) -> bool| sent.iter().position(found).expect("event");
    let answer_at = place(&|event| event["itemId"] == answer_id);
    let notice_at = place(&|event| event["item"]["code"] == "team_result_missing");
    let closed_at = place(&|event| event["type"] == "turn.completed");
    assert!(
        answer_at < notice_at && notice_at < closed_at,
        "{answer_at} {notice_at} {closed_at}"
    );

    let covered = task(&ended, "covered");
    let covered_snap = fx
        .ok(
            Method::GET,
            &format!(
                "/api/sessions/{}/snapshot",
                covered["sessionId"].as_str().expect("session")
            ),
            None,
        )
        .await;
    assert!(
        items_of(&covered_snap, "notice").is_empty(),
        "{covered_snap}"
    );
    let (status, accepted) = fx.answer(&covered, allow()).await;
    assert_eq!(status, StatusCode::OK, "{accepted}");

    fx.rule("다시 정리해 주세요", json!([result()]));
    fx.say(&lost, "다시 정리해 주세요").await;
    let again = fx
        .until_status(&desk, &[("lost", "needs_review", Some("result"))])
        .await;
    let (status, accepted) = fx.answer(&task(&again, "lost"), allow()).await;
    assert_eq!(status, StatusCode::OK, "{accepted}");
    fx.until_status(&desk, &[("lost", "done", None), ("covered", "done", None)])
        .await;
}

#[tokio::test]
async fn only_the_turn_that_lost_its_team_loses_its_request() {
    let mut fx = Fx::start("team-cut").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let result = || {
        work_tool(
            "submit_result",
            json!({ "title": "결과", "content": "본문" }),
        )
    };
    let with_team = || {
        let agent = json!({ "type": "assistant", "message": { "id": "m-agent", "content": [
            { "type": "tool_use", "id": "use-mate", "name": "Agent", "input": { "description": "자료 조사" } },
        ] } });
        let launched = json!({
            "type": "system", "subtype": "task_started", "task_id": "mate",
            "tool_use_id": "use-mate", "task_type": "local_agent",
        });
        json!({ "emit": [agent, launched, team(&["mate"])] })
    };
    let allow = || json!({ "kind": "approval", "decision": "allow_once" });
    let wait_for = async |session: &str, kind: &str| {
        let path = format!("/api/sessions/{session}/snapshot");
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        while items_of(&fx.ok(Method::GET, &path, None).await, kind).is_empty() {
            assert!(tokio::time::Instant::now() < deadline, "no {kind} item");
            tokio::time::sleep(POLL).await;
        }
    };
    fx.rule_with(json!({
        "when": "# failed",
        "steps": [with_team(), result(), { "hold": "failed" }],
        "fail": true,
    }));
    fx.rule_with(json!({
        "when": "# alone",
        "steps": [result(), { "hold": "alone" }],
        "fail": true,
    }));
    fx.rule("# cut", json!([with_team(), result(), { "hold": "cut" }]));
    let slices: Vec<Value> = ["failed", "alone", "cut"]
        .map(|name| slice(name, "claude", json!({ "completion": "human_approval" })))
        .to_vec();
    fx.run_plan(&desk, json!(slices)).await;
    for name in ["failed", "alone", "cut"] {
        fx.held(name).await;
    }
    let view = fx.tasks(&desk).await;
    let before = |name: &str| task(&view, name);
    let session = |name: &str| {
        before(name)["sessionId"]
            .as_str()
            .expect("session")
            .to_string()
    };
    for name in ["failed", "cut"] {
        wait_for(&session(name), "subagent").await;
    }
    fx.release("failed");
    fx.release("alone");
    let interrupt = format!("/api/sessions/{}/interrupt", session("cut"));
    fx.ok(Method::POST, &interrupt, Some(json!({}))).await;
    fx.until_status(
        &desk,
        &[
            ("failed", "failed", Some("turn_failed")),
            ("alone", "needs_review", Some("result")),
            ("cut", "paused", Some("turn_interrupted")),
        ],
    )
    .await;
    for name in ["failed", "cut"] {
        let (status, late) = fx.answer(&before(name), allow()).await;
        assert_eq!(status, StatusCode::CONFLICT, "{name}: {late}");
        let request = before(name)["request"]["id"]
            .as_str()
            .expect("request")
            .to_string();
        let row = fx.inbox(&request).await;
        assert!(row.is_none_or(|row| row["status"] == "dismissed"), "{name}");
    }
    let (status, accepted) = fx.answer(&before("alone"), allow()).await;
    assert_eq!(status, StatusCode::OK, "{accepted}");

    for name in ["ahead", "behind"] {
        fx.rule(&format!("# {name}"), json!([{ "hold": name }, result()]));
        fx.rule(
            &format!("{name} 더 찾아 주세요"),
            json!([with_team(), { "hold": format!("{name}-next") }, { "emit": [team(&[])] }]),
        );
    }
    let slices: Vec<Value> = ["ahead", "behind"]
        .map(|name| slice(name, "claude", json!({ "completion": "human_approval" })))
        .to_vec();
    fx.run_plan(&desk, json!(slices)).await;
    for name in ["ahead", "behind"] {
        fx.held(name).await;
        let session = task(&fx.tasks(&desk).await, name)["sessionId"]
            .as_str()
            .expect("session")
            .to_string();
        let messages = format!("/api/sessions/{session}/messages");
        let line_up = json!({ "text": format!("{name} 더 찾아 주세요"), "whenBusy": "queue" });
        fx.ok(Method::POST, &messages, Some(line_up)).await;
        fx.release(name);
        fx.held(&format!("{name}-next")).await;
        wait_for(&session, "subagent").await;
    }
    let view = fx.tasks(&desk).await;
    let (status, accepted) = fx.answer(&task(&view, "ahead"), allow()).await;
    assert_eq!(status, StatusCode::OK, "{accepted}");
    fx.release("ahead-next");
    fx.release("behind-next");
    let behind = task(&view, "behind")["sessionId"]
        .as_str()
        .expect("session")
        .to_string();
    wait_for(&behind, "notice").await;
    let ended = fx
        .until_status(
            &desk,
            &[
                ("ahead", "done", None),
                ("behind", "needs_review", Some("result")),
            ],
        )
        .await;
    let behind = task(&ended, "behind");
    let (status, accepted) = fx.answer(&behind, allow()).await;
    assert_eq!(status, StatusCode::OK, "{accepted}");

    fx.rule("# down", json!([with_team(), result(), { "hold": "down" }]));
    let slices: Vec<Value> = ["down", "spare"]
        .map(|name| slice(name, "claude", json!({ "completion": "human_approval" })))
        .to_vec();
    fx.run_plan(&desk, json!(slices)).await;
    fx.held("down").await;
    let before = task(&fx.tasks(&desk).await, "down");
    wait_for(before["sessionId"].as_str().expect("session"), "subagent").await;
    fx.restart().await;
    let (status, late) = fx.answer(&before, allow()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{late}");
    let request = before["request"]["id"].as_str().expect("request");
    let row = fx.inbox(request).await;
    assert!(row.is_none_or(|row| row["status"] == "dismissed"));
}

fn items_of(snap: &Value, kind: &str) -> Vec<Value> {
    snap["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|entry| &entry["item"])
        .filter(|item| item["kind"] == kind)
        .cloned()
        .collect()
}

#[tokio::test]
async fn a_fresh_conversation_goes_on_and_stops_tasks_only_when_asked() {
    let fx = Fx::start("fresh").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let other = fx.project("beta").await;
    fx.rule("# one", json!([{ "hold": "one" }]));
    let plan = json!([
        slice("one", "claude", json!({ "completion": "human_approval" })),
        slice(
            "two",
            "codex",
            json!({ "completion": "human_approval", "dependsOn": ["one"] })
        ),
    ]);
    let plan = fx.plan(&desk, plan).await;
    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    fx.held("one").await;

    let archive = format!("/api/sessions/{}/archive", desk.pm);
    let fresh = format!(
        "/api/orchestration/projects/{}/pm/start-fresh",
        desk.project_id
    );
    let stranger = fx.phone("mobile:standard", &other.project_id).await;
    let stop = json!({ "workTasks": "stop" });
    fx.hides(
        &stranger,
        Method::POST,
        &archive,
        &desk.pm,
        Some(stop.clone()),
    )
    .await;
    for (path, code) in [
        (&archive, "session_not_found"),
        (&fresh, "project_not_found"),
    ] {
        let (status, denied) = fx
            .call_as(&stranger, Method::POST, path, Some(stop.clone()))
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {denied}");
        assert_eq!(denied["error"]["code"], code, "{path}: {denied}");
        assert!(denied.get("openCount").is_none(), "{path}: {denied}");
        fx.refused(
            Method::POST,
            path,
            Some(json!({ "workTasks": "keep" })),
            (StatusCode::BAD_REQUEST, "invalid_work_tasks"),
        )
        .await;
    }
    let kept = fx
        .until_status(
            &desk,
            &[
                ("one", "running", None),
                ("two", "waiting", Some("dependency")),
            ],
        )
        .await;
    assert_eq!(kept["sessionId"], desk.pm);
    let own = fx
        .ok(Method::GET, &format!("/api/sessions/{}", desk.pm), None)
        .await;
    assert!(own["session"]["archivedAt"].is_null(), "{own}");

    let started = fx.ok(Method::POST, &fresh, None).await;
    assert_eq!(started["archivedSessionId"], desk.pm, "{started}");
    assert_ne!(started["session"]["id"], desk.pm, "{started}");
    fx.until_status(
        &desk,
        &[
            ("one", "running", None),
            ("two", "waiting", Some("dependency")),
        ],
    )
    .await;

    fx.ok(Method::POST, &archive, Some(json!({ "workTasks": "stop" })))
        .await;
    fx.until_status(
        &desk,
        &[
            ("one", "paused", Some("user")),
            ("two", "paused", Some("user")),
        ],
    )
    .await;
}

#[tokio::test]
async fn a_task_withdrawn_while_the_flag_was_off_can_be_retried() {
    let mut fx = Fx::start("retry").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    fx.rule("# first", json!([{ "hold": "first" }]));
    let plan = json!([
        slice("first", "claude", json!({ "completion": "human_approval" })),
        slice(
            "second",
            "codex",
            json!({ "completion": "human_approval", "dependsOn": ["first"] })
        ),
    ]);
    let plan = fx.plan(&desk, plan).await;
    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    fx.held("first").await;
    fx.ok(
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "pmWorkTasks": false } })),
    )
    .await;
    fx.restart().await;
    fx.turn_on().await;
    fx.until_status(&desk, &[("second", "failed", Some("withdrawn"))])
        .await;
    fx.ok(
        Method::POST,
        &format!(
            "/api/projects/{}/swarm/batches/{}/retry",
            desk.project_id,
            plan["data"]["plan_id"].as_str().expect("plan id")
        ),
        Some(json!({ "planSha": plan["data"]["plan_sha"] })),
    )
    .await;
    fx.until_status(&desk, &[("second", "waiting", Some("dependency"))])
        .await;
}

#[tokio::test]
async fn turning_the_flag_off_stops_new_work_and_keeps_the_tasks() {
    let fx = Fx::start("switch").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    fx.rule(
        "# first",
        json!([
            { "hold": "first" },
            work_tool("submit_result", json!({ "title": "결과", "content": "늦은 결과" }))
        ]),
    );
    let plan = json!([
        slice("first", "claude", json!({ "completion": "human_approval" })),
        slice(
            "second",
            "codex",
            json!({ "completion": "human_approval", "dependsOn": ["first"] })
        ),
    ]);
    let plan = fx.plan(&desk, plan).await;
    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    fx.held("first").await;
    fx.ok(
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "pmWorkTasks": false } })),
    )
    .await;
    fx.release("first");
    let late = fx.turn("# first").await;
    assert!(
        late["results"][0].to_string().contains("turned off"),
        "{late:#}"
    );
    fx.refused(
        Method::GET,
        &desk.tasks_path(),
        None,
        (StatusCode::SERVICE_UNAVAILABLE, "capability_unavailable"),
    )
    .await;
    fx.turn_on().await;
    fx.until_status(
        &desk,
        &[
            ("first", "needs_review", Some("no_result")),
            ("second", "waiting", Some("dependency")),
        ],
    )
    .await;
}

fn one_then_two() -> Value {
    json!([
        slice("one", "claude", json!({ "completion": "human_approval" })),
        slice(
            "two",
            "codex",
            json!({ "completion": "human_approval", "dependsOn": ["one"] })
        ),
    ])
}

impl Fx {
    async fn approve_check_commands(&self, desk: &Desk) {
        self.server
            .as_ref()
            .expect("running")
            .set_test_completion_checks_enabled(true);
        let config = desk.dir.join(".codeden");
        fs::create_dir_all(&config).expect("config dir");
        fs::write(
            config.join("project.json"),
            json!({ "checks": ["true"] }).to_string(),
        )
        .expect("project config");
        let path = format!("/api/projects/{}/completion-checks", desk.project_id);
        let seen = self.ok(Method::GET, &path, None).await;
        self.ok(
            Method::PUT,
            &path,
            Some(json!({ "enabled": true, "approvedHash": seen["current"]["hash"] })),
        )
        .await;
    }

    async fn run_plan(&self, desk: &Desk, slices: Value) {
        let plan = self.plan(desk, slices).await;
        let (status, approved) = self.approve(desk, &plan).await;
        assert_eq!(status, StatusCode::OK, "{approved}");
    }
}

#[tokio::test]
async fn putting_away_a_work_session_or_its_project_can_stop_its_tasks() {
    let fx = Fx::start("away").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let other = fx.project("beta").await;
    fx.approve_check_commands(&desk).await;
    fx.rule("# one", json!([{ "hold": "one" }]));
    fx.run_plan(&desk, one_then_two()).await;
    fx.held("one").await;
    let one = task(&fx.tasks(&desk).await, "one");
    let work = format!("/api/sessions/{}", one["sessionId"].as_str().unwrap());
    let shown = fx.ok(Method::GET, &work, None).await;
    assert_eq!(
        shown["session"]["checks"]["commands"],
        json!([{ "command": "true", "timeoutSec": 600 }]),
        "{shown}"
    );

    let archive = format!("{work}/archive");
    let removal = format!("/api/projects/{}", desk.project_id);
    let stranger = fx.phone("mobile:standard", &other.project_id).await;
    let unseen = StatusCode::NOT_FOUND;
    let ways = [
        (
            (Method::POST, archive.as_str(), json!({})),
            (unseen, "session_not_found"),
        ),
        (
            (Method::DELETE, removal.as_str(), json!({})),
            (unseen, "project_not_found"),
        ),
        (
            (
                Method::POST,
                "/api/af/project-remove",
                json!({ "id": desk.project_id }),
            ),
            (StatusCode::FORBIDDEN, "project_forbidden"),
        ),
    ];
    for ((method, path, body), (refused, code)) in &ways {
        let with = |choice: &str| {
            let mut body = body.clone();
            body["workTasks"] = json!(choice);
            Some(body)
        };
        let (status, denied) = fx
            .call_as(&stranger, method.clone(), path, with("stop"))
            .await;
        assert_eq!(status, *refused, "{path}: {denied}");
        assert_eq!(denied["error"]["code"], *code, "{path}: {denied}");
        assert!(denied.get("openCount").is_none(), "{path}: {denied}");
        fx.refused(
            method.clone(),
            path,
            with("keep"),
            (StatusCode::BAD_REQUEST, "invalid_work_tasks"),
        )
        .await;
    }
    fx.until_status(
        &desk,
        &[
            ("one", "running", None),
            ("two", "waiting", Some("dependency")),
        ],
    )
    .await;
    assert!(fx.af_calls("project").is_empty());
    let listed = fx.ok(Method::GET, "/api/projects", None).await;
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|project| project["id"] == json!(desk.project_id)),
        "{listed}"
    );

    let stop = Some(json!({ "workTasks": "stop" }));
    fx.ok(Method::POST, &archive, stop.clone()).await;
    fx.until_status(
        &desk,
        &[
            ("one", "paused", Some("user")),
            ("two", "waiting", Some("dependency")),
        ],
    )
    .await;
    let resume = desk.action(&one, "resume");
    fx.refused(
        Method::POST,
        &resume,
        None,
        (StatusCode::CONFLICT, "work_session_archived"),
    )
    .await;
    fx.ok(Method::POST, &format!("{work}/unarchive"), None)
        .await;
    fx.rule("이어서", json!([{ "hold": "one-again" }]));
    fx.ok(Method::POST, &resume, None).await;
    fx.held("one-again").await;

    fx.ok(Method::DELETE, &removal, stop).await;
    fx.until_status(
        &desk,
        &[
            ("one", "paused", Some("user")),
            ("two", "paused", Some("user")),
        ],
    )
    .await;
    fx.refused(
        Method::POST,
        &resume,
        None,
        (StatusCode::CONFLICT, "project_archived"),
    )
    .await;
}

fn is_running(pid: u32) -> bool {
    let listed = Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .expect("ps");
    let stat = String::from_utf8_lossy(&listed.stdout).trim().to_string();
    !stat.is_empty() && !stat.starts_with('Z')
}

fn end_by_hand(pid: u32) {
    let ended = Command::new("/bin/kill")
        .args(["-9", &pid.to_string()])
        .status()
        .expect("kill");
    assert!(ended.success());
}

fn left_pids(reply: &Value) -> Vec<u32> {
    reply["leftProcesses"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|process| process["pid"].as_u64().expect("pid") as u32)
        .collect()
}

#[tokio::test]
async fn a_conversation_without_tasks_is_put_away_only_after_its_whole_team_ended() {
    let mut fx = Fx::start("whole-team").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let other = fx.project("beta").await;
    fx.rule(
        "개발 서버 켜 줘",
        json!([{ "teammate": "dev", "roles": ["member"] }]),
    );
    fx.say(&desk.pm, "개발 서버 켜 줘").await;
    fx.turn("개발 서버 켜 줘").await;
    let dev = fx.pid("dev", "member");

    fx.rule(
        "팀으로 해 줘",
        json!([
            { "teammate": "team", "roles": ["member", "loose"] },
            { "hold": "team" }
        ]),
    );
    fx.say(&desk.pm, "팀으로 해 줘").await;
    fx.held("team").await;
    let (member, loose) = (fx.pid("team", "member"), fx.pid("team", "loose"));

    let conversation = format!("/api/sessions/{}", desk.pm);
    let interrupt = format!("{conversation}/interrupt");
    let archive = format!("{conversation}/archive");
    let fresh = format!(
        "/api/orchestration/projects/{}/pm/start-fresh",
        desk.project_id
    );
    let stop = Some(json!({ "workTasks": "stop" }));
    let check = Some(json!({ "checkOnly": true }));
    let running = fx.ok(Method::POST, &interrupt, check.clone()).await;
    assert_eq!(running["stopping"], false, "{running}");
    assert!(is_running(member) && is_running(loose));

    for path in [&archive, &fresh] {
        let refused = fx
            .refused(
                Method::POST,
                path,
                stop.clone(),
                (StatusCode::CONFLICT, "work_tasks_not_stopped"),
            )
            .await;
        assert_eq!(refused["openCount"], 0, "{refused}");
        assert_eq!(refused["openConversations"], 1, "{refused}");
        assert_eq!(left_pids(&refused), [loose], "{refused}");
        let message = refused["error"]["message"].as_str().expect("message");
        let guide = refused["howToEnd"].as_str().expect("guide");
        assert!(message.ends_with(guide), "{refused}");
        assert!(message.contains(&format!("kill -9 {loose}")), "{message}");
        assert!(
            message.starts_with("The conversation could not be stopped"),
            "{message}"
        );
    }
    assert!(!is_running(member), "the proven teammate was left running");
    assert!(is_running(loose) && is_running(dev));
    assert_eq!(fx.signals("team", "loose"), "");

    let stranger = fx.phone("mobile:standard", &other.project_id).await;
    for (path, body) in [(&archive, stop.clone()), (&interrupt, check.clone())] {
        let (status, denied) = fx.call_as(&stranger, Method::POST, path, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {denied}");
        assert!(denied.get("leftProcesses").is_none(), "{path}: {denied}");
    }
    let reader = fx.phone("mobile:readonly", &desk.project_id).await;
    for (token, want) in [
        ("not-a-token", StatusCode::UNAUTHORIZED),
        (reader.as_str(), StatusCode::FORBIDDEN),
    ] {
        let (status, denied) = fx
            .call_as(token, Method::POST, &interrupt, check.clone())
            .await;
        assert_eq!(status, want, "{denied}");
        assert!(denied.get("leftProcesses").is_none(), "{denied}");
    }

    for restarted in [false, true] {
        if restarted {
            fx.restart().await;
        }
        let shown = fx.ok(Method::GET, &conversation, None).await;
        assert!(shown["session"]["archivedAt"].is_null(), "{shown}");
        assert_eq!(shown["session"]["stopping"], true, "{shown}");
        assert_eq!(left_pids(&shown["session"]), [loose], "{shown}");
        for body in [check.clone(), Some(json!({}))] {
            let left = fx.ok(Method::POST, &interrupt, body).await;
            assert_eq!(left["stopping"], true, "{left}");
            assert_eq!(left_pids(&left), [loose], "{left}");
            let guide = left["howToEnd"].as_str().expect("guide");
            assert!(guide.contains(&format!("kill -9 {loose}")), "{left}");
        }
        let blocked = fx
            .refused(
                Method::POST,
                &format!("{conversation}/messages"),
                Some(json!({ "text": "이어서 해 줘" })),
                (StatusCode::CONFLICT, "previous_cli_unverified"),
            )
            .await;
        let message = blocked["error"]["message"].as_str().expect("message");
        assert!(message.contains(&format!("kill {loose}")), "{message}");
    }
    assert!(is_running(loose));
    assert_eq!(fx.signals("team", "loose"), "");

    end_by_hand(loose);
    let clear = fx.ok(Method::POST, &interrupt, check).await;
    assert_eq!(clear["stopping"], false, "{clear}");
    assert!(clear.get("leftProcesses").is_none(), "{clear}");
    fx.ok(Method::POST, &archive, stop).await;
    let shown = fx.ok(Method::GET, &conversation, None).await;
    assert!(shown["session"]["archivedAt"].is_string(), "{shown}");
    assert!(is_running(dev));
    assert_eq!(fx.signals("dev", "member"), "");
    end_by_hand(dev);
}

#[tokio::test]
async fn checking_again_sends_no_signal_even_to_a_proven_teammate() {
    let mut fx = Fx::start("check-only").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    fx.restart_as_process().await;
    fx.rule(
        "팀으로 해 줘",
        json!([
            { "emit": [{ "type": "assistant", "message": { "id": "m", "content": [
                { "type": "tool_use", "id": "t", "name": "Bash", "input": { "command": "team" } }
            ] } }] },
            { "teammate": "team", "roles": ["member"] },
            { "hold": "team" }
        ]),
    );
    fx.say(&desk.pm, "팀으로 해 줘").await;
    fx.held("team").await;
    let member = fx.pid("team", "member");
    let data = fx.root.join("data");
    let family = || {
        let conn = af_desk_db::rusqlite::Connection::open(data.join("agentflow.db")).expect("db");
        conn.query_row("SELECT family FROM session_cli_processes", [], |row| {
            row.get::<_, String>(0)
        })
        .unwrap_or_default()
    };
    let listed = tokio::time::timeout(TIMEOUT, async {
        while !family().contains(&member.to_string()) {
            tokio::time::sleep(POLL).await;
        }
    });
    listed.await.expect("the running teammate was never listed");
    fx.kill_process();
    {
        let conn = af_desk_db::rusqlite::Connection::open(data.join("agentflow.db")).expect("db");
        conn.execute(
            "UPDATE turns SET status = 'interrupted' WHERE status = 'running'",
            [],
        )
        .expect("cut turn");
        conn.execute(
            "UPDATE session_cli_processes SET unverified_at = '2027-01-01T00:00:00.000Z'",
            [],
        )
        .expect("unverified");
    }
    assert!(is_running(member));
    let db = DeskDb::open(
        &data.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .map(Arc::new)
    .expect("open db");
    let looked = af_desk_server::session_cli_process::check_stop(&db, &desk.pm)
        .await
        .expect("check");
    assert!(looked.is_stopping(), "{looked:?}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(is_running(member));
    assert_eq!(fx.signals("team", "member"), "");
    let ended = af_desk_server::session_cli_process::finish_stop(&db, &desk.pm)
        .await
        .expect("stop");
    assert!(!ended.is_stopping(), "{ended:?}");
    assert!(!is_running(member));
    assert_eq!(fx.signals("team", "member"), "15 ");
}

#[tokio::test]
async fn a_server_killed_while_stopping_leaves_no_task_half_stopped() {
    let mut fx = Fx::start("killed-stop").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let done = json!({ "completion": "human_approval" });
    let plan = fx
        .plan(
            &desk,
            json!([
                slice("one", "claude", done.clone()),
                slice("two", "codex", done)
            ]),
        )
        .await;
    fx.restart_as_process().await;
    for name in ["one", "two"] {
        fx.rule(
            &format!("# {name}"),
            json!([{ "teammate": name, "roles": ["member"] }, { "hold": name }]),
        );
    }
    fx.rule("기다려 줘", json!([{ "hold": "pm" }]));
    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    fx.held("one").await;
    fx.held("two").await;
    fx.say(&desk.pm, "기다려 줘").await;
    fx.held("pm").await;
    let members = ["one", "two"].map(|name| fx.pid(name, "member"));

    let archive = format!("/api/sessions/{}/archive", desk.pm);
    tokio::select! {
        reply = fx.call(Method::POST, &archive, Some(json!({ "workTasks": "stop" }))) => {
            panic!("answered before the stubborn teammate ended: {reply:?}");
        }
        () = async {
            while fx.signals("one", "member").is_empty() && fx.signals("two", "member").is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        } => {}
    }
    fx.kill_process();
    assert!(members.into_iter().any(is_running));
    let (paused, stopped_turns): (i64, i64) = {
        let conn =
            af_desk_db::rusqlite::Connection::open(fx.root.join("data/agentflow.db")).expect("db");
        conn.query_row(
            "SELECT (SELECT COUNT(*) FROM pm_swarm_slices \
                     WHERE stopped_at IS NOT NULL AND stop_reason = 'user'), \
                    (SELECT COUNT(*) FROM turns WHERE stop_reason = 'user_stop')",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("recorded stop")
    };
    assert_eq!((paused, stopped_turns), (2, 3));

    let turns = fx.turns().len();
    fx.boot().await;
    fx.until_status(
        &desk,
        &[
            ("one", "paused", Some("user")),
            ("two", "paused", Some("user")),
        ],
    )
    .await;
    tokio::time::timeout(TIMEOUT, async {
        while members.into_iter().any(is_running) {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        let rows = fx.db().list_session_cli_processes(None).expect("rows");
        panic!("teammates {members:?} were left after the restart: {rows:#?}")
    });
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(fx.turns().len(), turns, "{:#?}", fx.turns());
    fx.ok(Method::POST, &archive, Some(json!({ "workTasks": "stop" })))
        .await;
}

#[tokio::test]
async fn requests_of_an_archived_conversation_stay_answerable() {
    let fx = Fx::start("kept").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    fx.rule(
        "# one",
        json!([work_tool(
            "submit_result",
            json!({ "title": "보세요", "content": "첫 결과" })
        )]),
    );
    fx.rule("# two", json!([{ "hold": "two" }]));
    fx.run_plan(&desk, one_then_two()).await;
    let view = fx
        .until_status(&desk, &[("one", "needs_review", Some("result"))])
        .await;
    fx.ok(
        Method::POST,
        &format!("/api/sessions/{}/archive", desk.pm),
        None,
    )
    .await;

    let one = task(&view, "one");
    let request_id = one["request"]["id"].as_str().unwrap();
    let row = fx.inbox(request_id).await.expect("the request stays");
    assert_eq!(row["status"], "open", "{row}");
    assert_eq!(row["sessionId"], one["sessionId"], "{row}");
    let (status, answered) = fx
        .answer(
            &one,
            json!({ "kind": "approval", "decision": "allow_once" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answered}");
    assert_eq!(answered["idempotentReplay"], false, "{answered}");
    fx.held("two").await;
    let view = fx
        .until_status(&desk, &[("one", "done", None), ("two", "running", None)])
        .await;
    let (status, replayed) = fx
        .answer(
            &one,
            json!({ "kind": "approval", "decision": "allow_once" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{replayed}");
    assert_eq!(replayed["idempotentReplay"], true, "{replayed}");
    assert_eq!(replayed["seq"], answered["seq"], "{replayed}");
    let (status, late) = fx
        .answer(&one, json!({ "kind": "approval", "decision": "deny" }))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{late}");
    assert_eq!(late["error"]["code"], "request_already_settled", "{late}");
    assert_eq!(fx.tasks(&desk).await["revision"], view["revision"]);

    let removal = "/api/af/project-remove";
    assert!(fx.af_calls("project").is_empty());
    let removed = fx
        .ok(
            Method::POST,
            removal,
            Some(json!({ "id": desk.project_id, "workTasks": "stop" })),
        )
        .await;
    assert_eq!(removed["code"], 0, "{removed}");
    let calls = fx.af_calls("project");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(
        calls[0].starts_with(&format!("project remove {} ", desk.project_id)),
        "{calls:?}"
    );
    fx.until_status(
        &desk,
        &[("one", "done", None), ("two", "paused", Some("user"))],
    )
    .await;
    fx.refused(
        Method::POST,
        &desk.action(&task(&view, "two"), "resume"),
        None,
        (StatusCode::CONFLICT, "project_archived"),
    )
    .await;
}

#[tokio::test]
async fn a_message_for_a_removed_project_waits_until_it_returns() {
    let fx = Fx::start("held-message").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    fx.rule(
        "# one",
        json!([
            { "hold": "one" },
            work_tool("submit_result", json!({ "title": "보세요", "content": "첫 결과" })),
        ]),
    );
    fx.rule("색을 바꿔", json!([{ "hold": "again" }]));
    fx.run_plan(&desk, one_then_two()).await;
    fx.held("one").await;
    let removal = format!("/api/projects/{}", desk.project_id);
    fx.ok(Method::DELETE, &removal, None).await;
    fx.release("one");
    let view = fx
        .until_status(&desk, &[("one", "needs_review", Some("result"))])
        .await;
    let turns = fx.turns().len();

    let (status, answered) = fx
        .answer(
            &task(&view, "one"),
            json!({ "kind": "approval", "decision": "deny", "message": "색을 바꿔 주세요" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answered}");
    tokio::time::sleep(Duration::from_millis(1500)).await;

    assert_eq!(fx.turns().len(), turns);
    let still = fx.tasks(&desk).await;
    assert_eq!(task(&still, "one")["status"], "waiting", "{still:#}");
    assert_eq!(task(&still, "one")["reason"], "slot", "{still:#}");

    let path = desk.dir.display().to_string();
    fs::write(
        fx.root.join("project-add.json"),
        json!({ "project": { "id": desk.project_id, "path": path } }).to_string(),
    )
    .expect("registration");
    fx.ok(
        Method::POST,
        "/api/af/project-add",
        Some(json!({ "path": path })),
    )
    .await;
    fx.held("again").await;
}

#[tokio::test]
async fn a_removed_project_starts_nothing_new_and_goes_on_after_it_returns() {
    let fx = Fx::start("removed").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    fx.rule(
        "# one",
        json!([
            { "hold": "one" },
            work_tool("submit_result", json!({ "title": "보세요", "content": "첫 결과" })),
        ]),
    );
    fx.rule("# two", json!([{ "hold": "two" }]));
    fx.run_plan(&desk, one_then_two()).await;
    fx.held("one").await;
    let removal = format!("/api/projects/{}", desk.project_id);
    fx.ok(Method::DELETE, &removal, None).await;

    fx.release("one");
    let view = fx
        .until_status(
            &desk,
            &[
                ("one", "needs_review", Some("result")),
                ("two", "waiting", Some("dependency")),
            ],
        )
        .await;
    let one = task(&view, "one");
    let row = fx
        .inbox(one["request"]["id"].as_str().unwrap())
        .await
        .expect("the request stays");
    assert_eq!(row["status"], "open", "{row}");
    let (status, answered) = fx
        .answer(
            &one,
            json!({ "kind": "approval", "decision": "allow_once" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answered}");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let still = fx.tasks(&desk).await;
    assert_eq!(task(&still, "one")["status"], "done", "{still:#}");
    assert_eq!(task(&still, "two")["status"], "waiting", "{still:#}");
    assert!(task(&still, "two")["sessionId"].is_null(), "{still:#}");

    let path = desk.dir.display().to_string();
    fs::write(
        fx.root.join("project-add.json"),
        json!({ "project": { "id": desk.project_id, "path": path } }).to_string(),
    )
    .expect("registration");
    fx.ok(
        Method::POST,
        "/api/af/project-add",
        Some(json!({ "path": path })),
    )
    .await;
    fx.held("two").await;
}

#[tokio::test]
async fn a_phone_allowed_by_the_stored_id_reads_tasks_of_a_renamed_project() {
    let fx = Fx::start("alias").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let phone = fx.phone("mobile:standard", &desk.project_id).await;
    let renamed = json!([{
        "id": "alpha-public",
        "path": desk.dir.display().to_string(),
        "board": { "cards": [], "runs": [] },
    }]);
    fx.write_board(renamed.clone());
    let report = af_desk_db::ProjectionWriter::for_data_dir(&fx.root.join("data"))
        .apply_snapshot_value(&json!({ "schema": "af-board/1", "projects": renamed }))
        .expect("projection");
    assert!(report.is_complete(), "{report:?}");
    let view = fx
        .until(&desk, "the public id", |view| {
            view["projectId"] == "alpha-public"
        })
        .await;
    assert_eq!(view["sessionId"], desk.pm);
    for path in [format!("/api/sessions/{}", desk.pm), desk.tasks_path()] {
        let (status, own) = fx.call_as(&phone, Method::GET, &path, None).await;
        assert_eq!(status, StatusCode::OK, "{path}: {own}");
        let tasks = own.get("workTasks").unwrap_or(&own);
        assert_eq!(tasks["schema"], "desk-work-tasks/1", "{path}: {own}");
    }
}

#[tokio::test]
async fn a_run_that_just_finished_is_not_paused_from_an_old_board() {
    let fx = Fx::start("stale").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let app = json!({
        "completion": "checks",
        "ownedPaths": ["src/a.rs"],
        "acceptanceCommand": "cargo test"
    });
    fx.rule("# copy", json!([{ "hold": "copy" }]));
    let copy = json!({ "completion": "human_approval" });
    fx.run_plan(
        &desk,
        json!([slice("app", "claude", app), slice("copy", "codex", copy)]),
    )
    .await;
    fx.held("copy").await;
    let started = fx.until_status(&desk, &[("app", "running", None)]).await;
    let app = task(&started, "app");
    let id = app["id"].as_str().unwrap();
    fx.board(&desk, id, "run-1", json!({ "card_state": "WORKING" }));
    fx.until(&desk, "the run on the board", |view| {
        task(view, "app")["runId"] == "run-1"
    })
    .await;
    tokio::time::sleep(Duration::from_millis(3500)).await;
    fx.tasks(&desk).await;
    fx.board(
        &desk,
        id,
        "run-1",
        json!({ "card_state": "DONE", "desired": "done", "completed_at": "2026-12-23T06:00:00.000Z" }),
    );
    fx.refused(
        Method::POST,
        &desk.action(&app, "pause"),
        None,
        (StatusCode::CONFLICT, "task_already_done"),
    )
    .await;
    assert!(fx.af_calls("pause").is_empty());
}

fn a_run_and_a_draft() -> Value {
    json!([
        slice(
            "app",
            "claude",
            json!({
                "completion": "checks",
                "ownedPaths": ["src/a.rs"],
                "acceptanceCommand": "cargo test"
            })
        ),
        slice("copy", "codex", json!({ "completion": "human_approval" })),
    ])
}

async fn running_check(label: &str) -> (Fx, Desk, Value) {
    let fx = Fx::start(label).await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    fx.run_plan(&desk, a_run_and_a_draft()).await;
    let started = fx
        .until(&desk, "app running with runId", |view| {
            let app = task(view, "app");
            app["status"] == "running" && app["runId"] == "run-1"
        })
        .await;
    let app = task(&started, "app");
    fx.board(
        &desk,
        app["id"].as_str().unwrap(),
        "run-1",
        json!({ "card_state": "WORKING" }),
    );
    (fx, desk, app)
}

#[tokio::test]
async fn pause_read_precedes_resume_and_foreign_ids_never_wait() {
    let (fx, desk, app) = running_check("pause-read").await;
    let other = fx.project("other").await;
    let lock = fx
        .server
        .as_ref()
        .unwrap()
        .state()
        .batch3_state
        .work_tasks()
        .pause_lock(app["id"].as_str().unwrap());
    let pause = desk.action(&app, "pause");
    let resume = desk.action(&app, "resume");
    fs::write(fx.root.join("hold-status"), "1").unwrap();
    let during_read = async {
        fx.held("status").await;
        let queued = Arc::strong_count(&lock);
        let release = async {
            tokio::time::timeout(Duration::from_secs(3), async {
                while Arc::strong_count(&lock) <= queued {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("resume queued while reading status");
            for action in ["resume", "pause"] {
                tokio::time::timeout(
                    Duration::from_secs(2),
                    fx.refused(
                        Method::POST,
                        &other.action(&app, action),
                        None,
                        (StatusCode::NOT_FOUND, "work_task_not_found"),
                    ),
                )
                .await
                .expect("foreign task waited for the lock");
            }
            fx.release("status");
        };
        let (response, ()) = tokio::join!(fx.call(Method::POST, &resume, None), release);
        response
    };
    let (paused, resumed) = tokio::join!(fx.call(Method::POST, &pause, None), during_read);
    assert_eq!(paused.0, StatusCode::OK, "{paused:?}");
    assert_eq!(resumed.0, StatusCode::OK, "{resumed:?}");
    assert_eq!(resumed.1["task"]["status"], "running", "{resumed:?}");
    assert_eq!(fx.af_calls("resume").len(), 1);
}

#[tokio::test]
async fn resume_rechecks_archive_and_survives_client_disconnect() {
    let (mut fx, desk, app) = running_check("resume-disconnect").await;
    let pause = desk.action(&app, "pause");
    let resume = desk.action(&app, "resume");
    let archive = format!("/api/sessions/{}/archive", desk.pm);
    fx.ok(Method::POST, &pause, None).await;
    fx.restart_as_process().await;
    let mut request = format!("ws://127.0.0.1:{}/ws", fx.port())
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {TEST_TOKEN}").parse().unwrap(),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    fs::write(fx.root.join("hold-resume"), "1").unwrap();
    let mut stream = TcpStream::connect(("127.0.0.1", fx.port())).await.unwrap();
    stream.write_all(format!("POST {resume} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nContent-Length: 0\r\n\r\n", fx.port()).as_bytes()).await.unwrap();
    fx.held("resume").await;
    drop(stream);
    fx.release("resume");
    let live = fx.until_status(&desk, &[("app", "running", None)]).await;
    assert_eq!(task(&live, "app")["canResume"], false);
    tokio::time::timeout(TIMEOUT, async {
        while let Some(Ok(msg)) = ws.next().await {
            if let Message::Text(text) = msg
                && let Ok(frame) = serde_json::from_str::<Value>(&text)
                && frame["type"] == "work_tasks"
                && frame["sessionId"] == desk.pm
                && frame["revision"] == live["revision"]
            {
                return;
            }
        }
        panic!("socket closed before resume notification");
    })
    .await
    .expect("resume revision on websocket");
    fx.ok(Method::POST, &pause, None).await;
    for file in ["logs/go-resume", "logs/ready-resume"] {
        fs::remove_file(fx.root.join(file)).unwrap();
    }
    fs::write(fx.root.join("hold-resume"), "1").unwrap();
    let put_away = async {
        fx.held("resume").await;
        fx.ok(Method::POST, &archive, None).await;
        fx.release("resume");
    };
    let (response, ()) = tokio::join!(fx.call(Method::POST, &resume, None), put_away);
    assert_eq!(response.0, StatusCode::CONFLICT, "{response:?}");
    assert_eq!(response.1["error"]["code"], "work_task_not_resumable");
    let log = fs::read_to_string(fx.root.join("af.log")).unwrap();
    let after_resume = log.rsplit_once("resume ").unwrap().1;
    assert!(
        after_resume.lines().any(|line| line.starts_with("pause ")),
        "{log}"
    );
    let paused = task(&fx.tasks(&desk).await, "app");
    assert_eq!(paused["status"], "paused", "{paused}");
    assert_eq!(paused["canResume"], false, "{paused}");
    fx.refused(
        Method::POST,
        &resume,
        None,
        (StatusCode::CONFLICT, "work_task_not_resumable"),
    )
    .await;
    assert_eq!(fx.af_calls("resume").len(), 2);
}

#[tokio::test]
async fn blocked_cancelled_and_refused_runs_are_not_shown_as_running() {
    let fx = Fx::start("blocked").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    fx.rule("# copy", json!([{ "hold": "copy" }]));
    fx.run_plan(&desk, a_run_and_a_draft()).await;
    fx.held("copy").await;
    let started = fx.until_status(&desk, &[("app", "running", None)]).await;
    let app = task(&started, "app");
    let id = app["id"].as_str().unwrap();

    fx.board(&desk, id, "run-1", json!({ "card_state": "BLOCKED" }));
    let view = fx
        .until_status(&desk, &[("app", "needs_review", Some("run_blocked"))])
        .await;
    let blocked = task(&view, "app");
    assert_eq!(blocked["canPause"], false, "{blocked}");
    assert_eq!(blocked["canResume"], false, "{blocked}");

    fx.board(&desk, id, "run-1", json!({ "card_state": "CANCELLED" }));
    fx.until_status(&desk, &[("app", "failed", Some("cancelled"))])
        .await;
}

#[tokio::test]
async fn a_start_the_core_refused_later_is_shown_as_a_failed_start() {
    let fx = Fx::start("late-refusal").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    fs::write(fx.root.join("no-answer"), "1").unwrap();
    fx.rule("# copy", json!([{ "hold": "copy" }]));
    fx.run_plan(&desk, a_run_and_a_draft()).await;
    fx.held("copy").await;
    let view = fx
        .until_status(&desk, &[("app", "needs_review", Some("start_unknown"))])
        .await;
    let app = task(&view, "app");
    let origin = format!("card:{}", app["id"].as_str().unwrap());
    let mut board = json!([{
        "id": desk.project_id,
        "path": desk.dir.display().to_string(),
        "runs": [],
        "cards": [{ "key": origin, "origin": origin, "card_state": "CANCELLED", "run": null }],
        "requests": [{ "origin": origin, "state": "cancelled", "run": null }],
    }]);
    fx.write_board(board.clone());
    fx.until_status(&desk, &[("app", "failed", Some("cancelled"))])
        .await;
    board[0]["requests"][0]["refused"] = json!("capacity_exceeded");
    fx.write_board(board);
    fx.until_status(&desk, &[("app", "failed", Some("start_failed"))])
        .await;
}

fn one_run(extra: Value) -> Value {
    json!([slice(
        "app",
        "claude",
        with_fields(
            json!({
                "completion": "checks",
                "ownedPaths": ["src/a.rs"],
                "acceptanceCommand": "cargo test",
            }),
            extra,
        )
    )])
}

#[tokio::test]
async fn one_small_task_gets_its_workflow_at_planning_and_starts_after_approval() {
    let fx = Fx::start("one-task").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    fs::remove_file(desk.dir.join(TEAM_YAML)).expect("no default workflow");

    let refused = fx.plan(&desk, one_run(json!({}))).await;
    assert_eq!(
        refused["error"]["code"], "composition_required",
        "{refused}"
    );
    let choices = refused["error"]["message"].as_str().expect("message");
    assert!(
        choices.contains("bugfix") && choices.contains("core-stage1"),
        "{choices}"
    );
    assert!(!choices.contains("parallel"), "{choices}");

    let chosen = one_run(json!({ "composition": "bugfix" }));
    let plan = fx.run_shown_plan(&desk, chosen).await;
    fx.until(&desk, "the approved task has its run", |view| {
        let app = task(view, "app");
        app["status"] == "running" && app["runId"] == "run-1"
    })
    .await;
    let starts = fx.af_calls("start");
    assert_eq!(starts.len(), 1, "{starts:?}");
    assert!(starts[0].contains("--composition bugfix"), "{starts:?}");
    let batches = fx
        .ok(
            Method::GET,
            &format!("/api/projects/{}/swarm/batches?state=all", desk.project_id),
            None,
        )
        .await;
    assert_eq!(
        batches["batches"][0]["batchId"], plan["data"]["plan_id"],
        "{batches}"
    );
}

#[tokio::test]
async fn a_start_the_core_refuses_frees_its_files_but_a_run_that_exists_keeps_them() {
    let fx = Fx::start("refused-start").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let refusal = json!({ "refused": "dirty_base", "message": "commit your changes first; password=hunter2hunter2" });
    let requested = json!({ "requested": "r", "origin": "card:app", "run": null });
    fs::write(
        fx.root.join("refusal.json"),
        format!("{requested}\n{refusal}\n"),
    )
    .expect("refusal");
    let mut with_next = one_run(json!({}));
    with_next
        .as_array_mut()
        .expect("slices")
        .push(approval_task("next", json!({ "dependsOn": ["app"] })));
    fx.run_plan(&desk, with_next).await;
    let behind = [
        ("app", "failed", Some("start_failed")),
        ("next", "waiting", Some("dependency")),
    ];
    let view = fx.until_status(&desk, &behind).await;
    let why = task(&view, "app")["activity"].to_string();
    assert!(
        why.contains("dirty_base") && why.contains("commit your changes first"),
        "{why}"
    );
    let stored_details = || {
        fx.db()
            .with_conn(|conn| {
                let mut rows = conn.prepare(
                    "SELECT failure_detail FROM pm_swarm_slices WHERE failure_code = 'dirty_base' ORDER BY rowid",
                )?;
                let details = rows.query_map([], |row| row.get::<_, String>(0))?;
                Ok(details.collect::<Result<Vec<_>, _>>()?)
            })
            .expect("details")
    };
    let all_masked = |count: usize| {
        let details = stored_details();
        assert_eq!(details.len(), count, "{details:?}");
        for detail in details {
            assert!(
                detail.contains("commit your changes first") && !detail.contains("hunter2"),
                "{detail}"
            );
        }
    };
    all_masked(1);
    let left_specs = || {
        fs::read_dir(fx.root.join("data/pm-specs"))
            .expect("specs")
            .count()
    };
    assert_eq!(left_specs(), 0);

    let project_row = json!([{
        "id": desk.project_id,
        "path": desk.dir.display().to_string(),
        "cards": [],
        "runs": [],
    }]);
    fx.write_board(json!([]));
    fx.run_plan(&desk, one_run(json!({}))).await;
    let is_second = |view: &Value, status: &str, reason: Option<&str>| {
        let tasks = view["tasks"].as_array().expect("tasks");
        tasks.len() == 3 && tasks[2]["status"] == status && tasks[2]["reason"].as_str() == reason
    };
    let held = fx
        .until(&desk, "the second start is unknown", |view| {
            is_second(view, "needs_review", Some("start_unknown"))
        })
        .await;
    all_masked(2);
    assert_eq!(left_specs(), 1);
    let reasons = |plan: Value| plan["data"]["rejected"][0]["reasons"].to_string();
    let same_file = reasons(fx.plan(&desk, one_run(json!({}))).await);
    assert!(same_file.contains("overlaps_active_lease"), "{same_file}");

    fx.write_board(project_row);
    fx.until(&desk, "the board shows that nothing started", |view| {
        is_second(view, "failed", Some("start_failed"))
    })
    .await;
    assert_eq!(left_specs(), 0);

    fx.write_board(json!([]));
    fx.run_plan(&desk, one_run(json!({}))).await;
    let third = fx
        .until(&desk, "the third start is unknown", |view| {
            view["tasks"][3]["reason"] == "start_unknown"
        })
        .await;
    let third = third["tasks"][3]["id"].as_str().expect("id").to_string();
    assert_ne!(third, held["tasks"][2]["id"].as_str().expect("id"));
    fx.board(&desk, &third, "run-9", json!({ "card_state": "WORKING" }));
    fx.until(&desk, "the run that exists is shown", |view| {
        view["tasks"][3]["status"] == "running" && view["tasks"][3]["runId"] == "run-9"
    })
    .await;
    let same_file = reasons(fx.plan(&desk, one_run(json!({}))).await);
    assert!(same_file.contains("overlaps_active_lease"), "{same_file}");
}

#[tokio::test]
async fn a_start_left_in_the_queue_keeps_its_spec_until_the_core_refuses_it_for_good() {
    let fx = Fx::start("queued-refusal").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let full = json!({ "refused": "at_capacity", "message": "project is at live run capacity" });
    fs::write(fx.root.join("refusal.json"), format!("{full}\n")).expect("refusal");
    fx.write_board(json!([]));
    fx.run_plan(&desk, one_run(json!({}))).await;
    let unknown = [("app", "needs_review", Some("start_unknown"))];
    let view = fx.until_status(&desk, &unknown).await;
    let id = task(&view, "app")["id"].as_str().expect("id").to_string();
    let specs = || {
        fs::read_dir(fx.root.join("data/pm-specs"))
            .expect("specs")
            .count()
    };
    let show_request = |state: &str, refused: Value| {
        fx.write_board(json!([{
            "id": desk.project_id,
            "path": desk.dir.display().to_string(),
            "cards": [],
            "runs": [],
            "requests": [{
                "request_id": id,
                "origin": format!("card:{id}"),
                "state": state,
                "refused": refused,
            }],
        }]));
    };

    show_request("queued", Value::Null);
    let reads = || fx.af_calls("status").len();
    let before = reads();
    fx.until(&desk, "the queued request was read again", |_| {
        reads() >= before + 4
    })
    .await;
    fx.until_status(&desk, &unknown).await;
    assert_eq!(specs(), 1);

    show_request("cancelled", json!("dirty_base"));
    let view = fx
        .until(&desk, "the last refusal is recorded", |view| {
            let app = task(view, "app");
            app["status"] == "failed" && app["activity"].is_string()
        })
        .await;
    let why = task(&view, "app")["activity"].to_string();
    assert!(
        why.contains("dirty_base") && !why.contains("capacity"),
        "{why}"
    );
    assert_eq!(specs(), 0);
}

#[tokio::test]
async fn a_task_whose_spec_cannot_be_written_says_so_and_never_reaches_the_core() {
    let fx = Fx::start("linked-specs").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let (outside, link) = (fx.root.join("outside"), fx.root.join("data/pm-specs"));
    fs::create_dir(&outside).expect("outside");
    std::os::unix::fs::symlink(&outside, &link).expect("link");
    fx.run_plan(&desk, one_run(json!({}))).await;
    let view = fx
        .until_status(&desk, &[("app", "failed", Some("start_failed"))])
        .await;
    let why = task(&view, "app")["activity"].to_string();
    assert!(why.contains("시작을 거절했어요(spec_unavailable)"), "{why}");
    assert_eq!(fx.af_calls("start"), Vec::<String>::new());
    assert!(fs::symlink_metadata(&link).expect("link").is_symlink());
    assert_eq!(fs::read_dir(&outside).expect("outside").count(), 0);
}

#[tokio::test]
async fn an_approved_task_waits_for_the_worker_permission_and_goes_on_when_the_owner_raises_it() {
    let fx = Fx::start("permission").await;
    fx.turn_on().await;
    let desk = fx.project_without_permission("alpha").await;
    let providers = ["claude", "codex"];
    fs::write(
        fx.root.join("slow-doctor.json"),
        json!({ "doctor": { "checks": [{ "id": "host.reviewers", "fix": "af install" }] } })
            .to_string(),
    )
    .expect("doctor");
    let plan = fx
        .plan(
            &desk,
            Value::Array(
                providers
                    .iter()
                    .map(|provider| {
                        slice(
                            provider,
                            provider,
                            json!({
                                "completion": "checks",
                                "ownedPaths": [format!("src/{provider}.rs")],
                                "acceptanceCommand": "cargo test",
                            }),
                        )
                    })
                    .collect(),
            ),
        )
        .await;
    let batches = format!("/api/projects/{}/swarm/batches", desk.project_id);
    let proposed = fx.ok(Method::GET, &batches, None).await;
    let all = format!("{batches}?state=all");
    let all = fx.ok(Method::GET, &all, None).await;
    for (warnings, codes) in [
        (&plan["data"]["warnings"], &["worker_permission"][..]),
        (
            &proposed["batches"][0]["warnings"],
            &["worker_permission", "reviewers_missing"],
        ),
        (
            &all["batches"][0]["warnings"],
            &["worker_permission", "reviewers_missing"],
        ),
    ] {
        let shown: Vec<&str> = warnings
            .as_array()
            .expect("warnings")
            .iter()
            .filter_map(|warning| warning["code"].as_str())
            .collect();
        assert_eq!(shown, codes, "{plan} {proposed} {all}");
        assert_eq!(warnings[0]["unblock"], "project_permission");
    }

    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    let blocked = Some("worker_permission");
    let view = fx
        .until_status(
            &desk,
            &providers.map(|provider| (provider, "needs_review", blocked)),
        )
        .await;
    for provider in providers {
        let shown = task(&view, provider);
        assert_eq!(shown["unblock"], "project_permission", "{shown}");
        assert_eq!(shown["activity"], plan["data"]["warnings"][0]["message"]);
    }
    assert!(fx.af_calls("start").is_empty());

    let cap = async |level: &str| {
        fx.ok(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "autonomy": { "unattendedCap": level } })),
        )
        .await
    };
    cap("supervised").await;
    fx.allow_project(&desk, "auto").await;
    fx.until(&desk, "the unattended limit is named", |view| {
        let shown = task(view, "claude");
        shown["reason"].as_str() == blocked && shown["unblock"] == "permission_limits"
    })
    .await;
    assert!(fx.af_calls("start").is_empty());

    cap("auto").await;
    let view = fx
        .until(&desk, "the same task starts", |view| {
            let shown = task(view, "claude");
            shown["status"] == "running" && shown["runId"].is_string()
        })
        .await;
    let started = task(&view, "claude");
    assert_eq!(started["attempt"], 1);
    assert_eq!(started["unblock"], Value::Null);
    fx.board(
        &desk,
        started["id"].as_str().expect("id"),
        started["runId"].as_str().expect("run"),
        json!({ "card_state": "DONE", "desired": "done", "completed_at": "2026-12-23T06:00:00.000Z" }),
    );
    fx.until_status(&desk, &[("claude", "done", None)]).await;
}

#[tokio::test]
async fn a_run_of_a_removed_project_is_refused_before_the_core_resumes_it() {
    let fx = Fx::start("removed").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    fx.rule("# copy", json!([{ "hold": "copy" }]));
    fx.run_plan(&desk, a_run_and_a_draft()).await;
    fx.held("copy").await;
    let started = fx.until_status(&desk, &[("app", "running", None)]).await;
    let app = task(&started, "app");
    let id = app["id"].as_str().unwrap();
    fx.board(&desk, id, "run-1", json!({ "card_state": "WORKING" }));
    fx.until(&desk, "the run on the board", |view| {
        task(view, "app")["runId"] == "run-1"
    })
    .await;

    fx.ok(
        Method::DELETE,
        &format!("/api/projects/{}", desk.project_id),
        Some(json!({ "workTasks": "stop" })),
    )
    .await;
    assert_eq!(fx.af_calls("pause").len(), 1);
    fx.refused(
        Method::POST,
        &desk.action(&app, "resume"),
        None,
        (StatusCode::CONFLICT, "project_archived"),
    )
    .await;
    assert!(fx.af_calls("resume").is_empty());
}

enum SendVerdict {
    Unknown,
    NotSent(&'static str),
    Sent,
}

fn spending(id: &str, tokens: i64) -> Value {
    json!({
        "type": "assistant", "parent_tool_use_id": null,
        "message": {
            "id": id, "role": "assistant", "content": [{ "type": "text", "text": id }],
            "usage": {
                "input_tokens": tokens / 2, "output_tokens": tokens / 4,
                "cache_creation_input_tokens": tokens / 4 - 1_000,
                "cache_read_input_tokens": 10_000,
            },
        },
    })
}

fn two_teammates(finished: bool) -> Value {
    let recorded: Value =
        serde_json::from_str(include_str!("../fixtures/recorded_teams.json")).expect("recording");
    let rows = recorded["claude_agents"]["stream"]
        .as_array()
        .expect("rows");
    let last = rows
        .iter()
        .position(|row| {
            let (subtype, mate) = if finished {
                ("task_notification", "red")
            } else {
                ("task_started", "blue")
            };
            row["subtype"] == subtype && row["description"] == mate
        })
        .expect("recorded row");
    json!(rows[..=last])
}

const CONTINUED: &str = "automatic notice from the server";

impl Fx {
    fn budget_notices(&self, session_id: &str) -> Vec<String> {
        self.db()
            .with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT json_extract(data, '$.code') FROM items \
                     WHERE kind = 'notice' AND json_extract(data, '$.code') LIKE 'team_budget_%' \
                       AND (?1 = '' OR session_id = ?1) ORDER BY rowid",
                )?;
                let codes = stmt.query_map([session_id], |r| r.get(0))?;
                Ok(codes.collect::<Result<Vec<_>, _>>()?)
            })
            .expect("budget notices")
    }

    fn host_says(&self, session_id: &str, text: &str) {
        self.db()
            .append_session_turn_message(
                session_id,
                "messages",
                &json!({ "text": text }),
                af_desk_db::write_sessions::TurnOrigin::Host,
            )
            .expect("host message");
    }

    async fn set_team_turn_limit(&self, limit: Value) -> (StatusCode, Value) {
        let body = json!({ "sessions": { "teamTurnLimit": limit } });
        self.call(Method::PATCH, "/api/settings", Some(body)).await
    }
}

async fn tasks_of_one_plan_share_a_limit_until_a_person_allows_more() {
    let mut fx = Fx::start("plan-budget").await;
    fx.gather_for(Duration::from_millis(300));
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let other = fx.project("beta").await;
    fx.rule(
        "# left",
        json!([{ "emit": [spending("left", 450_000)] }, { "hold": "left" }]),
    );
    fx.rule(
        "# right",
        json!([{ "emit": [spending("right", 400_000)] }, { "hold": "right" }]),
    );
    fx.run_plan(
        &desk,
        json!([
            approval_task("left", json!({})),
            approval_task("right", json!({})),
            approval_task("later", json!({ "dependsOn": ["left"] })),
        ]),
    )
    .await;
    fx.held("left").await;
    fx.held("right").await;
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    while fx.budget_notices("").is_empty() {
        assert!(tokio::time::Instant::now() < deadline, "no warning at 80%");
        tokio::time::sleep(POLL).await;
    }
    let both_run = fx
        .until_status(
            &desk,
            &[("left", "running", None), ("right", "running", None)],
        )
        .await;
    assert_eq!(fx.budget_notices(""), ["team_budget_warning"], "{both_run}");

    fx.rule(
        CONTINUED,
        json!([{ "emit": [spending("more", 200_000)] }, { "hold": "more" }]),
    );
    let used = json!({ "input_tokens": 10, "output_tokens": 5 });
    fx.rule_with(json!({
        "when": CONTINUED, "steps": [{ "hold": "idle" }], "usage": used,
    }));
    fx.restart().await;
    fx.gather_for(Duration::from_millis(300));
    let spent = [
        ("left", "paused", Some("budget")),
        ("right", "paused", Some("budget")),
        ("later", "paused", Some("budget")),
    ];
    let stopped = fx.until_status(&desk, &spent).await;
    assert_eq!(
        fx.budget_notices(""),
        ["team_budget_warning", "team_budget_spent"]
    );
    let left = task(&stopped, "left");
    let left_session = left["sessionId"].as_str().expect("session").to_string();
    let before = fx.turns().len();
    fx.host_says(&left_session, "서버가 넣어 둔 말");
    fx.restart().await;
    fx.gather_for(Duration::from_millis(300));
    fx.until_status(&desk, &spent).await;
    assert_eq!(fx.settled_wakes(&desk).await, Vec::new());
    assert_eq!(fx.turns().len(), before);

    let resume = desk.action(&left, "resume");
    let (status, denied) = fx.call_as("wrong", Method::POST, &resume, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{denied}");
    let reader = fx.phone("mobile:readonly", &desk.project_id).await;
    let (status, denied) = fx.call_as(&reader, Method::POST, &resume, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{denied}");
    let stranger = fx.phone("mobile:standard", &other.project_id).await;
    fx.hides(&stranger, Method::POST, &resume, &desk.pm, None)
        .await;
    fx.until_status(&desk, &spent).await;

    fx.rule_with(json!({
        "when": "서버가 넣어 둔 말", "steps": [{ "emit": two_teammates(true) }], "usage": used,
    }));
    for _ in 0..3 {
        fx.rule_with(json!({ "when": "멈췄던 작업을 이어서", "usage": used }));
    }
    fx.release("idle");
    fx.ok(Method::POST, &resume, None).await;
    fx.until_status(
        &desk,
        &[
            ("left", "needs_review", Some("no_result")),
            ("right", "needs_review", Some("no_result")),
            ("later", "waiting", Some("dependency")),
        ],
    )
    .await;
    let said = fx.turn_matching_prompt("서버가 넣어 둔 말").await;
    assert_eq!(said["finished"], true, "{said}");
    assert_eq!(fx.budget_notices("").len(), 2);

    let change_usage = |sql: &str, session: &str| {
        fx.db()
            .with_conn(|conn| Ok(conn.execute(sql, [session])?))
            .expect("usage")
    };
    let confirm = "UPDATE usage_ledger SET provisional = 0 WHERE session_id = ?1";
    assert!(change_usage(confirm, &left_session) > 0);
    let view = fx.tasks(&desk).await;
    let team = &task(&view, "left")["team"];
    assert_eq!(team["usageComplete"], true, "{view:#}");
    let right = task(&view, "right");
    let right_session = right["sessionId"].as_str().expect("session");
    let lose = "DELETE FROM usage_ledger WHERE session_id = ?1";
    assert!(change_usage(lose, right_session) > 0);
    let view = fx.tasks(&desk).await;
    let team = &task(&view, "left")["team"];
    assert_eq!(team["usageComplete"], false, "{view:#}");

    let db = fx.db();
    fx.server.take().unwrap().shutdown().await;
    let sid = left_session.as_str();
    let say = |text: &str| {
        db.append_session_turn_message(
            sid,
            "messages",
            &json!({"text": text}),
            af_desk_db::write_sessions::TurnOrigin::Owner,
        )
        .unwrap()
    };
    let active = say("continue");
    assert_eq!(active["status"], "running");
    let pending = say("delivery");
    let id = pending["turnId"].as_str().unwrap();
    assert_eq!(say("later")["status"], "queued");
    let message = db.delivery_candidate(sid, &format!("turn-{id}")).unwrap();
    db.reserve_delivery(
        sid,
        active["turnId"].as_str().unwrap(),
        &message,
        true,
        &Default::default(),
    )
    .unwrap()
    .unwrap();
    db.with_conn(af_desk_db::write_sessions::repair_orphaned_running_turns_on_conn)
        .unwrap();
    assert!(db.has_unsure_delivery(sid).unwrap());
    assert!(!db.waits_since_team_was_renewed(sid).unwrap());
    db.change_queued_owner_turn_checked(sid, id, None, true)
        .unwrap();
    assert!(db.waits_since_team_was_renewed(sid).unwrap());
}

async fn a_provider_team_stops_at_its_limit_and_only_a_person_starts_it_again() {
    let mut fx = Fx::start("team-budget").await;
    fx.gather_for(Duration::from_millis(300));
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    fx.rule_with(json!({ "when": "# bad", "steps": [{ "hold": "bad" }], "fail": true }));
    fx.rule("# quiet", json!([{ "hold": "quiet" }]));
    let tasks = ["bad", "quiet"].map(|name| approval_task(name, json!({})));
    fx.run_plan(&desk, json!(tasks)).await;
    fx.held("quiet").await;
    fx.held("bad").await;
    fx.rule(
        "팀으로 해 줘",
        json!([
            { "emit": two_teammates(true) },
            { "emit": [spending("most", 850_000)] },
            { "hold": "most" },
            { "emit": [spending("rest", 200_000)] },
            { "hold": "never" },
        ]),
    );
    fx.say(&desk.pm, "팀으로 해 줘").await;
    fx.held("most").await;
    fx.until(&desk, "the team is counted", |view| {
        view["pm"]["team"]["usedTokens"] == 850_000
    })
    .await;
    fx.release("most");
    let stopped = fx
        .until(&desk, "the team stops at its limit", |view| {
            view["pm"]["team"]["state"] == "stopped"
        })
        .await;
    let team = &stopped["pm"]["team"];
    assert_eq!(team["stopReason"], "budget", "{stopped}");
    assert_eq!(team["usedTokens"], 1_050_000, "{stopped}");
    let mut children = counts(0, 1);
    children["cancelled"] = json!(1);
    assert_eq!(stopped["pm"]["children"], children, "{stopped}");
    let told = ["team_budget_warning", "team_budget_spent"];
    assert_eq!(fx.budget_notices(&desk.pm), told);

    fx.host_says(&desk.pm, "서버가 넣어 둔 말");
    fx.release("bad");
    fx.release("quiet");
    fx.until_status(
        &desk,
        &[
            ("bad", "failed", Some("turn_failed")),
            ("quiet", "needs_review", Some("no_result")),
        ],
    )
    .await;
    assert_eq!(fx.settled_wakes(&desk).await, Vec::new());
    let before = fx.turns().len();
    fx.restart().await;
    fx.gather_for(Duration::from_millis(300));
    assert_eq!(fx.settled_wakes(&desk).await, Vec::new());
    assert_eq!(fx.turns().len(), before, "only a person starts it again");

    fx.rule(
        "이제 이어서 해 줘",
        json!([
            { "emit": two_teammates(false) },
            { "emit": [spending("again", 100_000)] },
            { "hold": "again" },
        ]),
    );
    fx.say(&desk.pm, "이제 이어서 해 줘").await;
    fx.held("again").await;
    fx.until(&desk, "a new count starts from zero", |view| {
        view["pm"]["team"]["usedTokens"] == 100_000
    })
    .await;
    fx.release("again");
    fx.turn_matching_prompt("서버가 넣어 둔 말").await;
    assert_eq!(fx.budget_notices(&desk.pm), told);
}

async fn a_person_goes_on_past_the_limit_of_a_team_while_others_wait() {
    let fx = Fx::start("team-budget-line").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let queue = format!("/api/sessions/{}/queue", desk.pm);
    let waiting = async |text: &str| {
        let line = fx.ok(Method::GET, &queue, None).await;
        line["messages"]
            .as_array()
            .expect("line")
            .iter()
            .find(|message| message["input"]["text"] == text)
            .and_then(|message| message["id"].as_str().map(str::to_string))
            .unwrap_or_else(|| panic!("{text} does not wait: {line}"))
    };
    fx.rule(
        "팀으로 해 줘",
        json!([
            { "hold": "early" },
            { "emit": two_teammates(false) },
            { "emit": [spending("all", 1_050_000)] },
            { "hold": "never" },
        ]),
    );
    fx.say(&desk.pm, "팀으로 해 줘").await;
    fx.held("early").await;
    fx.say(&desk.pm, "지울 말").await;
    let deleted = waiting("지울 말").await;
    fx.ok(Method::DELETE, &format!("{queue}/{deleted}"), None)
        .await;
    fx.release("early");
    fx.until(&desk, "the team stops at its limit", |view| {
        view["pm"]["team"]["state"] == "stopped"
    })
    .await;
    let refused = fx
        .db()
        .append_session_turn_message(
            &desk.pm,
            "messages",
            &json!({ "text": "바쁘면 그만", "whenBusy": "reject" }),
            af_desk_db::write_sessions::TurnOrigin::Host,
        )
        .expect_err("a spent team does not start");
    assert!(
        matches!(
            refused,
            af_desk_db::DbError::Conflict {
                code: "team_budget_spent",
                ..
            }
        ),
        "{refused}"
    );
    fx.host_says(&desk.pm, "서버가 넣어 둔 말");
    let before = fx.turns().len();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(fx.turns().len(), before);

    let resume = format!("/api/sessions/{}/resume-recovery", desk.pm);
    let resumed = fx.ok(Method::POST, &resume, None).await;
    assert_eq!(resumed["alreadyQueued"], true, "{resumed}");
    fx.turn_matching_prompt("서버가 넣어 둔 말").await;

    fx.rule(
        "한 번 더 팀으로",
        json!([
            { "stubborn": true },
            { "emit": two_teammates(false) },
            { "hold": "again" },
            { "emit": [spending("more", 1_050_000)] },
            { "hold": "never" },
        ]),
    );
    fx.say(&desk.pm, "한 번 더 팀으로").await;
    fx.held("again").await;
    fx.say(&desk.pm, "지금 보낼 말").await;
    let urgent = waiting("지금 보낼 말").await;
    fx.rule("지금 보낼 말", json!([{ "hold": "urgent" }]));
    fx.release("again");
    fx.until(&desk, "the team is being stopped", |view| {
        view["pm"]["team"]["state"] == "stopping"
    })
    .await;
    fx.ok(
        Method::POST,
        &format!("{queue}/{urgent}/send-now"),
        Some(json!({})),
    )
    .await;
    fx.held("urgent").await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    fx.release("urgent");
    fx.turn_matching_prompt("지금 보낼 말").await;
    let last = fx
        .until(&desk, "the message ends by itself", |view| {
            view["pm"]["team"]["state"] != "stopping"
        })
        .await;
    let ended: (String, Option<String>) = fx
        .db()
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT t.status, t.stop_reason FROM turns t JOIN items i \
                   ON i.session_id = t.session_id AND i.turn_id = t.id AND i.kind = 'user_message' \
                 WHERE t.session_id = ?1 AND json_extract(i.data, '$.input.text') = '지금 보낼 말'",
                [&desk.pm],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .expect("turn");
    assert_ne!(ended.0, "interrupted", "{ended:?} {last}");
    assert_eq!(ended.1, None, "{last}");
}

type TurnUsage = (String, i64, Option<String>);

impl Fx {
    fn usage_rows(&self, session_id: &str) -> Vec<TurnUsage> {
        self.db()
            .with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT turn_id, input_tokens + output_tokens + cache_write_tokens \
                       + cache_read_tokens / 10, team_key \
                     FROM usage_ledger WHERE session_id = ?1 ORDER BY rowid",
                )?;
                let rows =
                    stmt.query_map([session_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })
            .expect("usage rows")
    }

    async fn usage_when(
        &self,
        session_id: &str,
        ready: impl Fn(&[TurnUsage]) -> bool,
    ) -> Vec<TurnUsage> {
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        loop {
            let rows = self.usage_rows(session_id);
            if ready(&rows) {
                return rows;
            }
            assert!(tokio::time::Instant::now() < deadline, "{rows:?}");
            tokio::time::sleep(POLL).await;
        }
    }
}

async fn a_person_resumes_a_team_that_is_still_stopping() {
    let fx = Fx::start("team-resume").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    fx.rule(
        "팀으로 해 줘",
        json!([
            { "stubborn": true },
            { "emit": [spending("solo", 200_000)] },
            { "hold": "solo" },
            { "emit": two_teammates(false) },
            { "emit": [spending("team", 650_000)] },
            { "hold": "never" },
        ]),
    );
    fx.rule(
        "팀으로 해 줘",
        json!([{ "emit": [spending("lead", 300_000)] }, { "hold": "lead" }]),
    );
    fx.say(&desk.pm, "팀으로 해 줘").await;
    fx.held("solo").await;
    fx.usage_when(&desk.pm, |rows| matches!(rows, [(_, 200_000, None)]))
        .await;
    fx.db()
        .with_conn(|conn| {
            Ok(conn.execute(
                "UPDATE usage_ledger SET turn_id = turn_id || ':retry:transient_0' \
                 WHERE session_id = ?1",
                [&desk.pm],
            )?)
        })
        .expect("the usage of an earlier attempt");
    fx.release("solo");
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    let is_stopping = || {
        fx.db()
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 \
                     AND status = 'running' AND stop_reason = 'policy_stop')",
                    [&desk.pm],
                    |r| r.get::<_, bool>(0),
                )?)
            })
            .expect("turn")
    };
    while !is_stopping() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "{:?}",
            fx.usage_rows(&desk.pm)
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let resume = format!("/api/sessions/{}/resume-recovery", desk.pm);
    let resumed = fx.ok(Method::POST, &resume, None).await;
    assert_eq!(resumed["alreadyQueued"], false, "{resumed}");
    let again = fx.ok(Method::POST, &resume, None).await;
    assert_eq!(again["alreadyQueued"], true, "{again}");
    assert_eq!(again["turnId"], resumed["turnId"], "{again}");

    fx.held("lead").await;
    let rows = fx
        .usage_when(&desk.pm, |rows| {
            rows.iter().any(|row| resumed["turnId"] == row.0.as_str())
        })
        .await;
    let (next, first): (Vec<_>, Vec<_>) = rows
        .into_iter()
        .partition(|row| resumed["turnId"] == row.0.as_str());
    assert_eq!(first.len(), 2, "{first:?}");
    assert!(
        first[0].2.is_some() && first[0].2 == first[1].2,
        "{first:?}"
    );
    assert_eq!(first.iter().map(|row| row.1).sum::<i64>(), 1_050_000);
    assert!(next[0].2.is_some() && next[0].2 != first[0].2, "{next:?}");
    let claims = fx
        .db()
        .list_pm_coordination_claims_for_session(&desk.pm)
        .unwrap();
    assert_eq!(claims.len(), 2, "{claims:?}");
    assert_eq!(
        claims
            .iter()
            .filter(|claim| resumed["turnId"] == claim.user_turn_id)
            .count(),
        1
    );
    assert!(claims.iter().all(|claim| claim.status.is_terminal()
        && claim.active_children == 0
        && claim.dispatched_count == 0));
    fx.release("lead");
}

#[tokio::test]
async fn a_sibling_spends_the_budget_while_a_limit_resume_waits() {
    race_limit_resume(false).await;
    race_limit_resume(true).await;
}

async fn race_limit_resume(renew_before_due: bool) {
    let fx = Fx::start("budget-reservation").await;
    fx.turn_on().await;
    let desk = fx.project("shared").await;
    fx.server
        .as_ref()
        .unwrap()
        .set_test_session_auto_retry_delays(Some(vec![Duration::from_secs(3)]));
    fx.ok(
        Method::PATCH,
        "/api/settings",
        Some(json!({"sessions":{"limitResumeMode":"auto_resume"}})),
    )
    .await;
    let resets_at = (chrono::Utc::now()
        + chrono::TimeDelta::seconds(if renew_before_due { 90 } else { 10 }))
    .to_rfc3339();
    fx.rule_with(json!({
        "when":"# limited", "fail":true,
        "steps":[{"emit":[{"type":"result","is_error":true,"result":format!("You've hit your limit · resets {resets_at}")}]}]
    }));
    fx.rule(
        "# spender",
        json!([{"hold":"allow"}, {"emit":[spending("limit",1_000_000)]}, {"hold":"stopped"}]),
    );
    fx.rule("# quiet", json!([{"hold":"quiet"}]));
    fx.run_plan(
        &desk,
        json!(["limited", "spender", "quiet"].map(|n| approval_task(n, json!({})))),
    )
    .await;
    fx.held("allow").await;
    fx.held("quiet").await;
    let view = fx.tasks(&desk).await;
    let limited = task(&view, "limited");
    let sid = limited["sessionId"].as_str().unwrap();
    let quiet = task(&view, "quiet");
    let other = quiet["sessionId"].as_str().unwrap();
    let db = fx.db();
    let (turn_id, thread_id): (String, String) = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT id, thread_id FROM turns WHERE session_id=?1 AND status='running'",
                [other],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    let wait_for = async |wanted: &str| {
        let until = tokio::time::Instant::now() + TIMEOUT;
        loop {
            let reason: Option<String> = db.with_conn(|conn|Ok(conn.query_row(
                "SELECT (SELECT COALESCE(reason, 'scheduled') FROM session_limit_resumes WHERE session_id = ?1)",
                [sid],|r|r.get(0))?)).unwrap();
            if reason.as_deref() == Some(wanted) {
                break;
            }
            assert!(
                tokio::time::Instant::now() < until,
                "{reason:?} expected {wanted}"
            );
            tokio::time::sleep(POLL).await;
        }
    };
    wait_for("scheduled").await;
    let reservation = db.next_limit_resume_except(&[]).unwrap().unwrap();
    assert_eq!(reservation.session_id, sid);
    assert!(!db.close_limit_resume_for_spent_team(&reservation).unwrap());
    wait_for("scheduled").await;
    fx.release("allow");
    fx.until_status(
        &desk,
        &[
            ("limited", "paused", Some("budget")),
            ("spender", "paused", Some("budget")),
            ("quiet", "paused", Some("budget")),
        ],
    )
    .await;
    if renew_before_due {
        use af_desk_db::limit_resume::{LimitResumeCheck, LimitResumeReason};
        let check = || {
            db.check_limit_resume(
                sid,
                &reservation.failed_turn_id,
                chrono::Utc::now(),
                af_desk_server::session_runner::next_turn_account,
            )
            .unwrap()
        };
        assert!(matches!(
            check(),
            LimitResumeCheck::Refused(LimitResumeReason::PolicyDenied)
        ));
        assert!(db.is_team_spent(sid).unwrap());
        fx.ok(Method::POST, &desk.action(&quiet, "resume"), None)
            .await;
        assert!(!db.close_limit_resume_for_spent_team(&reservation).unwrap());
        assert_eq!(
            db.next_limit_resume_except(&[]).unwrap().unwrap().revision,
            reservation.revision
        );
        assert!(!db.is_team_spent(sid).unwrap());
        assert!(matches!(check(), LimitResumeCheck::Ready(_)));
        return;
    }
    wait_for("policy_denied").await;
    let old_key = fx.usage_rows(task(&view, "spender")["sessionId"].as_str().unwrap())[0]
        .2
        .clone()
        .unwrap();
    assert!(fx.usage_rows(other).is_empty());
    assert!(db.pause_spent_team(sid).unwrap());
    fx.ok(Method::POST, &desk.action(&quiet, "resume"), None)
        .await;
    assert!(
        !db.pause_spent_team(sid).unwrap(),
        "a renewed team must stay open"
    );
    assert!(!db.close_limit_resume_for_spent_team(&reservation).unwrap());
    for suffix in [":retry:transient_0", ""] {
        let id = format!("{turn_id}{suffix}");
        db.record_turn_usage(af_desk_db::RecordTurnUsageInput {
            session_id: other.to_string(),
            turn_id: id.clone(),
            thread_id: thread_id.clone(),
            provider: "claude".to_string(),
            input_tokens: 50_000,
            ..Default::default()
        })
        .unwrap();
        let rows = fx.usage_rows(other);
        let row = rows.iter().find(|r| r.0 == id).unwrap();
        assert_eq!(row.2.as_ref(), Some(&old_key), "{rows:?}");
    }
    assert!(!db.is_team_spent(other).unwrap());
}

#[tokio::test]
async fn a_restarted_team_keeps_its_owner_period_until_spent() {
    use af_desk_db::write_sessions::{TurnOrigin, repair_orphaned_running_turns_on_conn};
    let mut fx = Fx::start("owner-period").await;
    fx.turn_on().await;
    let desk = fx.project("owner-period").await;
    let sid = &desk.pm;
    fx.rule(
        "owner-budget",
        json!([{"emit":two_teammates(false)},{"hold":"owner-cut"}]),
    );
    fx.say(sid, "owner-budget").await;
    fx.held("owner-cut").await;
    fx.until(&desk, "owner team", |v| {
        v["pm"]["team"]["state"] == "running"
    })
    .await;
    let db = fx.db();
    let (first, thread): (String, String) = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT id,thread_id FROM turns WHERE session_id=?1 AND status='running'",
                [sid],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?)
        })
        .unwrap();
    fx.server.take().unwrap().shutdown().await;
    let restart = || db.with_conn(repair_orphaned_running_turns_on_conn).unwrap();
    restart();
    let key = |id: &str| {
        db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT team_key FROM turns WHERE session_id=?1 AND id=?2",
                (sid, id),
                |row| row.get::<_, Option<String>>(0),
            )?)
        })
        .unwrap()
    };
    let charge = |turn: &str, tokens| {
        db.record_turn_usage(af_desk_db::RecordTurnUsageInput {
            session_id: sid.clone(),
            thread_id: thread.clone(),
            turn_id: turn.to_string(),
            provider: "claude".to_string(),
            input_tokens: tokens,
            ..Default::default()
        })
        .unwrap()
    };
    let say = || {
        db.append_session_turn_message(
            sid,
            "messages",
            &json!({"text":"owner continues"}),
            TurnOrigin::Owner,
        )
        .unwrap()["turnId"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let recovery = db
        .resume_session_recovery_for_turn(sid, Some(&first))
        .unwrap();
    let resumed = recovery["turnId"].as_str().unwrap();
    db.start_queued_session_turn(sid, &thread, resumed).unwrap();
    let old = key(&first).expect("cut turn pinned before renewal");
    let renewed = key(resumed).expect("manual recovery has its own period");
    assert_ne!(old, renewed);
    charge(&first, 1_000_000);
    assert!(!db.is_team_spent(sid).unwrap());
    charge(resumed, 900_000);
    restart();
    db.with_conn(|conn| af_desk_db::team_budget::end_session_team_period_on_conn(conn, sid))
        .unwrap();
    let continued = say();
    assert_eq!(key(&continued).as_ref(), Some(&renewed));
    charge(&continued, 100_000);
    assert!(db.is_team_spent(sid).unwrap());
    restart();
    let fresh = say();
    let fresh_key = key(&fresh).unwrap();
    assert_ne!(fresh_key, renewed);
    assert_ne!(fresh_key, old);
    assert!(!db.is_team_spent(sid).unwrap());
    db.append_session_turn_message(sid, "interrupt", &json!({}), TurnOrigin::Owner)
        .unwrap();
    let plain = say();
    assert_eq!(key(&plain), None);
    restart();
    assert_eq!(key(&say()), None);
}

#[tokio::test]
async fn restart_slots_protect_the_claim_and_the_queued_recovery_prompt() {
    let mut fx = Fx::start("recovery-slots").await;
    fx.turn_on().await;
    let mut chats = Vec::new();
    for n in 0..6 {
        let name = format!("slot-cut-{n}");
        let desk = fx.project(&name).await;
        fx.rule(&name, json!([{"emit":two_teammates(false)},{"hold":name}]));
        fx.say(&desk.pm, &name).await;
        fx.held(&name).await;
        fx.until(&desk, "before restart", |v| {
            v["pm"]["team"]["state"] == "running"
        })
        .await;
        chats.push(desk.pm);
    }
    for n in 0..4 {
        fx.rule(CONTINUED, json!([{"hold":format!("automatic-{n}")}]));
    }
    fx.restart().await;
    fx.held("automatic-3").await;
    let db = fx.db();
    let waiting: Vec<_> = chats
        .iter()
        .filter(|s| db.waits_for_team_slot(s).unwrap())
        .collect();
    assert_eq!(waiting.len(), 2);
    let sid = waiting[0];
    let pending = || {
        db.with_conn(|conn|Ok(conn.query_row(
        "SELECT cut_turn_id,state,starts,turn_id FROM session_restart_continues WHERE session_id=?1",[sid],
        |r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?,r.get::<_,Option<String>>(3)?)))?)).unwrap()
    };
    let before = pending();
    assert_eq!(before.1, "pending");
    assert!(matches!(
        db.continue_session_after_restart(sid, &before.0, None),
        Err(af_desk_db::DbError::Conflict {
            code: "team_slot_full",
            ..
        })
    ));
    assert_eq!(pending(), before);
    let owner = waiting[1];
    fx.rule("owner-slot", json!([{"hold":"owner-started"}]));
    fx.say(owner, "owner-slot").await;
    assert!(db.waits_for_team_slot(owner).unwrap());
    let notice = "The server stopped before the previous turn finished.";
    fx.rule(notice, json!([{"hold":"manual-started"}]));
    let queued = fx
        .ok(
            Method::POST,
            &format!("/api/sessions/{sid}/resume-recovery"),
            None,
        )
        .await;
    assert_eq!(queued["alreadyQueued"], false, "{queued}");
    let (_, id, prompt, _) = db
        .next_queued_session_turn_with_attachments(sid)
        .unwrap()
        .unwrap();
    assert_eq!(id, queued["turnId"]);
    assert!(prompt.contains(notice), "{prompt}");
    assert!(db.waits_for_team_slot(sid).unwrap());
    fx.release("automatic-0");
    fx.release("automatic-1");
    fx.held("manual-started").await;
    fx.held("owner-started").await;
    for name in [
        "automatic-2",
        "automatic-3",
        "manual-started",
        "owner-started",
    ] {
        fx.release(name);
    }
}

#[tokio::test]
async fn plain_queued_slot_after_restart_before_the_first_usage() {
    let mut fx = Fx::start("plain-queued-slot").await;
    fx.turn_on().await;
    let mut sessions = Vec::new();
    for n in 0..5 {
        let desk = fx.project(&format!("project-{n}")).await;
        let first = format!("first-{n}");
        let next = format!("next-{n}");
        fx.rule(
            &first,
            json!([{"emit":two_teammates(false)},{"hold":first}]),
        );
        fx.rule(
            &next,
            json!([{"emit":[spending(&next,50_000)]},{"hold":next}]),
        );
        fx.say(&desk.pm, &first).await;
        fx.held(&first).await;
        fx.until(&desk, "members before usage", |v| {
            v["pm"]["team"]["state"] == "running"
        })
        .await;
        fx.say(&desk.pm, &next).await;
        assert!(fx.usage_rows(&desk.pm).is_empty());
        sessions.push(desk.pm);
    }
    fx.restart().await;
    let db = fx.db();
    let until = tokio::time::Instant::now() + TIMEOUT;
    let (sid, thread, turn) = loop {
        let running = sessions
            .iter()
            .filter(|sid| !fx.usage_rows(sid).is_empty())
            .count();
        let waiting: Vec<_> = sessions
            .iter()
            .filter(|sid| db.waits_for_team_slot(sid).unwrap())
            .collect();
        assert!(running <= 4, "started {running} teams");
        if running == 4 && waiting.len() == 1 {
            let sid = waiting[0];
            let queued: (String, String) = db
                .with_conn(|conn| {
                    Ok(conn.query_row(
                        "SELECT thread_id,id FROM turns WHERE session_id=?1 AND status='queued'",
                        [sid],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )?)
                })
                .unwrap();
            break (sid, queued.0, queued.1);
        }
        assert!(
            tokio::time::Instant::now() < until,
            "running={running}, waiting={waiting:?}"
        );
        tokio::time::sleep(POLL).await;
    };
    let outcome = db
        .start_queued_session_turn_checked_with_leftover(
            (sid, &thread, &turn),
            false,
            &HashSet::new(),
            false,
            false,
            None,
        )
        .unwrap();
    assert_eq!(outcome.0, af_desk_db::PreStartTurnOutcome::WaitsForTeamSlot);
    assert!(fx.usage_rows(sid).is_empty());
    let other = sessions.iter().position(|s| s != sid).unwrap();
    fx.release(&format!("next-{other}"));
    let rows = fx.usage_when(sid, |rows| !rows.is_empty()).await;
    assert_eq!(rows[0].0, turn);
    assert!(rows[0].2.is_some(), "{rows:?}");
    for n in 0..5 {
        fx.release(&format!("next-{n}"));
    }
}

async fn a_limit_resume_of_a_spent_team_does_not_wait_for_a_slot(fx: &Fx) {
    let desk = fx.project("limited").await;
    fx.server
        .as_ref()
        .expect("server")
        .set_test_session_auto_retry_delays(Some(vec![Duration::from_secs(3)]));
    let mode = json!({ "sessions": { "limitResumeMode": "auto_resume" } });
    fx.ok(Method::PATCH, "/api/settings", Some(mode)).await;
    let resets_at = (chrono::Utc::now() + chrono::TimeDelta::seconds(6)).to_rfc3339();
    let limited = json!({
        "type": "result", "is_error": true,
        "result": format!("You've hit your limit · resets {resets_at}"),
    });
    fx.rule_with(json!({
        "when": "한도에 걸린 팀", "fail": true,
        "steps": [
            { "emit": two_teammates(false) },
            { "emit": [spending("limited", 200_000), limited] },
        ],
    }));
    fx.say(&desk.pm, "한도에 걸린 팀").await;
    let reservation = || {
        fx.db()
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT (SELECT COALESCE(reason, 'scheduled') FROM session_limit_resumes \
                             WHERE session_id = ?1), \
                            EXISTS(SELECT 1 FROM items WHERE session_id = ?1 \
                                   AND data LIKE '%team_slot_full%')",
                    [&desk.pm],
                    |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, bool>(1)?)),
                )?)
            })
            .expect("limit resume")
    };
    let wait_for = async |state: &str| {
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        while reservation() != (Some(state.to_string()), false) {
            let found = reservation();
            assert!(
                tokio::time::Instant::now() < deadline && !found.1,
                "{found:?}"
            );
            tokio::time::sleep(POLL).await;
        }
    };
    wait_for("scheduled").await;
    let spent = "UPDATE usage_ledger SET input_tokens = 1000000 \
                 WHERE session_id = ?1 AND team_key IS NOT NULL";
    let changed = fx
        .db()
        .with_conn(|conn| Ok(conn.execute(spent, [&desk.pm])?))
        .expect("usage");
    assert_eq!(changed, 1);
    wait_for("policy_denied").await;
}

async fn a_cut_team_waits_while_four_teams_run() {
    let mut fx = Fx::start("team-slots").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    for wrong in [json!(0), json!(9), json!(2.5), json!("4"), Value::Null] {
        let (status, refused) = fx.set_team_turn_limit(wrong.clone()).await;
        assert_eq!(
            (status, refused["error"]["code"].as_str()),
            (StatusCode::BAD_REQUEST, Some("invalid_settings_patch")),
            "{wrong}: {refused}"
        );
    }
    let phone = fx.phone("mobile:standard", &desk.project_id).await;
    let one = json!({ "sessions": { "teamTurnLimit": 1 } });
    for (token, want) in [
        ("wrong", StatusCode::UNAUTHORIZED),
        (phone.as_str(), StatusCode::FORBIDDEN),
    ] {
        let (status, denied) = fx
            .call_as(token, Method::PATCH, "/api/settings", Some(one.clone()))
            .await;
        assert_eq!(status, want, "{denied}");
    }
    let settings = fx.ok(Method::GET, "/api/settings", None).await;
    assert_eq!(settings["sessions"]["teamTurnLimit"], 4, "{settings}");
    for limit in [1, 8, 4] {
        let (status, reply) = fx.set_team_turn_limit(json!(limit)).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        let settings = fx.ok(Method::GET, "/api/settings", None).await;
        assert_eq!(settings["sessions"]["teamTurnLimit"], limit, "{settings}");
    }

    let names = ["a", "b", "c", "d", "e"];
    for name in names {
        fx.rule(
            &format!("# cut-{name}"),
            json!([{ "emit": two_teammates(false) }, { "hold": format!("cut-{name}") }]),
        );
    }
    let plan = names.map(|name| approval_task(&format!("cut-{name}"), json!({})));
    fx.run_plan(&desk, json!(plan)).await;
    for name in names {
        fx.held(&format!("cut-{name}")).await;
    }
    fx.until(&desk, "every started team runs", |view| {
        names
            .iter()
            .all(|name| task(view, &format!("cut-{name}"))["team"]["state"] == "running")
    })
    .await;
    for name in &names[..4] {
        fx.rule(CONTINUED, json!([{ "hold": format!("go-{name}") }]));
    }
    let view = fx.tasks(&desk).await;
    let last_to_go_on = names
        .iter()
        .filter_map(|name| {
            task(&view, &format!("cut-{name}"))["sessionId"]
                .as_str()
                .map(str::to_string)
        })
        .max()
        .expect("session");
    fx.host_says(&last_to_go_on, "끊긴 팀에 줄 선 말");
    fx.rule("끊긴 팀에 줄 선 말", json!([{ "hold": "go-e" }]));
    fx.restart().await;
    let four_run = |view: &Value| {
        count(view, "running", None) == 4 && count(view, "waiting", Some("slot")) == 1
    };
    let view = fx
        .until(&desk, "four teams go on and one waits", four_run)
        .await;
    for name in &names[..4] {
        fx.held(&format!("go-{name}")).await;
    }
    let waiting = names
        .iter()
        .map(|name| task(&view, &format!("cut-{name}")))
        .find(|task| task["status"] == "waiting")
        .expect("waiting team");
    assert_eq!(waiting["sessionId"], last_to_go_on.as_str(), "{view:#}");
    let agents = format!("/api/sessions/{}/agents", desk.pm);
    let listed = fx.ok(Method::GET, &agents, None).await;
    assert_eq!(listed["counts"]["waiting"], 1, "{listed}");

    fx.rule(
        "팀을 불러 줘",
        json!([{ "emit": two_teammates(false) }, { "hold": "own" }]),
    );
    fx.say(&desk.pm, "팀을 불러 줘").await;
    fx.held("own").await;
    fx.until(&desk, "a team the model made is not stopped", |view| {
        view["pm"]["team"]["state"] == "running"
    })
    .await;
    fx.release("go-a");
    fx.until(&desk, "one team ended", |view| {
        count(view, "running", None) == 3
    })
    .await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let still = fx.tasks(&desk).await;
    assert_eq!(count(&still, "waiting", Some("slot")), 1, "{still:#}");
    assert_eq!(still["pm"]["team"]["state"], "running", "{still:#}");
    fx.release("own");
    fx.held("go-e").await;
    fx.until(&desk, "the waiting team goes on", |view| {
        count(view, "running", None) == 4 && count(view, "waiting", Some("slot")) == 0
    })
    .await;
    a_limit_resume_of_a_spent_team_does_not_wait_for_a_slot(&fx).await;
    for name in &names[1..] {
        fx.release(&format!("go-{name}"));
    }
}

#[tokio::test]
async fn after_a_restart_only_the_task_that_was_running_goes_on() {
    let mut fx = Fx::start("restart").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    fx.rule("# stopped", json!([{ "hold": "stopped" }]));
    fx.rule("# cut", json!([{ "hold": "cut" }]));
    let done = json!({ "completion": "human_approval" });
    fx.run_plan(
        &desk,
        json!([
            slice("stopped", "claude", done.clone()),
            slice("cut", "codex", done)
        ]),
    )
    .await;
    fx.held("stopped").await;
    fx.held("cut").await;
    let stopped = task(&fx.tasks(&desk).await, "stopped");
    fx.ok(Method::POST, &desk.action(&stopped, "pause"), None)
        .await;
    use af_desk_db::{PmCoordinationSettleOutcome, PmCoordinationStatus};
    use af_protocol::pm_delegation::{
        PmCancelScope, PmDelegationReason, PmExecutionMode, PmObservability,
    };

    let epoch = fx.db().get_estop_epoch().unwrap();
    let pending = af_desk_db::ClaimPmCoordinationInput {
        project_id: desk.project_id.clone(),
        user_turn_id: "prior-turn".into(),
        pm_session_id: desk.pm.clone(),
        execution_generation: 1,
        execution_mode: PmExecutionMode::NativeExclusive,
        reason: PmDelegationReason::NativeVerified,
        observability: PmObservability::Observable,
        cancel_scope: PmCancelScope::TurnOnly,
        binding_digest: "b".repeat(64),
        authorized_estop_epoch: epoch,
        max_children: 1,
        host_harness_disabled: false,
    };
    fx.db().claim_pm_coordination(pending.clone()).unwrap();
    fx.db()
        .mark_pm_coordination_dispatched(af_desk_db::DispatchPmCoordinationInput {
            project_id: desk.project_id.clone(),
            user_turn_id: pending.user_turn_id.clone(),
            pm_session_id: desk.pm.clone(),
            execution_generation: 1,
            binding_digest: pending.binding_digest.clone(),
            expected_estop_epoch: epoch,
            request_id: "prior-request".into(),
            requested_children: 1,
            host_harness_disabled: false,
        })
        .unwrap();
    let requested = fx
        .db()
        .request_pm_coordination_cancel(&desk.project_id, &pending.user_turn_id, &desk.pm, 1)
        .unwrap();
    assert_eq!(
        (requested.status, requested.active_children),
        (PmCoordinationStatus::CancelRequested, 1)
    );
    let before = fx.turns().len();
    fx.rule("automatic notice from the server", json!([]));
    fx.restart().await;
    let recovered = fx
        .db()
        .get_pm_coordination_claim(&desk.project_id, &pending.user_turn_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            recovered.status,
            recovered.dispatched_count,
            recovered.active_children
        ),
        (PmCoordinationStatus::Unknown, 1, 1)
    );
    let late = fx
        .db()
        .settle_pm_coordination(af_desk_db::SettlePmCoordinationInput {
            project_id: desk.project_id.clone(),
            user_turn_id: pending.user_turn_id,
            pm_session_id: desk.pm.clone(),
            execution_generation: 1,
            binding_digest: pending.binding_digest,
            outcome: PmCoordinationSettleOutcome::Completed,
            remaining_children: 0,
            detail: None,
        });
    assert!(matches!(
        late,
        Err(af_desk_db::DbError::Conflict {
            code: "coordination_already_settled",
            ..
        })
    ));
    fx.until_status(
        &desk,
        &[
            ("stopped", "paused", Some("user")),
            ("cut", "needs_review", Some("no_result")),
        ],
    )
    .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let turns = fx.turns();
    assert_eq!(turns.len(), before + 1, "{turns:#?}");
    assert_eq!(turns[before]["provider"], "codex");

    tokio::join!(
        tasks_of_one_plan_share_a_limit_until_a_person_allows_more(),
        a_provider_team_stops_at_its_limit_and_only_a_person_starts_it_again(),
        a_person_goes_on_past_the_limit_of_a_team_while_others_wait(),
        a_person_resumes_a_team_that_is_still_stopping(),
        a_cut_team_waits_while_four_teams_run(),
    );
}

#[tokio::test]
async fn a_send_cut_by_a_restart_is_not_sent_again() {
    let mut fx = Fx::start("cut-send").await;
    fx.turn_on().await;
    fx.send_channel().await;
    let desk = fx.project("alpha").await;
    fx.rule(
        "# post",
        json!([work_tool(
            "request_send",
            json!({ "connectorId": "team-channel", "recipients": ["C_PROMO"], "body": "하나" })
        )]),
    );
    fx.rule(
        "# memo",
        json!([work_tool(
            "submit_result",
            json!({ "title": "보세요", "content": "첫 결과" })
        )]),
    );
    fx.run_plan(
        &desk,
        json!([
            slice("post", "claude", json!({ "completion": "human_approval" })),
            slice("memo", "codex", json!({ "completion": "human_approval" }))
        ]),
    )
    .await;
    let waiting = fx
        .until(&desk, "both tasks wait", |view| {
            task(view, "post")["reason"] == "send" && task(view, "memo")["status"] == "needs_review"
        })
        .await;
    *fx.outbox.answer.lock().unwrap() = Some((NEVER_ANSWERS, ""));
    let post = task(&waiting, "post");
    let (status, reply) = fx
        .answer(
            &post,
            json!({ "kind": "approval", "decision": "allow_once" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    tokio::time::timeout(TIMEOUT, async {
        while fx.outbox.bodies.lock().unwrap().is_empty() {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("one send");
    let turns_before = fx.turns().len();
    fx.restart().await;
    fx.until_status(&desk, &[("post", "needs_review", Some("send_check"))])
        .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(fx.outbox.bodies.lock().unwrap().len(), 1);
    assert_eq!(fx.turns().len(), turns_before);
}

#[tokio::test]
async fn a_send_the_provider_does_not_confirm_is_never_repeated_by_itself() {
    let fx = Fx::start("verdicts").await;
    fx.turn_on().await;
    fx.send_channel().await;
    fx.telegram_channel().await;
    let desk = fx.project("alpha").await;
    let db = DeskDb::open(&fx.root.join("data/agentflow.db"), None).expect("server db");

    let slack = ("team-channel", "C_PROMO", "channel");
    let telegram = ("team-telegram", "-1001", "chat_id");
    let cases = [
        (
            slack,
            "하나",
            "307 Temporary Redirect",
            "{}",
            SendVerdict::Unknown,
        ),
        (slack, "둘", "200 OK", "{}", SendVerdict::Unknown),
        (
            telegram,
            "셋",
            "200 OK",
            r#"{"result":{"message_id":7}}"#,
            SendVerdict::Unknown,
        ),
        (
            slack,
            "넷",
            "200 OK",
            r#"{"ok":false,"error":"internal_error"}"#,
            SendVerdict::Unknown,
        ),
        (
            slack,
            "다섯",
            "200 OK",
            r#"{"ok":false}"#,
            SendVerdict::Unknown,
        ),
        (
            slack,
            "여섯",
            "200 OK",
            r#"{"ok":false,"error":"channel_not_found"}"#,
            SendVerdict::NotSent(
                "발송하지 못했어요. 이유: delivery_failed: slack API error: channel_not_found\n다시 보내려면 승인을 새로 요청하세요.",
            ),
        ),
        (
            slack,
            "여섯",
            "200 OK",
            r#"{"ok":true,"ts":"1733600000.000200"}"#,
            SendVerdict::Sent,
        ),
    ];

    let asks = |(connector, recipient, _): (&str, &str, &str), body: &str| {
        json!([work_tool(
            "request_send",
            json!({ "connectorId": connector, "recipients": [recipient], "body": body })
        )])
    };
    fx.rule("# post", asks(cases[0].0, cases[0].1));
    fx.rule(
        "# memo",
        json!([work_tool(
            "submit_result",
            json!({ "title": "보세요", "content": "첫 결과" })
        )]),
    );
    let plan = fx
        .plan(
            &desk,
            json!([
                slice("post", "claude", json!({ "completion": "human_approval" })),
                slice("memo", "codex", json!({ "completion": "human_approval" }))
            ]),
        )
        .await;
    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");

    for (index, (channel, body, line, returned, verdict)) in cases.iter().enumerate() {
        let waiting = fx
            .until_status(&desk, &[("post", "needs_review", Some("send"))])
            .await;
        let post = task(&waiting, "post");
        let detail = fx
            .ok(
                Method::GET,
                &format!("{}/{}", desk.tasks_path(), post["id"].as_str().unwrap()),
                None,
            )
            .await;
        assert_eq!(detail["request"]["content"]["body"], *body, "{detail}");
        assert_eq!(fx.outbox.bodies.lock().unwrap().len(), index, "{body}");

        if let Some(next) = cases.get(index + 1) {
            let woken_by = match verdict {
                SendVerdict::NotSent(told) => *told,
                _ => "사용자가 확인했어요. 발송은 되지 않았어요.",
            };
            fx.rule(woken_by, asks(next.0, next.1));
        }
        *fx.outbox.answer.lock().unwrap() = Some((*line, *returned));
        let (status, reply) = fx
            .answer(
                &post,
                json!({ "kind": "approval", "decision": "allow_once" }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{reply}");

        let (standing, reason, approval) = match verdict {
            SendVerdict::Unknown => ("needs_review", Some("send_check"), "void"),
            SendVerdict::NotSent(_) => ("needs_review", Some("send"), "void"),
            SendVerdict::Sent => ("done", None, "executed"),
        };
        let settled = fx.until_status(&desk, &[("post", standing, reason)]).await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        {
            let arrived = fx.outbox.bodies.lock().unwrap();
            assert_eq!(arrived.len(), index + 1, "{body}: {arrived:?}");
            assert_eq!(
                arrived[index],
                json!({ (channel.2): channel.1, "text": body })
            );
        }
        let request_id = post["request"]["id"].as_str().expect("request id");
        assert_eq!(
            fx.send_approval_status(&db, request_id).await,
            approval,
            "{body} {line} {returned}"
        );
        if matches!(verdict, SendVerdict::Unknown) {
            let (status, reply) = fx
                .answer(
                    &task(&settled, "post"),
                    json!({ "kind": "answer", "answers": { "choice": ["not_sent"] } }),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{reply}");
        }
    }
}

const TEAM_YAML: &str = ".agent-flow/team.yaml";
const AD_FLOW: &str = ".agent-flow/compositions/ad-copy.yaml";

fn write_ad_flow(desk: &Desk, yaml: &str) {
    fs::write(desk.dir.join(AD_FLOW), yaml).expect("flow");
}

fn add_ad_flow(desk: &mut Desk) {
    fs::remove_file(desk.dir.join(TEAM_YAML)).expect("no default workflow");
    let kit = desk.dir.join(".git/agent-flow/kit");
    fs::create_dir_all(&kit).expect("kit dir");
    let capabilities = json!({ "version": "2.5.0", "capabilities": ["afdesk/1", "afdesk/5"] });
    fs::write(
        kit.join("kit.json"),
        json!({ "kit": capabilities }).to_string(),
    )
    .expect("kit");
    fs::create_dir_all(desk.dir.join(".agent-flow/compositions")).expect("flows");
    write_ad_flow(desk, "id: ad-copy\n");
    git(&desk.dir, &["add", "-A"]);
    git(&desk.dir, &["commit", "-q", "-m", "workflow"]);
    desk.head = git(&desk.dir, &["rev-parse", "HEAD"]);
}

fn with_fields(mut base: Value, extra: Value) -> Value {
    for (key, value) in extra.as_object().expect("extra") {
        base[key] = value.clone();
    }
    base
}

fn flow_change(name: &str, provider: &str, extra: Value) -> Value {
    let fields = json!({
        "completion": "checks",
        "ownedPaths": ["src/a.rs"],
        "acceptanceCommand": "cargo test",
        "composition": AD_FLOW,
    });
    slice(name, provider, with_fields(fields, extra))
}

fn approval_task(name: &str, extra: Value) -> Value {
    let fields = json!({ "completion": "human_approval" });
    slice(name, "claude", with_fields(fields, extra))
}

impl Fx {
    async fn run_shown_plan(&self, desk: &Desk, slices: Value) -> Value {
        let plan = self.plan(desk, slices).await;
        let path = format!(
            "/api/projects/{}/swarm/batches/{}/approve",
            desk.project_id,
            plan["data"]["plan_id"].as_str().expect("plan id")
        );
        let body = json!({ "planSha": plan["data"]["plan_sha"], "compositionsShown": true });
        self.ok(Method::POST, &path, Some(body)).await;
        plan
    }
}

#[tokio::test]
async fn only_the_confirmed_option_reaches_the_next_approved_development_task() {
    let fx = Fx::start("selected-result").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let other = fx.project("beta").await;
    let selected = "첫 화면 제목을 \"봄맞이\"로 표시\n둘째 줄에는 날짜만 표시";
    fx.rule(
        "# poster",
        json!([work_tool(
            "submit_result",
            json!({
                "title": "시안을 골라 주세요",
                "options": [
                    { "title": "1안", "content": "UNSELECTED_ORANGE" },
                    { "title": "2안", "content": selected }
                ]
            })
        )]),
    );
    fx.rule(
        "# notes",
        json!([work_tool(
            "submit_result",
            json!({
                "title": "기록", "content": "다른 자료".repeat(800)
            })
        )]),
    );
    let plan = fx
        .plan(
            &desk,
            json!([
                slice("poster", "claude", json!({ "completion": "human_choice" })),
                approval_task("notes", json!({}))
            ]),
        )
        .await;
    assert_eq!(fx.approve(&desk, &plan).await.0, StatusCode::OK);
    let pending = fx
        .until_status(
            &desk,
            &[
                ("poster", "needs_review", Some("result")),
                ("notes", "needs_review", Some("result")),
            ],
        )
        .await;
    let poster = task(&pending, "poster");
    let notes = task(&pending, "notes");
    let lookup = |card: &Value| {
        json!({
            "server":"afdesk_pm","tool":"get_project_status",
            "arguments":{"filter":"selected_result","card":card}
        })
    };
    fx.rule("선택 전 조회", json!([lookup(&poster["id"])]));
    fx.say(&desk.pm, "선택 전 조회").await;
    let rows = |turn: &Value, index: usize| {
        turn["results"][index]["result"]["structuredContent"]["data"]["rows"].clone()
    };
    assert_eq!(rows(&fx.turn("선택 전 조회").await, 0), json!([]));
    let choice = json!({ "kind":"answer", "answers":{"choice":["option-2"]} });
    assert_eq!(fx.answer(&poster, choice).await.0, StatusCode::OK);
    assert_eq!(
        fx.answer(&notes, json!({"kind":"approval","decision":"allow_once"}))
            .await
            .0,
        StatusCode::OK
    );
    fx.until_status(&desk, &[("poster", "done", None), ("notes", "done", None)])
        .await;
    let (status, sibling) = fx
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({"projectId": desk.project_id, "role": "pm", "provider": "claude"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{sibling}");
    let sibling = sibling["session"]["id"].as_str().expect("another PM");
    assert_ne!(sibling, desk.pm);
    for (pm, text) in [
        (other.pm.as_str(), "다른 프로젝트 조회"),
        (sibling, "다른 대화 조회"),
    ] {
        fx.rule(text, json!([lookup(&poster["id"])]));
        fx.say(pm, text).await;
        assert_eq!(rows(&fx.turn(text).await, 0), json!([]));
    }
    let request = "포스터에서 고른 안으로 앱 첫 화면도 바꿔 줘";
    fx.rule(request,json!([
        {"list":"afdesk_pm"},
        {"server":"afdesk_pm","tool":"get_project_status","arguments":{"filter":"selected_result"}},
        lookup(&poster["id"]), lookup(&notes["id"])
    ]));
    fx.say(&desk.pm, request).await;
    let turn = fx.turn(request).await;
    let listed = rows(&turn, 1);
    assert_eq!(listed.as_array().map(Vec::len), Some(2), "{listed}");
    assert!(turn["results"][0].to_string().contains("selected_result"));
    assert!(!listed.to_string().contains("봄맞이"));
    assert!(!turn.to_string().contains("UNSELECTED_ORANGE"));
    assert!(!turn["prompt"].as_str().unwrap().contains("봄맞이"));
    let detail = rows(&turn, 2);
    assert_eq!(detail[0]["id"], poster["id"]);
    let source = detail[0]["summary"].as_str().expect("selected result");
    let data: Value = serde_json::from_str(source).expect("quoted evidence");
    assert_eq!(data["content"], selected);
    assert_eq!(data["choiceId"], "option-2");
    assert_eq!(data["taskId"], poster["id"]);
    assert_eq!(data["ref"], "poster");
    assert_eq!(data["attempt"], 0);
    let too_long = rows(&turn, 3);
    assert_eq!(too_long[0]["state"], "needs_clarification");
    assert!(!too_long.to_string().contains("다른 자료"));
    assert!(fx.af_calls("start").is_empty());
    let mut development = fx
        .plan(
            &desk,
            json!([
                slice(
                    "home",
                    "claude",
                    json!({
                        "task":format!("첫 화면 초안 {source}"), "completion":"checks", "ownedPaths":["src/a.rs"],
                        "acceptanceCommand":"cargo test"
                    })
                ),
                approval_task("review", json!({"dependsOn":["home"]}))
            ]),
        )
        .await;
    let proposed = development["data"].clone();
    let instruction =
        format!("src/a.rs의 첫 화면에만 적용하고 cargo test로 확인할 확정 자료 {source}");
    let path = format!("/api/projects/{}/swarm/batches", desk.project_id);
    let edited = fx.ok(Method::PATCH,
        &format!("{path}/{}", proposed["plan_id"].as_str().expect("development plan")),
        Some(json!({"planSha": proposed["plan_sha"], "slices": [
            {"ref":"home","task":instruction,"ownedPaths":["src/a.rs"],"acceptanceCommand":"cargo test","provider":"claude","model":"claude-sonnet-4-5"},
            {"ref":"review","task":"review 작업을 해요","ownedPaths":[],"acceptanceCommand":"","provider":"claude","model":"claude-sonnet-4-5"}
        ]})),
    ).await;
    assert_ne!(edited["planSha"], proposed["plan_sha"]);
    let batches = fx.ok(Method::GET, &path, None).await;
    let shown = batches["batches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["batchId"] == development["data"]["plan_id"])
        .unwrap();
    assert_eq!(shown["slices"][0]["task"], instruction);
    assert_eq!(shown["planSha"], edited["planSha"]);
    let (status, refusal) = fx.approve(&desk, &development).await;
    assert!(!status.is_success(), "{refusal}");
    assert_eq!(refusal["error"]["code"], "plan_sha_mismatch");
    assert!(fx.af_calls("start").is_empty());
    development["data"]["plan_sha"] = shown["planSha"].clone();
    assert_eq!(fx.approve(&desk, &development).await.0, StatusCode::OK);
    let started = fx
        .until(&desk, "approved run id", |view| {
            task(view, "home")["runId"] == "run-1"
        })
        .await;
    assert_eq!(task(&started, "home")["status"], "running");
    assert_eq!(task(&started, "review")["reason"], "dependency");
    let args = fs::read_to_string(fx.root.join("start-1.argv")).expect("af start arguments");
    assert!(args.split('\0').any(|arg| arg == instruction), "{args:?}");
    assert!(!args.contains("UNSELECTED_ORANGE"));
    assert_eq!(fx.af_calls("start").len(), 1);
    assert!(fx.outbox.bodies.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_task_without_checks_takes_no_workflow_in_a_plan_or_an_edit() {
    let fx = Fx::start("noflow").await;
    fx.turn_on().await;
    let mut desk = fx.project("alpha").await;
    add_ad_flow(&mut desk);
    let batches = format!("/api/projects/{}/swarm/batches", desk.project_id);
    for selector in [AD_FLOW, ".agent-flow/compositions/missing.yaml"] {
        let slices = json!([
            flow_change("copy", "codex", json!({})),
            approval_task("post", json!({ "composition": selector })),
        ]);
        let refused = fx.plan(&desk, slices).await;
        assert_eq!(refused["error"]["code"], "invalid_params", "{refused}");
        let why = refused["error"]["message"].as_str().expect("message");
        assert!(
            why.contains("`post`") && why.contains("work session"),
            "{why}"
        );
    }
    let stored = fx.ok(Method::GET, &batches, None).await;
    assert_eq!(
        stored["batches"].as_array().map(Vec::len),
        Some(0),
        "{stored}"
    );

    let slices = json!([
        flow_change("copy", "codex", json!({})),
        approval_task("post", json!({})),
    ]);
    let plan = fx.plan(&desk, slices).await;
    let path = format!(
        "{batches}/{}",
        plan["data"]["plan_id"].as_str().expect("plan id")
    );
    let edit = |composition: Value| {
        json!({
            "planSha": plan["data"]["plan_sha"],
            "slices": [
                {
                    "ref": "copy", "task": "copy 작업을 해요", "ownedPaths": ["src/a.rs"],
                    "acceptanceCommand": "cargo test", "provider": "codex", "model": "gpt-5.5",
                },
                {
                    "ref": "post", "task": "post 작업을 해요", "ownedPaths": [],
                    "acceptanceCommand": "", "provider": "claude", "model": "claude-sonnet-4-5",
                    "composition": composition,
                },
            ],
        })
    };
    let before = fx.ok(Method::GET, &batches, None).await["batches"][0]["slices"].clone();
    let refused = fx
        .refused(
            Method::PATCH,
            &path,
            Some(edit(json!("bugfix"))),
            (StatusCode::BAD_REQUEST, "invalid_params"),
        )
        .await;
    let why = refused["error"]["message"].as_str().expect("message");
    assert!(why.contains("`post`"), "{why}");
    let after = fx.ok(Method::GET, &batches, None).await["batches"][0]["slices"].clone();
    assert_eq!(after, before);
    fx.ok(Method::PATCH, &path, Some(edit(Value::Null))).await;
}

#[tokio::test]
async fn a_workflow_changed_before_a_task_starts_closes_it_and_the_tasks_behind_it() {
    let fx = Fx::start("flow").await;
    fx.turn_on().await;
    let mut desk = fx.project("alpha").await;
    add_ad_flow(&mut desk);
    for when in ["# gate", "# other"] {
        fx.rule(
            when,
            json!([work_tool(
                "submit_result",
                json!({ "title": "보세요", "content": "결과" })
            )]),
        );
    }
    let slices = json!([
        approval_task("gate", json!({})),
        flow_change("copy", "codex", json!({ "dependsOn": ["gate"] })),
        approval_task("after", json!({ "dependsOn": ["copy"] })),
        approval_task("chain", json!({ "dependsOn": ["after"] })),
        approval_task("other", json!({})),
    ]);
    let plan = fx.run_shown_plan(&desk, slices).await;
    let view = fx
        .until_status(
            &desk,
            &[
                ("gate", "needs_review", Some("result")),
                ("other", "needs_review", Some("result")),
            ],
        )
        .await;

    fs::write(fx.root.join("decl-down"), "1").expect("decl down");
    let checked = fx.af_calls("decl").len();
    let allow = json!({ "kind": "approval", "decision": "allow_once" });
    let (status, answered) = fx.answer(&task(&view, "gate"), allow).await;
    assert_eq!(status, StatusCode::OK, "{answered}");
    fx.until(&desk, "the workflow check fails twice", |_| {
        fx.af_calls("decl").len() >= checked + 2
    })
    .await;
    fx.until_status(
        &desk,
        &[
            ("gate", "done", None),
            ("copy", "waiting", Some("slot")),
            ("after", "waiting", Some("dependency")),
            ("chain", "waiting", Some("dependency")),
        ],
    )
    .await;

    write_ad_flow(&desk, "id: ad-copy\nchanged: yes\n");
    fs::remove_file(fx.root.join("decl-down")).expect("decl up");
    let view = fx
        .until_status(
            &desk,
            &[
                ("gate", "done", None),
                ("copy", "failed", Some("start_failed")),
                ("after", "failed", Some("withdrawn")),
                ("chain", "failed", Some("withdrawn")),
                ("other", "needs_review", Some("result")),
            ],
        )
        .await;
    let why = task(&view, "copy")["activity"].to_string();
    assert!(
        why.contains("파일을 되돌리고") && why.contains("PM에게 새 계획"),
        "{why}"
    );
    assert!(fx.af_calls("start").is_empty());

    let retry = format!(
        "/api/projects/{}/swarm/batches/{}/retry",
        desk.project_id,
        plan["data"]["plan_id"].as_str().expect("plan id")
    );
    let body = json!({ "planSha": plan["data"]["plan_sha"] });
    let refused = fx
        .refused(
            Method::POST,
            &retry,
            Some(body.clone()),
            (StatusCode::CONFLICT, "composition_changed"),
        )
        .await;
    let why = refused["error"]["message"].as_str().expect("message");
    assert!(
        why.contains("restore the file") && why.contains("makes a new plan"),
        "{why}"
    );

    write_ad_flow(&desk, "id: ad-copy\n");
    fx.ok(Method::POST, &retry, Some(body)).await;
    fx.until_status(
        &desk,
        &[
            ("copy", "running", None),
            ("after", "waiting", Some("dependency")),
            ("chain", "waiting", Some("dependency")),
        ],
    )
    .await;
    tokio::time::timeout(TIMEOUT, async {
        while fx.af_calls("start").is_empty() {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("the retried task calls af start");
    let starts = fx.af_calls("start");
    assert_eq!(starts.len(), 1, "{starts:?}");
    assert!(
        starts[0].contains(&format!("--composition {AD_FLOW}")),
        "{starts:?}"
    );
}

#[tokio::test]
async fn a_queued_start_is_not_called_again_after_its_workflow_changed() {
    let fx = Fx::start("queued-flow").await;
    fx.turn_on().await;
    let mut desk = fx.project("alpha").await;
    add_ad_flow(&mut desk);
    fs::write(fx.root.join("full"), "").expect("fill the machine");
    let slices = json!([
        flow_change("copy", "claude", json!({})),
        approval_task("after", json!({ "dependsOn": ["copy"] })),
    ]);
    let plan = fx.run_shown_plan(&desk, slices).await;
    fx.until_status(&desk, &[("copy", "needs_review", Some("start_unknown"))])
        .await;
    let starts = fx.af_calls("start");
    assert_eq!(starts.len(), 1, "{starts:?}");
    let value_of = |start: &str, flag: &str| {
        start
            .split_whitespace()
            .skip_while(|word| *word != flag)
            .nth(1)
            .expect(flag)
            .to_owned()
    };
    let queued_req_id = value_of(&starts[0], "--request-id");
    let queued_spec = PathBuf::from(value_of(&starts[0], "--spec"));
    assert!(queued_spec.is_file(), "{queued_spec:?}");

    write_ad_flow(&desk, "id: ad-copy\nchanged: yes\n");
    fs::remove_file(fx.root.join("full")).expect("free a slot");
    let queued_board = json!({
        "schema": "af-board/1",
        "cards": [],
        "runs": [],
        "prs": [],
        "requests": [{
            "request_id": queued_req_id,
            "origin": value_of(&starts[0], "--origin"),
            "host": value_of(&starts[0], "--host"),
            "start_args": ["--provider", "claude", "--composition", AD_FLOW, "copy 작업을 해요"],
            "exec_args": [],
            "state": "queued",
            "refused": null,
        }],
    });
    let board = queued_board.to_string();
    af_desk_server::orchestration::fleet_runtime::parse_project_board(&desk.project_id, &board)
        .expect("the queued board must also be readable by the fleet");
    let pending = fx.root.join("project-board.part");
    fs::write(&pending, board).expect("project board");
    fs::rename(pending, fx.root.join("project-board.json")).expect("publish project board");
    fs::write(fx.root.join("timeout-abort-once"), "").expect("simulate abort failure once");
    fx.write_board(json!([{
        "id": desk.project_id,
        "path": desk.dir.display().to_string(),
        "cards": queued_board["cards"],
        "runs": queued_board["runs"],
        "requests": queued_board["requests"],
    }]));
    fx.until_status(
        &desk,
        &[
            ("copy", "failed", Some("start_failed")),
            ("after", "failed", Some("withdrawn")),
        ],
    )
    .await;
    let starts = fx.af_calls("start");
    assert_eq!(starts.len(), 1, "{starts:?}");
    assert!(!queued_spec.exists(), "{queued_spec:?}");
    let aborts = fx.af_calls("abort");
    assert_eq!(aborts.len(), 1, "{aborts:?}");
    assert!(
        aborts[0].starts_with(&format!("abort --request {queued_req_id} ")),
        "{aborts:?}"
    );

    let after_abort: Value = serde_json::from_str(
        &fs::read_to_string(fx.root.join("project-board.json")).expect("read project board"),
    )
    .expect("json");
    assert_eq!(
        after_abort["requests"][0]["state"], "cancelled",
        "{after_abort}"
    );
    write_ad_flow(&desk, "id: ad-copy\n");
    let retry = format!(
        "/api/projects/{}/swarm/batches/{}/retry",
        desk.project_id,
        plan["data"]["plan_id"].as_str().expect("plan id")
    );
    let body = json!({ "planSha": plan["data"]["plan_sha"] });
    fx.ok(Method::POST, &retry, Some(body)).await;
    fx.until_status(
        &desk,
        &[
            ("copy", "running", None),
            ("after", "waiting", Some("dependency")),
        ],
    )
    .await;
    tokio::time::timeout(TIMEOUT, async {
        while fx.af_calls("start").len() < 2 {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("the retried task calls af start once");
    let starts = fx.af_calls("start");
    assert_eq!(starts.len(), 2, "{starts:?}");
    assert_eq!(value_of(&starts[1], "--composition"), AD_FLOW);
    assert_ne!(value_of(&starts[1], "--request-id"), queued_req_id);
    assert_eq!(fx.af_calls("abort").len(), 1);
}

mod prior_attempt_readonly {
    use super::*;
    use af_desk_db::{NewPmSwarmSlice, SliceMode, SliceProvenance, plan_slice_request_id};

    #[tokio::test]
    async fn prior_attempt_is_read_only_and_detail_adds_attempts_without_changing_list() {
        let fx = Fx::start("prior-readonly").await;
        fx.turn_on().await;
        let desk = fx.project("alpha").await;
        let other = fx.project("beta").await;
        fx.rule(
            "# one",
            json!([work_tool(
                "ask_owner",
                json!({ "question": "먼저 물을게요" })
            )]),
        );
        let plan = fx.plan(&desk, one_then_two()).await;
        let plan_id = plan["data"]["plan_id"].as_str().expect("plan id");
        let plan_sha = plan["data"]["plan_sha"].as_str().expect("plan sha");
        let (status, approved) = fx.approve(&desk, &plan).await;
        assert_eq!(status, StatusCode::OK, "{approved}");

        let before = fx
            .until_status(
                &desk,
                &[
                    ("one", "needs_review", Some("question")),
                    ("two", "waiting", Some("dependency")),
                ],
            )
            .await;
        let first_one = task(&before, "one");
        let first_id = first_one["id"].as_str().expect("first id").to_string();
        let first_session = first_one["sessionId"]
            .as_str()
            .expect("first session")
            .to_string();
        let first_req_id = first_one["request"]["id"]
            .as_str()
            .expect("first request id")
            .to_string();
        assert!(
            before["tasks"]
                .as_array()
                .expect("tasks")
                .iter()
                .all(|row| row.get("attempts").is_none())
        );
        let first_detail = fx
            .ok(
                Method::GET,
                &format!("{}/{first_id}", desk.tasks_path()),
                None,
            )
            .await;
        assert_eq!(first_detail["attempts"], json!([]));
        assert_eq!(fx.tasks(&desk).await["revision"], before["revision"]);

        let db = DeskDb::open(&fx.root.join("data/agentflow.db"), None).expect("server db");
        let first_task = db
            .get_pm_work_task(&first_id)
            .expect("load first task")
            .expect("first task exists");
        let retry_id = format!("{first_id}-2");
        let retry_slice = NewPmSwarmSlice {
            slice_id: retry_id.clone(),
            project_id: desk.project_id.clone(),
            mode: SliceMode::Plan,
            provenance: SliceProvenance::User,
            declared_owned_paths_json: first_task.slice.declared_owned_paths_json,
            plan_id: Some(plan_id.to_string()),
            plan_sha: Some(plan_sha.to_string()),
            authorized_estop_epoch: first_task.slice.authorized_estop_epoch,
            request_id: plan_slice_request_id(plan_id, "one", 1),
            pinned_provider: first_task.slice.pinned_provider,
            pinned_model: first_task.slice.pinned_model,
            pinned_effort: first_task.slice.pinned_effort,
        };
        fx.rule(
            "# one",
            json!([work_tool(
                "submit_result",
                json!({ "title": "새 결과", "content": "다시 만든 결과" })
            )]),
        );
        db.prepare_pm_batch_retry(
            &desk.project_id,
            plan_id,
            plan_sha,
            &[("one".to_string(), first_id.clone())],
            vec![retry_slice],
            |_, _| Ok(()),
        )
        .expect("prepare retry");

        let after = fx
            .until(&desk, "retried task opens result", |view| {
                let row = task(view, "one");
                row["attempt"] == 2
                    && row["status"] == "needs_review"
                    && row["reason"] == "result"
                    && row["sessionId"]
                        .as_str()
                        .is_some_and(|s| s != first_session)
            })
            .await;
        assert!(
            after["tasks"]
                .as_array()
                .expect("tasks")
                .iter()
                .all(|row| row.get("attempts").is_none())
        );
        let retry_one = task(&after, "one");
        let second_session = retry_one["sessionId"]
            .as_str()
            .expect("second session")
            .to_string();
        assert_eq!(retry_one["id"], retry_id);

        let detail_path = format!("{}/{retry_id}", desk.tasks_path());
        let detail = fx.ok(Method::GET, &detail_path, None).await;
        assert_eq!(detail["task"]["attempt"], 2);
        let attempts = detail["attempts"].as_array().expect("attempts array");
        assert_eq!(attempts.len(), 1, "{detail:#}");
        assert_eq!(attempts[0]["attempt"], 1);
        assert_eq!(attempts[0]["sessionId"], first_session);
        assert!(attempts[0]["startedAt"].is_string(), "{detail:#}");
        assert_eq!(fx.tasks(&desk).await["revision"], after["revision"]);

        let counted = fx.agents(&desk.pm, "scope=past").await;
        assert_eq!(
            counted["taskCounts"],
            agent_counts(&[("waiting", 2), ("cancelled", 1)]),
            "{counted}"
        );
        let replaced = &counted["items"][0];
        assert_eq!(
            replaced["key"],
            format!("task:{}:{first_id}:1", desk.pm),
            "{replaced}"
        );
        assert_eq!(replaced["attempt"], 1, "{replaced}");
        assert_eq!(replaced["reason"], "superseded", "{replaced}");
        assert_eq!(replaced["target"]["sessionId"], first_session, "{replaced}");
        assert!(replaced["endedAt"].is_string(), "{replaced}");

        let count_turns = |sid: &str| -> i64 {
            db.with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM turns WHERE session_id = ?1",
                    [sid],
                    |r| r.get(0),
                )?)
            })
            .expect("count turns")
        };
        let turns_before = count_turns(&first_session);
        let answer_body = json!({
            "requestId": first_req_id,
            "response": { "kind": "answer", "answers": { "answer": ["늦은 답"] } },
        });
        for (path, body) in [
            (
                format!("/api/sessions/{first_session}/messages"),
                Some(json!({ "text": "새 말" })),
            ),
            (
                format!("/api/sessions/{first_session}/steer"),
                Some(json!({ "text": "끼어들기" })),
            ),
            (
                format!("/api/sessions/{first_session}/queue"),
                Some(json!({ "text": "대기 말" })),
            ),
            (
                format!("/api/sessions/{first_session}/respond"),
                Some(answer_body),
            ),
            (format!("/api/sessions/{first_session}/interrupt"), None),
            (format!("/api/sessions/{first_session}/stop"), None),
            (
                format!("/api/sessions/{first_session}/resume-recovery"),
                None,
            ),
        ] {
            let refused = fx
                .refused(
                    Method::POST,
                    &path,
                    body,
                    (StatusCode::CONFLICT, "session_read_only"),
                )
                .await;
            let message = refused["error"]["message"].as_str().expect("error message");
            assert!(message.contains("읽기만"), "{path}: {refused}");
        }
        assert_eq!(count_turns(&first_session), turns_before);

        let phone_other = fx.phone("mobile:standard", &other.project_id).await;
        fx.hides(&phone_other, Method::GET, &detail_path, &desk.pm, None)
            .await;
        let phone_alpha = fx.phone("mobile:standard", &desk.project_id).await;
        let (status, allowed_detail) = fx
            .call_as(&phone_alpha, Method::GET, &detail_path, None)
            .await;
        assert_eq!(status, StatusCode::OK, "{allowed_detail}");
        assert_eq!(allowed_detail["attempts"].as_array().map(Vec::len), Some(1));

        let (status, answered) = fx
            .answer(
                &retry_one,
                json!({ "kind": "approval", "decision": "allow_once" }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{answered}");
        assert_ne!(first_session, second_session);

        fx.ok(
            Method::POST,
            &format!("/api/sessions/{first_session}/archive"),
            None,
        )
        .await;
        let archived_detail = fx.ok(Method::GET, &detail_path, None).await;
        assert!(archived_detail["attempts"][0]["sessionId"].is_null());

        let earlier = async |observation: &str| {
            let past = fx.every_agent(&desk.pm, "past", 100).await;
            let first_key = format!("task:{}:{first_id}:1", desk.pm);
            let row = past
                .into_iter()
                .find(|item| item["key"] == first_key)
                .expect("the earlier attempt stays listed");
            assert_eq!(
                row["target"],
                json!({ "type": "task", "sessionId": desk.pm, "taskId": retry_id }),
                "{row}"
            );
            let view = fx.agents(&desk.pm, "scope=past").await;
            assert_eq!(view["observation"], observation, "{view}");
            assert_eq!(
                view["counts"].is_null(),
                observation != "observed",
                "{view}"
            );
            assert!(view["taskCounts"].is_object(), "{view}");
            row
        };
        earlier("observed").await;
        let change_first = |sql: &str| {
            db.with_conn(|conn| Ok(conn.execute(sql, [&first_session])?))
                .expect("change the first attempt")
        };
        let failed_turns = change_first("UPDATE turns SET status = 'failed' WHERE session_id = ?1");
        assert!(failed_turns > 0);
        change_first("UPDATE pm_swarm_slices SET request_json = NULL WHERE session_id = ?1");
        let noted = change_first(
            "UPDATE items SET kind = 'error', data = '{\"error\":{\"message\":\"첫 시도가 깨졌어요\"}}' \
             WHERE rowid = (SELECT MAX(rowid) FROM items WHERE session_id = ?1)",
        );
        assert_eq!(noted, 1);
        let failed = earlier("observed").await;
        assert_eq!(failed["status"], "failed", "{failed}");
        assert_eq!(failed["detail"], "첫 시도가 깨졌어요", "{failed}");

        change_first("UPDATE sessions SET provider = 'ollama' WHERE id = ?1");
        let hidden = earlier("unsupported").await;
        assert_eq!(hidden["unobserved"], json!(["children"]), "{hidden}");
        assert_eq!(hidden["provider"], "ollama", "{hidden}");
        change_first("UPDATE sessions SET deleted_at = '2027-01-02T00:00:00.000Z' WHERE id = ?1");
        let gone = earlier("unobservable").await;
        assert_eq!(gone["unobserved"], json!(["children"]), "{gone}");
    }
}

fn session_count(db: &DeskDb) -> i64 {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM sessions WHERE deleted_at IS NULL",
            [],
            |row| row.get(0),
        )?)
    })
    .expect("session count")
}

fn turn_statuses(snap: &Value) -> Vec<&str> {
    snap["turns"]
        .as_array()
        .expect("turns")
        .iter()
        .filter_map(|turn| turn["status"].as_str())
        .collect()
}

async fn assert_sending_is_refused(fx: &Fx, sid: &str, code: &str, label: &str) {
    let (status, before_snap) = fx
        .call(Method::GET, &format!("/api/sessions/{sid}/snapshot"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{before_snap}");
    let before = turn_statuses(&before_snap).len();
    let (q_status, before_queue) = fx
        .call(Method::GET, &format!("/api/sessions/{sid}/queue"), None)
        .await;
    assert_eq!(q_status, StatusCode::OK, "{label}: {before_queue}");
    let queued_ids: Vec<String> = before_queue["messages"]
        .as_array()
        .expect("queued messages")
        .iter()
        .filter_map(|message| message["id"].as_str().map(str::to_string))
        .collect();
    for action in ["messages", "steer", "queue", "compact"] {
        let (status, refused) = fx
            .call(
                Method::POST,
                &format!("/api/sessions/{sid}/{action}"),
                Some(json!({ "text": "too late" })),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{label} {action}: {refused}");
        assert_eq!(refused["error"]["code"], code, "{label} {action}");
    }
    let (status, refused) = fx
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/side-chat"),
            Some(json!({ "question": "too late" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{label} side-chat: {refused}");
    assert_eq!(
        refused["error"]["code"], "session_archived",
        "{label} side-chat"
    );
    for mid in &queued_ids {
        let (status, refused) = fx
            .call(
                Method::POST,
                &format!("/api/sessions/{sid}/queue/{mid}/send-now"),
                Some(json!({})),
            )
            .await;
        assert_eq!(
            status,
            StatusCode::CONFLICT,
            "{label} send-now {mid}: {refused}"
        );
        assert_eq!(refused["error"]["code"], code, "{label} send-now {mid}");
    }
    let (status, after) = fx
        .call(Method::GET, &format!("/api/sessions/{sid}/snapshot"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{after}");
    assert!(after["session"]["archivedAt"].is_string(), "{label}");
    assert_eq!(turn_statuses(&after).len(), before, "{label}");
    let (q_status, after_queue) = fx
        .call(Method::GET, &format!("/api/sessions/{sid}/queue"), None)
        .await;
    assert_eq!(q_status, StatusCode::OK, "{label}: {after_queue}");
    assert_eq!(after_queue["messages"], before_queue["messages"], "{label}");
}

#[tokio::test]
async fn archived_work_session_and_queued_messages_refuse_sending() {
    let fx = Fx::start("archive-work-refuse").await;
    let desk = fx.project("work-refuse").await;
    let project_id = desk.project_id;
    let cwd = desk.dir.display().to_string();
    let db = DeskDb::open(&fx.root.join("data/agentflow.db"), None).expect("server db");
    let provider = SupportedProvider::ALL
        .into_iter()
        .find(|provider| read_only_supported(Some(&fx.root.join("data")), *provider))
        .expect("read-only provider")
        .id();
    let pm_path = format!("/api/orchestration/projects/{project_id}/pm/start-fresh");
    let fresh = fx
        .ok(
            Method::POST,
            &pm_path,
            Some(json!({ "provider": provider })),
        )
        .await;
    assert_eq!(fresh["session"]["provider"], provider, "{fresh}");
    let pm_sid = fresh["session"]["id"]
        .as_str()
        .expect("role session id")
        .to_string();

    let plan_id = "plan-archived";
    let plan_sha = "sha-archived";
    let slice_id = "slice-archived-work";
    let task = |slice_id: &str, title: &str, index| NewPmWorkTask {
        slice: NewPmSwarmSlice {
            slice_id: slice_id.to_string(),
            project_id: project_id.clone(),
            mode: SliceMode::Plan,
            provenance: SliceProvenance::User,
            declared_owned_paths_json: "[]".to_string(),
            plan_id: Some(plan_id.to_string()),
            plan_sha: Some(plan_sha.to_string()),
            authorized_estop_epoch: 0,
            request_id: plan_slice_request_id(plan_id, slice_id, index),
            pinned_provider: provider.to_string(),
            pinned_model: "default".to_string(),
            pinned_effort: None,
        },
        completion: WorkCompletion::HumanApproval,
        kind: Some("design".to_string()),
        title: Some(title.to_string()),
        depends_on: Vec::new(),
    };
    db.create_pm_work_plan(&PmWorkPlanInput {
        parent_session_id: &pm_sid,
        project_id: &project_id,
        plan_id,
        plan_sha,
        body_json: "{}",
        tasks: &[
            task(slice_id, "보관 작업", 0),
            task("slice-waiting-work", "대기 작업", 1),
        ],
    })
    .expect("create work plan");
    db.decide_pm_batch(&project_id, plan_id, plan_sha, true, |_, _| Ok(()))
        .expect("approve work plan");
    let work_sid = db
        .start_pm_work_session(slice_id, &[], "작업 시작")
        .expect("start work session")
        .session_id
        .expect("work session id");
    let work_row = db.get_session(&work_sid).expect("work session");
    assert_eq!(work_row.role, "worker");
    assert_eq!(work_row.purpose, WORK_SESSION_PURPOSE);

    for (sid, code, label) in [
        (&work_sid, "session_archived", "work"),
        (&pm_sid, "role_session_archived", "pm"),
    ] {
        db.enqueue_session_message_with_sender(
            sid,
            &json!({ "text": "waiting before archive" }),
            Some("user"),
            &[],
            None,
            None,
        )
        .expect("enqueue");
        fx.ok(
            Method::POST,
            &format!("/api/sessions/{sid}/archive"),
            Some(json!({})),
        )
        .await;
        assert_eq!(
            db.list_queued_messages(sid).expect("queue").len(),
            1,
            "{label}"
        );
        let sessions_before = session_count(&db);
        assert_sending_is_refused(&fx, sid, code, label).await;
        assert_eq!(session_count(&db), sessions_before, "{label}");
    }

    for prov in SupportedProvider::ALL {
        let id = prov.id();
        let (worker, _) = db
            .create_session(
                &json!({
                    "projectId": project_id,
                    "role": "worker",
                    "autonomy": "read_only",
                    "provider": id,
                    "cwd": cwd
                }),
                UsageInitiatorKind::Unknown,
            )
            .expect("create read-only worker");
        let (queued, _) = db
            .enqueue_session_message_with_sender(
                &worker.id,
                &json!({ "text": "waiting before archive" }),
                Some("user"),
                &[],
                None,
                None,
            )
            .expect("enqueue worker");
        fx.ok(
            Method::POST,
            &format!("/api/sessions/{}/archive", worker.id),
            Some(json!({})),
        )
        .await;
        let sessions_before = session_count(&db);
        let (status, refused) = fx
            .call(
                Method::POST,
                &format!("/api/sessions/{}/side-chat", worker.id),
                Some(json!({ "question": "too late" })),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{id} side-chat: {refused}");
        assert_eq!(
            refused["error"]["code"], "session_archived",
            "{id} side-chat"
        );
        let (status, refused) = fx
            .call(
                Method::POST,
                &format!("/api/sessions/{}/queue/{}/send-now", worker.id, queued.id),
                Some(json!({})),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{id} send-now: {refused}");
        assert_eq!(
            refused["error"]["code"], "session_archived",
            "{id} send-now"
        );
        assert_eq!(session_count(&db), sessions_before, "{id}");
        assert_eq!(
            db.list_queued_messages(&worker.id).expect("queue").len(),
            1,
            "{id}"
        );
    }
}

#[tokio::test]
async fn a_task_status_notice_wakes_only_the_pm_conversation_that_created_it() {
    let fx = Fx::start("notice-parent").await;
    let server = fx.server.as_ref().expect("server");
    server
        .orchestration()
        .coalescer
        .with_coalescer(|coalescer| {
            *coalescer = WakeCoalescer::new(WakeCoalesceConfig {
                window: Duration::from_secs(1),
                ..WakeCoalesceConfig::default()
            });
        });
    server.orchestration().fleet.with_projector(|projector| {
        *projector = FleetProjector::new(FleetProjectorConfig {
            active_interval: Duration::from_secs(1),
            idle_initial_backoff: Duration::from_secs(1),
            idle_max_backoff: Duration::from_secs(1),
            ..projector.config()
        });
    });
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    fx.rule("# copy", json!([{ "hold": "copy" }]));
    fx.run_plan(&desk, a_run_and_a_draft()).await;
    fx.held("copy").await;
    let started = fx.until_status(&desk, &[("app", "running", None)]).await;
    let app = task(&started, "app");
    let id = app["id"].as_str().expect("app task id");
    fx.board(&desk, id, "run-1", json!({ "card_state": "WORKING" }));
    fx.until(&desk, "the run on the board", |view| {
        task(view, "app")["runId"] == "run-1"
    })
    .await;

    let (status, created) = fx
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": desk.project_id,
                "role": "pm",
                "provider": "claude",
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let pm_new = created["session"]["id"]
        .as_str()
        .expect("new pm id")
        .to_string();
    assert_ne!(pm_new, desk.pm);
    fx.say(&pm_new, "새 대화에서 이어서 하자").await;
    tokio::time::timeout(TIMEOUT, async {
        loop {
            let detail = fx
                .ok(Method::GET, &format!("/api/sessions/{pm_new}"), None)
                .await;
            if detail["turns"][0]["status"] == "completed" {
                break;
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("the new pm conversation answers once");
    let old_open = fx
        .ok(Method::GET, &format!("/api/sessions/{}", desk.pm), None)
        .await;
    assert!(old_open["session"]["archivedAt"].is_null(), "{old_open}");
    let active = fx
        .ok(
            Method::GET,
            &format!("/api/orchestration/projects/{}/pm", desk.project_id),
            None,
        )
        .await;
    assert_eq!(active["session"]["id"], pm_new, "{active}");

    let project_board = fx.root.join("project-board.json");
    let project_board_part = fx.root.join("project-board.part");
    let write_project_board = |card_state: &str| {
        let board = json!({
            "schema": "af-board/1",
            "runs": [{
                "run": "run-1",
                "origin": format!("card:{id}"),
                "desired": "live",
                "waiting": { "kind": "none" },
                "card_state": card_state,
            }],
            "requests": [],
            "prs": [],
        });
        fs::write(&project_board_part, board.to_string()).expect("project board");
        fs::rename(&project_board_part, &project_board).expect("publish project board");
    };
    write_project_board("WORKING");
    let polled_path = fx.root.join("board-polled.log");
    tokio::time::timeout(TIMEOUT, async {
        while !fs::read_to_string(&polled_path)
            .unwrap_or_default()
            .lines()
            .any(|line| line == desk.project_id)
        {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("fleet poller reads the project board");
    write_project_board("BLOCKED");

    let transition_notices = |detail: &Value| -> Vec<String> {
        detail["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|rec| rec["item"]["kind"] == "user_message")
            .filter_map(|rec| rec["item"]["input"]["text"].as_str())
            .filter(|text| text.starts_with("[Worker transition] "))
            .map(str::to_string)
            .collect()
    };
    let (old_detail, new_detail, old_notices, new_notices) = tokio::time::timeout(TIMEOUT, async {
        loop {
            let old_detail = fx
                .ok(Method::GET, &format!("/api/sessions/{}", desk.pm), None)
                .await;
            let new_detail = fx
                .ok(Method::GET, &format!("/api/sessions/{pm_new}"), None)
                .await;
            let old_notices = transition_notices(&old_detail);
            let new_notices = transition_notices(&new_detail);
            if !old_notices.is_empty() || !new_notices.is_empty() {
                break (old_detail, new_detail, old_notices, new_notices);
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("transition notice delivered");
    assert_eq!(
        old_notices.len(),
        1,
        "old pm: {old_detail:#}\nnew pm: {new_detail:#}"
    );
    assert!(old_notices[0].contains("run-1"), "{}", old_notices[0]);
    assert!(
        new_notices.is_empty(),
        "active pm received notice: {new_notices:?}"
    );

    let polls_before = fs::read_to_string(&polled_path)
        .unwrap_or_default()
        .lines()
        .filter(|line| *line == desk.project_id)
        .count();
    tokio::time::timeout(TIMEOUT, async {
        while fs::read_to_string(&polled_path)
            .unwrap_or_default()
            .lines()
            .filter(|line| *line == desk.project_id)
            .count()
            < polls_before + 3
        {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("fleet poller settles after first notice");
    let settled_old_detail = fx
        .ok(Method::GET, &format!("/api/sessions/{}", desk.pm), None)
        .await;
    let settled_new_detail = fx
        .ok(Method::GET, &format!("/api/sessions/{pm_new}"), None)
        .await;
    let settled_old_notices = transition_notices(&settled_old_detail);
    let settled_new_notices = transition_notices(&settled_new_detail);
    fx.release("copy");

    assert_eq!(
        settled_old_notices.len(),
        1,
        "settled old pm: {settled_old_detail:#}\nsettled new pm: {settled_new_detail:#}"
    );
    assert!(
        settled_old_notices[0].contains("run-1"),
        "{}",
        settled_old_notices[0]
    );
    assert!(
        settled_new_notices.is_empty(),
        "active pm received delayed duplicate notice: {settled_new_notices:?}"
    );
    assert_eq!(
        settled_new_detail["turns"].as_array().map(Vec::len),
        Some(1),
        "{settled_new_detail:#}"
    );
}

#[tokio::test]
async fn post_approval_disabled_provider_shows_reason_and_never_loops() {
    let fx = Fx::start("disabled-after-approve").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let mut request = format!("ws://127.0.0.1:{}/ws", fx.port())
        .into_client_request()
        .expect("ws request");
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {TEST_TOKEN}").parse().expect("header"),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(request).await.expect("ws");

    fx.rule(
        "# gate",
        json!([work_tool(
            "submit_result",
            json!({
                "title": "Approve gate",
                "options": [
                    { "title": "Go", "content": "go" },
                    { "title": "Wait", "content": "wait" }
                ]
            })
        )]),
    );
    fx.rule("# follow", json!([{ "hold": "follow" }]));
    let plan = fx
        .plan(
            &desk,
            json!([
                slice(
                    "gate",
                    "claude",
                    json!({ "kind": "design", "completion": "human_choice" })
                ),
                slice(
                    "app",
                    "codex",
                    json!({
                        "kind": "dev",
                        "completion": "checks",
                        "dependsOn": ["gate"],
                        "ownedPaths": ["src/a.rs"],
                        "acceptanceCommand": "cargo test"
                    })
                ),
                slice(
                    "follow",
                    "codex",
                    json!({
                        "kind": "ad",
                        "completion": "human_approval",
                        "dependsOn": ["gate"]
                    })
                ),
            ]),
        )
        .await;
    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert!(fx.af_calls("start").is_empty());

    let review = fx
        .until_status(&desk, &[("gate", "needs_review", Some("result"))])
        .await;
    assert_eq!(task(&review, "app")["status"], "waiting");
    assert_eq!(task(&review, "app")["reason"], "dependency");
    assert_eq!(task(&review, "follow")["status"], "waiting");
    assert_eq!(task(&review, "follow")["reason"], "dependency");

    fx.ok(
        Method::PATCH,
        "/api/settings",
        Some(json!({ "providers": { "disabled": ["codex"] } })),
    )
    .await;

    let gate = task(&review, "gate");
    let first_option = gate["request"]["options"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, answered) = fx
        .answer(
            &gate,
            json!({ "kind": "answer", "answers": { "choice": [first_option] } }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answered}");

    let paused = fx
        .until_status(
            &desk,
            &[
                ("gate", "done", None),
                ("app", "paused", Some("provider_disabled")),
                ("follow", "paused", Some("provider_disabled")),
            ],
        )
        .await;
    let app = task(&paused, "app");
    let follow = task(&paused, "follow");
    assert_eq!(app["canPause"], false, "{app}");
    assert_eq!(app["canResume"], false, "{app}");
    assert_eq!(follow["canPause"], false, "{follow}");
    assert_eq!(follow["canResume"], false, "{follow}");
    assert!(follow["sessionId"].is_null(), "{follow}");
    assert!(
        app["activity"]
            .as_str()
            .is_some_and(|text| text.contains("Codex")),
        "{app}"
    );
    assert!(
        follow["activity"]
            .as_str()
            .is_some_and(|text| text.contains("Codex")),
        "{follow}"
    );
    assert!(fx.af_calls("start").is_empty());

    fx.refused(
        Method::POST,
        &desk.action(&app, "resume"),
        None,
        (StatusCode::CONFLICT, "provider_disabled"),
    )
    .await;
    fx.refused(
        Method::POST,
        &desk.action(&follow, "resume"),
        None,
        (StatusCode::CONFLICT, "provider_disabled"),
    )
    .await;
    assert!(fx.af_calls("start").is_empty());

    let paused_revision = paused["revision"].as_str().expect("revision").to_string();
    tokio::time::timeout(TIMEOUT, async {
        while let Some(Ok(msg)) = ws.next().await {
            if let Message::Text(text) = msg
                && let Ok(frame) = serde_json::from_str::<Value>(&text)
                && frame["type"] == "work_tasks"
                && frame["sessionId"] == desk.pm
                && frame["revision"] == paused_revision
            {
                return;
            }
        }
        panic!("ws closed before paused work_tasks frame");
    })
    .await
    .expect("paused work_tasks frame");

    let mut work_frames = 0usize;
    let quiet_deadline = tokio::time::Instant::now() + Duration::from_millis(750);
    while tokio::time::Instant::now() < quiet_deadline {
        let remaining = quiet_deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining, ws.next()).await {
            Ok(Some(Ok(Message::Text(text)))) => {
                if let Ok(frame) = serde_json::from_str::<Value>(&text)
                    && frame["type"] == "work_tasks"
                    && frame["sessionId"] == desk.pm
                {
                    work_frames += 1;
                }
            }
            Ok(Some(Ok(_))) => {}
            _ => break,
        }
    }
    assert_eq!(
        work_frames, 0,
        "unexpected repeated work_tasks frames: {work_frames}"
    );
    assert!(fx.af_calls("start").is_empty());

    fx.ok(
        Method::PATCH,
        "/api/settings",
        Some(json!({ "providers": { "disabled": [] } })),
    )
    .await;
    let restarted = fx
        .until_status(
            &desk,
            &[("app", "running", None), ("follow", "running", None)],
        )
        .await;
    assert!(task(&restarted, "follow")["sessionId"].is_string());
    tokio::time::timeout(TIMEOUT, async {
        while fx.af_calls("start").is_empty() {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("af start after re-enabling provider");
    let launched = fx
        .until(&desk, "app run id persisted", |view| {
            let app = task(view, "app");
            app["status"] == "running" && app["runId"] == "run-1"
        })
        .await;
    assert_eq!(fx.af_calls("start").len(), 1);
    let running_app = task(&launched, "app");
    fx.ok(Method::POST, &desk.action(&running_app, "pause"), None)
        .await;
    assert!(
        fx.af_calls("pause")
            .first()
            .is_some_and(|line| line.contains("run-1 human=1")),
        "{:?}",
        fx.af_calls("pause")
    );
    fx.until_status(&desk, &[("app", "paused", Some("user"))])
        .await;
    fx.ok(
        Method::PATCH,
        "/api/settings",
        Some(json!({ "providers": { "disabled": ["codex"] } })),
    )
    .await;
    let paused_app = task(&fx.tasks(&desk).await, "app");
    assert_eq!(paused_app["status"], "paused", "{paused_app}");
    assert_eq!(paused_app["reason"], "user", "{paused_app}");
    assert_eq!(paused_app["canResume"], true, "{paused_app}");
    let (status, resumed) = fx
        .call(Method::POST, &desk.action(&paused_app, "resume"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{resumed}");
    assert_eq!(resumed["task"]["status"], "running", "{resumed}");
    assert_eq!(
        fx.af_calls("resume").len(),
        1,
        "{:?}",
        fx.af_calls("resume")
    );
    assert!(
        fx.af_calls("resume")[0].contains("run-1 human=1"),
        "{:?}",
        fx.af_calls("resume")
    );
    fx.release("follow");
}

#[cfg(feature = "synthetic-provider")]
#[tokio::test]
async fn a_plan_with_an_mcp_unsupported_provider_cannot_be_approved() {
    let unsupported = SupportedProvider::Synthetic;
    assert!(
        unsupported.descriptor().capabilities.af_coding_delegation,
        "synthetic provider must stay selectable for coding delegation"
    );
    assert!(
        !unsupported.supports_session_work_tools_mcp(),
        "synthetic provider must stay unsupported for session work tools MCP"
    );

    let fx = Fx::start("mcp-unsupported-plan").await;
    let synthetic_log = fx.root.join("logs/synthetic-exec.log");
    write_exec(
        &fx.root
            .join("bin")
            .join(unsupported.descriptor().binary_name),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexit 99\n",
            synthetic_log.display()
        ),
    );
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let plan = fx
        .plan(
            &desk,
            json!([
                slice(
                    "blocked",
                    unsupported.id(),
                    json!({
                        "kind": "ad",
                        "completion": "human_approval",
                        "model": af_desk_server::providers::synthetic::SYNTHETIC_MODEL_ID
                    })
                ),
                slice("follow", "codex", json!({ "completion": "human_approval" })),
            ]),
        )
        .await;
    assert_eq!(
        plan["data"]["accepted"].as_array().map(Vec::len),
        Some(2),
        "{plan}"
    );
    fx.refuses_unstartable(&desk, &plan, unsupported).await;
    assert!(!synthetic_log.exists(), "unsupported provider executed");
}

#[tokio::test]
async fn post_approval_agy_without_read_only_opt_in_leaves_approval_unconsumed() {
    let agy = SupportedProvider::Agy;
    assert!(!agy.descriptor().capabilities.af_coding_delegation);

    let fx = Fx::start("agy-read-only-off-after-approve").await;
    let agy_log = fx.root.join("logs/agy-exec.log");
    write_exec(
        &fx.root.join("bin").join(agy.descriptor().binary_name),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexit 99\n",
            agy_log.display()
        ),
    );
    fx.turn_on().await;
    fx.ok(
        Method::PATCH,
        "/api/settings",
        Some(json!({ "providers": { "agyReadOnlySandbox": true } })),
    )
    .await;
    let supported = cfg!(target_os = "macos");
    assert_eq!(
        read_only_supported(Some(&fx.root.join("data")), agy),
        supported
    );

    let desk = fx.project("alpha").await;
    let db = fx
        .server
        .as_ref()
        .expect("server")
        .state()
        .db
        .clone()
        .expect("db");

    fx.rule(
        "# follow",
        json!([work_tool(
            "submit_result",
            json!({ "title": "Independent ready", "content": "ok" })
        )]),
    );
    let plan = fx
        .plan(
            &desk,
            json!([
                slice(
                    "blocked",
                    agy.id(),
                    json!({ "completion": "human_approval", "dependsOn": ["follow"] })
                ),
                slice("follow", "codex", json!({ "completion": "human_approval" })),
            ]),
        )
        .await;
    assert_eq!(
        plan["data"]["accepted"].as_array().map(Vec::len),
        Some(2),
        "{plan}"
    );
    let before_sessions = session_count(&db);
    if supported {
        let (status, approved) = fx.approve(&desk, &plan).await;
        assert_eq!(status, StatusCode::OK, "{approved}");
    } else {
        fx.refuses_unstartable(&desk, &plan, agy).await;
        db.decide_pm_batch(
            &desk.project_id,
            plan["data"]["plan_id"].as_str().expect("plan id"),
            plan["data"]["plan_sha"].as_str().expect("plan sha"),
            true,
            |_, _| Ok(()),
        )
        .expect("load a plan approved on a supported host");
    }
    assert!(fx.af_calls("start").is_empty());

    fx.ok(
        Method::PATCH,
        "/api/settings",
        Some(json!({ "providers": { "agyReadOnlySandbox": false } })),
    )
    .await;
    assert!(
        !read_only_supported(Some(&fx.root.join("data")), agy),
        "agy read_only opt-in must stay off"
    );

    let view = fx
        .until_status(
            &desk,
            &[
                ("blocked", "waiting", Some("dependency")),
                ("follow", "needs_review", Some("result")),
            ],
        )
        .await;
    let follow = task(&view, "follow");
    let (status, answered) = fx
        .answer(
            &follow,
            json!({ "kind": "approval", "decision": "allow_once" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answered}");
    let view = fx
        .until_status(
            &desk,
            &[
                ("blocked", "needs_review", Some("provider_mcp_unsupported")),
                ("follow", "done", None),
            ],
        )
        .await;
    let blocked = task(&view, "blocked");
    let follow = task(&view, "follow");
    assert_eq!(blocked["status"], "needs_review", "{blocked}");
    assert_eq!(blocked["reason"], "provider_mcp_unsupported", "{blocked}");
    assert_eq!(blocked["canPause"], false, "{blocked}");
    assert_eq!(blocked["canResume"], false, "{blocked}");
    assert!(blocked["sessionId"].is_null(), "{blocked}");
    assert!(follow["sessionId"].is_string(), "{follow}");
    assert_eq!(session_count(&db), before_sessions + 1);
    assert!(!agy_log.exists(), "agy executed without read_only opt-in");

    let blocked_id = blocked["id"].as_str().expect("blocked id");
    let stored = db
        .get_pm_work_task(blocked_id)
        .expect("load blocked")
        .expect("blocked task");
    assert!(stored.plan_approved, "{stored:?}");
    assert_eq!(
        stored.slice.state,
        af_desk_db::SliceState::Approved,
        "{stored:?}"
    );
    assert!(stored.session_id.is_none(), "{stored:?}");
    assert!(stored.started_at.is_none(), "{stored:?}");
    assert!(stored.outbox.is_empty(), "{stored:?}");
    assert!(stored.turn.is_none(), "{stored:?}");

    fx.refused(
        Method::POST,
        &desk.action(&blocked, "resume"),
        None,
        (StatusCode::CONFLICT, "provider_mcp_unsupported"),
    )
    .await;

    assert!(task(&view, "blocked")["sessionId"].is_null(), "{view}");
    assert_eq!(session_count(&db), before_sessions + 1);
    assert!(!agy_log.exists(), "agy executed without read_only opt-in");
    assert!(
        fx.turns().iter().all(|turn| {
            !turn["prompt"]
                .as_str()
                .is_some_and(|p| p.contains("# blocked"))
        }),
        "blocked agy task started a provider turn"
    );
    assert!(fx.af_calls("start").is_empty());
}

#[tokio::test]
async fn existing_session_provider_loss_refuses_resume_and_preserves_pending_delivery() {
    let unsupported = SupportedProvider::Grok;
    assert!(
        !unsupported.supports_session_work_tools_mcp(),
        "grok must stay unsupported for session work tools MCP"
    );

    let fx = Fx::start("session-provider-loss").await;
    let grok_log = fx.root.join("logs/grok-exec.log");
    write_exec(
        &fx.root
            .join("bin")
            .join(unsupported.descriptor().binary_name),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexit 99\n",
            grok_log.display()
        ),
    );
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let db = fx
        .server
        .as_ref()
        .expect("server")
        .state()
        .db
        .clone()
        .expect("db");
    let turn_count = |session_id: &str| -> i64 {
        db.with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM turns WHERE session_id = ?1",
                [session_id],
                |row| row.get(0),
            )
            .map_err(af_desk_db::DbError::from)
        })
        .expect("count turns")
    };

    fx.rule_with(json!({ "when": "# failed", "fail": true }));
    fx.rule("# interrupted", json!([{ "hold": "int-turn" }]));
    fx.rule(
        "# queued",
        json!([work_tool(
            "submit_result",
            json!({ "title": "초안", "content": "draft" })
        )]),
    );
    let plan = fx
        .plan(
            &desk,
            json!([
                slice(
                    "failed",
                    "claude",
                    json!({ "completion": "human_approval" })
                ),
                slice(
                    "interrupted",
                    "claude",
                    json!({ "completion": "human_approval" })
                ),
                slice(
                    "queued",
                    "claude",
                    json!({ "completion": "human_approval" })
                ),
            ]),
        )
        .await;
    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    fx.held("int-turn").await;
    let running = fx
        .until(&desk, "interrupted session started", |view| {
            task(view, "interrupted")["sessionId"].is_string()
        })
        .await;
    let int_sid = task(&running, "interrupted")["sessionId"]
        .as_str()
        .expect("interrupted session id")
        .to_string();
    fx.ok(
        Method::POST,
        &format!("/api/sessions/{int_sid}/interrupt"),
        None,
    )
    .await;

    let ready = fx
        .until_status(
            &desk,
            &[
                ("failed", "failed", Some("turn_failed")),
                ("interrupted", "paused", Some("turn_interrupted")),
                ("queued", "needs_review", Some("result")),
            ],
        )
        .await;
    let failed_task = task(&ready, "failed");
    let queued_task = task(&ready, "queued");
    let failed_sid = failed_task["sessionId"]
        .as_str()
        .expect("failed session id")
        .to_string();
    let queued_sid = queued_task["sessionId"]
        .as_str()
        .expect("queued session id")
        .to_string();

    for sid in [&failed_sid, &int_sid, &queued_sid] {
        fx.ok(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "provider": unsupported.id(), "model": null })),
        )
        .await;
        assert_eq!(
            db.get_session(sid).expect("load session").provider,
            unsupported.id()
        );
    }

    let failed_turns_before = turn_count(&failed_sid);
    let int_turns_before = turn_count(&int_sid);
    let queued_turns_before = turn_count(&queued_sid);

    let after_switch = fx.tasks(&desk).await;
    let failed_after = task(&after_switch, "failed");
    let int_after = task(&after_switch, "interrupted");
    assert_eq!(failed_after["status"], "failed", "{failed_after}");
    assert_eq!(failed_after["reason"], "turn_failed", "{failed_after}");
    assert_eq!(failed_after["canResume"], false, "{failed_after}");
    assert_eq!(int_after["status"], "paused", "{int_after}");
    assert_eq!(int_after["reason"], "turn_interrupted", "{int_after}");
    assert_eq!(int_after["canResume"], false, "{int_after}");

    fx.refused(
        Method::POST,
        &desk.action(&failed_after, "resume"),
        None,
        (StatusCode::CONFLICT, "provider_mcp_unsupported"),
    )
    .await;
    fx.refused(
        Method::POST,
        &desk.action(&int_after, "resume"),
        None,
        (StatusCode::CONFLICT, "provider_mcp_unsupported"),
    )
    .await;

    let failed_stored = db
        .get_pm_work_task(failed_after["id"].as_str().expect("failed id"))
        .expect("load failed")
        .expect("failed task");
    let int_stored = db
        .get_pm_work_task(int_after["id"].as_str().expect("int id"))
        .expect("load interrupted")
        .expect("interrupted task");
    assert!(failed_stored.outbox.is_empty(), "{failed_stored:?}");
    assert!(int_stored.outbox.is_empty(), "{int_stored:?}");
    assert_eq!(
        failed_stored.turn.as_ref().map(|t| t.status.as_str()),
        Some("failed")
    );
    assert_eq!(
        int_stored.turn.as_ref().map(|t| t.status.as_str()),
        Some("interrupted")
    );
    assert_eq!(turn_count(&failed_sid), failed_turns_before);
    assert_eq!(turn_count(&int_sid), int_turns_before);
    assert!(!grok_log.exists(), "unsupported provider executed");

    let user_note = "이 문구는 유지해 주세요";
    let (status, answered) = fx
        .answer(
            &queued_task,
            json!({
                "kind": "approval",
                "decision": "deny",
                "message": user_note
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answered}");

    let queued_id = queued_task["id"].as_str().expect("queued id");
    let deadline = tokio::time::Instant::now() + Duration::from_millis(600);
    while tokio::time::Instant::now() < deadline {
        let current = db
            .get_pm_work_task(queued_id)
            .expect("load queued")
            .expect("queued task");
        if grok_log.exists()
            || turn_count(&queued_sid) != queued_turns_before
            || current.outbox.is_empty()
            || current.failure_code.is_some()
        {
            break;
        }
        tokio::time::sleep(POLL).await;
    }

    let queued_stored = db
        .get_pm_work_task(queued_id)
        .expect("load queued")
        .expect("queued task");
    assert!(!grok_log.exists(), "unsupported provider executed");
    assert_eq!(turn_count(&queued_sid), queued_turns_before);
    assert_eq!(queued_stored.outbox.len(), 1, "{queued_stored:?}");
    assert!(
        queued_stored.outbox[0].text.contains(user_note),
        "{queued_stored:?}"
    );
    assert!(queued_stored.failure_code.is_none(), "{queued_stored:?}");
    assert!(queued_stored.request.is_none(), "{queued_stored:?}");

    let settled = fx.tasks(&desk).await;
    let queued_after = task(&settled, "queued");
    assert_eq!(queued_after["status"], "needs_review", "{queued_after}");
    assert_eq!(
        queued_after["reason"], "provider_mcp_unsupported",
        "{queued_after}"
    );
    assert_eq!(queued_after["canPause"], false, "{queued_after}");
    assert_eq!(queued_after["canResume"], false, "{queued_after}");
    fx.refused(
        Method::POST,
        &desk.action(&queued_after, "resume"),
        None,
        (StatusCode::CONFLICT, "provider_mcp_unsupported"),
    )
    .await;
    assert!(fx.af_calls("start").is_empty());
}

#[tokio::test]
async fn mixed_checks_and_unsupported_human_plan_starts_nothing() {
    let unsupported = SupportedProvider::Grok;
    assert!(!unsupported.descriptor().capabilities.af_coding_delegation);
    assert!(!unsupported.supports_session_work_tools_mcp());

    let fx = Fx::start("mixed-checks-and-unsupported-human").await;
    let grok_log = fx.root.join("logs/grok-exec.log");
    write_exec(
        &fx.root
            .join("bin")
            .join(unsupported.descriptor().binary_name),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexit 99\n",
            grok_log.display()
        ),
    );
    fx.turn_on().await;
    let desk = fx.project("alpha").await;

    let plan = fx
        .plan(
            &desk,
            json!([
                slice(
                    "app",
                    "claude",
                    json!({
                        "kind": "dev",
                        "completion": "checks",
                        "ownedPaths": ["src/a.rs"],
                        "acceptanceCommand": "cargo test"
                    })
                ),
                slice(
                    "blocked",
                    unsupported.id(),
                    json!({ "completion": "human_approval" })
                ),
            ]),
        )
        .await;
    assert_eq!(
        plan["data"]["accepted"].as_array().map(Vec::len),
        Some(2),
        "{plan}"
    );
    fx.refuses_unstartable(&desk, &plan, unsupported).await;
    assert!(!grok_log.exists(), "unsupported provider executed");
}

#[tokio::test]
async fn blocked_run_cannot_be_resumed() {
    let fx = Fx::start("blocked-no-resume").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let plan = fx
        .plan(
            &desk,
            json!([
                slice(
                    "app",
                    "claude",
                    json!({
                        "kind": "dev",
                        "completion": "checks",
                        "ownedPaths": ["src/a.rs"],
                        "acceptanceCommand": "cargo test"
                    })
                ),
                slice("note", "claude", json!({ "completion": "human_approval" })),
            ]),
        )
        .await;
    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    let running = fx.until_status(&desk, &[("app", "running", None)]).await;
    let app = task(&running, "app");
    let app_id = app["id"].as_str().unwrap().to_string();
    fx.board(&desk, &app_id, "run-1", json!({ "card_state": "BLOCKED" }));
    let blocked = fx
        .until_status(&desk, &[("app", "needs_review", Some("run_blocked"))])
        .await;
    let blocked_app = task(&blocked, "app");
    assert_eq!(blocked_app["canResume"], false, "{blocked_app}");
    let (status, body) = fx
        .call(Method::POST, &desk.action(&blocked_app, "resume"), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "work_task_not_resumable", "{body}");
    assert!(fx.af_calls("resume").is_empty());
}

#[tokio::test]
async fn archived_parent_suppresses_notices_and_manages_run_failed_inbox() {
    let mut fx = Fx::start("archived-run-failed").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let other = fx.project("beta").await;
    let data_dir = fx.root.join("data");
    let db = fx
        .server
        .as_ref()
        .expect("server")
        .state()
        .db
        .clone()
        .expect("db");

    let provider = SupportedProvider::ALL
        .into_iter()
        .find(|p| read_only_supported(Some(&data_dir), *p))
        .expect("read-only provider")
        .id();
    let plan_id = "plan-2800";
    let plan_sha = "sha-2800";
    let mk_task = |slice_id: &str, title: &str, completion: WorkCompletion, index: u32| {
        let is_checks = completion == WorkCompletion::Checks;
        NewPmWorkTask {
            slice: NewPmSwarmSlice {
                slice_id: slice_id.to_string(),
                project_id: desk.project_id.clone(),
                mode: SliceMode::Plan,
                provenance: SliceProvenance::User,
                declared_owned_paths_json: if is_checks {
                    format!("[\"src/{slice_id}.rs\"]")
                } else {
                    "[]".to_string()
                },
                plan_id: Some(plan_id.to_string()),
                plan_sha: Some(plan_sha.to_string()),
                authorized_estop_epoch: 0,
                request_id: plan_slice_request_id(plan_id, slice_id, index),
                pinned_provider: provider.to_string(),
                pinned_model: "default".to_string(),
                pinned_effort: None,
            },
            completion,
            kind: Some(if is_checks { "dev" } else { "design" }.to_string()),
            title: Some(title.to_string()),
            depends_on: Vec::new(),
        }
    };
    let tasks = [
        mk_task("s-blocked", "막힌 작업", WorkCompletion::Checks, 0),
        mk_task("s-failed", "실패 작업", WorkCompletion::Checks, 1),
        mk_task("s-refused", "거절 작업", WorkCompletion::Checks, 2),
        mk_task("s-cancel", "취소 작업", WorkCompletion::Checks, 3),
        mk_task("s-done", "완료 작업", WorkCompletion::Checks, 4),
        mk_task("s-prefail", "이전 실패", WorkCompletion::Checks, 5),
        mk_task("s-turnfail", "세션 실패", WorkCompletion::HumanApproval, 6),
        mk_task("s-pblock", "제공자 막힘", WorkCompletion::Checks, 7),
    ];
    db.create_pm_work_plan(&PmWorkPlanInput {
        parent_session_id: &desk.pm,
        project_id: &desk.project_id,
        plan_id,
        plan_sha,
        body_json: "{}",
        tasks: &tasks,
    })
    .expect("create plan");
    db.decide_pm_batch(&desk.project_id, plan_id, plan_sha, true, |_, _| Ok(()))
        .expect("approve plan");
    for (sid, run_id) in [
        ("s-blocked", Some("run-blocked")),
        ("s-failed", Some("run-failed")),
        ("s-refused", None),
        ("s-cancel", Some("run-cancel")),
        ("s-done", Some("run-done")),
        ("s-prefail", Some("run-prefail")),
        ("s-pblock", Some("run-pblock")),
    ] {
        db.claim_pm_work_run(sid, &[]).expect("claim");
        if let Some(run_id) = run_id {
            db.record_pm_swarm_slice_run(sid, run_id)
                .expect("record run");
        }
    }
    let work_sid = db
        .start_pm_work_session("s-turnfail", &[], "세션 시작")
        .expect("start work session")
        .session_id
        .expect("work sid");
    let first_msg_key = db
        .get_pm_work_task("s-turnfail")
        .expect("get task")
        .expect("some")
        .outbox[0]
        .key
        .clone();
    db.finish_pm_work_message("s-turnfail", &first_msg_key)
        .expect("finish msg");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO turns (id, session_id, thread_id, status, started_at, completed_at) \
             VALUES ('turn-fail-1', ?1, 'thread-1', 'failed', '2026-12-27T01:00:00Z', '2026-12-27T01:01:00Z')",
            [&work_sid],
        )?;
        Ok(())
    })
    .expect("insert turn-fail-1");

    let apply_board = |dir: &Path, runs: Value, cards: Value, requests: Value, prs: Value| {
        let snapshot = json!({
            "schema": "af-board/1",
            "state_root": dir.display().to_string(),
            "global": { "hold": null, "roles": [] },
            "self": { "version": "2.0.0-alpha.2" },
            "projects": [{
                "id": desk.project_id,
                "path": desk.dir.display().to_string(),
                "kit": { "version": "2.0.0-alpha.2" },
                "board": {
                    "schema": "af-board/1",
                    "runs": runs,
                    "requests": requests,
                    "cards": cards,
                    "prs": prs,
                    "roles": [],
                    "scope": null,
                    "control": { "hold": null },
                    "project": { "id": desk.project_id },
                    "capacity": { "max_live_runs": 8, "counted": 1 }
                }
            }]
        });
        let applied = af_desk_db::ProjectionWriter::for_data_dir(dir)
            .apply_snapshot_json(&snapshot.to_string())
            .expect("apply snapshot");
        assert!(applied.is_complete(), "{applied:?}");
    };

    let wt = fx.root.join("wt").display().to_string();
    apply_board(
        &data_dir,
        json!([
            { "run": "run-prefail", "origin": "card:s-prefail", "desired": "paused", "card_state": "FAILED", "worktree": wt, "waiting": { "kind": "none" } },
            { "run": "run-blocked", "origin": "card:s-blocked", "desired": "live", "card_state": "WORKING", "worktree": wt, "waiting": { "kind": "none" } }
        ]),
        json!([
            { "key": "card:s-prefail", "origin": "card:s-prefail", "title": "PreFail", "provider": provider, "host": "host-1", "request_id": "req-prefail", "card_state": "FAILED", "run": "run-prefail" },
            { "key": "card:s-blocked", "origin": "card:s-blocked", "title": "Blocked", "provider": provider, "host": "host-1", "request_id": "req-blocked", "card_state": "WORKING", "run": "run-blocked" }
        ]),
        json!([]),
        json!([]),
    );

    let live_inbox = fx.ok(Method::GET, "/api/inbox", None).await;
    let run_failed_ids = |inbox: &Value| -> Vec<String> {
        inbox
            .as_array()
            .into_iter()
            .flatten()
            .filter(|item| item["kind"] == "run_failed")
            .filter_map(|item| item["id"].as_str().map(str::to_string))
            .collect()
    };
    assert!(
        run_failed_ids(&live_inbox).is_empty(),
        "live parent must not emit run_failed: {live_inbox:#}"
    );

    let fresh = fx
        .ok(
            Method::POST,
            &format!(
                "/api/orchestration/projects/{}/pm/start-fresh",
                desk.project_id
            ),
            Some(json!({ "provider": provider })),
        )
        .await;
    let pm_new = fresh["session"]["id"].as_str().expect("pm_new").to_string();
    assert_ne!(pm_new, desk.pm);
    assert_eq!(fresh["archivedSessionId"], desk.pm);

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO turns (id, session_id, thread_id, status, started_at, completed_at) \
             VALUES ('turn-fail-2', ?1, 'thread-1', 'failed', '2026-12-27T02:00:00Z', '2026-12-27T02:01:00Z')",
            [&work_sid],
        )?;
        Ok(())
    })
    .expect("insert turn-fail-2");

    apply_board(
        &data_dir,
        json!([
            { "run": "run-prefail", "origin": "card:s-prefail", "desired": "paused", "card_state": "FAILED", "worktree": wt, "waiting": { "kind": "none" } },
            { "run": "run-blocked", "origin": "card:s-blocked", "desired": "live", "card_state": "BLOCKED", "worktree": wt, "waiting": { "kind": "none" } },
            { "run": "run-failed", "origin": "card:s-failed", "desired": "paused", "card_state": "FAILED", "worktree": wt, "waiting": { "kind": "none" }, "completed_at": "2026-12-27T02:02:00Z" },
            { "run": "run-cancel", "origin": "card:s-cancel", "desired": "aborted", "card_state": "CANCELLED", "worktree": wt, "waiting": { "kind": "none" } },
            { "run": "run-done", "origin": "card:s-done", "desired": "done", "card_state": "DONE", "worktree": wt, "waiting": { "kind": "none" } }
        ]),
        json!([
            { "key": "card:s-prefail", "origin": "card:s-prefail", "title": "PreFail", "provider": provider, "host": "host-1", "request_id": "req-prefail", "card_state": "FAILED", "run": "run-prefail" },
            { "key": "card:s-blocked", "origin": "card:s-blocked", "title": "Blocked", "provider": provider, "host": "host-1", "request_id": "req-blocked", "card_state": "BLOCKED", "run": "run-blocked" },
            { "key": "card:s-failed", "origin": "card:s-failed", "title": "Failed", "provider": provider, "host": "host-1", "request_id": "req-failed", "card_state": "FAILED", "run": "run-failed" },
            { "key": "card:s-cancel", "origin": "card:s-cancel", "title": "Cancel", "provider": provider, "host": "host-1", "request_id": "req-cancel", "card_state": "CANCELLED", "run": "run-cancel" },
            { "key": "card:s-done", "origin": "card:s-done", "title": "Done", "provider": provider, "host": "host-1", "request_id": "req-done", "card_state": "DONE", "run": "run-done" }
        ]),
        json!([
            { "request_id": "s-refused", "origin": "card:s-refused", "state": "queued", "refused": "capacity" }
        ]),
        json!([
            { "run": "run-done", "sha": "abc", "url": "https://github.com/o/r/pull/1", "number": 1, "merged": false }
        ]),
    );

    let inbox = fx.ok(Method::GET, "/api/inbox", None).await;
    let mut got_ids = run_failed_ids(&inbox);
    got_ids.sort();
    let blocked_id = af_desk_db::work_run_failed_inbox_id(&desk.project_id, "s-blocked");
    let failed_id = af_desk_db::work_run_failed_inbox_id(&desk.project_id, "s-failed");
    let refused_id = af_desk_db::work_run_failed_inbox_id(&desk.project_id, "s-refused");
    let turnfail_id = af_desk_db::work_run_failed_inbox_id(&desk.project_id, "s-turnfail");
    let mut expected_ids = vec![
        blocked_id.clone(),
        failed_id.clone(),
        refused_id.clone(),
        turnfail_id.clone(),
    ];
    expected_ids.sort();
    assert_eq!(got_ids, expected_ids, "inbox: {inbox:#}");

    let item_for = |id: &str| -> &Value {
        inbox
            .as_array()
            .expect("array")
            .iter()
            .find(|item| item["id"] == id)
            .expect("item")
    };
    assert_eq!(item_for(&blocked_id)["sessionId"], desk.pm);
    assert_eq!(item_for(&blocked_id)["notify"], "failure");
    assert_eq!(item_for(&blocked_id)["priority"], "high");
    assert_eq!(
        item_for(&blocked_id)["resolution"]["af"]["reason"],
        "run_blocked"
    );
    assert_eq!(
        item_for(&failed_id)["resolution"]["af"]["reason"],
        "run_failed"
    );
    assert_eq!(
        item_for(&refused_id)["resolution"]["af"]["reason"],
        "start_failed"
    );
    assert_eq!(
        item_for(&turnfail_id)["resolution"]["af"]["reason"],
        "turn_failed"
    );

    let counts = fx.ok(Method::GET, "/api/inbox/counts", None).await;
    assert!(counts["open"].as_i64().unwrap_or(0) >= 4, "{counts}");
    let snapshot = fx.ok(Method::GET, "/api/snapshot", None).await;
    assert_eq!(run_failed_ids(&snapshot["inbox"]).len(), 4, "{snapshot:#}");
    let single = fx
        .ok(Method::GET, &format!("/api/inbox/{blocked_id}"), None)
        .await;
    assert_eq!(single["id"], blocked_id);

    let (status, resolved) = fx
        .call(
            Method::POST,
            &format!("/api/inbox/{blocked_id}/resolve"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{resolved}");
    assert_eq!(
        resolved["error"]["code"], "af_inbox_read_only",
        "{resolved}"
    );
    assert!(
        resolved["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("dismiss"),
        "{resolved}"
    );
    assert!(
        !resolved["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("unarchive"),
        "{resolved}"
    );

    let reader = fx.phone("mobile:readonly", &desk.project_id).await;
    let stranger = fx.phone("mobile:standard", &other.project_id).await;
    let owner_phone = fx.phone("mobile:standard", &desk.project_id).await;

    let (status, ro_denied) = fx
        .call_as(
            &reader,
            Method::POST,
            "/api/inbox/dismiss",
            Some(json!({ "id": blocked_id })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{ro_denied}");
    let (status, ro_restore) = fx
        .call_as(
            &reader,
            Method::POST,
            "/api/inbox/restore",
            Some(json!({ "id": blocked_id })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{ro_restore}");

    let (status, stranger_inbox) = fx.call_as(&stranger, Method::GET, "/api/inbox", None).await;
    assert_eq!(status, StatusCode::OK, "{stranger_inbox}");
    assert!(
        run_failed_ids(&stranger_inbox).is_empty(),
        "disallowed mobile saw run_failed: {stranger_inbox:#}"
    );
    let (status, stranger_get) = fx
        .call_as(
            &stranger,
            Method::GET,
            &format!("/api/inbox/{blocked_id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{stranger_get}");
    assert_eq!(
        stranger_get["error"]["code"], "inbox_item_not_found",
        "{stranger_get}"
    );
    let (status, stranger_dismiss) = fx
        .call_as(
            &stranger,
            Method::POST,
            "/api/inbox/dismiss",
            Some(json!({ "id": blocked_id })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{stranger_dismiss}");
    assert_eq!(stranger_dismiss["updated"], 0, "{stranger_dismiss}");
    assert_eq!(
        stranger_dismiss["skippedAfIds"],
        json!([blocked_id]),
        "{stranger_dismiss}"
    );
    let (status, stranger_restore) = fx
        .call_as(
            &stranger,
            Method::POST,
            "/api/inbox/restore",
            Some(json!({ "id": blocked_id })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{stranger_restore}");
    assert_eq!(stranger_restore["updated"], 0, "{stranger_restore}");
    assert_eq!(
        stranger_restore["skippedAfIds"],
        json!([blocked_id]),
        "{stranger_restore}"
    );

    let af_before =
        fx.af_calls("abort").len() + fx.af_calls("pause").len() + fx.af_calls("resume").len();
    let (status, dismissed) = fx
        .call_as(
            &owner_phone,
            Method::POST,
            "/api/inbox/dismiss",
            Some(json!({ "id": blocked_id })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{dismissed}");
    assert_eq!(dismissed["updated"], 1, "{dismissed}");
    assert_eq!(dismissed["skippedAfIds"], json!([]), "{dismissed}");
    assert_eq!(
        fx.af_calls("abort").len() + fx.af_calls("pause").len() + fx.af_calls("resume").len(),
        af_before
    );
    let (status, dismissed_again) = fx
        .call(
            Method::POST,
            "/api/inbox/dismiss",
            Some(json!({ "id": blocked_id })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{dismissed_again}");
    assert_eq!(dismissed_again["updated"], 0, "{dismissed_again}");
    assert_eq!(
        dismissed_again["skippedAfIds"],
        json!([blocked_id]),
        "{dismissed_again}"
    );

    let after_dismiss = fx.ok(Method::GET, "/api/inbox", None).await;
    assert!(!run_failed_ids(&after_dismiss).contains(&blocked_id));

    fx.restart().await;
    let after_restart = fx.ok(Method::GET, "/api/inbox", None).await;
    assert!(!run_failed_ids(&after_restart).contains(&blocked_id));
    assert!(run_failed_ids(&after_restart).contains(&failed_id));

    let (status, restored) = fx
        .call(
            Method::POST,
            "/api/inbox/restore",
            Some(json!({ "id": blocked_id })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{restored}");
    assert_eq!(restored["updated"], 1, "{restored}");
    assert_eq!(restored["skippedAfIds"], json!([]), "{restored}");
    let after_restore = fx.ok(Method::GET, "/api/inbox", None).await;
    assert!(run_failed_ids(&after_restore).contains(&blocked_id));

    let (status, restored_again) = fx
        .call(
            Method::POST,
            "/api/inbox/restore",
            Some(json!({ "id": blocked_id })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{restored_again}");
    assert_eq!(restored_again["updated"], 0, "{restored_again}");
    assert_eq!(
        restored_again["skippedAfIds"],
        json!([blocked_id]),
        "{restored_again}"
    );

    let (status, dismiss_turn) = fx
        .call(
            Method::POST,
            "/api/inbox/dismiss",
            Some(json!({ "id": turnfail_id })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{dismiss_turn}");
    assert_eq!(dismiss_turn["updated"], 1, "{dismiss_turn}");
    let db = fx
        .server
        .as_ref()
        .expect("server")
        .state()
        .db
        .clone()
        .expect("db");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO turns (id, session_id, thread_id, status, started_at, completed_at) \
             VALUES ('turn-fail-3', ?1, 'thread-1', 'failed', '2026-12-27T03:00:00Z', '2026-12-27T03:01:00Z')",
            [&work_sid],
        )?;
        Ok(())
    })
    .expect("insert turn-fail-3");
    let after_new_turn_fail = fx.ok(Method::GET, "/api/inbox", None).await;
    assert!(
        run_failed_ids(&after_new_turn_fail).contains(&turnfail_id),
        "new turn failure must reappear: {after_new_turn_fail:#}"
    );

    let pblock_id = af_desk_db::work_run_failed_inbox_id(&desk.project_id, "s-pblock");
    let apply_pblock_board = |dir: &Path, run_entry: Value, card_state: &str| {
        apply_board(
            dir,
            json!([
                { "run": "run-prefail", "origin": "card:s-prefail", "desired": "paused", "card_state": "FAILED", "worktree": wt, "waiting": { "kind": "none" } },
                { "run": "run-blocked", "origin": "card:s-blocked", "desired": "live", "card_state": "BLOCKED", "worktree": wt, "waiting": { "kind": "none" } },
                { "run": "run-failed", "origin": "card:s-failed", "desired": "paused", "card_state": "FAILED", "worktree": wt, "waiting": { "kind": "none" }, "completed_at": "2026-12-27T02:02:00Z" },
                { "run": "run-cancel", "origin": "card:s-cancel", "desired": "aborted", "card_state": "CANCELLED", "worktree": wt, "waiting": { "kind": "none" } },
                { "run": "run-done", "origin": "card:s-done", "desired": "done", "card_state": "DONE", "worktree": wt, "waiting": { "kind": "none" } },
                run_entry
            ]),
            json!([
                { "key": "card:s-prefail", "origin": "card:s-prefail", "title": "PreFail", "provider": provider, "host": "host-1", "request_id": "req-prefail", "card_state": "FAILED", "run": "run-prefail" },
                { "key": "card:s-blocked", "origin": "card:s-blocked", "title": "Blocked", "provider": provider, "host": "host-1", "request_id": "req-blocked", "card_state": "BLOCKED", "run": "run-blocked" },
                { "key": "card:s-failed", "origin": "card:s-failed", "title": "Failed", "provider": provider, "host": "host-1", "request_id": "req-failed", "card_state": "FAILED", "run": "run-failed" },
                { "key": "card:s-cancel", "origin": "card:s-cancel", "title": "Cancel", "provider": provider, "host": "host-1", "request_id": "req-cancel", "card_state": "CANCELLED", "run": "run-cancel" },
                { "key": "card:s-done", "origin": "card:s-done", "title": "Done", "provider": provider, "host": "host-1", "request_id": "req-done", "card_state": "DONE", "run": "run-done" },
                { "key": "card:s-pblock", "origin": "card:s-pblock", "title": "ProviderBlock", "provider": provider, "host": "host-1", "request_id": "req-pblock", "card_state": card_state, "run": "run-pblock" }
            ]),
            json!([
                { "request_id": "s-refused", "origin": "card:s-refused", "state": "queued", "refused": "capacity" }
            ]),
            json!([
                { "run": "run-done", "sha": "abc", "url": "https://github.com/o/r/pull/1", "number": 1, "merged": false }
            ]),
        );
    };
    apply_pblock_board(
        &data_dir,
        json!({
            "run": "run-pblock",
            "origin": "card:s-pblock",
            "desired": "live",
            "card_state": "IDLE",
            "worktree": wt,
            "attempt": { "task": "review", "n": 1 },
            "waiting": { "kind": "provider_backoff", "since": 10 },
            "provider_block": { "category": "auth", "exhausted": true, "retry_at": Value::Null, "error_seq": 42 }
        }),
        "IDLE",
    );
    let pblock_first_inbox = fx.ok(Method::GET, "/api/inbox", None).await;
    assert!(
        run_failed_ids(&pblock_first_inbox).contains(&pblock_id),
        "provider_block exhausted must emit run_failed: {pblock_first_inbox:#}"
    );
    let pblock_first_item = pblock_first_inbox
        .as_array()
        .expect("array")
        .iter()
        .find(|item| item["id"] == pblock_id)
        .expect("pblock item");
    assert_eq!(
        pblock_first_item["resolution"]["af"]["reason"], "run_blocked",
        "{pblock_first_item:#}"
    );
    let (status, dismiss_pblock) = fx
        .call(
            Method::POST,
            "/api/inbox/dismiss",
            Some(json!({ "id": pblock_id })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{dismiss_pblock}");
    assert_eq!(dismiss_pblock["updated"], 1, "{dismiss_pblock}");
    let after_pblock_dismiss = fx.ok(Method::GET, "/api/inbox", None).await;
    assert!(
        !run_failed_ids(&after_pblock_dismiss).contains(&pblock_id),
        "dismissed provider_block must be hidden: {after_pblock_dismiss:#}"
    );
    apply_pblock_board(
        &data_dir,
        json!({
            "run": "run-pblock",
            "origin": "card:s-pblock",
            "desired": "live",
            "card_state": "WORKING",
            "worktree": wt,
            "attempt": { "task": "review", "n": 1 },
            "waiting": { "kind": "none", "since": 11 },
            "provider_block": Value::Null
        }),
        "WORKING",
    );
    let after_pblock_clear = fx.ok(Method::GET, "/api/inbox", None).await;
    assert!(
        !run_failed_ids(&after_pblock_clear).contains(&pblock_id),
        "cleared provider_block must stay hidden: {after_pblock_clear:#}"
    );
    apply_pblock_board(
        &data_dir,
        json!({
            "run": "run-pblock",
            "origin": "card:s-pblock",
            "desired": "live",
            "card_state": "IDLE",
            "worktree": wt,
            "attempt": { "task": "review", "n": 1 },
            "waiting": { "kind": "provider_backoff", "since": 12 },
            "provider_block": { "category": "auth", "exhausted": true, "retry_at": Value::Null, "error_seq": 45 }
        }),
        "IDLE",
    );
    let after_pblock_recur = fx.ok(Method::GET, "/api/inbox", None).await;
    assert!(
        run_failed_ids(&after_pblock_recur).contains(&pblock_id),
        "provider_block recurring on same attempt with new error_seq must reappear: {after_pblock_recur:#}"
    );
    let (status, dismiss_pblock_again) = fx
        .call(
            Method::POST,
            "/api/inbox/dismiss",
            Some(json!({ "id": pblock_id })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{dismiss_pblock_again}");
    assert_eq!(dismiss_pblock_again["updated"], 1, "{dismiss_pblock_again}");
    let after_same_seq = fx.ok(Method::GET, "/api/inbox", None).await;
    assert!(
        !run_failed_ids(&after_same_seq).contains(&pblock_id),
        "dismissed provider_block with same error_seq must stay hidden: {after_same_seq:#}"
    );

    let (status, pm_unarchive) = fx
        .call(
            Method::POST,
            &format!("/api/sessions/{}/unarchive", desk.pm),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{pm_unarchive}");
    assert_eq!(
        pm_unarchive["error"]["code"], "role_session_archived",
        "{pm_unarchive}"
    );

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET archived_at = NULL, status = 'idle' WHERE id = ?1",
            [&desk.pm],
        )?;
        Ok(())
    })
    .expect("simulate unarchived parent in db");
    let after_unarchive = fx.ok(Method::GET, "/api/inbox", None).await;
    assert!(
        run_failed_ids(&after_unarchive).is_empty(),
        "{after_unarchive:#}"
    );
    db.set_session_archived(&desk.pm, true)
        .expect("rearchive parent");
    let after_rearchive = fx.ok(Method::GET, "/api/inbox", None).await;
    assert!(
        run_failed_ids(&after_rearchive).is_empty(),
        "rearchiving must not re-emit already seen failures: {after_rearchive:#}"
    );

    let pm_new_detail = fx
        .ok(Method::GET, &format!("/api/sessions/{pm_new}"), None)
        .await;
    let leaked = pm_new_detail["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|rec| rec["item"]["kind"] == "user_message")
        .filter_map(|rec| rec["item"]["input"]["text"].as_str())
        .any(|text| text.starts_with("[Worker transition] "));
    assert!(
        !leaked,
        "pm_new received transition notice: {pm_new_detail:#}"
    );
}

#[tokio::test]
async fn r2_run_failed_inbox_handles_resume_attempts_withdrawals_aliases_and_archive_edges() {
    let fx = Fx::start("r2-edges").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let data_dir = fx.root.join("data");
    let db = fx
        .server
        .as_ref()
        .expect("server")
        .state()
        .db
        .clone()
        .expect("db");
    let provider = SupportedProvider::ALL
        .into_iter()
        .find(|p| read_only_supported(Some(&data_dir), *p))
        .expect("read-only provider")
        .id();
    let plan_id = "plan-r2";
    let plan_sha = "sha-r2";
    let mk_task =
        |slice_id: &str, slice_ref: &str, title: &str, completion: WorkCompletion, index: u32| {
            let is_checks = completion == WorkCompletion::Checks;
            NewPmWorkTask {
                slice: NewPmSwarmSlice {
                    slice_id: slice_id.to_string(),
                    project_id: desk.project_id.clone(),
                    mode: SliceMode::Plan,
                    provenance: SliceProvenance::User,
                    declared_owned_paths_json: if is_checks {
                        format!("[\"src/{slice_ref}.rs\"]")
                    } else {
                        "[]".to_string()
                    },
                    plan_id: Some(plan_id.to_string()),
                    plan_sha: Some(plan_sha.to_string()),
                    authorized_estop_epoch: 0,
                    request_id: plan_slice_request_id(plan_id, slice_ref, index),
                    pinned_provider: provider.to_string(),
                    pinned_model: "default".to_string(),
                    pinned_effort: None,
                },
                completion,
                kind: Some(if is_checks { "dev" } else { "design" }.to_string()),
                title: Some(title.to_string()),
                depends_on: Vec::new(),
            }
        };
    let tasks = [
        mk_task("s-retry", "retry", "재시도 작업", WorkCompletion::Checks, 0),
        mk_task("s-dep", "dep", "후속 철회", WorkCompletion::Checks, 1),
        mk_task(
            "s-reqonly",
            "reqonly",
            "요청 번호 매칭",
            WorkCompletion::Checks,
            2,
        ),
        mk_task(
            "s-msg",
            "msg",
            "메시지 실패",
            WorkCompletion::HumanApproval,
            0,
        ),
        mk_task("s-old", "old", "구시도", WorkCompletion::HumanApproval, 0),
    ];
    db.create_pm_work_plan(&PmWorkPlanInput {
        parent_session_id: &desk.pm,
        project_id: &desk.project_id,
        plan_id,
        plan_sha,
        body_json: "{}",
        tasks: &tasks,
    })
    .expect("create plan");
    db.decide_pm_batch(&desk.project_id, plan_id, plan_sha, true, |_, _| Ok(()))
        .expect("approve plan");
    db.claim_pm_work_run("s-retry", &[]).expect("claim retry");
    db.record_pm_swarm_slice_run("s-retry", "run-r2")
        .expect("record run-r2");
    db.claim_pm_work_run("s-reqonly", &[])
        .expect("claim reqonly");
    db.transition_pm_swarm_slice(
        "s-reqonly",
        af_desk_db::SliceState::Submitting,
        af_desk_db::SliceState::Unknown,
    )
    .expect("reqonly unknown");
    let reqonly_id_key = db
        .get_pm_work_task("s-reqonly")
        .expect("get reqonly")
        .expect("reqonly")
        .slice
        .slice_id;
    db.transition_pm_swarm_slice(
        "s-dep",
        af_desk_db::SliceState::Approved,
        af_desk_db::SliceState::Withdrawn,
    )
    .expect("withdraw dependent slice");
    db.start_pm_work_session("s-msg", &[], "첫 메시지")
        .expect("start msg task");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE pm_swarm_slices SET failure_seen = 'previous' WHERE slice_id = 's-msg'",
            [],
        )?;
        Ok(())
    })
    .expect("seed previously seen failure");
    db.resume_pm_work_task("s-msg")
        .expect("resume before archive");
    let resumed = db
        .get_pm_work_task("s-msg")
        .expect("get s-msg")
        .expect("s-msg");
    assert!(resumed.failure_seen.is_none(), "{resumed:?}");
    db.fail_pm_work_message("s-msg").expect("fail msg task");
    db.start_pm_work_session("s-old", &[], "구시도 메시지")
        .expect("start old task");
    db.fail_pm_work_message("s-old").expect("fail old task");
    let old_v1_req = plan_slice_request_id(plan_id, "old", 1);
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO pm_swarm_slices (slice_id, project_id, mode, state, provenance, \
             declared_owned_paths_json, plan_id, plan_sha, authorized_estop_epoch, start_attempted, \
             request_id, pinned_provider, pinned_model, created_at, updated_at, executor, \
             completion_kind, task_kind, title, depends_on_json, parent_session_id, failure_code) \
             VALUES ('s-old-v1', ?1, 'plan', 'withdrawn', 'user', '[]', ?2, ?3, 0, 1, ?4, ?5, \
             'default', '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z', 'af_run', 'checks', 'dev', \
             '구시도 v1', '[]', ?6, 'composition_changed')",
            [
                desk.project_id.as_str(),
                plan_id,
                plan_sha,
                old_v1_req.as_str(),
                provider,
                desk.pm.as_str(),
            ],
        )?;
        Ok(())
    })
    .expect("insert newer attempt");

    let wt = fx.root.join("wt").display().to_string();
    let board_public_id = "public-alpha-alias";
    let apply_aliased_board = |attempt_n: u64, card_state: &str| {
        let snapshot = json!({
            "schema": "af-board/1",
            "state_root": data_dir.display().to_string(),
            "global": { "hold": null, "roles": [] },
            "self": { "version": "2.0.0-alpha.2" },
            "projects": [{
                "id": board_public_id,
                "path": desk.dir.display().to_string(),
                "kit": { "version": "2.0.0-alpha.2" },
                "board": {
                    "schema": "af-board/1",
                    "runs": [
                        {
                            "run": "run-r2",
                            "origin": "card:s-retry",
                            "desired": "paused",
                            "card_state": card_state,
                            "worktree": wt,
                            "waiting": { "kind": "none" },
                            "attempt": { "task": "t1", "n": attempt_n }
                        },
                        {
                            "run": "run-reqonly",
                            "request_id": reqonly_id_key,
                            "desired": "paused",
                            "card_state": card_state,
                            "worktree": wt,
                            "waiting": { "kind": "none" },
                            "attempt": { "task": "t1", "n": 1 }
                        }
                    ],
                    "requests": [],
                    "cards": [{
                        "key": "card:s-retry",
                        "origin": "card:s-retry",
                        "title": "Retry",
                        "provider": provider,
                        "host": "host-1",
                        "request_id": "req-r2",
                        "card_state": card_state,
                        "run": "run-r2"
                    }],
                    "prs": [],
                    "roles": [],
                    "scope": null,
                    "control": { "hold": null },
                    "project": { "id": board_public_id },
                    "capacity": { "max_live_runs": 8, "counted": 1 }
                }
            }]
        });
        let applied = af_desk_db::ProjectionWriter::for_data_dir(&data_dir)
            .apply_snapshot_json(&snapshot.to_string())
            .expect("apply snapshot");
        assert!(applied.is_complete(), "{applied:?}");
    };

    apply_aliased_board(1, "WORKING");
    db.set_session_archived(&desk.pm, true)
        .expect("archive parent");
    apply_aliased_board(1, "FAILED");
    db.set_session_archived(&desk.pm, true)
        .expect("duplicate archive must not hide post-archive failure");

    let run_failed_ids = |inbox: &Value| -> Vec<String> {
        inbox
            .as_array()
            .into_iter()
            .flatten()
            .filter(|item| item["kind"] == "run_failed")
            .filter_map(|item| item["id"].as_str().map(str::to_string))
            .collect()
    };
    let retry_id = af_desk_db::work_run_failed_inbox_id(board_public_id, "s-retry");
    let reqonly_inbox_id = af_desk_db::work_run_failed_inbox_id(board_public_id, "s-reqonly");
    let dep_id = af_desk_db::work_run_failed_inbox_id(board_public_id, "s-dep");
    let msg_id = af_desk_db::work_run_failed_inbox_id(board_public_id, "s-msg");
    let old_id = af_desk_db::work_run_failed_inbox_id(board_public_id, "s-old");

    let inbox = fx.ok(Method::GET, "/api/inbox", None).await;
    let ids = run_failed_ids(&inbox);
    assert!(
        ids.contains(&retry_id),
        "alias run_failed missing: {inbox:#}"
    );
    assert!(
        ids.contains(&reqonly_inbox_id),
        "request_id-only run_failed missing: {inbox:#}"
    );
    assert!(!ids.contains(&dep_id), "withdrawn dep leaked: {inbox:#}");
    assert!(
        !ids.contains(&msg_id),
        "pre-archive msg failure leaked: {inbox:#}"
    );
    assert!(
        !ids.contains(&old_id),
        "superseded attempt leaked: {inbox:#}"
    );

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE pm_swarm_slices SET failure_seen = NULL WHERE slice_id = 's-old'",
            [],
        )?;
        Ok(())
    })
    .expect("clear s-old failure_seen");
    let (status, old_dismiss) = fx
        .call(
            Method::POST,
            "/api/inbox/dismiss",
            Some(json!({ "id": old_id })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{old_dismiss}");
    assert_eq!(old_dismiss["updated"], 0, "{old_dismiss}");
    assert_eq!(
        old_dismiss["skippedAfIds"],
        json!([old_id]),
        "{old_dismiss}"
    );

    let (status, d1) = fx
        .call(
            Method::POST,
            "/api/inbox/dismiss",
            Some(json!({ "id": retry_id })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{d1}");
    assert_eq!(d1["updated"], 1, "{d1}");

    apply_aliased_board(2, "FAILED");
    let after_attempt2 = fx.ok(Method::GET, "/api/inbox", None).await;
    assert!(
        run_failed_ids(&after_attempt2).contains(&retry_id),
        "new board attempt.n must reappear: {after_attempt2:#}"
    );

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE pm_swarm_slices SET failure_seen = NULL WHERE slice_id = 's-msg'",
            [],
        )?;
        Ok(())
    })
    .expect("expose msg failure");
    assert!(run_failed_ids(&fx.ok(Method::GET, "/api/inbox", None).await).contains(&msg_id));
    let (status, dm) = fx
        .call(
            Method::POST,
            "/api/inbox/dismiss",
            Some(json!({ "id": msg_id })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{dm}");
    assert_eq!(dm["updated"], 1, "{dm}");
    db.resume_pm_work_task("s-msg")
        .expect_err("parent still archived");
    let stopped = db
        .get_pm_work_task("s-msg")
        .expect("get s-msg")
        .expect("s-msg");
    assert!(stopped.failure_seen.is_some(), "{stopped:?}");
    assert!(!run_failed_ids(&fx.ok(Method::GET, "/api/inbox", None).await).contains(&msg_id));

    db.archive_project(&desk.project_id)
        .expect("archive project");
    db.restore_registered_project(&desk.project_id)
        .expect("restore project");
    let after_restore_proj = fx.ok(Method::GET, "/api/inbox", None).await;
    assert!(
        run_failed_ids(&after_restore_proj).is_empty(),
        "project restore must not re-emit pre-archive failures: {after_restore_proj:#}"
    );

    apply_aliased_board(3, "FAILED");
    let after_new_fail = fx.ok(Method::GET, "/api/inbox", None).await;
    assert!(run_failed_ids(&after_new_fail).contains(&retry_id));
    fx.ok(
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "pmWorkTasks": false } })),
    )
    .await;
    let flag_off_inbox = fx.ok(Method::GET, "/api/inbox", None).await;
    assert!(
        run_failed_ids(&flag_off_inbox).is_empty(),
        "flag off must emit 0 run_failed: {flag_off_inbox:#}"
    );
    let (status, flag_off_dismiss) = fx
        .call(
            Method::POST,
            "/api/inbox/dismiss",
            Some(json!({ "id": retry_id })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{flag_off_dismiss}");
    assert_eq!(flag_off_dismiss["updated"], 0, "{flag_off_dismiss}");
    assert_eq!(
        flag_off_dismiss["skippedAfIds"],
        json!([retry_id]),
        "{flag_off_dismiss}"
    );
}

#[tokio::test]
async fn a_general_project_can_run_non_code_tasks_without_setup() {
    let fx = Fx::start("general").await;
    let created = fx
        .ok(
            Method::POST,
            "/api/projects/empty",
            Some(json!({
                "name": "campaign",
                "parentDir": fx.root.join("home"),
                "projectMode": "general"
            })),
        )
        .await;
    assert_eq!(created["project"]["isGitRepo"], false);
    let project_id = created["project"]["id"].as_str().unwrap();
    let role = fx
        .ok(
            Method::POST,
            "/api/sessions",
            Some(json!({ "projectId": project_id, "provider": "claude" })),
        )
        .await;
    assert_eq!(role["session"]["role"], "pm", "{role}");
    let desk = Desk {
        pm: role["session"]["id"].as_str().unwrap().to_string(),
        head: String::new(),
        project_id: project_id.to_string(),
        dir: created["project"]["path"].as_str().unwrap().into(),
    };
    for (task, content) in [("# one", "초안"), ("# two", "최종안")] {
        fx.rule(
            task,
            json!([work_tool(
                "submit_result",
                json!({ "title": "확인해 주세요", "content": content })
            )]),
        );
    }
    let plan = fx.plan(&desk, one_then_two()).await;
    assert_eq!(
        plan["data"]["accepted"].as_array().map(Vec::len),
        Some(2),
        "{plan}"
    );
    fx.until_status(
        &desk,
        &[
            ("one", "not_started", Some("plan_not_approved")),
            ("two", "not_started", Some("plan_not_approved")),
        ],
    )
    .await;
    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    for name in ["one", "two"] {
        let view = fx
            .until_status(&desk, &[(name, "needs_review", Some("result"))])
            .await;
        let (status, answered) = fx
            .answer(
                &task(&view, name),
                json!({ "kind": "approval", "decision": "allow_once" }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{answered}");
    }
    fx.until_status(&desk, &[("one", "done", None), ("two", "done", None)])
        .await;
    assert!(fx.af_calls("start").is_empty());
}

#[tokio::test]
async fn task_changes_wake_their_pm_once_and_a_restart_gathers_the_missed_ones() {
    let mut fx = Fx::start("wake-once").await;
    fx.gather_for(Duration::from_millis(300));
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let fails = |fx: &Fx, name: &str| {
        fx.rule_with(json!({ "when": format!("# {name}"), "steps": [], "fail": true }));
    };
    fails(&fx, "bad");
    fx.rule(
        "# good",
        json!([work_tool(
            "submit_result",
            json!({ "title": "보세요", "content": "결과" })
        )]),
    );
    fx.run_plan(
        &desk,
        json!([
            approval_task("bad", json!({})),
            approval_task("good", json!({}))
        ]),
    )
    .await;
    let view = fx
        .until_status(
            &desk,
            &[
                ("bad", "failed", Some("turn_failed")),
                ("good", "needs_review", Some("result")),
            ],
        )
        .await;
    let wakes = fx.woken(&desk, 1, "completed").await;
    assert!(
        wakes[0]
            .1
            .contains("[bad] status=failed reason=turn_failed"),
        "{wakes:#?}"
    );
    assert!(!wakes[0].1.contains("[good]"), "{wakes:#?}");

    let (status, answered) = fx
        .answer(
            &task(&view, "good"),
            json!({ "kind": "approval", "decision": "allow_once" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answered}");
    let wakes = fx.woken(&desk, 2, "completed").await;
    assert!(
        wakes[1].1.contains("plan over: done=1 failed=1"),
        "{wakes:#?}"
    );
    assert!(!wakes[1].1.contains("[bad]"), "{wakes:#?}");

    fx.gather_for(Duration::from_secs(60));
    fails(&fx, "late-a");
    fails(&fx, "late-b");
    fx.run_plan(
        &desk,
        json!([
            approval_task("late-a", json!({})),
            approval_task("late-b", json!({}))
        ]),
    )
    .await;
    fx.until_status(
        &desk,
        &[
            ("late-a", "failed", Some("turn_failed")),
            ("late-b", "failed", Some("turn_failed")),
        ],
    )
    .await;
    assert_eq!(fx.pm_wakes(&desk).len(), 2);
    fx.restart().await;
    fx.gather_for(Duration::from_millis(300));
    let wakes = fx.woken(&desk, 3, "completed").await;
    for part in ["[late-a]", "[late-b]", "plan over: done=0 failed=2"] {
        assert!(wakes[2].1.contains(part), "{wakes:#?}");
    }

    fx.rule("# auto-cut", json!([{ "hold": "auto-cut" }]));
    fx.run_plan(
        &desk,
        json!([
            approval_task("auto-cut", json!({})),
            approval_task("auto-next", json!({ "dependsOn": ["auto-cut"] }))
        ]),
    )
    .await;
    fx.held("auto-cut").await;
    let auto_view = fx
        .until(&desk, "auto-cut session started", |view| {
            task(view, "auto-cut")["sessionId"].is_string()
        })
        .await;
    let auto_task = task(&auto_view, "auto-cut");
    let auto_task_id = auto_task["id"].as_str().expect("auto-cut id").to_string();
    let auto_session = auto_task["sessionId"]
        .as_str()
        .expect("auto-cut session id")
        .to_string();
    let mut auto_blocker = Command::new("/bin/sleep")
        .arg("120")
        .spawn()
        .expect("another live process for auto-cut");
    fx.db()
        .with_conn(|conn| {
            Ok(conn.execute_batch(&format!(
                "INSERT INTO session_cli_processes (session_id, turn_id, cli_pid, cli_pgid, \
                 cli_start_time, unverified_at, created_at, updated_at) \
                 VALUES ('{0}', 'old', {1}, {1}, 'another start', 'now', 'now', 'now')",
                auto_session,
                auto_blocker.id()
            ))?)
        })
        .expect("insert unverified cli row");
    fx.restart().await;
    fx.gather_for(Duration::from_millis(300));
    fx.until_status(&desk, &[("auto-cut", "paused", Some("server_restarted"))])
        .await;
    let settled = fx.settled_wakes(&desk).await;
    let restart_state: String = fx
        .db()
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT state FROM session_restart_continues WHERE session_id = ?1",
                [&auto_session],
                |r| r.get(0),
            )?)
        })
        .expect("restart continue state");
    let wake_seen: Option<String> = fx
        .db()
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT wake_seen FROM pm_swarm_slices WHERE slice_id = ?1",
                [&auto_task_id],
                |r| r.get(0),
            )?)
        })
        .expect("wake_seen");
    fx.ok(
        Method::POST,
        &format!("/api/sessions/{auto_session}/interrupt"),
        None,
    )
    .await;
    let closed_state: (String, Option<String>) = fx
        .db()
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT state, reason FROM session_restart_continues WHERE session_id = ?1",
                [&auto_session],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .expect("closed restart continue state");
    let after_interrupt = fx.settled_wakes(&desk).await;
    auto_blocker.kill().expect("stop auto-cut blocker");
    auto_blocker.wait().expect("reap auto-cut blocker");
    fx.db()
        .with_conn(|conn| {
            Ok(conn.execute_batch(&format!(
                "DELETE FROM session_cli_processes WHERE session_id = '{auto_session}' AND turn_id = 'old'"
            ))?)
        })
        .expect("remove auto-cut blocker row");
    assert_eq!(restart_state, "pending");
    assert_eq!(settled.len(), 3, "{settled:#?}");
    assert!(
        !wake_seen.as_deref().is_some_and(
            |text| text.contains("server_restarted") || text.contains("turn_interrupted")
        ),
        "{wake_seen:?}"
    );
    assert_eq!(
        closed_state,
        ("closed".to_string(), Some("stopped".to_string()))
    );
    assert_eq!(after_interrupt.len(), 3, "{after_interrupt:#?}");

    fx.rule("# setting-cut", json!([{ "hold": "setting-cut" }]));
    fx.run_plan(
        &desk,
        json!([
            approval_task("setting-cut", json!({})),
            approval_task("setting-next", json!({ "dependsOn": ["setting-cut"] }))
        ]),
    )
    .await;
    fx.held("setting-cut").await;
    let setting_view = fx
        .until(&desk, "setting-cut session started", |view| {
            task(view, "setting-cut")["sessionId"].is_string()
        })
        .await;
    let setting_session = task(&setting_view, "setting-cut")["sessionId"]
        .as_str()
        .expect("setting-cut session id")
        .to_string();
    let mut setting_blocker = Command::new("/bin/sleep")
        .arg("120")
        .spawn()
        .expect("another live process for setting-cut");
    fx.db()
        .with_conn(|conn| {
            Ok(conn.execute_batch(&format!(
                "INSERT INTO session_cli_processes (session_id, turn_id, cli_pid, cli_pgid, \
                 cli_start_time, unverified_at, created_at, updated_at) \
                 VALUES ('{0}', 'old', {1}, {1}, 'another start', 'now', 'now', 'now')",
                setting_session,
                setting_blocker.id()
            ))?)
        })
        .expect("insert unverified cli row for setting-cut");
    fx.restart().await;
    fx.gather_for(Duration::from_millis(300));
    fx.until_status(
        &desk,
        &[("setting-cut", "paused", Some("server_restarted"))],
    )
    .await;
    let setting_pending_wakes = fx.settled_wakes(&desk).await;
    let setting_restart_state: String = fx
        .db()
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT state FROM session_restart_continues WHERE session_id = ?1",
                [&setting_session],
                |r| r.get(0),
            )?)
        })
        .expect("setting restart continue state");
    fx.ok(
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "continueAfterRestart": false } })),
    )
    .await;
    let setting_closed_state: (String, Option<String>) = fx
        .db()
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT state, reason FROM session_restart_continues WHERE session_id = ?1",
                [&setting_session],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .expect("setting closed restart continue state");
    setting_blocker.kill().expect("stop setting-cut blocker");
    setting_blocker.wait().expect("reap setting-cut blocker");
    fx.db()
        .with_conn(|conn| {
            Ok(conn.execute_batch(&format!(
                "DELETE FROM session_cli_processes WHERE session_id = '{setting_session}' AND turn_id = 'old'"
            ))?)
        })
        .expect("remove setting-cut blocker row");
    assert_eq!(setting_restart_state, "pending");
    assert_eq!(setting_pending_wakes.len(), 3, "{setting_pending_wakes:#?}");
    assert_eq!(
        setting_closed_state,
        ("closed".to_string(), Some("setting_off".to_string()))
    );
    let setting_wakes = fx.woken(&desk, 4, "completed").await;
    assert!(
        setting_wakes[3]
            .1
            .contains("[setting-cut] status=paused reason=server_restarted"),
        "{setting_wakes:#?}"
    );

    fx.rule("# cut", json!([{ "hold": "cut" }]));
    fx.run_plan(
        &desk,
        json!([
            approval_task("cut", json!({})),
            approval_task("next", json!({ "dependsOn": ["cut"] }))
        ]),
    )
    .await;
    fx.held("cut").await;
    fx.rule("오래 걸리는 일", json!([{ "hold": "pm" }]));
    fx.say(&desk.pm, "오래 걸리는 일").await;
    fx.held("pm").await;
    fx.ok(
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "continueAfterRestart": false } })),
    )
    .await;
    fx.restart().await;
    fx.gather_for(Duration::from_millis(300));
    fx.until_status(&desk, &[("cut", "paused", Some("server_restarted"))])
        .await;
    fx.woken(&desk, 4, "completed").await;
    fx.rule("이어서 해 줘", json!([]));
    fx.say(&desk.pm, "이어서 해 줘").await;
    let carried = fx.turn("이어서 해 줘").await;
    let prompt = carried["prompt"].as_str().expect("prompt");
    assert!(
        prompt.contains("[cut] status=paused reason=server_restarted"),
        "{prompt}"
    );
    fx.woken(&desk, 4, "completed").await;
}

#[tokio::test]
async fn a_failed_wake_about_failures_is_not_repeated_and_other_wakes_stop_at_six() {
    let fx = Fx::start("wake-limit").await;
    fx.gather_for(Duration::from_secs(60));
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    for failing in ["# bad", "[Worker transition]"] {
        fx.rule_with(json!({ "when": failing, "steps": [], "fail": true }));
    }
    fx.run_plan(
        &desk,
        json!([
            approval_task("next", json!({ "dependsOn": ["bad"] })),
            approval_task("bad", json!({}))
        ]),
    )
    .await;
    fx.until(&desk, "bad fails", |view| {
        task(view, "bad")["status"] == "failed"
    })
    .await;
    let change = |sql: String| {
        fx.db()
            .with_conn(|conn| Ok(conn.execute_batch(&sql)?))
            .expect("change what refuses the wake");
    };
    let mut other_cli = Command::new("/bin/sleep")
        .arg("120")
        .spawn()
        .expect("another live process");
    change(format!(
        "INSERT INTO session_cli_processes (session_id, turn_id, cli_pid, cli_pgid, \
         cli_start_time, unverified_at, created_at, updated_at) \
         VALUES ('{0}', 'old', {1}, {1}, 'another start', 'now', 'now', 'now')",
        desk.pm,
        other_cli.id()
    ));
    fx.gather_for(Duration::from_millis(100));
    let unverified = fx.settled_wakes(&desk).await;
    change(format!(
        "CREATE TRIGGER no_wake BEFORE INSERT ON items WHEN NEW.session_id = '{}' \
         BEGIN SELECT RAISE(ABORT, 'disk trouble'); END; DELETE FROM session_cli_processes",
        desk.pm
    ));
    other_cli.kill().expect("stop the other process");
    other_cli.wait().expect("reap the other process");
    let unwritten = fx.settled_wakes(&desk).await;
    assert_eq!((unverified, unwritten), (Vec::new(), Vec::new()));
    change("DROP TRIGGER no_wake".to_string());
    let wakes = fx.woken(&desk, 1, "failed").await;
    assert!(wakes[0].1.contains("[bad] status=failed"), "{wakes:#?}");
    fx.rule("어떻게 됐어", json!([]));
    fx.say(&desk.pm, "어떻게 됐어").await;
    let told = fx.turn("어떻게 됐어").await;
    let prompt = told["prompt"].as_str().expect("prompt");
    assert!(prompt.contains("[bad] status=failed"), "{prompt}");
    fx.woken(&desk, 1, "failed").await;

    fx.gather_for(Duration::from_secs(60));
    for name in ["left", "right"] {
        fx.rule(
            &format!("# {name}"),
            json!([work_tool(
                "submit_result",
                json!({ "title": "보세요", "content": "결과" })
            )]),
        );
    }
    fx.run_plan(
        &desk,
        json!([
            approval_task("left", json!({})),
            approval_task("right", json!({}))
        ]),
    )
    .await;
    let view = fx
        .until_status(
            &desk,
            &[
                ("left", "needs_review", Some("result")),
                ("right", "needs_review", Some("result")),
            ],
        )
        .await;
    for name in ["left", "right"] {
        let (status, answered) = fx
            .answer(
                &task(&view, name),
                json!({ "kind": "approval", "decision": "allow_once" }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{answered}");
    }
    let disabled = |ids: Value| json!({ "providers": { "disabled": ids } });
    fx.ok(
        Method::PATCH,
        "/api/settings",
        Some(disabled(json!(["claude"]))),
    )
    .await;
    fx.gather_for(Duration::from_millis(100));
    let wakes = fx.woken(&desk, 7, "failed").await;
    assert!(wakes[6].1.contains("provider_disabled"), "{wakes:#?}");

    fx.ok(Method::PATCH, "/api/settings", Some(disabled(json!([]))))
        .await;
    fx.rule("다 끝났어", json!([]));
    fx.say(&desk.pm, "다 끝났어").await;
    fx.turn("다 끝났어").await;
    fx.woken(&desk, 7, "failed").await;
}

fn speed_fleet(fx: &Fx, gather: Duration) {
    fx.server
        .as_ref()
        .expect("server")
        .orchestration()
        .fleet
        .with_projector(|projector| {
            *projector = FleetProjector::new(FleetProjectorConfig {
                active_interval: Duration::from_secs(1),
                idle_initial_backoff: Duration::from_secs(1),
                idle_max_backoff: Duration::from_secs(1),
                degraded_retry_interval: Duration::from_secs(1),
                ..projector.config()
            });
        });
    fx.gather_for(gather);
}

async fn wait_for_board_key(fx: &Fx, desk: &Desk, key: &str, present: bool) {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        let state = fx.db().pm_wake_state(&desk.pm).expect("PM wake state");
        if state.seen.contains(key) == present {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "expected {key} present={present}, found {:?}",
            state.seen
        );
        tokio::time::sleep(POLL).await;
    }
}

#[tokio::test]
async fn digest_seen_without_fleet_observation_is_cleared_before_refailure() {
    let fx = Fx::start("digest-without-fleet").await;
    speed_fleet(&fx, Duration::from_millis(250));
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    fx.run_plan(&desk, one_run(json!({"kind":"dev"}))).await;
    let view = fx
        .until(&desk, "app running", |v| {
            task(v, "app")["runId"].is_string()
        })
        .await;
    let app = task(&view, "app");
    let slice = app["id"].as_str().expect("slice");
    let run = app["runId"].as_str().expect("run");
    let key = format!("board:{slice}:needs_you:{run}");
    let publish = |raw: &str| {
        let tmp = fx.root.join("project-board.part");
        fs::write(&tmp, raw).expect("project board");
        fs::rename(tmp, fx.root.join("project-board.json")).expect("publish");
    };
    let board = |waiting: &str| {
        json!({"schema":"af-board/1","runs":[{
        "run":run,"origin":format!("card:{slice}"),"desired":"live","waiting":{"kind":waiting},"card_state":"WORKING"
    }],"requests":[],"prs":[]}).to_string()
    };
    publish(&board("none"));
    let db = fx.db();
    tokio::time::timeout(TIMEOUT, async {
        while db.get_board_epoch(&desk.project_id).expect("epoch") == 0 {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("healthy baseline");
    let epoch = db.get_board_epoch(&desk.project_id).expect("epoch");
    publish(r#"{"schema":"af-board/1","runs":["#);
    tokio::time::timeout(TIMEOUT, async {
        while !fx
            .server
            .as_ref()
            .expect("server")
            .orchestration()
            .fleet
            .with_projector(|p| {
                p.project_state(&desk.project_id)
                    .is_some_and(|s| s.consecutive_failures > 0)
            })
        {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("fleet poll rejected the truncated board");
    fx.board(
        &desk,
        slice,
        run,
        json!({"card_state":"WORKING","waiting":{"kind":"human"}}),
    );
    fx.rule("작업 상태 확인", json!([]));
    fx.say(&desk.pm, "작업 상태 확인").await;
    let turn = fx.turn("작업 상태 확인").await;
    assert!(
        turn["prompt"]
            .as_str()
            .expect("prompt")
            .contains("board=needs_you")
    );
    wait_for_board_key(&fx, &desk, &key, true).await;
    assert_eq!(db.get_board_epoch(&desk.project_id).expect("epoch"), epoch);
    assert!(fx.pm_wakes(&desk).is_empty());
    fx.board(
        &desk,
        slice,
        run,
        json!({"card_state":"WORKING","waiting":{"kind":"none"}}),
    );
    publish(&board("none"));
    wait_for_board_key(&fx, &desk, &key, false).await;
    assert!(fx.pm_wakes(&desk).is_empty());
    publish(&board("human"));
    let wakes = fx.woken(&desk, 1, "completed").await;
    assert!(
        wakes[0].1.contains("needs_you") && wakes[0].1.contains(run),
        "{wakes:?}"
    );
    wait_for_board_key(&fx, &desk, &key, true).await;
}

#[tokio::test]
async fn checks_failure_during_restart_wakes_pm_once_and_never_duplicates_on_second_restart() {
    let mut fx = Fx::start("checks-restart").await;
    speed_fleet(&fx, Duration::from_millis(300));
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    fx.rule("# follow", json!([{ "hold": "follow" }]));
    fx.run_plan(
        &desk,
        json!([
            slice(
                "app",
                "claude",
                json!({
                    "kind": "dev", "completion": "checks",
                    "ownedPaths": ["src/a.rs"], "acceptanceCommand": "cargo test"
                })
            ),
            approval_task("follow", json!({ "dependsOn": ["app"] })),
        ]),
    )
    .await;
    let started = fx
        .until(&desk, "app running with runId", |view| {
            task(view, "app")["status"] == "running" && task(view, "app")["runId"].is_string()
        })
        .await;
    let app_id = task(&started, "app")["id"]
        .as_str()
        .expect("app task id")
        .to_string();
    let run_id = task(&started, "app")["runId"]
        .as_str()
        .expect("app run id")
        .to_string();

    let project_board = fx.root.join("project-board.json");
    let project_board_part = fx.root.join("project-board.part");
    let all_board = fx.root.join("board.json");
    let all_board_part = fx.root.join("board.part");
    let write_project_board = |card_state: &str, desired: &str| {
        let board = json!({
            "schema": "af-board/1",
            "runs": [{
                "run": &run_id,
                "origin": format!("card:{app_id}"),
                "desired": desired,
                "waiting": { "kind": "none" },
                "card_state": card_state,
            }],
            "requests": [],
            "prs": [],
        });
        fs::write(&project_board_part, board.to_string()).expect("project board");
        fs::rename(&project_board_part, &project_board).expect("publish project board");
        let all = json!({
            "projects": [{
                "id": &desk.project_id,
                "board": {
                    "schema": "af-board/1",
                    "cards": [{
                        "key": format!("card:{app_id}"),
                        "origin": format!("card:{app_id}"),
                        "card_state": card_state,
                        "run": &run_id,
                    }],
                    "runs": [{
                        "run": &run_id,
                        "origin": format!("card:{app_id}"),
                        "desired": desired,
                        "waiting": { "kind": "none" },
                        "card_state": card_state,
                    }],
                    "requests": [],
                    "prs": [],
                },
            }],
        });
        fs::write(&all_board_part, all.to_string()).expect("all board");
        fs::rename(&all_board_part, &all_board).expect("publish all board");
    };
    let polled_path = fx.root.join("board-polled.log");
    let poll_count = || {
        fs::read_to_string(&polled_path)
            .unwrap_or_default()
            .lines()
            .filter(|line| *line == desk.project_id)
            .count()
    };

    write_project_board("WORKING", "live");
    tokio::time::timeout(TIMEOUT, async {
        while poll_count() == 0 {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("baseline poll");

    fx.server.take().expect("running").shutdown().await;
    write_project_board("FAILED", "paused");

    fx.boot().await;
    speed_fleet(&fx, Duration::from_millis(300));
    let wakes = fx.woken(&desk, 1, "completed").await;
    assert!(wakes[0].1.contains(&run_id), "{wakes:#?}");
    let expected_key = format!("board:{app_id}:blocked:{run_id}");
    wait_for_board_key(&fx, &desk, &expected_key, true).await;

    fx.restart().await;
    speed_fleet(&fx, Duration::from_millis(300));
    let polls_before = poll_count();
    tokio::time::timeout(TIMEOUT, async {
        while poll_count() < polls_before + 2 {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("polls after second restart");
    assert_eq!(fx.settled_wakes(&desk).await.len(), 1);

    write_project_board("WORKING", "live");
    wait_for_board_key(&fx, &desk, &expected_key, false).await;

    write_project_board("FAILED", "paused");
    let wakes = fx.woken(&desk, 2, "completed").await;
    assert!(wakes[1].1.contains(&run_id), "{wakes:#?}");

    write_project_board("WORKING", "live");
    wait_for_board_key(&fx, &desk, &expected_key, false).await;

    fx.ok(
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "continueAfterRestart": false } })),
    )
    .await;
    fx.rule("오래 걸리는 일", json!([{ "hold": "pm" }]));
    fx.say(&desk.pm, "오래 걸리는 일").await;
    fx.held("pm").await;
    fx.server.take().expect("running").shutdown().await;

    write_project_board("FAILED", "paused");
    let polls_before_resume = poll_count();
    fx.boot().await;
    speed_fleet(&fx, Duration::from_millis(300));
    fx.gather_for(Duration::from_secs(3));
    fx.rule("이어서 해 줘", json!([]));
    fx.say(&desk.pm, "이어서 해 줘").await;
    fx.turn("이어서 해 줘").await;
    tokio::time::timeout(TIMEOUT, async {
        while poll_count() < polls_before_resume + 2 {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("polls during section 30.9 resume");
    tokio::time::sleep(Duration::from_millis(3600)).await;
    let wakes_after_resume = fx.pm_wakes(&desk);
    assert_eq!(wakes_after_resume.len(), 2, "{wakes_after_resume:#?}");
    let wake_seen_after_resume: Option<String> = fx
        .db()
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT wake_seen FROM pm_swarm_slices WHERE slice_id = ?1",
                [&app_id],
                |r| r.get(0),
            )?)
        })
        .expect("wake_seen after section 30.9 resume");
    assert!(
        wake_seen_after_resume
            .as_deref()
            .is_some_and(|raw| raw.contains(&expected_key)),
        "{wake_seen_after_resume:?}"
    );

    write_project_board("WORKING", "live");
    wait_for_board_key(&fx, &desk, &expected_key, false).await;

    fx.gather_for(Duration::from_secs(4));
    let polls_before_window = poll_count();
    write_project_board("FAILED", "paused");
    tokio::time::timeout(TIMEOUT, async {
        loop {
            let buffered = fx
                .server
                .as_ref()
                .expect("server")
                .orchestration()
                .coalescer
                .with_coalescer(|c| c.buffered_project_count());
            if poll_count() >= polls_before_window + 1 && buffered > 0 {
                break;
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("failure entered coalescing window");

    let polls_before_recover = poll_count();
    write_project_board("WORKING", "live");
    tokio::time::timeout(TIMEOUT, async {
        while poll_count() < polls_before_recover + 2 {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("recovery polled inside coalescing window");
    let buffered_after_recovery = fx
        .server
        .as_ref()
        .expect("server")
        .orchestration()
        .coalescer
        .with_coalescer(|c| c.buffered_project_count());
    assert_eq!(buffered_after_recovery, 0);

    tokio::time::sleep(Duration::from_millis(4500)).await;
    let wakes_after_window = fx.pm_wakes(&desk);
    assert_eq!(wakes_after_window.len(), 2, "{wakes_after_window:#?}");
    let wake_seen_after_window: Option<String> = fx
        .db()
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT wake_seen FROM pm_swarm_slices WHERE slice_id = ?1",
                [&app_id],
                |r| r.get(0),
            )?)
        })
        .expect("wake_seen after expired in-window recovery");
    assert!(
        !wake_seen_after_window
            .as_deref()
            .is_some_and(|raw| raw.contains(&expected_key)),
        "{wake_seen_after_window:?}"
    );

    fx.gather_for(Duration::from_millis(300));
    write_project_board("FAILED", "paused");
    let wakes = fx.woken(&desk, 3, "completed").await;
    assert!(wakes[2].1.contains(&run_id), "{wakes:#?}");
    wait_for_board_key(&fx, &desk, &expected_key, true).await;

    write_project_board("WORKING", "live");
    wait_for_board_key(&fx, &desk, &expected_key, false).await;

    fx.server.take().expect("running").shutdown().await;
    write_project_board("FAILED", "paused");
    fx.rule("턴 대기 작업", json!([{ "hold": "hold-recover-refail" }]));
    fx.boot().await;
    speed_fleet(&fx, Duration::from_millis(300));
    fx.gather_for(Duration::from_secs(6));
    let polls_before_hold_fail = poll_count();
    tokio::time::timeout(TIMEOUT, async {
        while poll_count() < polls_before_hold_fail + 2 {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("initial failure polled before held turn");
    fx.say(&desk.pm, "턴 대기 작업").await;
    fx.held("hold-recover-refail").await;
    let db = fx.db();
    let held_turn = db
        .running_turn_id(&desk.pm)
        .expect("turn")
        .expect("held turn");
    let held_epoch = db.get_board_epoch(&desk.project_id).expect("held epoch");
    let claimed = || {
        db.with_conn(|conn| Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pm_board_wake_claims WHERE session_id=?1 AND turn_id=?2 AND wake_key=?3)",
        [&desk.pm,&held_turn,&expected_key],|row|row.get::<_,bool>(0))?)).expect("board claim")
    };
    assert!(claimed());

    let polls_before_hold_recover = poll_count();
    write_project_board("WORKING", "live");
    tokio::time::timeout(TIMEOUT, async {
        while poll_count() < polls_before_hold_recover + 2 {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("recovery polled during held PM turn");

    let polls_before_hold_refail = poll_count();
    write_project_board("FAILED", "paused");
    tokio::time::timeout(TIMEOUT, async {
        while poll_count() < polls_before_hold_refail + 2 {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("refailure polled during held PM turn");

    assert!(!claimed());
    db.claim_board_wake_keys(
        &desk.project_id,
        &desk.pm,
        &held_turn,
        Some(held_epoch),
        &[af_desk_db::pm_wake::PmWakeMark {
            task_id: app_id.clone(),
            keys: vec![expected_key.clone()],
        }],
    )
    .expect("delayed digest");
    assert!(!claimed());
    fx.release("hold-recover-refail");
    fx.turn("턴 대기 작업").await;

    let wakes = fx.woken(&desk, 4, "completed").await;
    assert!(wakes[3].1.contains(&run_id), "{wakes:#?}");
    wait_for_board_key(&fx, &desk, &expected_key, true).await;

    let done_with_pr = json!({
        "schema": "af-board/1",
        "runs": [{
            "run": &run_id,
            "origin": format!("card:{app_id}"),
            "desired": "done",
            "waiting": { "kind": "none" },
            "card_state": "CONFLICT",
        }],
        "requests": [],
        "prs": [{
            "run": &run_id,
            "sha": "abc122",
            "url": "https://example.invalid/pr/2",
            "number": 2,
            "merged": true,
        }, {
            "run": &run_id,
            "sha": "abc123",
            "url": "https://example.invalid/pr/1",
            "number": 1,
            "merged": false,
        }],
    });
    fs::write(&project_board_part, done_with_pr.to_string()).expect("project board done+pr");
    fs::rename(&project_board_part, &project_board).expect("publish project board done+pr");
    let done_all = json!({
        "projects": [{
            "id": &desk.project_id,
            "board": {
                "schema": "af-board/1",
                "cards": [{
                    "key": format!("card:{app_id}"),
                    "origin": format!("card:{app_id}"),
                    "card_state": "DONE",
                    "run": &run_id,
                }],
                "runs": [{
                    "run": &run_id,
                    "origin": format!("card:{app_id}"),
                    "desired": "done",
                    "waiting": { "kind": "none" },
                    "card_state": "DONE",
                }],
                "requests": [],
                "prs": done_with_pr["prs"],
            },
        }],
    });
    fs::write(&all_board_part, done_all.to_string()).expect("all board done+pr");
    fs::rename(&all_board_part, &all_board).expect("publish all board done+pr");
    let done_view = fx.until_status(&desk, &[("app", "done", None)]).await;
    let wakes = fx.woken(&desk, 5, "completed").await;
    assert!(wakes[4].1.contains("conflict+ready_to_merge"), "{wakes:#?}");
    for label in ["conflict", "ready_to_merge"] {
        wait_for_board_key(
            &fx,
            &desk,
            &format!("board:{app_id}:{label}:{run_id}"),
            true,
        )
        .await;
    }
    assert!(
        fx.server
            .as_ref()
            .expect("server")
            .state()
            .batch3_state
            .work_tasks()
            .is_run_done(&app_id),
        "Done run with open PR (ready_to_merge) must stay in finished cache"
    );
    let pauses_before = fx.af_calls("pause").len();
    fx.refused(
        Method::POST,
        &desk.action(&task(&done_view, "app"), "pause"),
        None,
        (StatusCode::CONFLICT, "task_already_done"),
    )
    .await;
    assert_eq!(fx.af_calls("pause").len(), pauses_before);
}

#[tokio::test]
async fn mixed_dev_and_non_dev_wakes_share_cap_six_and_track_pending_count_with_scope_isolation() {
    let mut fx = Fx::start("mixed-wake-cap").await;
    speed_fleet(&fx, Duration::from_millis(200));
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let other = fx.project("beta").await;

    let connect = async |port: u16| {
        let mut request = format!("ws://127.0.0.1:{port}/ws")
            .into_client_request()
            .expect("ws request");
        request.headers_mut().insert(
            "authorization",
            format!("Bearer {TEST_TOKEN}").parse().expect("header"),
        );
        let (mut socket, _) = tokio_tungstenite::connect_async(request).await.expect("ws");
        let hello = tokio::time::timeout(TIMEOUT, socket.next())
            .await
            .expect("ws hello timeout")
            .expect("ws open")
            .expect("ws hello");
        let frame: Value =
            serde_json::from_str(hello.to_text().expect("text")).expect("hello frame");
        assert_eq!(frame["type"], "hello");
        socket
    };
    let mut ws = connect(fx.port()).await;
    let ws_counts = async |ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<TcpStream>,
    >,
                           wanted: u64,
                           pm_id: &str| {
        let mut seen = Vec::new();
        tokio::time::timeout(TIMEOUT, async {
            while let Some(Ok(Message::Text(text))) = ws.next().await {
                let Ok(frame) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                for event in frame["events"].as_array().into_iter().flatten() {
                    if event["type"] == "session.updated"
                        && event["payload"]["session"]["id"] == pm_id
                        && let Some(count) =
                            event["payload"]["session"]["pmPendingWakeCount"].as_u64()
                    {
                        seen.push(count);
                        if count == wanted {
                            return seen.clone();
                        }
                    }
                }
            }
            panic!("ws closed before pmPendingWakeCount={wanted}, seen={seen:?}");
        })
        .await
        .unwrap_or_else(|_| {
            panic!("timed out waiting for ws pmPendingWakeCount={wanted}, seen={seen:?}")
        })
    };

    fx.rule_with(json!({ "when": "# nd-1", "steps": [], "fail": true }));
    for held_name in ["nd-2", "nd-3", "late-nd"] {
        fx.rule_with(json!({
            "when": format!("# {held_name}"),
            "steps": [{ "hold": held_name }],
            "fail": true,
        }));
    }
    fx.run_plan(
        &desk,
        json!([
            slice(
                "d1",
                "claude",
                json!({
                    "kind": "dev", "completion": "checks",
                    "ownedPaths": ["src/d1.rs"], "acceptanceCommand": "cargo test"
                })
            ),
            approval_task("nd-1", json!({})),
            approval_task("nd-2", json!({})),
            approval_task("nd-3", json!({})),
            approval_task("late-nd", json!({})),
            approval_task("late-nd-next", json!({ "dependsOn": ["late-nd"] })),
        ]),
    )
    .await;
    let d1_view = fx
        .until(&desk, "d1 running with runId and nd-1 failed", |view| {
            task(view, "d1")["runId"].is_string()
                && task(view, "nd-1")["status"] == "failed"
                && task(view, "nd-1")["sessionId"].is_string()
        })
        .await;
    let d1_id = task(&d1_view, "d1")["id"]
        .as_str()
        .expect("d1 id")
        .to_string();
    let d1_run = task(&d1_view, "d1")["runId"]
        .as_str()
        .expect("d1 runId")
        .to_string();
    let worker_sid = task(&d1_view, "nd-1")["sessionId"]
        .as_str()
        .expect("nd-1 sessionId")
        .to_string();
    fx.held("nd-2").await;
    fx.held("nd-3").await;
    fx.held("late-nd").await;
    fx.woken(&desk, 1, "completed").await;
    fx.release("nd-2");
    fx.until_status(&desk, &[("nd-2", "failed", Some("turn_failed"))])
        .await;
    fx.woken(&desk, 2, "completed").await;
    fx.release("nd-3");
    fx.until_status(&desk, &[("nd-3", "failed", Some("turn_failed"))])
        .await;
    fx.woken(&desk, 3, "completed").await;

    let project_board = fx.root.join("project-board.json");
    let project_board_part = fx.root.join("project-board.part");
    let write_runs = |runs: &[(&str, &str, &str)]| {
        let list: Vec<Value> = runs
            .iter()
            .map(|(run, origin, state)| {
                json!({
                    "run": run,
                    "origin": origin,
                    "desired": if *state == "FAILED" { "paused" } else { "live" },
                    "waiting": { "kind": "none" },
                    "card_state": state,
                })
            })
            .collect();
        let board = json!({
            "schema": "af-board/1",
            "runs": list,
            "requests": [],
            "prs": [],
        });
        fs::write(&project_board_part, board.to_string()).expect("project board");
        fs::rename(&project_board_part, &project_board).expect("publish project board");
    };
    let polled_path = fx.root.join("board-polled.log");
    let poll_count = || {
        fs::read_to_string(&polled_path)
            .unwrap_or_default()
            .lines()
            .filter(|line| *line == desk.project_id)
            .count()
    };

    let d1_origin = format!("card:{d1_id}");
    write_runs(&[
        (&d1_run, &d1_origin, "WORKING"),
        ("run-d2", "card:run-d2", "WORKING"),
        ("run-d3", "card:run-d3", "WORKING"),
        ("run-d4", "card:run-d4", "WORKING"),
    ]);
    tokio::time::timeout(TIMEOUT, async {
        while poll_count() == 0 {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("initial dev board poll");

    for (idx, failed) in [
        (
            4usize,
            vec![
                (d1_run.as_str(), d1_origin.as_str(), "FAILED"),
                ("run-d2", "card:run-d2", "WORKING"),
                ("run-d3", "card:run-d3", "WORKING"),
                ("run-d4", "card:run-d4", "WORKING"),
            ],
        ),
        (
            5usize,
            vec![
                (d1_run.as_str(), d1_origin.as_str(), "FAILED"),
                ("run-d2", "card:run-d2", "FAILED"),
                ("run-d3", "card:run-d3", "WORKING"),
                ("run-d4", "card:run-d4", "WORKING"),
            ],
        ),
        (
            6usize,
            vec![
                (d1_run.as_str(), d1_origin.as_str(), "FAILED"),
                ("run-d2", "card:run-d2", "FAILED"),
                ("run-d3", "card:run-d3", "FAILED"),
                ("run-d4", "card:run-d4", "WORKING"),
            ],
        ),
    ] {
        write_runs(&failed);
        fx.woken(&desk, idx, "completed").await;
    }

    let find_session = |arr: &Value, sid: &str| -> Option<Value> {
        arr.as_array()
            .into_iter()
            .flatten()
            .find(|s| s["id"] == sid)
            .cloned()
    };
    let check_pending = async |fx: &Fx, expected: u64| {
        let detail = fx
            .ok(Method::GET, &format!("/api/sessions/{}", desk.pm), None)
            .await;
        assert_eq!(
            detail["session"]["pmPendingWakeCount"],
            json!(expected),
            "{detail}"
        );
        let worker_detail = fx
            .ok(Method::GET, &format!("/api/sessions/{worker_sid}"), None)
            .await;
        assert!(
            worker_detail["session"].get("pmPendingWakeCount").is_none(),
            "{worker_detail}"
        );
        let list = fx
            .ok(
                Method::GET,
                &format!("/api/sessions?projectId={}", desk.project_id),
                None,
            )
            .await;
        let listed = find_session(&list, &desk.pm).expect("pm in /api/sessions");
        assert_eq!(listed["pmPendingWakeCount"], json!(expected), "{listed}");
        let listed_worker = find_session(&list, &worker_sid).expect("worker in /api/sessions");
        assert!(
            listed_worker.get("pmPendingWakeCount").is_none(),
            "{listed_worker}"
        );
        let snap = fx.ok(Method::GET, "/api/snapshot", None).await;
        let snapped = find_session(&snap["sessions"], &desk.pm).expect("pm in /api/snapshot");
        assert_eq!(snapped["pmPendingWakeCount"], json!(expected), "{snapped}");
        let orch_status = fx
            .ok(
                Method::GET,
                &format!("/api/orchestration/projects/{}/status", desk.project_id),
                None,
            )
            .await;
        let status_pm =
            find_session(&orch_status["sessions"], &desk.pm).expect("pm in project status");
        assert_eq!(
            status_pm["pmPendingWakeCount"],
            json!(expected),
            "{status_pm}"
        );
        let status_worker =
            find_session(&orch_status["sessions"], &worker_sid).expect("worker in project status");
        assert!(
            status_worker.get("pmPendingWakeCount").is_none(),
            "{status_worker}"
        );
    };
    check_pending(&fx, 0).await;

    write_runs(&[
        (&d1_run, &d1_origin, "FAILED"),
        ("run-d2", "card:run-d2", "FAILED"),
        ("run-d3", "card:run-d3", "FAILED"),
        ("run-d4", "card:run-d4", "FAILED"),
    ]);
    ws_counts(&mut ws, 1, &desk.pm).await;
    assert_eq!(fx.settled_wakes(&desk).await.len(), 6);
    check_pending(&fx, 1).await;

    write_runs(&[
        (&d1_run, &d1_origin, "WORKING"),
        ("run-d2", "card:run-d2", "FAILED"),
        ("run-d3", "card:run-d3", "FAILED"),
        ("run-d4", "card:run-d4", "WORKING"),
    ]);
    ws_counts(&mut ws, 0, &desk.pm).await;
    check_pending(&fx, 0).await;
    let d1_key = format!("board:{d1_id}:blocked:{d1_run}");
    wait_for_board_key(&fx, &desk, &d1_key, false).await;
    write_runs(&[
        (&d1_run, &d1_origin, "FAILED"),
        ("run-d2", "card:run-d2", "FAILED"),
        ("run-d3", "card:run-d3", "FAILED"),
        ("run-d4", "card:run-d4", "WORKING"),
    ]);
    ws_counts(&mut ws, 1, &desk.pm).await;
    check_pending(&fx, 1).await;
    fx.release("late-nd");
    fx.until_status(&desk, &[("late-nd", "failed", Some("turn_failed"))])
        .await;
    ws_counts(&mut ws, 2, &desk.pm).await;
    assert_eq!(fx.settled_wakes(&desk).await.len(), 6);
    check_pending(&fx, 2).await;

    fx.restart().await;
    speed_fleet(&fx, Duration::from_millis(200));
    let polls_before = poll_count();
    tokio::time::timeout(TIMEOUT, async {
        while poll_count() < polls_before + 2 {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("polls after restart while capped");
    assert_eq!(fx.settled_wakes(&desk).await.len(), 6);
    check_pending(&fx, 2).await;

    let alpha_std = fx.phone("mobile:standard", &desk.project_id).await;
    let alpha_ro = fx.phone("mobile:readonly", &desk.project_id).await;
    for token in [&alpha_std, &alpha_ro] {
        let (status, body) = fx
            .call_as(
                token,
                Method::GET,
                &format!("/api/sessions/{}", desk.pm),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["session"]["pmPendingWakeCount"], json!(2), "{body}");
        let (list_status, list) = fx.call_as(token, Method::GET, "/api/sessions", None).await;
        assert_eq!(list_status, StatusCode::OK);
        let listed = find_session(&list, &desk.pm).expect("allowed pm in /api/sessions");
        assert_eq!(listed["pmPendingWakeCount"], json!(2), "{listed}");
        let (snap_status, snap) = fx.call_as(token, Method::GET, "/api/snapshot", None).await;
        assert_eq!(snap_status, StatusCode::OK);
        let snapped =
            find_session(&snap["sessions"], &desk.pm).expect("allowed pm in /api/snapshot");
        assert_eq!(snapped["pmPendingWakeCount"], json!(2), "{snapped}");
    }

    let stranger_std = fx.phone("mobile:standard", &other.project_id).await;
    let stranger_ro = fx.phone("mobile:readonly", &other.project_id).await;
    for token in [&stranger_std, &stranger_ro] {
        let (status, _) = fx
            .call_as(
                token,
                Method::GET,
                &format!("/api/sessions/{}", desk.pm),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (list_status, list) = fx.call_as(token, Method::GET, "/api/sessions", None).await;
        assert_eq!(list_status, StatusCode::OK);
        assert!(find_session(&list, &desk.pm).is_none(), "{list}");
        let (snap_status, snap) = fx.call_as(token, Method::GET, "/api/snapshot", None).await;
        assert_eq!(snap_status, StatusCode::OK);
        assert!(
            find_session(&snap["sessions"], &desk.pm).is_none(),
            "{snap}"
        );
    }

    use af_desk_db::write_sessions::TurnOrigin;
    let mut reset_ws = connect(fx.port()).await;
    let busy = fx
        .db()
        .append_session_turn_message(
            &desk.pm,
            "messages",
            &json!({"text":"상태 점검"}),
            TurnOrigin::Host,
        )
        .expect("host turn");
    assert_eq!(busy["status"], "running");
    assert_eq!(
        fx.db().pm_wake_readiness(&desk.pm, false).expect("busy PM"),
        af_desk_db::pm_wake::PmWakeReadiness::Blocked
    );
    assert!(
        !fx.db()
            .record_pm_pending_wake_keys(&desk.pm, &["busy".to_string()])
            .expect("defer while active")
    );
    let queued = fx
        .db()
        .append_session_turn_message(
            &desk.pm,
            "messages",
            &json!({"text":"취소할 메시지"}),
            TurnOrigin::Owner,
        )
        .expect("queue owner input");
    assert_eq!(queued["status"], "queued");
    check_pending(&fx, 2).await;
    fx.db()
        .change_queued_owner_turn_checked(&desk.pm, queued["turnId"].as_str().unwrap(), None, true)
        .expect("delete queued input");
    check_pending(&fx, 2).await;
    fx.db()
        .claim_board_wake_keys(
            &desk.project_id,
            &desk.pm,
            busy["turnId"].as_str().unwrap(),
            None,
            &[af_desk_db::pm_wake::PmWakeMark {
                task_id: d1_id.clone(),
                keys: vec![d1_key.clone()],
            }],
        )
        .expect("pending board key carried by active turn");
    fx.db()
        .complete_session_turn(
            &desk.pm,
            busy["threadId"].as_str().unwrap(),
            busy["turnId"].as_str().unwrap(),
            "확인",
            None,
            None,
        )
        .expect("complete host turn");
    ws_counts(&mut reset_ws, 1, &desk.pm).await;
    wait_for_board_key(&fx, &desk, &d1_key, true).await;
    check_pending(&fx, 1).await;
    let queued_id = "q-owner-reset-5112";
    let queued_at = chrono::Utc::now().to_rfc3339();
    let queued_input = json!({ "text": "대기열 확인했어", "attachments": [] }).to_string();
    fx.db()
        .with_conn(|conn| {
            conn.execute_batch(&format!(
                "INSERT INTO queued_messages (session_id, id, input, sender, created_at) \
                 VALUES ('{}', '{queued_id}', '{queued_input}', 'user', '{queued_at}')",
                desk.pm
            ))?;
            Ok(())
        })
        .expect("seed queued owner message");
    let snapshot = match fx
        .db()
        .peek_next_queued_message_for_drain(&desk.pm)
        .expect("peek queued")
    {
        af_desk_db::write_sessions::PeekQueuedMessageOutcome::Ready(row) => row,
        other => panic!(
            "expected ready queued message, got {:?}",
            std::mem::discriminant(&other)
        ),
    };
    let promoted = fx
        .db()
        .promote_queued_message_to_turn_for_drain(
            af_desk_db::write_sessions::PromoteQueuedMessageParams {
                session_id: &desk.pm,
                snapshot: &snapshot,
                connected_standard_device_ids: &HashSet::new(),
                queued_prov_key_prefix: "queued_turn_prov:test:",
                queued_prov_value: "owner",
                mark_owner_origin: true,
                effort_patch: &af_desk_db::write_sessions::TurnEffortPatch::Unchanged,
                service_tier_patch: &af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged,
            },
        )
        .expect("promote queued owner message");
    let af_desk_db::write_sessions::PromoteQueuedOutcome::Promoted((thread, turn, _, _)) = promoted
    else {
        panic!("expected Promoted");
    };
    fx.server
        .as_ref()
        .expect("server")
        .state()
        .batch4_state
        .notify_db_changed();
    ws_counts(&mut reset_ws, 0, &desk.pm).await;
    let flag_left: bool = fx
        .db()
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM desk_flags WHERE key = ?1)",
                [format!("pm_pending_wake_keys:{}", desk.pm)],
                |r| r.get(0),
            )?)
        })
        .expect("check pending wake flag cleared");
    assert!(!flag_left);
    wait_for_board_key(&fx, &desk, &d1_key, true).await;
    let after_reset = fx
        .ok(Method::GET, &format!("/api/sessions/{}", desk.pm), None)
        .await;
    assert_eq!(
        after_reset["session"]["pmPendingWakeCount"],
        json!(0),
        "{after_reset}"
    );
    fx.db()
        .complete_session_turn(&desk.pm, &thread, &turn, "확인", None, None)
        .expect("complete promoted turn");

    fx.db()
        .with_conn(|conn| {
            conn.execute_batch(&format!(
                "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) \
                 VALUES ('pm_pending_wake_keys:{}', '[\"direct-reset\"]', 0)",
                desk.pm
            ))?;
            Ok(())
        })
        .expect("seed pending wake key for direct user message reset");
    fx.rule("직접 확인했어", json!([]));
    let mut say_ws = connect(fx.port()).await;
    fx.say(&desk.pm, "직접 확인했어").await;
    ws_counts(&mut say_ws, 0, &desk.pm).await;
    let direct_flag_left: bool = fx
        .db()
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM desk_flags WHERE key = ?1)",
                [format!("pm_pending_wake_keys:{}", desk.pm)],
                |r| r.get(0),
            )?)
        })
        .expect("check pending wake flag cleared after direct message");
    assert!(!direct_flag_left);
    let after_say = fx
        .ok(Method::GET, &format!("/api/sessions/{}", desk.pm), None)
        .await;
    assert_eq!(
        after_say["session"]["pmPendingWakeCount"],
        json!(0),
        "{after_say}"
    );
}

#[tokio::test]
async fn skill_evidence_projects_matching_turns_aliases_and_mixed_failures() {
    let fx = Fx::start("skill-evidence").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    fx.rule(
        "# one",
        json!([work_tool(
            "submit_result",
            json!({ "title": "결과", "content": "완료" })
        )]),
    );
    let plan = fx.plan(&desk, one_then_two()).await;
    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    let view = fx
        .until_status(
            &desk,
            &[
                ("one", "needs_review", Some("result")),
                ("two", "waiting", Some("dependency")),
            ],
        )
        .await;
    let one = task(&view, "one");
    let task_id = one["id"].as_str().expect("task id").to_string();
    let session_id = one["sessionId"].as_str().expect("session id").to_string();
    let db = DeskDb::open(&fx.root.join("data/agentflow.db"), None).expect("server db");
    let turn_id: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT id FROM turns WHERE session_id = ?1 ORDER BY started_at DESC LIMIT 1",
                [&session_id],
                |r| r.get(0),
            )?)
        })
        .expect("turn id");
    let detail_path = format!("{}/{task_id}", desk.tasks_path());

    let clear_events = |db: &DeskDb, sid: &str| {
        db.with_conn(|conn| {
            conn.execute(
                "DELETE FROM events WHERE session_id = ?1 AND type = 'provider.model_telemetry'",
                [sid],
            )?;
            Ok(())
        })
        .expect("clear telemetry");
    };
    let make_payload = |sid: &str, pid: &str, tid: &str, extra_skill: Option<Value>| {
        let mut skills = vec![json!({
            "slug": "alpha-skill",
            "status": "delivered",
            "deliveryChannel": "mcp",
        })];
        if let Some(extra) = extra_skill {
            skills.push(extra);
        }
        json!({
            "scope": "session",
            "sessionId": sid,
            "projectId": pid,
            "turnId": tid,
            "skillObservation": {
                "schema": 1,
                "latestAttemptSeq": 1,
                "attempts": [{
                    "attemptSeq": 1,
                    "attemptOutcome": "completed",
                    "provider": "claude",
                    "skillTransport": "host",
                    "promptDispatched": true,
                    "catalogAttached": true,
                    "catalogStatus": "delivered",
                    "catalog": {
                        "status": "delivered",
                        "bodyDeliveredAllowedCount": 1,
                        "skills": [{
                            "skillId": "alpha-skill",
                            "status": "delivered",
                            "bodyStatus": "delivered",
                            "source": "desk",
                            "version": "1.0.0",
                            "approvalVersion": 1,
                            "bodyBytes": 42,
                        }],
                    },
                    "skills": skills,
                }],
            },
        })
    };

    let rename_to_alias = || {
        let renamed = json!([{
            "id": "alpha-public",
            "path": desk.dir.display().to_string(),
            "board": { "cards": [], "runs": [] },
        }]);
        fx.write_board(renamed.clone());
        let report = af_desk_db::ProjectionWriter::for_data_dir(&fx.root.join("data"))
            .apply_snapshot_value(&json!({ "schema": "af-board/1", "projects": renamed }))
            .expect("projection");
        assert!(report.is_complete(), "{report:?}");
    };

    let cases: Vec<(&str, Option<Value>, bool, Option<&str>)> = vec![
        ("no_record", None, false, None),
        (
            "wrong_turn",
            Some(make_payload(
                &session_id,
                &desk.project_id,
                "other-turn",
                None,
            )),
            false,
            None,
        ),
        (
            "wrong_session",
            Some(make_payload(
                "other-session",
                &desk.project_id,
                &turn_id,
                None,
            )),
            false,
            None,
        ),
        (
            "wrong_project",
            Some(make_payload(&session_id, "other-project", &turn_id, None)),
            false,
            None,
        ),
        (
            "matching_turn",
            Some(make_payload(&session_id, &desk.project_id, &turn_id, None)),
            false,
            Some("delivered"),
        ),
        (
            "mixed_direct_failed",
            Some(make_payload(
                &session_id,
                &desk.project_id,
                &turn_id,
                Some(json!({
                    "slug": "pinned-fail",
                    "status": "failed",
                    "deliveryChannel": "inline_body",
                    "reason": "missing_file",
                })),
            )),
            false,
            Some("failed"),
        ),
        (
            "mixed_direct_missing",
            Some(make_payload(
                &session_id,
                &desk.project_id,
                &turn_id,
                Some(json!({
                    "slug": "pinned-missing",
                    "status": "unobservable",
                    "deliveryChannel": "inline_body",
                    "missing": true,
                })),
            )),
            false,
            Some("failed"),
        ),
        (
            "aliased_project",
            Some(make_payload(&session_id, &desk.project_id, &turn_id, None)),
            true,
            Some("delivered"),
        ),
    ];

    for (label, payload, alias, expected) in cases {
        clear_events(&db, &session_id);
        if alias {
            rename_to_alias();
            fx.until(&desk, "public alias id", |v| {
                v["projectId"] == "alpha-public"
            })
            .await;
        }
        if let Some(ev) = payload {
            db.append_event(Some(&session_id), "provider.model_telemetry", &ev)
                .expect("append telemetry");
        }
        let detail = fx.ok(Method::GET, &detail_path, None).await;
        let actual = detail["task"]
            .get("skillEvidence")
            .and_then(|v| v.get("status"))
            .and_then(Value::as_str);
        assert_eq!(actual, expected, "case {label}: {detail:#}");
    }
}

#[tokio::test]
async fn pm_worker_skill_list_permission_matrix() {
    let fx = Fx::start("worker-skill-perm").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    fx.rule(
        "# one",
        json!([work_tool("ask_owner", json!({ "question": "진행할까요?" }))]),
    );
    let plan = fx.plan(&desk, one_then_two()).await;
    let plan_id = plan["data"]["plan_id"]
        .as_str()
        .expect("plan id")
        .to_string();
    let plan_sha = plan["data"]["plan_sha"]
        .as_str()
        .expect("plan sha")
        .to_string();
    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    let view = fx
        .until_status(
            &desk,
            &[
                ("one", "needs_review", Some("question")),
                ("two", "waiting", Some("dependency")),
            ],
        )
        .await;
    let one = task(&view, "one");
    let task_id = one["id"].as_str().expect("task id").to_string();
    let worker_sid = one["sessionId"].as_str().expect("session id").to_string();
    let db = DeskDb::open(&fx.root.join("data/agentflow.db"), None).expect("server db");
    let plain_sid = desk.pm.clone();

    let (orig_epoch, orig_state, orig_plan_approved_at): (i64, String, Option<String>) = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT s.authorized_estop_epoch, s.state, n.approved_at \
                 FROM pm_swarm_slices s \
                 JOIN pm_swarm_notes n ON n.kind = 'plan' AND n.plan_id = s.plan_id \
                 WHERE s.slice_id = ?1",
                [&task_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .expect("snapshot slice state");

    let cases: Vec<(&str, &str, bool)> = vec![
        ("approved_in_progress", &worker_sid, true),
        ("before_approval", &worker_sid, false),
        ("withdrawn", &worker_sid, false),
        ("completed", &worker_sid, false),
        ("paused", &worker_sid, false),
        ("estop_active", &worker_sid, false),
        ("estop_released_unresumed", &worker_sid, false),
        ("archived_worker_session", &worker_sid, false),
        ("deleted_worker_session", &worker_sid, false),
        ("archived_parent_session", &worker_sid, false),
        ("deleted_parent_session", &worker_sid, false),
        ("archived_project", &worker_sid, false),
        ("plain_unattended_session", &plain_sid, false),
        ("prior_attempt", &worker_sid, false),
    ];

    for (label, target_sid, expected) in cases {
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE pm_swarm_slices SET state = ?2, accepted_at = NULL, \
                 stopped_at = NULL, stop_reason = NULL, authorized_estop_epoch = ?3 \
                 WHERE slice_id = ?1",
                (&task_id, &orig_state, orig_epoch),
            )?;
            conn.execute(
                "UPDATE pm_swarm_notes SET approved_at = ?2 WHERE kind = 'plan' AND plan_id = ?1",
                (&plan_id, &orig_plan_approved_at),
            )?;
            conn.execute(
                "UPDATE sessions SET archived_at = NULL, deleted_at = NULL WHERE id IN (?1, ?2)",
                (&worker_sid, &desk.pm),
            )?;
            conn.execute(
                "UPDATE projects SET archived_at = NULL WHERE id = ?1",
                [&desk.project_id],
            )?;
            conn.execute(
                "DELETE FROM desk_flags WHERE key = 'estop' OR key = 'estop_epoch'",
                [],
            )?;
            if orig_epoch != 0 {
                conn.execute(
                    "INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop_epoch', ?1, 0)",
                    [orig_epoch.to_string()],
                )?;
            }
            match label {
                "approved_in_progress" | "plain_unattended_session" => {}
                "before_approval" => {
                    conn.execute(
                        "UPDATE pm_swarm_notes SET approved_at = NULL WHERE kind = 'plan' AND plan_id = ?1",
                        [&plan_id],
                    )?;
                }
                "withdrawn" => {
                    conn.execute(
                        "UPDATE pm_swarm_slices SET state = 'withdrawn' WHERE slice_id = ?1",
                        [&task_id],
                    )?;
                }
                "completed" => {
                    conn.execute(
                        "UPDATE pm_swarm_slices SET accepted_at = '2027-01-01T00:00:00Z' WHERE slice_id = ?1",
                        [&task_id],
                    )?;
                }
                "paused" => {
                    conn.execute(
                        "UPDATE pm_swarm_slices SET stopped_at = '2027-01-01T00:00:00Z', stop_reason = 'user' WHERE slice_id = ?1",
                        [&task_id],
                    )?;
                }
                "estop_active" => {
                    conn.execute(
                        "INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop', '1', 0)",
                        [],
                    )?;
                }
                "estop_released_unresumed" => {
                    conn.execute(
                        "INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop', '0', 0)",
                        [],
                    )?;
                    conn.execute(
                        "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES ('estop_epoch', ?1, 0)",
                        [(orig_epoch + 1).to_string()],
                    )?;
                }
                "archived_worker_session" => {
                    conn.execute(
                        "UPDATE sessions SET archived_at = '2027-01-01T00:00:00Z' WHERE id = ?1",
                        [&worker_sid],
                    )?;
                }
                "deleted_worker_session" => {
                    conn.execute(
                        "UPDATE sessions SET deleted_at = '2027-01-01T00:00:00Z' WHERE id = ?1",
                        [&worker_sid],
                    )?;
                }
                "archived_parent_session" => {
                    conn.execute(
                        "UPDATE sessions SET archived_at = '2027-01-01T00:00:00Z' WHERE id = ?1",
                        [&desk.pm],
                    )?;
                }
                "deleted_parent_session" => {
                    conn.execute(
                        "UPDATE sessions SET deleted_at = '2027-01-01T00:00:00Z' WHERE id = ?1",
                        [&desk.pm],
                    )?;
                }
                "archived_project" => {
                    conn.execute(
                        "UPDATE projects SET archived_at = '2027-01-01T00:00:00Z' WHERE id = ?1",
                        [&desk.project_id],
                    )?;
                }
                "prior_attempt" => {}
                other => panic!("unexpected case {other}"),
            }
            Ok(())
        })
        .expect("setup case");

        if label == "prior_attempt" {
            let first_task = db
                .get_pm_work_task(&task_id)
                .expect("load first task")
                .expect("first task exists");
            let retry_id = format!("{task_id}-2");
            let retry_slice = af_desk_db::NewPmSwarmSlice {
                slice_id: retry_id,
                project_id: desk.project_id.clone(),
                mode: af_desk_db::SliceMode::Plan,
                provenance: af_desk_db::SliceProvenance::User,
                declared_owned_paths_json: first_task.slice.declared_owned_paths_json,
                plan_id: Some(plan_id.clone()),
                plan_sha: Some(plan_sha.clone()),
                authorized_estop_epoch: orig_epoch,
                request_id: af_desk_db::plan_slice_request_id(&plan_id, "one", 1),
                pinned_provider: first_task.slice.pinned_provider,
                pinned_model: first_task.slice.pinned_model,
                pinned_effort: first_task.slice.pinned_effort,
            };
            db.prepare_pm_batch_retry(
                &desk.project_id,
                &plan_id,
                &plan_sha,
                &[("one".to_string(), task_id.clone())],
                vec![retry_slice],
                |_, _| Ok(()),
            )
            .expect("prepare retry");
        }

        let actual = db
            .is_open_approved_pm_work_session(target_sid)
            .expect("check permission");
        assert_eq!(actual, expected, "case {label}");
    }
}

#[cfg(target_os = "macos")]
fn port_of(url: &Value) -> u16 {
    url.as_str()
        .and_then(|url| url.parse::<http::Uri>().ok())
        .and_then(|uri| uri.port_u16())
        .unwrap_or_else(|| panic!("no port in {url}"))
}

#[cfg(target_os = "macos")]
async fn until_closed(port: u16) {
    tokio::time::timeout(TIMEOUT, async {
        while TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("port {port} is still open after its turn"));
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn sandboxed_agy_hands_in_its_result_on_a_port_that_closes_with_the_turn() {
    let agy = SupportedProvider::Agy;
    let fx = Fx::start("agy-sandbox-result").await;
    write_exec(
        &fx.root.join("bin").join(agy.descriptor().binary_name),
        &SANDBOXED_AGY
            .replace("__PY__", python3_path())
            .replace(
                "__RESPONSES__",
                &super::support::agy_measured_acp_responses().to_string(),
            )
            .replace("__DESK_PORT__", &fx.port().to_string())
            .replace("__INSTALL_TOKEN__", TEST_TOKEN),
    );
    fx.turn_on().await;
    fx.ok(
        Method::PATCH,
        "/api/settings",
        Some(json!({ "providers": { "agyReadOnlySandbox": true } })),
    )
    .await;
    let desk = fx.project("alpha").await;
    fx.rule("# two", json!([{ "hold": "two" }]));
    fx.run_plan(
        &desk,
        json!([
            slice(
                "one",
                agy.id(),
                json!({ "completion": "human_approval", "model": "gemini-4-neon" })
            ),
            slice("two", "claude", json!({ "completion": "human_approval" })),
        ]),
    )
    .await;
    fx.held("two").await;
    let view = fx
        .until(&desk, "agy turn ended", |view| {
            task(view, "one")["status"] == "needs_review"
                && task(view, "two")["status"] == "running"
        })
        .await;
    let one = task(&view, "one");
    let path = format!(
        "/api/sessions/{}/snapshot",
        one["sessionId"].as_str().expect("session")
    );
    let seen: Value = tokio::time::timeout(TIMEOUT, async {
        loop {
            let snapshot = fx.ok(Method::GET, &path, None).await;
            let report = snapshot["items"]
                .as_array()
                .expect("items")
                .iter()
                .map(|row| &row["item"])
                .find(|item| item["kind"] == "assistant_message" && item["status"] == "completed")
                .and_then(|item| serde_json::from_str(item["text"].as_str()?).ok());
            if let Some(report) = report {
                return report;
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("agy report");
    assert_eq!(seen["desk"], "EPERM", "{seen}");
    assert_eq!(
        seen["asked"],
        json!({
            "run_command": "deny",
            "mcp_afdesk_work_items_desk_snapshot": "deny",
            "mcp_afdesk_work_items_desk_session_work_submit_result": "allow",
        })
    );
    assert_eq!(one["reason"], "result", "{seen}");
    assert_eq!(seen["submitted"], true, "{seen}");
    assert_eq!(seen["otherTool"], "mcp_tool_not_allowed_for_scope");
    assert_eq!(seen["otherToken"], json!({ "http": 401 }));
    assert!(
        seen["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .filter_map(Value::as_str)
            .all(|name| name.starts_with("desk_session_work_") || name == "report_harness_issue"),
        "{seen}"
    );
    until_closed(port_of(&seen["url"])).await;

    let held = fx.turn_matching("# two", false).await;
    let port = port_of(&held["mcp"]["afdesk_work_items"]);
    assert_ne!(port, fx.port());
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_ok());
    fx.ok(
        Method::POST,
        &desk.action(&task(&view, "two"), "pause"),
        None,
    )
    .await;
    until_closed(port).await;
}

#[tokio::test]
async fn paused_project_keeps_approved_af_and_session_tasks_waiting_until_resumed() {
    let mut fx = Fx::start("paused-work").await;
    let desk = fx.project("paused-work").await;
    fx.rule("# copy", json!([{ "hold": "copy" }]));
    let plan = fx
        .plan(
            &desk,
            json!([
                slice(
                    "app",
                    "claude",
                    json!({
                        "kind": "dev",
                        "completion": "checks",
                        "ownedPaths": ["src/a.rs"],
                        "acceptanceCommand": "cargo test"
                    })
                ),
                slice("copy", "codex", json!({ "completion": "human_approval" })),
            ]),
        )
        .await;
    assert_eq!(
        plan["data"]["accepted"].as_array().map(Vec::len),
        Some(2),
        "{plan}"
    );
    let plan_id = plan["data"]["plan_id"]
        .as_str()
        .expect("plan_id")
        .to_string();
    let plan_sha = plan["data"]["plan_sha"]
        .as_str()
        .expect("plan_sha")
        .to_string();
    let before = fx
        .until_status(
            &desk,
            &[
                ("app", "not_started", Some("plan_not_approved")),
                ("copy", "not_started", Some("plan_not_approved")),
            ],
        )
        .await;
    let app_id = task(&before, "app")["id"]
        .as_str()
        .expect("app id")
        .to_string();
    let copy_id = task(&before, "copy")["id"]
        .as_str()
        .expect("copy id")
        .to_string();

    let db = fx
        .server
        .as_ref()
        .expect("server")
        .state()
        .db
        .clone()
        .expect("db");
    db.set_project_kill_switch(&desk.project_id, true)
        .expect("pause project");
    let (status, denied) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::CONFLICT, "{denied}");
    assert_eq!(denied["error"]["code"], "project_paused", "{denied}");

    fx.server.take().expect("running").shutdown().await;
    db.set_project_kill_switch(&desk.project_id, false)
        .expect("resume for approval");
    db.decide_pm_batch(&desk.project_id, &plan_id, &plan_sha, true, |_, _| Ok(()))
        .expect("approve batch");
    db.set_project_kill_switch(&desk.project_id, true)
        .expect("pause before boot");
    let before_sessions = session_count(&db);
    fx.boot().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        db.get_pm_swarm_slice(&app_id)
            .expect("app slice")
            .expect("present")
            .state,
        af_desk_db::SliceState::Approved
    );
    assert_eq!(
        db.get_pm_swarm_slice(&copy_id)
            .expect("copy slice")
            .expect("present")
            .state,
        af_desk_db::SliceState::Approved
    );
    assert_eq!(session_count(&db), before_sessions);
    assert!(fx.af_calls("start").is_empty());

    db.set_project_kill_switch(&desk.project_id, false)
        .expect("resume project");
    fx.held("copy").await;
    fx.until_status(
        &desk,
        &[("app", "running", None), ("copy", "running", None)],
    )
    .await;
    tokio::time::timeout(TIMEOUT, async {
        while fx.af_calls("start").is_empty()
            || db
                .get_pm_swarm_slice(&app_id)
                .expect("app slice")
                .and_then(|s| s.af_run_id)
                .is_none()
        {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "app af start timed out: starts={:?}, slice={:?}",
            fx.af_calls("start"),
            db.get_pm_swarm_slice(&app_id)
        )
    });
    assert_eq!(fx.af_calls("start").len(), 1);
    assert_eq!(session_count(&db), before_sessions + 1);

    let desk2 = fx.project("paused-race").await;
    let plan2 = fx
        .plan(
            &desk2,
            json!([slice(
                "race",
                "claude",
                json!({
                    "kind": "dev",
                    "completion": "checks",
                    "ownedPaths": ["src/r.rs"],
                    "acceptanceCommand": "cargo test"
                })
            )]),
        )
        .await;
    let plan2_id = plan2["data"]["plan_id"]
        .as_str()
        .expect("plan2_id")
        .to_string();
    let plan2_sha = plan2["data"]["plan_sha"]
        .as_str()
        .expect("plan2_sha")
        .to_string();
    let before2 = fx
        .until_status(
            &desk2,
            &[("race", "not_started", Some("plan_not_approved"))],
        )
        .await;
    let race_id = task(&before2, "race")["id"]
        .as_str()
        .expect("race id")
        .to_string();

    fx.server.take().expect("running").shutdown().await;
    db.decide_pm_batch(
        &desk2.project_id,
        &plan2_id,
        &plan2_sha,
        true,
        |_, _| Ok(()),
    )
    .expect("approve batch 2");
    let claimed = db
        .claim_pm_work_run(&race_id, &[])
        .expect("claim before race pause");
    assert_eq!(claimed.state, af_desk_db::SliceState::Submitting);
    assert!(claimed.start_attempted);
    db.set_project_kill_switch(&desk2.project_id, true)
        .expect("pause during race window");
    assert!(
        db.requeue_pm_slice_after_pause(&race_id)
            .expect("requeue after pause")
    );
    let requeued = db
        .get_pm_swarm_slice(&race_id)
        .expect("race slice")
        .expect("present");
    assert_eq!(requeued.state, af_desk_db::SliceState::Approved);
    assert!(!requeued.start_attempted);

    fx.boot().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        db.get_pm_swarm_slice(&race_id)
            .expect("race slice")
            .expect("present")
            .state,
        af_desk_db::SliceState::Approved
    );
    assert_eq!(fx.af_calls("start").len(), 1);

    db.set_project_kill_switch(&desk2.project_id, false)
        .expect("resume race project");
    fx.until_status(&desk2, &[("race", "running", None)]).await;
    tokio::time::timeout(TIMEOUT, async {
        while fx.af_calls("start").len() < 2
            || db
                .get_pm_swarm_slice(&race_id)
                .expect("race slice")
                .and_then(|s| s.af_run_id)
                .is_none()
        {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "race af start timed out: starts={:?}, slice={:?}",
            fx.af_calls("start"),
            db.get_pm_swarm_slice(&race_id)
        )
    });
    assert_eq!(fx.af_calls("start").len(), 2);
}

#[tokio::test]
async fn earlier_result_truncation_guards_boundaries_hangul_labels_and_full_result_holds() {
    let fx = Fx::start("earlier-truncation").await;
    fx.turn_on().await;
    fx.send_channel().await;
    let desk = fx.project("alpha").await;
    let other = fx.project("beta").await;

    let task_in = |view: &Value, batch_id: &str, name: &str| {
        view["tasks"]
            .as_array()
            .expect("tasks")
            .iter()
            .find(|item| item["batchId"] == batch_id && item["ref"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("no {name} in batch {batch_id}: {view:#}"))
    };
    async fn until_in(
        fx: &Fx,
        desk: &Desk,
        batch_id: &str,
        wanted: &[(&str, &str, Option<&str>)],
    ) -> Value {
        fx.until(desk, &format!("{batch_id}:{wanted:?}"), |view| {
            wanted.iter().all(|(name, status, reason)| {
                view["tasks"].as_array().expect("tasks").iter().any(|item| {
                    item["batchId"] == batch_id
                        && item["ref"] == *name
                        && item["status"] == *status
                        && item["reason"].as_str() == *reason
                })
            })
        })
        .await
    }

    fx.ok(
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "pmWorkTasks": false } })),
    )
    .await;
    let flag_off = fx
        .plan(
            &desk,
            json!([
                {
                    "ref": "src",
                    "task": "src 작업을 해요",
                    "ownedPaths": ["src/a.rs"],
                    "acceptanceCommand": "cargo test",
                    "provider": "claude",
                    "model": "claude-sonnet-4-5"
                },
                {
                    "ref": "dst",
                    "task": "dst 작업을 해요",
                    "ownedPaths": ["src/b.rs"],
                    "acceptanceCommand": "cargo test",
                    "provider": "codex",
                    "model": "gpt-5.5",
                    "requiresFullResults": ["src"]
                }
            ]),
        )
        .await;
    assert_eq!(flag_off["ok"], false, "{flag_off:#}");
    assert_eq!(flag_off["error"]["code"], "invalid_params", "{flag_off:#}");
    assert!(
        flag_off["error"]["message"]
            .as_str()
            .is_some_and(|msg| msg.contains("requiresFullResults")),
        "{flag_off:#}"
    );
    fx.turn_on().await;

    let checks_decl = fx
        .plan(
            &desk,
            json!([
                slice(
                    "code",
                    "claude",
                    json!({
                        "completion": "checks",
                        "ownedPaths": ["src/a.rs"],
                        "acceptanceCommand": "cargo test",
                        "requiresFullResults": []
                    })
                ),
                slice("other", "codex", json!({ "completion": "human_approval" })),
            ]),
        )
        .await;
    assert_eq!(checks_decl["ok"], false, "{checks_decl:#}");
    assert_eq!(
        checks_decl["error"]["code"], "invalid_params",
        "{checks_decl:#}"
    );

    let outside_dep = fx
        .plan(
            &desk,
            json!([
                slice("src", "claude", json!({ "completion": "human_approval" })),
                slice(
                    "dst",
                    "codex",
                    json!({ "completion": "human_approval", "requiresFullResults": ["src"] })
                ),
            ]),
        )
        .await;
    assert_eq!(outside_dep["ok"], false, "{outside_dep:#}");
    assert_eq!(
        outside_dep["error"]["code"], "invalid_dependency",
        "{outside_dep:#}"
    );

    let dup_req = fx
        .plan(
            &desk,
            json!([
                slice("src", "claude", json!({ "completion": "human_approval" })),
                slice(
                    "dst",
                    "codex",
                    json!({
                        "completion": "human_approval",
                        "dependsOn": ["src"],
                        "requiresFullResults": ["src", "src"]
                    })
                ),
            ]),
        )
        .await;
    assert_eq!(dup_req["ok"], false, "{dup_req:#}");
    assert_eq!(
        dup_req["error"]["code"], "invalid_dependency",
        "{dup_req:#}"
    );

    let checks_target = fx
        .plan(
            &desk,
            json!([
                slice(
                    "code",
                    "claude",
                    json!({
                        "completion": "checks",
                        "ownedPaths": ["src/a.rs"],
                        "acceptanceCommand": "cargo test"
                    })
                ),
                slice(
                    "dst",
                    "codex",
                    json!({
                        "completion": "human_approval",
                        "dependsOn": ["code"],
                        "requiresFullResults": ["code"]
                    })
                ),
            ]),
        )
        .await;
    assert_eq!(checks_target["ok"], false, "{checks_target:#}");
    assert_eq!(
        checks_target["error"]["code"], "invalid_dependency",
        "{checks_target:#}"
    );

    fx.rule(
        "# other_over",
        json!([work_tool(
            "submit_result",
            json!({ "title": "other", "content": "OTHER_PROJECT_LEAK_MARKER" })
        )]),
    );
    fx.rule(
        "# other_filler",
        json!([work_tool(
            "submit_result",
            json!({ "title": "other_filler", "content": "OTHER_PROJECT_FILLER" })
        )]),
    );
    let other_plan = fx
        .plan(
            &other,
            json!([
                slice(
                    "over_ko",
                    "claude",
                    json!({ "title": "other_over", "completion": "human_approval" })
                ),
                slice(
                    "other_filler",
                    "claude",
                    json!({ "completion": "human_approval" })
                ),
            ]),
        )
        .await;
    let other_plan_id = other_plan["data"]["plan_id"]
        .as_str()
        .expect("other plan_id")
        .to_string();
    assert_eq!(fx.approve(&other, &other_plan).await.0, StatusCode::OK);
    let other_review = until_in(
        &fx,
        &other,
        &other_plan_id,
        &[
            ("over_ko", "needs_review", Some("result")),
            ("other_filler", "needs_review", Some("result")),
        ],
    )
    .await;
    for name in ["over_ko", "other_filler"] {
        assert_eq!(
            fx.answer(
                &task_in(&other_review, &other_plan_id, name),
                json!({ "kind": "approval", "decision": "allow_once" }),
            )
            .await
            .0,
            StatusCode::OK
        );
    }
    until_in(
        &fx,
        &other,
        &other_plan_id,
        &[("over_ko", "done", None), ("other_filler", "done", None)],
    )
    .await;

    fx.rule(
        "# prior_over",
        json!([work_tool(
            "submit_result",
            json!({ "title": "prior", "content": "PRIOR_PLAN_LEAK_MARKER" })
        )]),
    );
    fx.rule(
        "# prior_filler",
        json!([work_tool(
            "submit_result",
            json!({ "title": "prior_filler", "content": "PRIOR_PLAN_FILLER" })
        )]),
    );
    let prior_plan = fx
        .plan(
            &desk,
            json!([
                slice(
                    "over_ko",
                    "claude",
                    json!({ "title": "prior_over", "completion": "human_approval" })
                ),
                slice(
                    "prior_filler",
                    "claude",
                    json!({ "completion": "human_approval" })
                ),
            ]),
        )
        .await;
    let prior_plan_id = prior_plan["data"]["plan_id"]
        .as_str()
        .expect("prior plan_id")
        .to_string();
    assert_eq!(fx.approve(&desk, &prior_plan).await.0, StatusCode::OK);
    let prior_review = until_in(
        &fx,
        &desk,
        &prior_plan_id,
        &[
            ("over_ko", "needs_review", Some("result")),
            ("prior_filler", "needs_review", Some("result")),
        ],
    )
    .await;
    for name in ["over_ko", "prior_filler"] {
        assert_eq!(
            fx.answer(
                &task_in(&prior_review, &prior_plan_id, name),
                json!({ "kind": "approval", "decision": "allow_once" }),
            )
            .await
            .0,
            StatusCode::OK
        );
    }
    until_in(
        &fx,
        &desk,
        &prior_plan_id,
        &[("over_ko", "done", None), ("prior_filler", "done", None)],
    )
    .await;

    let rejected_plan = fx
        .plan(
            &desk,
            json!([
                slice(
                    "over_ko",
                    "claude",
                    json!({ "title": "rejected_over", "completion": "human_approval" })
                ),
                slice(
                    "rejected_filler",
                    "claude",
                    json!({ "completion": "human_approval" })
                ),
            ]),
        )
        .await;
    let rejected_plan_id = rejected_plan["data"]["plan_id"]
        .as_str()
        .expect("rejected plan_id")
        .to_string();
    let rejected_plan_sha = rejected_plan["data"]["plan_sha"]
        .as_str()
        .expect("rejected plan_sha")
        .to_string();
    let (reject_status, reject_body) = fx
        .call(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{rejected_plan_id}/reject",
                desk.project_id
            ),
            Some(json!({ "planSha": rejected_plan_sha })),
        )
        .await;
    assert_eq!(reject_status, StatusCode::OK, "{reject_body}");
    let db = fx.db();
    let withdrawn_result = serde_json::to_string(&json!({
        "type": "result",
        "choice": null,
        "title": "철회",
        "content": { "content": "WITHDRAWN_LEAK_MARKER" }
    }))
    .expect("withdrawn result json");
    let rejected_state: (String, Option<String>) = db
        .with_conn(|conn| {
            let row = conn.query_row(
                "SELECT state, accepted_at FROM pm_swarm_slices \
                 WHERE plan_id = ?1 AND request_id LIKE '%:over_ko'",
                [&rejected_plan_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            conn.execute(
                "UPDATE pm_swarm_slices SET result_json = ?2 \
                 WHERE plan_id = ?1 AND request_id LIKE '%:over_ko'",
                [&rejected_plan_id, &withdrawn_result],
            )?;
            Ok(row)
        })
        .expect("inspect rejected slice");
    assert_eq!(rejected_state.0, "withdrawn");
    assert!(rejected_state.1.is_none());

    let chosen_19999 = format!("{}S", "s".repeat(19_998));
    let unchosen_huge = format!("UNSELECTED_HUGE_SECRET{}", "x".repeat(20_500));
    let exact_hangul_20000 = format!("{}끝", "가".repeat(19_999));
    let over_hangul_prefix = "나".repeat(20_000);
    let over_hangul_20001 = format!("{over_hangul_prefix}넘");
    let over_ascii_prefix = "a".repeat(20_000);
    let over_ascii_20001 = format!("{over_ascii_prefix}O");

    fx.rule(
        "# 시안 선택",
        json!([work_tool(
            "submit_result",
            json!({
                "title": "선택",
                "options": [
                    { "title": "미선택 긴안", "content": unchosen_huge },
                    { "title": "선택 경계안", "content": chosen_19999 }
                ]
            })
        )]),
    );
    fx.rule(
        "# 정확한 한글",
        json!([work_tool(
            "submit_result",
            json!({ "title": "한글20000", "content": exact_hangul_20000 })
        )]),
    );
    fx.rule(
        "# 초과한 한글",
        json!([work_tool(
            "submit_result",
            json!({ "title": "한글20001", "content": over_hangul_20001 })
        )]),
    );
    fx.rule(
        "# over_ascii",
        json!([work_tool(
            "submit_result",
            json!({ "title": "영문20001", "content": over_ascii_20001 })
        )]),
    );
    fx.rule(
        "# 이전 시도 자료",
        json!([work_tool(
            "submit_result",
            json!({ "title": "이전시도", "content": "OLDER_ATTEMPT_LEAK_MARKER" })
        )]),
    );
    fx.rule(
        "# consumer",
        json!([
            { "list": "afdesk_work_items" },
            work_tool(
                "ask_owner",
                json!({
                    "question": "잘린 앞 작업 원문을 확인해 주세요",
                    "options": ["원문 전달", "중단"]
                })
            )
        ]),
    );
    fx.rule(
        "# guarded_exact",
        json!([work_tool(
            "submit_result",
            json!({ "title": "정상 원문", "content": "원문 확인 완료" })
        )]),
    );
    fx.rule(
        "# guarded_choice",
        json!([work_tool(
            "submit_result",
            json!({
                "title": "선택 보류",
                "options": [
                    { "title": "1안", "content": "선택 1안" },
                    { "title": "2안", "content": "선택 2안" }
                ]
            })
        )]),
    );
    fx.rule(
        "# guarded_send",
        json!([work_tool(
            "request_send",
            json!({
                "connectorId": "team-channel",
                "recipients": ["C_TRUNC"],
                "body": "부분 발송 본문"
            })
        )]),
    );
    fx.rule(
        "# guarded_over",
        json!([work_tool(
            "submit_result",
            json!({ "title": "불가", "content": "SHOULD_NOT_RUN" })
        )]),
    );

    let plan = fx
        .plan(
            &desk,
            json!([
                slice(
                    "short_choice",
                    "claude",
                    json!({ "title": "시안 선택", "completion": "human_choice" })
                ),
                slice(
                    "exact_ko",
                    "claude",
                    json!({ "title": "정확한 한글", "completion": "human_approval" })
                ),
                slice(
                    "over_ko",
                    "claude",
                    json!({ "title": "초과한 한글", "completion": "human_approval" })
                ),
                slice(
                    "over_ascii",
                    "claude",
                    json!({ "completion": "human_approval" })
                ),
                slice(
                    "superseded_src",
                    "claude",
                    json!({ "title": "이전 시도 자료", "completion": "human_approval" })
                ),
                slice(
                    "consumer",
                    "codex",
                    json!({
                        "completion": "human_approval",
                        "dependsOn": ["short_choice", "exact_ko", "over_ko", "over_ascii", "superseded_src"]
                    })
                ),
                slice(
                    "guarded_exact",
                    "codex",
                    json!({
                        "completion": "human_approval",
                        "dependsOn": ["short_choice", "exact_ko"],
                        "requiresFullResults": ["exact_ko"]
                    })
                ),
                slice(
                    "guarded_choice",
                    "codex",
                    json!({
                        "completion": "human_choice",
                        "dependsOn": ["exact_ko"],
                        "requiresFullResults": ["exact_ko"]
                    })
                ),
                slice(
                    "guarded_send",
                    "codex",
                    json!({
                        "completion": "human_approval",
                        "dependsOn": ["exact_ko"],
                        "requiresFullResults": ["exact_ko"]
                    })
                ),
                slice(
                    "guarded_over",
                    "codex",
                    json!({
                        "completion": "human_approval",
                        "dependsOn": ["short_choice", "exact_ko", "over_ko"],
                        "requiresFullResults": ["over_ko"]
                    })
                ),
            ]),
        )
        .await;
    assert_eq!(
        plan["data"]["accepted"].as_array().map(Vec::len),
        Some(10),
        "{plan}"
    );
    let plan_id = plan["data"]["plan_id"]
        .as_str()
        .expect("plan_id")
        .to_string();
    let detail = fx
        .ok(
            Method::GET,
            &format!("/api/projects/{}/swarm/batches/{plan_id}", desk.project_id),
            None,
        )
        .await;
    let detail_slice = |name: &str| {
        detail["slices"]
            .as_array()
            .expect("slices")
            .iter()
            .find(|item| item["ref"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("missing {name} in {detail:#}"))
    };
    assert_eq!(
        detail_slice("guarded_over")["requiresFullResults"],
        json!(["over_ko"])
    );
    assert_eq!(
        detail_slice("guarded_exact")["requiresFullResults"],
        json!(["exact_ko"])
    );
    assert!(
        detail_slice("consumer")
            .get("requiresFullResults")
            .is_none()
    );

    assert_eq!(fx.approve(&desk, &plan).await.0, StatusCode::OK);
    let review = until_in(
        &fx,
        &desk,
        &plan_id,
        &[
            ("short_choice", "needs_review", Some("result")),
            ("exact_ko", "needs_review", Some("result")),
            ("over_ko", "needs_review", Some("result")),
            ("over_ascii", "needs_review", Some("result")),
            ("superseded_src", "needs_review", Some("result")),
        ],
    )
    .await;

    assert_eq!(
        fx.answer(
            &task_in(&review, &plan_id, "short_choice"),
            json!({ "kind": "answer", "answers": { "choice": ["option-2"] } }),
        )
        .await
        .0,
        StatusCode::OK
    );
    for name in ["over_ko", "over_ascii", "superseded_src"] {
        assert_eq!(
            fx.answer(
                &task_in(&review, &plan_id, name),
                json!({ "kind": "approval", "decision": "allow_once" }),
            )
            .await
            .0,
            StatusCode::OK
        );
    }
    until_in(
        &fx,
        &desk,
        &plan_id,
        &[
            ("short_choice", "done", None),
            ("over_ko", "done", None),
            ("over_ascii", "done", None),
            ("superseded_src", "done", None),
        ],
    )
    .await;

    let exact_id = task_in(&review, &plan_id, "exact_ko")["id"]
        .as_str()
        .expect("exact id")
        .to_string();
    let plan_sha = plan["data"]["plan_sha"]
        .as_str()
        .expect("plan_sha")
        .to_string();
    let superseded_v1_req = plan_slice_request_id(&plan_id, "superseded_src", 1);
    let latest_attempt_result = serde_json::to_string(&json!({
        "type": "result",
        "choice": null,
        "title": "최신 시도",
        "content": { "content": "LATEST_ATTEMPT_OK" }
    }))
    .expect("latest result json");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO pm_swarm_slices (slice_id, project_id, mode, state, provenance, \
             declared_owned_paths_json, plan_id, plan_sha, authorized_estop_epoch, start_attempted, \
             request_id, pinned_provider, pinned_model, created_at, updated_at, executor, \
             completion_kind, task_kind, title, depends_on_json, parent_session_id, \
             result_json, accepted_at) \
             VALUES ('s-superseded-v1', ?1, 'plan', 'submitted', 'user', '[]', ?2, ?3, 0, 1, \
             ?4, 'claude', 'claude-sonnet-4-5', '2027-01-01T00:00:00.000Z', \
             '2027-01-01T00:00:00.000Z', 'desk_session', 'human_approval', NULL, \
             '최신 시도 자료', '[]', ?5, ?6, '2027-01-01T00:00:00.000Z')",
            [
                desk.project_id.as_str(),
                plan_id.as_str(),
                plan_sha.as_str(),
                superseded_v1_req.as_str(),
                desk.pm.as_str(),
                latest_attempt_result.as_str(),
            ],
        )?;
        Ok(())
    })
    .expect("add newer attempt");

    assert_eq!(
        fx.answer(
            &task_in(&review, &plan_id, "exact_ko"),
            json!({ "kind": "approval", "decision": "allow_once" }),
        )
        .await
        .0,
        StatusCode::OK
    );

    let after = until_in(
        &fx,
        &desk,
        &plan_id,
        &[
            ("consumer", "needs_review", Some("question")),
            ("guarded_exact", "needs_review", Some("result")),
            ("guarded_choice", "needs_review", Some("result")),
            ("guarded_send", "needs_review", Some("send")),
            ("guarded_over", "waiting", Some("dependency")),
        ],
    )
    .await;

    let consumer_turn = fx.turn("# consumer").await;
    let prompt = consumer_turn["prompt"].as_str().expect("consumer prompt");
    assert!(prompt.contains(&chosen_19999), "19999 chosen missing");
    assert!(!prompt.contains("UNSELECTED_HUGE_SECRET"));
    assert!(
        prompt.contains(&exact_hangul_20000),
        "20000 hangul char missing"
    );
    assert!(
        prompt.contains(&over_hangul_prefix),
        "20000 hangul prefix missing"
    );
    assert!(
        !prompt.contains("넘"),
        "20001st hangul char must be truncated"
    );
    assert!(
        prompt.contains(&over_ascii_prefix),
        "20000 ascii prefix missing"
    );
    assert!(
        !prompt.contains(&format!("{over_ascii_prefix}O")),
        "20001st ascii char must be truncated"
    );
    assert!(!prompt.contains("OTHER_PROJECT_LEAK_MARKER"));
    assert!(!prompt.contains("PRIOR_PLAN_LEAK_MARKER"));
    assert!(!prompt.contains("WITHDRAWN_LEAK_MARKER"));
    assert!(!prompt.contains("OLDER_ATTEMPT_LEAK_MARKER"));
    assert!(prompt.contains("LATEST_ATTEMPT_OK"));

    let (_, rest) = prompt
        .split_once("## 앞 작업의 결과\n")
        .expect("earlier section");
    let (earlier_block, rules_block) = rest.split_once("\n\n## 일하는 방법").expect("rules");
    let section_of = |heading: &str| {
        earlier_block
            .split("### ")
            .find(|part| part.starts_with(heading))
            .unwrap_or_else(|| panic!("missing section {heading}"))
    };
    assert!(!section_of("시안 선택").contains("[불완전한 자료]"));
    assert!(!section_of("정확한 한글").contains("[불완전한 자료]"));
    let over_ko_section = section_of("초과한 한글");
    assert!(
        over_ko_section.contains("[불완전한 자료]"),
        "missing truncation notice on over_ko"
    );
    assert!(
        over_ko_section.contains("\"초과한 한글 [over_ko]\""),
        "missing labeled ref on over_ko"
    );
    assert!(
        over_ko_section.contains("전체 20001자 중 앞 20000자만"),
        "missing char counts on over_ko"
    );
    let over_ascii_section = section_of("over_ascii");
    assert!(
        over_ascii_section.contains("[불완전한 자료]"),
        "missing truncation notice on over_ascii"
    );
    assert!(
        over_ascii_section.contains("\"over_ascii\""),
        "missing label on over_ascii"
    );
    assert!(rules_block.contains("[불완전한 자료]"));
    assert!(rules_block.contains("desk_session_work_ask_owner"));

    let consumer_tools: Vec<&str> = consumer_turn["results"][0]["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert_eq!(
        consumer_tools,
        vec![
            "report_harness_issue",
            "desk_session_work_submit_result",
            "desk_session_work_ask_owner",
            "desk_session_work_request_send",
        ]
    );

    let guarded_exact_turn = fx.turn("# guarded_exact").await;
    let exact_prompt = guarded_exact_turn["prompt"].as_str().expect("exact prompt");
    assert!(exact_prompt.contains(&exact_hangul_20000));
    assert!(!exact_prompt.contains("[불완전한 자료]"));

    let guarded_over = task_in(&after, &plan_id, "guarded_over");
    assert!(guarded_over["sessionId"].is_null(), "{guarded_over:#}");
    assert_eq!(guarded_over["canResume"], false, "{guarded_over:#}");
    let over_waiting: Vec<&str> = guarded_over["waitingFor"]
        .as_array()
        .expect("waitingFor")
        .iter()
        .filter_map(|item| item["ref"].as_str())
        .collect();
    assert_eq!(over_waiting, vec!["over_ko"], "{guarded_over:#}");
    assert!(
        fx.turns()
            .iter()
            .all(|turn| turn["when"] != "# guarded_over")
    );

    let guarded_over_id = guarded_over["id"].as_str().expect("guarded_over id");
    assert!(matches!(
        db.start_pm_work_session(guarded_over_id, &[], "bypass"),
        Err(af_desk_db::DbError::Conflict {
            code: "task_dependency_waiting",
            ..
        })
    ));
    fx.refused(
        Method::POST,
        &desk.action(&guarded_over, "resume"),
        None,
        (StatusCode::CONFLICT, "task_dependency_waiting"),
    )
    .await;

    let guarded_exact_task = task_in(&after, &plan_id, "guarded_exact");
    let guarded_choice_task = task_in(&after, &plan_id, "guarded_choice");
    let guarded_send_task = task_in(&after, &plan_id, "guarded_send");
    let guarded_exact_session = guarded_exact_task["sessionId"]
        .as_str()
        .expect("guarded_exact session")
        .to_string();
    let guarded_send_id = guarded_send_task["id"]
        .as_str()
        .expect("guarded_send id")
        .to_string();

    let original_exact_result: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT result_json FROM pm_swarm_slices WHERE slice_id = ?1",
                [&exact_id],
                |row| row.get(0),
            )?)
        })
        .expect("read exact_ko result");
    let mut parsed: Value = serde_json::from_str(&original_exact_result).expect("result json");
    parsed["content"]["content"] = json!(format!("{exact_hangul_20000}초"));
    let truncated_exact_result = serde_json::to_string(&parsed).expect("serialize result");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE pm_swarm_slices SET result_json = ?2 WHERE slice_id = ?1",
            [&exact_id, &truncated_exact_result],
        )?;
        Ok(())
    })
    .expect("truncate exact_ko after start");

    for (target, response, label) in [
        (
            &guarded_exact_task,
            json!({ "kind": "approval", "decision": "allow_once" }),
            "human_approval",
        ),
        (
            &guarded_choice_task,
            json!({ "kind": "answer", "answers": { "choice": ["option-1"] } }),
            "human_choice",
        ),
        (
            &guarded_send_task,
            json!({ "kind": "approval", "decision": "allow_once" }),
            "send",
        ),
    ] {
        let (status, denied) = fx.answer(target, response).await;
        assert_eq!(status, StatusCode::CONFLICT, "{label}: {denied}");
        assert_eq!(
            denied["error"]["code"], "task_dependency_waiting",
            "{label}: {denied}"
        );
    }

    let guarded_exact_id = guarded_exact_task["id"]
        .as_str()
        .expect("guarded_exact id")
        .to_string();
    let guarded_send_session = guarded_send_task["sessionId"]
        .as_str()
        .expect("guarded_send session")
        .to_string();
    let turn_count_for = |session_id: &str| -> i64 {
        db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM turns WHERE session_id = ?1",
                [session_id],
                |row| row.get(0),
            )?)
        })
        .expect("count session turns")
    };
    let exact_turns_before = fx.turns().len();
    let (deny_status, deny_body) = fx
        .answer(
            &guarded_exact_task,
            json!({ "kind": "approval", "decision": "deny" }),
        )
        .await;
    assert_eq!(deny_status, StatusCode::OK, "{deny_body}");
    let denied_view = until_in(
        &fx,
        &desk,
        &plan_id,
        &[("guarded_exact", "waiting", Some("dependency"))],
    )
    .await;
    let denied_exact = task_in(&denied_view, &plan_id, "guarded_exact");
    assert_eq!(denied_exact["canResume"], false, "{denied_exact:#}");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(
        fx.turns().len(),
        exact_turns_before,
        "guarded_exact must not run another turn"
    );
    assert_eq!(turn_count_for(&guarded_exact_session), 1);
    let exact_after_wait = task_in(&fx.tasks(&desk).await, &plan_id, "guarded_exact");
    assert_eq!(
        exact_after_wait["status"], "waiting",
        "{exact_after_wait:#}"
    );
    assert_eq!(
        exact_after_wait["reason"], "dependency",
        "{exact_after_wait:#}"
    );
    assert_eq!(exact_after_wait["canResume"], false, "{exact_after_wait:#}");
    let exact_stored = db
        .get_pm_work_task(&guarded_exact_id)
        .expect("get guarded_exact")
        .expect("present");
    assert!(
        !exact_stored.outbox.is_empty(),
        "guarded_exact outbox feedback must remain queued"
    );
    fx.refused(
        Method::POST,
        &desk.action(&denied_exact, "resume"),
        None,
        (StatusCode::CONFLICT, "task_dependency_waiting"),
    )
    .await;

    assert!(matches!(
        db.open_pm_work_request(
            &guarded_exact_session,
            &af_desk_db::NewWorkRequest {
                request_type: af_desk_db::WorkRequestType::Result,
                title: "재제출".to_string(),
                body: String::new(),
                content: json!({ "content": "부분 결과" }),
                options: Vec::new(),
            },
        ),
        Err(af_desk_db::DbError::Conflict {
            code: "task_dependency_waiting",
            ..
        })
    ));
    assert!(matches!(
        db.open_pm_work_request(
            &guarded_exact_session,
            &af_desk_db::NewWorkRequest {
                request_type: af_desk_db::WorkRequestType::Send,
                title: "발송 요청".to_string(),
                body: String::new(),
                content: json!({ "body": "부분 발송" }),
                options: Vec::new(),
            },
        ),
        Err(af_desk_db::DbError::Conflict {
            code: "task_dependency_waiting",
            ..
        })
    ));
    db.open_pm_work_request(
        &guarded_exact_session,
        &af_desk_db::NewWorkRequest {
            request_type: af_desk_db::WorkRequestType::Question,
            title: "원문 확인 요청".to_string(),
            body: String::new(),
            content: json!({ "context": "선행 결과 확인" }),
            options: Vec::new(),
        },
    )
    .expect("ask_owner stays allowed");
    until_in(
        &fx,
        &desk,
        &plan_id,
        &[("guarded_exact", "needs_review", Some("question"))],
    )
    .await;

    let open_send_raw: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT request_json FROM pm_swarm_slices WHERE slice_id = ?1",
                [&guarded_send_id],
                |row| row.get(0),
            )?)
        })
        .expect("read guarded_send request");
    let mut approved_send: Value = serde_json::from_str(&open_send_raw).expect("send json");
    approved_send["phase"] = json!("approved");
    approved_send["approvedEpoch"] = json!(0);
    let approved_send_raw = serde_json::to_string(&approved_send).expect("serialize send");
    let send_turns_before = fx.turns().len();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE pm_swarm_slices SET request_json = ?2 WHERE slice_id = ?1",
            [&guarded_send_id, &approved_send_raw],
        )?;
        Ok(())
    })
    .expect("seed approved send");
    tokio::time::timeout(TIMEOUT, async {
        loop {
            let current = db
                .get_pm_work_task(&guarded_send_id)
                .expect("get send task")
                .expect("present");
            if current.request.is_none()
                && current.outbox.iter().any(|msg| {
                    msg.text
                        .contains(af_desk_db::pm_swarm::work::MISSING_FULL_RESULT_BEFORE_SEND)
                })
            {
                assert!(current.accepted_at.is_none());
                break;
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("live WorkSupervisor::begin_send must stop truncated send");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        fx.outbox.bodies.lock().expect("outbox").is_empty(),
        "external connector must not be called"
    );
    assert_eq!(
        fx.turns().len(),
        send_turns_before,
        "guarded_send must not run another turn"
    );
    assert_eq!(turn_count_for(&guarded_send_session), 1);
    let send_stored = db
        .get_pm_work_task(&guarded_send_id)
        .expect("get send task after wait")
        .expect("present");
    assert!(
        send_stored.outbox.iter().any(|msg| {
            msg.text
                .contains(af_desk_db::pm_swarm::work::MISSING_FULL_RESULT_BEFORE_SEND)
        }),
        "guarded_send outbox notice must remain queued: {:#?}",
        send_stored.outbox
    );
    let send_view = until_in(
        &fx,
        &desk,
        &plan_id,
        &[("guarded_send", "waiting", Some("dependency"))],
    )
    .await;
    assert_eq!(
        task_in(&send_view, &plan_id, "guarded_send")["canResume"],
        false
    );
}

#[tokio::test]
async fn host_reviewer_auth_warning_is_shown_before_approval_and_redacted() {
    let fx = Fx::start("reviewer-auth-warn").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let secret = "sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let leaked_path = "/Users/exampleuser/.config/reviewer/auth.json";
    fs::write(
        fx.root.join("doctor.json"),
        json!({
            "doctor": {
                "checks": [
                    {
                        "id": "host.reviewer_auth",
                        "severity": "info",
                        "subject": "codex",
                        "message": format!("codex reviewer lacks credential {secret} {leaked_path}"),
                        "fix": format!("set OPENAI_API_KEY={secret} and read {leaked_path}")
                    },
                    {
                        "id": "host.reviewer_auth",
                        "severity": "info",
                        "subject": "claude",
                        "message": "claude reviewer lacks credential",
                        "fix": "set ANTHROPIC_API_KEY or CLAUDE_CODE_OAUTH_TOKEN in the environment `af continue` runs in"
                    }
                ]
            }
        })
        .to_string(),
    )
    .expect("doctor");
    let plan = fx.plan(&desk, one_run(json!({}))).await;
    let batches = format!("/api/projects/{}/swarm/batches", desk.project_id);
    let proposed = fx.ok(Method::GET, &batches, None).await;
    for warnings in [
        &plan["data"]["warnings"],
        &proposed["batches"][0]["warnings"],
    ] {
        let rows = warnings.as_array().expect("warnings array");
        let auth_rows: Vec<&Value> = rows
            .iter()
            .filter(|row| row["code"] == "reviewer_auth_missing")
            .collect();
        assert_eq!(auth_rows.len(), 2, "{warnings}");
        let joined = serde_json::to_string(&auth_rows).expect("serialize");
        assert!(joined.contains("codex"), "{joined}");
        assert!(joined.contains("claude"), "{joined}");
        assert!(joined.contains("격리된 HOME"), "{joined}");
        assert!(joined.contains("OPENAI_API_KEY"), "{joined}");
        assert!(joined.contains("ANTHROPIC_API_KEY"), "{joined}");
        assert!(!joined.contains(secret), "{joined}");
        assert!(!joined.contains("/Users/"), "{joined}");
        assert!(!joined.contains("exampleuser"), "{joined}");
        for row in auth_rows {
            assert_eq!(row["unblock"], Value::Null, "{row}");
        }
    }
}

#[tokio::test]
async fn provider_unavailable_and_review_auth_block_show_immediately_without_attach_stall() {
    let fx = Fx::start("review-auth-block").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;
    let plan = fx.plan(&desk, one_run(json!({}))).await;
    let task_id = plan["data"]["accepted"][0]["slice_id"]
        .as_str()
        .expect("slice_id")
        .to_string();
    let (status, approved) = fx.approve(&desk, &plan).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    let started = fx
        .until(&desk, "run id assigned", |view| {
            task(view, "app")["runId"].is_string()
        })
        .await;
    let run_id = task(&started, "app")["runId"]
        .as_str()
        .expect("runId")
        .to_string();

    let run_dir = desk.dir.join(".git/agent-flow/runs").join(&run_id);
    let review_dir = run_dir.join("review");
    fs::create_dir_all(&review_dir).expect("review dir");

    let secret = "sk-ant-api03-BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";
    let leaked_path = "/Users/alice/.config/codex/auth.json";
    fs::write(
        review_dir.join("42.unavailable.json"),
        json!({
            "reviewer": "codex",
            "cause": "not_authenticated",
            "exit_code": 1,
            "signal": null,
            "evidence": format!("login missing {secret} at {leaked_path}")
        })
        .to_string(),
    )
    .expect("unavailable json");

    fx.board(
        &desk,
        &task_id,
        &run_id,
        json!({
            "card_state": "IDLE",
            "attempt": { "task": "transient-backoff-task", "n": 1 },
            "waiting_on": "none",
            "waiting": { "kind": "provider_backoff", "since": 1 },
            "provider_block": {
                "category": "rate_limit",
                "exhausted": false,
                "retry_at": 999999,
                "error_seq": 42
            }
        }),
    );
    let transient_view = fx
        .until(&desk, "transient provider_block stays running", |view| {
            let shown = task(view, "app");
            shown["status"] == "running"
                && shown["canPause"] == true
                && shown["activity"] == "transient-backoff-task"
        })
        .await;
    assert_eq!(task(&transient_view, "app")["status"], "running");

    fx.board(
        &desk,
        &task_id,
        &run_id,
        json!({
            "card_state": "BLOCKED",
            "waiting_on": "none",
            "waiting": { "kind": "none", "since": 2 },
            "provider_block": Value::Null
        }),
    );
    let abort_only_view = fx
        .until(
            &desk,
            "abort-only BLOCKED ignores review unavailable json",
            |view| {
                let shown = task(view, "app");
                shown["status"] == "needs_review"
                    && shown["reason"] == "run_blocked"
                    && shown["activity"].is_null()
            },
        )
        .await;
    assert_eq!(task(&abort_only_view, "app")["canPause"], false);
    assert_eq!(task(&abort_only_view, "app")["canResume"], false);

    fx.board(
        &desk,
        &task_id,
        &run_id,
        json!({
            "card_state": "IDLE",
            "waiting_on": "none",
            "waiting": { "kind": "provider_backoff", "since": 3 },
            "provider_block": {
                "category": "auth",
                "exhausted": true,
                "retry_at": Value::Null,
                "error_seq": 42
            }
        }),
    );
    let auth_view = fx
        .until(&desk, "review auth block shown immediately", |view| {
            let shown = task(view, "app");
            let text = shown["activity"].as_str().unwrap_or("");
            shown["status"] == "needs_review"
                && shown["reason"] == "run_blocked"
                && text.contains("codex 리뷰어 인증이 필요해요")
        })
        .await;
    let shown = task(&auth_view, "app");
    let activity = shown["activity"].as_str().unwrap_or("");
    assert!(activity.contains("호스트 로그인 파일 미사용"), "{shown}");
    assert!(activity.contains("인증 해결 후"), "{shown}");
    assert!(
        activity.contains("af policy override provider_retry.max <n> --worktree <경로> --run <id>"),
        "{shown}"
    );
    assert!(
        activity.contains("af continue --worktree <경로>"),
        "{shown}"
    );
    assert!(
        activity.contains("현재 제외·오류 수 이상·override_max 이하"),
        "{shown}"
    );
    assert!(!activity.contains("다시 붙여 주세요"), "{shown}");
    assert!(!activity.contains(secret), "{shown}");
    assert!(!activity.contains("/Users/"), "{shown}");
    assert!(!activity.contains("alice"), "{shown}");
    assert_eq!(shown["unblock"], Value::Null, "{shown}");
    assert_eq!(shown["canPause"], false, "{shown}");
    assert_eq!(shown["canResume"], false, "{shown}");

    let access_denied_evidence =
        "Error: EACCES: permission denied, open '/var/lib/agent/session.lock'";
    fs::write(
        review_dir.join("43.unavailable.json"),
        json!({
            "reviewer": "codex",
            "cause": "access_denied",
            "exit_code": 1,
            "signal": null,
            "evidence": access_denied_evidence
        })
        .to_string(),
    )
    .expect("access denied unavailable json");
    fx.board(
        &desk,
        &task_id,
        &run_id,
        json!({
            "card_state": "IDLE",
            "waiting_on": "none",
            "waiting": { "kind": "provider_backoff", "since": 35 },
            "provider_block": {
                "category": "unknown",
                "exhausted": true,
                "retry_at": Value::Null,
                "error_seq": 43
            }
        }),
    );
    let access_denied_view = fx
        .until(
            &desk,
            "non-auth review block keeps evidence and command within 200 chars",
            |view| {
                let shown = task(view, "app");
                let text = shown["activity"].as_str().unwrap_or("");
                shown["status"] == "needs_review"
                    && shown["reason"] == "run_blocked"
                    && text.contains("access_denied")
            },
        )
        .await;
    let access_shown = task(&access_denied_view, "app");
    let access_text = access_shown["activity"].as_str().unwrap_or("");
    assert!(access_text.chars().count() <= 200, "{access_text}");
    assert!(access_text.contains("EACCES"), "{access_text}");
    assert!(access_text.contains("permission denied"), "{access_text}");
    assert!(access_text.contains("원인 해결 후"), "{access_text}");
    assert!(!access_text.contains("인증 해결 후"), "{access_text}");
    assert!(
        access_text
            .contains("af policy override provider_retry.max <n> --worktree <경로> --run <id>"),
        "{access_text}"
    );
    assert!(
        access_text.contains("af continue --worktree <경로>"),
        "{access_text}"
    );

    let outside = fx.root.join("outside-unavailable.json");
    fs::write(
        &outside,
        json!({
            "reviewer": "codex",
            "cause": "not_authenticated",
            "evidence": "symlink-should-not-be-read"
        })
        .to_string(),
    )
    .expect("outside");
    let target = review_dir.join("42.unavailable.json");
    fs::remove_file(&target).expect("remove regular unavailable");
    std::os::unix::fs::symlink(&outside, &target).expect("symlink unavailable");
    fx.board(
        &desk,
        &task_id,
        &run_id,
        json!({
            "card_state": "IDLE",
            "waiting_on": "none",
            "waiting": { "kind": "provider_backoff", "since": 4 },
            "provider_block": {
                "category": "auth",
                "exhausted": true,
                "retry_at": Value::Null,
                "error_seq": 42
            }
        }),
    );
    let sym_file_view = fx
        .until(
            &desk,
            "symlink unavailable json falls back safely",
            |view| {
                let shown = task(view, "app");
                let text = shown["activity"].as_str().unwrap_or("");
                shown["status"] == "needs_review"
                    && shown["reason"] == "run_blocked"
                    && text.contains("제공자·리뷰어 인증이 필요해요")
            },
        )
        .await;
    assert!(
        !task(&sym_file_view, "app")["activity"]
            .as_str()
            .unwrap_or("")
            .contains("symlink-should-not-be-read"),
        "{sym_file_view}"
    );

    fs::remove_file(&target).expect("remove symlink");
    let oversized_evidence = format!("oversize-should-not-be-read-{}", "x".repeat(4200));
    fs::write(
        &target,
        json!({
            "reviewer": "codex",
            "cause": "not_authenticated",
            "evidence": oversized_evidence
        })
        .to_string(),
    )
    .expect("oversized file");
    fx.board(
        &desk,
        &task_id,
        &run_id,
        json!({
            "card_state": "IDLE",
            "waiting_on": "none",
            "waiting": { "kind": "provider_backoff", "since": 5 },
            "provider_block": {
                "category": "oversize_cat_check",
                "exhausted": true,
                "retry_at": Value::Null,
                "error_seq": 42
            }
        }),
    );
    let oversized_view = fx
        .until(
            &desk,
            "oversized unavailable json falls back safely",
            |view| {
                let shown = task(view, "app");
                let text = shown["activity"].as_str().unwrap_or("");
                shown["status"] == "needs_review"
                    && shown["reason"] == "run_blocked"
                    && text.contains("oversize_cat_check")
                    && !text.contains("oversize-should-not-be-read")
            },
        )
        .await;
    let oversized_shown = task(&oversized_view, "app");
    let oversized_text = oversized_shown["activity"].as_str().unwrap_or("");
    assert!(oversized_text.contains("원인 해결 후"), "{oversized_view}");
    assert!(!oversized_text.contains("인증 해결 후"), "{oversized_view}");
    assert!(
        oversized_text
            .contains("af policy override provider_retry.max <n> --worktree <경로> --run <id>"),
        "{oversized_view}"
    );
    assert!(
        oversized_text.contains("af continue --worktree <경로>"),
        "{oversized_view}"
    );
    assert_eq!(task(&oversized_view, "app")["canPause"], false);

    let outside_review_dir = fx.root.join("outside-review-dir");
    fs::create_dir_all(&outside_review_dir).expect("outside review dir");
    fs::write(
        outside_review_dir.join("42.unavailable.json"),
        json!({
            "reviewer": "codex",
            "cause": "not_authenticated",
            "evidence": "dir-symlink-should-not-be-read"
        })
        .to_string(),
    )
    .expect("outside dir file");
    fs::remove_dir_all(&review_dir).expect("remove review dir");
    std::os::unix::fs::symlink(&outside_review_dir, &review_dir).expect("symlink review dir");
    fx.board(
        &desk,
        &task_id,
        &run_id,
        json!({
            "card_state": "IDLE",
            "waiting_on": "none",
            "waiting": { "kind": "provider_backoff", "since": 6 },
            "provider_block": {
                "category": "dir_symlink_cat_check",
                "exhausted": true,
                "retry_at": Value::Null,
                "error_seq": 42
            }
        }),
    );
    let sym_dir_view = fx
        .until(&desk, "symlink review dir falls back safely", |view| {
            let shown = task(view, "app");
            let text = shown["activity"].as_str().unwrap_or("");
            shown["status"] == "needs_review"
                && shown["reason"] == "run_blocked"
                && text.contains("dir_symlink_cat_check")
                && !text.contains("dir-symlink-should-not-be-read")
        })
        .await;
    assert_eq!(task(&sym_dir_view, "app")["canResume"], false);
}

#[tokio::test]
async fn plan_slices_resolves_head_when_base_oid_omitted_and_keeps_explicit_validation() {
    let fx = Fx::start("auto-base-oid").await;
    fx.turn_on().await;
    let desk = fx.project("alpha").await;

    let run_plan_raw = async |target: &Desk, label: &str, mut arguments: Value| -> Value {
        if arguments.get("slices").is_none() {
            arguments["slices"] = one_run(json!({}));
        }
        fx.rule(
            label,
            json!([
                { "list": "afdesk_pm" },
                {
                    "server": "afdesk_pm",
                    "tool": "plan_slices",
                    "arguments": arguments,
                }
            ]),
        );
        fx.say(&target.pm, label).await;
        let turn = fx.turn(label).await;
        let out = turn["results"][1]["result"].clone();
        fs::remove_file(fx.last_turn_file()).expect("consume turn");
        out
    };

    let omitted = run_plan_raw(&desk, "omit base", json!({})).await;
    assert_eq!(omitted["isError"], false, "{omitted}");
    let batches = fx
        .ok(
            Method::GET,
            &format!("/api/projects/{}/swarm/batches", desk.project_id),
            None,
        )
        .await;
    let first_id = omitted["structuredContent"]["data"]["plan_id"]
        .as_str()
        .expect("plan_id");
    let first_batch = batches["batches"]
        .as_array()
        .expect("batches")
        .iter()
        .find(|batch| batch["batchId"] == first_id)
        .expect("first batch");
    assert_eq!(first_batch["baseOid"], desk.head, "{first_batch}");

    let blank = run_plan_raw(&desk, "blank base", json!({ "baseOid": "   " })).await;
    assert_eq!(blank["isError"], false, "{blank}");
    let batches_after_blank = fx
        .ok(
            Method::GET,
            &format!("/api/projects/{}/swarm/batches", desk.project_id),
            None,
        )
        .await;
    let second_id = blank["structuredContent"]["data"]["plan_id"]
        .as_str()
        .expect("plan_id");
    let second_batch = batches_after_blank["batches"]
        .as_array()
        .expect("batches")
        .iter()
        .find(|batch| batch["batchId"] == second_id)
        .expect("second batch");
    assert_eq!(second_batch["baseOid"], desk.head, "{second_batch}");

    let null_base = run_plan_raw(&desk, "null base", json!({ "baseOid": Value::Null })).await;
    assert_eq!(null_base["isError"], false, "{null_base}");
    let batches_after_null = fx
        .ok(
            Method::GET,
            &format!("/api/projects/{}/swarm/batches", desk.project_id),
            None,
        )
        .await;
    let third_id = null_base["structuredContent"]["data"]["plan_id"]
        .as_str()
        .expect("plan_id");
    let third_batch = batches_after_null["batches"]
        .as_array()
        .expect("batches")
        .iter()
        .find(|batch| batch["batchId"] == third_id)
        .expect("third batch");
    assert_eq!(third_batch["baseOid"], desk.head, "{third_batch}");

    let bad_explicit = run_plan_raw(
        &desk,
        "bad explicit base",
        json!({ "baseOid": "not-a-valid-commit-oid" }),
    )
    .await;
    let rejected = bad_explicit["structuredContent"]["data"]["rejected"]
        .as_array()
        .expect("rejected");
    assert_eq!(rejected.len(), 1, "{bad_explicit}");
    assert_eq!(
        rejected[0]["reasons"],
        json!(["invalid_base_oid"]),
        "{bad_explicit}"
    );

    let empty_dir = fx.root.join("empty-nogit");
    fs::create_dir_all(&empty_dir).expect("empty dir");
    let created = fx
        .ok(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "empty-nogit", "path": empty_dir.display().to_string() })),
        )
        .await;
    let empty_project_id = created["project"]["id"].as_str().expect("id").to_string();
    let empty_pm = fx
        .ok(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": empty_project_id,
                "role": "pm",
                "provider": "claude",
                "model": "claude-sonnet-4-5"
            })),
        )
        .await["session"]["id"]
        .as_str()
        .expect("pm")
        .to_string();
    let empty_desk = Desk {
        project_id: empty_project_id,
        dir: empty_dir,
        head: String::new(),
        pm: empty_pm,
    };
    let no_git = run_plan_raw(&empty_desk, "nogit base", json!({})).await;
    assert_eq!(no_git["isError"], true, "{no_git}");
    assert_eq!(
        no_git["structuredContent"]["error"]["code"], "invalid_base_oid",
        "{no_git}"
    );

    let unborn_dir = fx.root.join("unborn-head");
    fs::create_dir_all(&unborn_dir).expect("unborn dir");
    git(&unborn_dir, &["init", "-q", "-b", "main"]);
    let unborn_created = fx
        .ok(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "unborn-head", "path": unborn_dir.display().to_string() })),
        )
        .await;
    let unborn_project_id = unborn_created["project"]["id"]
        .as_str()
        .expect("id")
        .to_string();
    let unborn_pm = fx
        .ok(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": unborn_project_id,
                "role": "pm",
                "provider": "claude",
                "model": "claude-sonnet-4-5"
            })),
        )
        .await["session"]["id"]
        .as_str()
        .expect("pm")
        .to_string();
    let unborn_desk = Desk {
        project_id: unborn_project_id,
        dir: unborn_dir,
        head: String::new(),
        pm: unborn_pm,
    };
    let unborn = run_plan_raw(&unborn_desk, "unborn head base", json!({})).await;
    assert_eq!(unborn["isError"], true, "{unborn}");
    assert_eq!(
        unborn["structuredContent"]["error"]["code"], "invalid_base_oid",
        "{unborn}"
    );
}

#[tokio::test]
async fn worker_tool_result_allows_empty_reply_across_providers_and_rejects_unsubmitted_blanks() {
    let claude = SupportedProvider::Claude;
    let codex = SupportedProvider::Codex;
    let agy = SupportedProvider::Agy;
    let grok = SupportedProvider::Grok;

    let fx = Fx::start("empty-reply-tool-result").await;
    let empty_acp = r##"#!__PY__
import json, sys, urllib.request
if sys.argv[1:] == ["--version"]:
    print("1.6.7", flush=True)
    sys.exit(0)
if "acp" not in sys.argv and "--no-memory" not in sys.argv:
    sys.exit(0)
responses = json.loads(r'''__RESPONSES__''')
servers = {}
def emit(obj):
    print(json.dumps(obj), flush=True)
def rpc(server, token, method, params):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
    headers = {"Content-Type": "application/json", "Authorization": token}
    req = urllib.request.Request(server["url"], data=body, method="POST", headers=headers)
    return json.loads(urllib.request.urlopen(req, timeout=20).read().decode())
def ask_allow(session_id, name, args):
    call = {"sessionUpdate": "tool_call", "toolCallId": "call-1", "name": name, "args": args, "status": "pending", "kind": "other", "title": "Run " + name, "rawInput": args}
    options = [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}, {"optionId": "deny", "name": "Deny", "kind": "reject_once"}]
    emit({"jsonrpc": "2.0", "id": "ask-" + name, "method": "session/request_permission", "params": {"sessionId": session_id, "toolCall": call, "options": options}})
    return json.loads(sys.stdin.readline())["result"]["outcome"].get("optionId")
for line in sys.stdin:
    if not line.strip():
        continue
    msg = json.loads(line)
    method, params = msg.get("method"), msg.get("params", {})
    if method is None or "id" not in msg:
        continue
    result = responses.get(method, {})
    if method == "session/new":
        servers = {server["name"]: server for server in params.get("mcpServers", [])}
        result = result or {"sessionId": "empty-acp-1"}
    elif method == "session/set_mode":
        result = {"modeId": params["modeId"]}
    elif method == "session/set_config_option":
        result = {"configOptions": [{"id": params["configId"], "type": "select", "currentValue": params["value"]}]}
    elif method == "session/prompt":
        prompt_text = "".join(part.get("text", "") for part in params.get("prompt", []) if isinstance(part, dict))
        if "# agy-ok" in prompt_text and "afdesk_work_items" in servers:
            server = servers["afdesk_work_items"]
            token = server["headers"][0]["value"]
            if ask_allow(params["sessionId"], "mcp_afdesk_work_items_desk_session_work_submit_result", {"title": "t"}) == "allow":
                res = rpc(server, token, "tools/call", {"name": "desk_session_work_submit_result", "arguments": {"title": "AGY result", "content": "ok"}})
                assert "result" in res, res
        result = {"stopReason": "end_turn"}
    emit({"jsonrpc": "2.0", "id": msg["id"], "result": result})
    if method == "session/close":
        break
"##;
    let agy_responses = super::support::agy_measured_acp_responses();
    write_exec(
        &fx.root.join("bin").join(agy.descriptor().binary_name),
        &empty_acp
            .replace("__PY__", python3_path())
            .replace("__RESPONSES__", &agy_responses.to_string()),
    );
    let grok_responses = json!({
        "initialize": { "protocolVersion": 1, "agentCapabilities": { "mcpCapabilities": { "http": true, "sse": true } } },
        "session/new": { "sessionId": "grok-empty-1" },
        "_x.ai/hooks/list": {
            "result": {
                "hooks": [
                    { "name": "plugin/desk-ask-first/shell", "matcher": "^Bash$", "disabled": false },
                    { "name": "plugin/desk-ask-first/other", "matcher": "^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$", "disabled": false }
                ]
            }
        }
    });
    write_exec(
        &fx.root.join("bin").join(grok.descriptor().binary_name),
        &empty_acp
            .replace("__PY__", python3_path())
            .replace("__RESPONSES__", &grok_responses.to_string()),
    );
    fx.turn_on().await;
    if cfg!(target_os = "macos") {
        fx.ok(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "agyReadOnlySandbox": true } })),
        )
        .await;
    }

    let desk = fx.project("empty-reply").await;
    fx.rule_with(json!({
        "when": "# claude-ok",
        "say": "",
        "steps": [work_tool("submit_result", json!({ "title": "Claude result", "content": "done" }))]
    }));
    fx.rule_with(json!({
        "when": "# codex-ok",
        "say": "",
        "steps": [work_tool("submit_result", json!({ "title": "Codex result", "content": "done" }))]
    }));
    fx.rule_with(json!({
        "when": "# claude-bad",
        "say": "",
        "steps": [work_tool("submit_result", json!({ "title": "Missing content" }))]
    }));
    fx.rule_with(json!({
        "when": "# claude-early",
        "say": "",
        "steps": [
            work_tool("submit_result", json!({ "title": "Early result", "content": "done" })),
            { "hold": "claude-early" }
        ]
    }));
    fx.rule_with(json!({
        "when": "# claude-stop",
        "say": "",
        "steps": [
            work_tool("submit_result", json!({ "title": "Stopped result", "content": "done" })),
            { "hold": "claude-stop" }
        ]
    }));
    let mut slices = vec![
        slice(
            "claude-ok",
            claude.id(),
            json!({ "completion": "human_approval" }),
        ),
        slice(
            "codex-ok",
            codex.id(),
            json!({ "completion": "human_approval" }),
        ),
        slice(
            "claude-bad",
            claude.id(),
            json!({ "completion": "human_approval" }),
        ),
        slice(
            "claude-early",
            claude.id(),
            json!({ "completion": "human_approval" }),
        ),
        slice(
            "claude-stop",
            claude.id(),
            json!({ "completion": "human_approval" }),
        ),
    ];
    if cfg!(target_os = "macos") {
        slices.push(slice(
            "agy-ok",
            agy.id(),
            json!({ "completion": "human_approval", "model": "gemini-4-neon" }),
        ));
    }
    fx.run_plan(&desk, Value::Array(slices)).await;

    let wait_turn_done = |sid: String, want_turns: usize| {
        let fx = &fx;
        async move {
            tokio::time::timeout(TIMEOUT, async {
                loop {
                    let snap = fx
                        .ok(Method::GET, &format!("/api/sessions/{sid}/snapshot"), None)
                        .await;
                    let turns = snap["turns"].as_array().expect("turns");
                    if turns.len() >= want_turns
                        && turns[want_turns - 1]["status"]
                            .as_str()
                            .is_some_and(|st| matches!(st, "completed" | "failed" | "interrupted"))
                    {
                        return snap;
                    }
                    tokio::time::sleep(POLL).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("session {sid} turn {want_turns} did not settle"))
        }
    };

    fx.held("claude-early").await;
    let early_view = fx
        .until(&desk, "claude-early request opened", |view| {
            task(view, "claude-early")["request"]["id"].is_string()
        })
        .await;
    let early = task(&early_view, "claude-early");
    let early_sid = early["sessionId"].as_str().expect("early sid").to_string();
    let (early_status, early_resp) = fx
        .answer(
            &early,
            json!({ "kind": "approval", "decision": "allow_once" }),
        )
        .await;
    assert_eq!(early_status, StatusCode::OK, "{early_resp}");
    let after_early = fx
        .until(&desk, "claude-early accepted before turn end", |view| {
            task(view, "claude-early")["request"].is_null()
        })
        .await;
    assert_eq!(
        task(&after_early, "claude-early")["status"],
        "done",
        "{after_early}"
    );
    fx.release("claude-early");
    let early_snap = wait_turn_done(early_sid.clone(), 1).await;
    assert_eq!(
        early_snap["turns"][0]["status"], "completed",
        "{early_snap}"
    );
    assert!(early_snap["turns"][0]["error"].is_null(), "{early_snap}");
    let early_turn_id = early_snap["turns"][0]["id"]
        .as_str()
        .expect("early turn id");
    assert!(
        !fx.db()
            .has_pm_work_request_for_turn(&early_sid, early_turn_id)
            .expect("flag check"),
        "turn flag must be cleared after turn completion"
    );
    let early_text = early_snap["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|row| &row["item"])
        .find(|item| item["kind"] == "assistant_message")
        .and_then(|item| item["text"].as_str())
        .expect("early assistant message");
    assert!(
        early_text.is_empty(),
        "claude-early leaked text: {early_text}"
    );

    fx.held("claude-stop").await;
    let stop_view = fx
        .until(&desk, "claude-stop request opened", |view| {
            task(view, "claude-stop")["request"]["id"].is_string()
        })
        .await;
    let stop_sid = task(&stop_view, "claude-stop")["sessionId"]
        .as_str()
        .expect("stop sid")
        .to_string();
    let stop_turn_id = fx
        .ok(
            Method::GET,
            &format!("/api/sessions/{stop_sid}/snapshot"),
            None,
        )
        .await["turns"][0]["id"]
        .as_str()
        .expect("stop turn id")
        .to_string();
    assert!(
        fx.db()
            .has_pm_work_request_for_turn(&stop_sid, &stop_turn_id)
            .expect("stop flag set"),
        "turn flag must exist while request is open"
    );
    fx.ok(
        Method::POST,
        &format!("/api/sessions/{stop_sid}/interrupt"),
        None,
    )
    .await;
    let stop_snap = wait_turn_done(stop_sid.clone(), 1).await;
    assert_eq!(
        stop_snap["turns"][0]["status"], "interrupted",
        "{stop_snap}"
    );
    assert!(
        !fx.db()
            .has_pm_work_request_for_turn(&stop_sid, &stop_turn_id)
            .expect("stop flag cleared"),
        "turn flag must be cleared on interrupt"
    );
    fx.release("claude-stop");

    let view = fx
        .until(&desk, "empty-reply tasks settled", |view| {
            let ok_names: &[&str] = if cfg!(target_os = "macos") {
                &["claude-ok", "codex-ok", "agy-ok"]
            } else {
                &["claude-ok", "codex-ok"]
            };
            task(view, "claude-bad")["sessionId"].is_string()
                && ok_names.iter().all(|name| {
                    task(view, name)["status"] == "needs_review"
                        && task(view, name)["reason"] == "result"
                })
        })
        .await;

    let ok_names: &[&str] = if cfg!(target_os = "macos") {
        &["claude-ok", "codex-ok", "agy-ok"]
    } else {
        &["claude-ok", "codex-ok"]
    };
    for name in ok_names {
        let sid = task(&view, name)["sessionId"]
            .as_str()
            .expect("sid")
            .to_string();
        let snap = wait_turn_done(sid, 1).await;
        let turn = &snap["turns"][0];
        assert_eq!(turn["status"], "completed", "{name}: {snap}");
        assert!(turn["error"].is_null(), "{name}: {snap}");
        let text = snap["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|row| &row["item"])
            .find(|item| item["kind"] == "assistant_message")
            .and_then(|item| item["text"].as_str())
            .expect("assistant message");
        assert!(text.is_empty(), "{name} leaked text: {text}");
    }

    let codex_sid = task(&view, "codex-ok")["sessionId"]
        .as_str()
        .expect("codex sid")
        .to_string();
    fx.rule_with(json!({
        "when": "follow-up-empty",
        "say": "",
        "steps": []
    }));
    fx.say(&codex_sid, "follow-up-empty").await;
    let codex_followup = wait_turn_done(codex_sid, 2).await;
    assert_eq!(
        codex_followup["turns"][1]["status"], "failed",
        "{codex_followup}"
    );
    assert_eq!(
        codex_followup["turns"][1]["error"]["code"], "empty_cli_response",
        "{codex_followup}"
    );
    assert_eq!(
        codex_followup["turns"][1]["error"]["message"], "모델이 답변을 반환하지 않았습니다.",
        "{codex_followup}"
    );

    let claude_bad_sid = task(&view, "claude-bad")["sessionId"]
        .as_str()
        .expect("claude-bad sid")
        .to_string();
    let claude_bad_snap = wait_turn_done(claude_bad_sid, 1).await;
    assert_eq!(
        claude_bad_snap["turns"][0]["status"], "failed",
        "{claude_bad_snap}"
    );
    assert_eq!(
        claude_bad_snap["turns"][0]["error"]["code"], "empty_cli_response",
        "{claude_bad_snap}"
    );

    for provider in SupportedProvider::ALL {
        let when = format!("plain-empty-{}", provider.id());
        fx.rule_with(json!({
            "when": when,
            "say": "",
            "steps": []
        }));
        let mut body = json!({
            "provider": provider.id(),
            "cwd": desk.dir.display().to_string()
        });
        if provider == agy {
            body["model"] = json!("gemini-4-neon");
        }
        let sid = fx.ok(Method::POST, "/api/sessions", Some(body)).await["session"]["id"]
            .as_str()
            .expect("plain sid")
            .to_string();
        fx.say(&sid, &when).await;
        let snap = wait_turn_done(sid, 1).await;
        assert_eq!(
            snap["turns"][0]["status"],
            "failed",
            "{}: {snap}",
            provider.id()
        );
        assert_eq!(
            snap["turns"][0]["error"]["code"],
            "empty_cli_response",
            "{}: {snap}",
            provider.id()
        );
        assert_eq!(
            snap["turns"][0]["error"]["message"],
            "모델이 답변을 반환하지 않았습니다.",
            "{}: {snap}",
            provider.id()
        );
    }
}
