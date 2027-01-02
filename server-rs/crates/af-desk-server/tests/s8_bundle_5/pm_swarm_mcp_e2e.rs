#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use af_desk_db::rusqlite::{Connection, OpenFlags, OptionalExtension};
use af_desk_db::{DeskDb, NewPmSwarmSlice, SliceMode, SliceProvenance, SliceState};
use af_desk_server::mcp_contract::validate_codemode_tool_descriptor;
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

#[path = "../support/pm_workflow_plan.rs"]
mod workflow_plan;
#[path = "../support/pm_workflow_start.rs"]
mod workflow_start;

const TEST_TOKEN: &str = "pm-swarm-mcp-e2e-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(25);
const PM_TOOLS: [&str; 5] = [
    "get_project_status",
    "start_session",
    "message_session",
    "plan_slices",
    "read_worker_digest",
];

const RECORDING_PROVIDER: &str = r#"#!__PY__
import json, os, sys, threading, time, urllib.request
log = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(sys.argv[0]))), "logs")
argv = sys.argv[1:]
if "-p" in argv and "--input-format" not in argv and "--" not in argv and all(a.startswith("--") for a in argv[argv.index("-p") + 1:][:1]):
    argv.insert(argv.index("-p") + 1, (sys.stdin.read() or sys.exit('fake cli: empty input')))
servers = {}
def emit(obj):
    print(json.dumps(obj), flush=True)

if argv == ["--version"]:
    print("2.1.353 (Claude Code)", flush=True)
    sys.exit(0)

if len(argv) >= 2 and argv[0] == "auth" and argv[1] == "status":
    mode_file = os.path.join(log, "auth-mode")
    mode = "logged_in"
    if os.path.exists(mode_file):
        with open(mode_file) as f:
            mode = f.read().strip() or "logged_in"
    with open(os.path.join(log, "auth-probes.log"), "a") as f:
        f.write(mode + "\n")
    if mode == "logged_out":
        emit({
            "loggedIn": False,
            "authMethod": "none",
            "apiProvider": "firstParty",
            "apiKeySource": "none",
        })
        sys.exit(0)
    if mode == "malformed":
        print("{malformed-auth-status", flush=True)
        sys.exit(0)
    emit({
        "loggedIn": True,
        "authMethod": "claude.ai",
        "apiProvider": "firstParty",
        "apiKeySource": "none",
        "subscriptionType": "max",
        "accountId": "acct-pm-e2e-synthetic",
        "orgId": "org-pm-e2e-synthetic",
    })
    sys.exit(0)

if "acp" in argv:
    for raw in sys.stdin:
        req = json.loads(raw)
        if "id" not in req or "method" not in req:
            continue
        method = req["method"]
        result = {}
        if method == "initialize":
            result = {"protocolVersion":1,"agentCapabilities":{"mcpCapabilities":{"http":True}}}
        if method in ("session/new","session/load"):
            sid = req["params"].get("sessionId","agy-test")
            for entry in req["params"].get("mcpServers",[]):
                if "url" in entry:
                    servers[entry["name"]] = {"url":entry["url"],"headers":{h["name"]:h["value"] for h in entry.get("headers",[])}}
            result = {"sessionId":sid,"modes":{"currentModeId":"plan","availableModes":[{"id":"plan","name":"Plan"}]}}
        if method == "session/prompt":
            break
        emit({"jsonrpc":"2.0","id":req["id"],"result":result})
for i, arg in enumerate(argv):
    if arg == "--mcp-config" and i + 1 < len(argv):
        try:
            cfg = json.load(open(argv[i + 1]))
        except Exception:
            continue
        servers.update(cfg.get("mcpServers", {}))
for arg in argv:
    if arg.startswith("mcp_servers.") and "=" in arg:
        key, value = arg.split("=",1)
        _, name, prop = key.split(".",2)
        if prop == "url":
            servers.setdefault(name,{})["url"] = json.loads(value)
        if prop == "bearer_token_env_var":
            servers.setdefault(name,{})["headers"] = {"Authorization":"Bearer " + os.environ[json.loads(value)]}
scenario_file = os.path.join(log, "scenario")
scenario = open(scenario_file).read().strip() if os.path.exists(scenario_file) else ""
ctx_file = os.path.join(log, "ctx.json")
ctx = json.load(open(ctx_file)) if os.path.exists(ctx_file) else {}
provider_sid = ("codex-pm-%d" if "exec" in argv else "claude-pm-%d") % os.getpid()
resume_sid = None
for i, arg in enumerate(argv):
    if arg in ("--resume", "resume") and i + 1 < len(argv):
        resume_sid = argv[i + 1]
        break
stdin_prompt = (sys.stdin.read() or sys.exit('fake cli: empty input')) if "acp" not in argv and "exec" in argv and "-" in argv else ""
record = {
    "argv": argv,
    "servers": sorted(servers),
    "pm": None,
    "ro": None,
    "scenario": scenario,
    "provider_session_id": provider_sid,
    "resume_session_id": resume_sid,
    "stdin_prompt": stdin_prompt,
}

def rpc(name, method, params=None, rid=1):
    srv = servers[name]
    body = json.dumps({"jsonrpc": "2.0", "id": rid, "method": method, "params": params or {}}).encode()
    headers = dict(srv.get("headers", {}))
    headers["Content-Type"] = "application/json"
    req = urllib.request.Request(srv["url"], data=body, method="POST", headers=headers)
    try:
        return json.loads(urllib.request.urlopen(req, timeout=20).read().decode())
    except Exception as exc:
        return {"transport_error": str(exc)}

def pm_tool(tool, args):
    return rpc("afdesk_pm", "tools/call", {"name": tool, "arguments": args})

def start_args(request_id, provider="claude"):
    return {
        "requestId": request_id,
        "provider": provider,
        "model": "claude-sonnet-4-5",
        "ownedPaths": ["src/a.rs"],
        "prompt": "implement the change",
    }

pm = []
if "afdesk_ro" in servers and scenario in ("full", "boff", "budget"):
    for _ in range(6 if scenario == "budget" else 1):
        record["ro"] = rpc("afdesk_ro", "tools/call", {"name": "get_qa_status", "arguments": {"projectId": ctx.get("projectId", "")}})
if "afdesk_pm" in servers:
    if scenario == "full":
        pm.append(["tools_list", rpc("afdesk_pm", "tools/list")])
        pm.append(["status", pm_tool("get_project_status", {})])
        pm.append(["status_unknown_key", pm_tool("get_project_status", {"bogus": 1})])
        pm.append(["digest", pm_tool("read_worker_digest", {"cardId": "card-1"})])
        pm.append(["digest_cross_project", pm_tool("read_worker_digest", {"cardId": "card-x"})])
        pm.append(["plan", pm_tool("plan_slices", {"baseOid": ctx["head"], "slices": [{"ref": "s1", "task": "Update the module", "ownedPaths": ["src/**"], "acceptanceCommand": "cargo test", "provider": "claude", "model": "claude-sonnet-4-5"}]})])
        pm.append(["start", pm_tool("start_session", start_args("0190A1B2-C3D4-7E5F-8A9B-000000001234"))])
        pm.append(["start_unknown_key", pm_tool("start_session", dict(start_args("req-full-2"), bogus=True))])
        pm.append(["message_session", pm_tool("message_session", {"sessionId": ctx["sameSession"], "message": "hello from the PM"})])
        pm.append(["message_cross_project", pm_tool("message_session", {"sessionId": ctx["otherSession"], "message": "hello"})])
        pm.append(["message_card", pm_tool("message_session", {"cardId": "card-1", "message": "hello"})])
    elif scenario == "card_report":
        for card in ("live", "card-x", "missing"):
            pm.append(["message_" + card, pm_tool("message_session", {"cardId": card, "message": "DONT_FORWARD_THIS"})])
        for card in ("live", "finished", "queued", "wrong", "stale", "conflict", "shared-a", "shared-b", "card-x"):
            pm.append([card, pm_tool("read_worker_digest", {"cardId": card, "maxLines": 1 if card == "finished" else 10})])
    elif scenario == "stage4":
        slices = [{"ref": name, "task": "  Update module " + name + " reporting  ", "ownedPaths": ["src/" + name + ".rs"], "acceptanceCommand": "cargo test", "provider": "claude", "model": "claude-sonnet-4-5"} for name in ("a", "b")]
        pm.append(["plan", pm_tool("plan_slices", {"baseOid": ctx["head"], "slices": slices})])
    elif scenario == "concurrent":
        barrier = threading.Barrier(2)
        out = [None, None]
        def worker(i):
            barrier.wait()
            args = start_args("req-conc-%d" % i)
            args["ownedPaths"] = ["src/a.rs" if i == 0 else "src/b.rs"]
            out[i] = pm_tool("start_session", args)
        threads = [threading.Thread(target=worker, args=(i,)) for i in range(2)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        pm.append(["start_a", out[0]])
        pm.append(["start_b", out[1]])
    elif scenario == "estop_late":
        open(os.path.join(log, "hold-host"), "w").write("1")
        pm.append(["start_late_estop", pm_tool("start_session", start_args("req-late-1"))])
    elif scenario == "agy":
        pm.append(["start_agy", pm_tool("start_session", start_args("req-agy-1", "agy"))])
    elif scenario == "estop":
        open(os.path.join(log, "ready"), "w").write("1")
        deadline = time.time() + 20
        while not os.path.exists(os.path.join(log, "go")) and time.time() < deadline:
            time.sleep(0.005)
        pm.append(["start_after_estop", pm_tool("start_session", start_args("req-estop-1"))])
    elif scenario == "queued":
        if not os.path.exists(os.path.join(log, "first-done")):
            open(os.path.join(log, "first-done"), "w").write("1")
            open(os.path.join(log, "ready"), "w").write("1")
            deadline = time.time() + 20
            while not os.path.exists(os.path.join(log, "go")) and time.time() < deadline:
                time.sleep(0.005)
            pm.append(["first", {}])
        else:
            pm.append(["start_queued", pm_tool("start_session", start_args("req-queued-1"))])
    elif scenario == "calls":
        for label, tool, args in json.load(open(os.path.join(log, "calls.json"))):
            pm.append([label, pm_tool(tool, args)])
    elif scenario == "handoff":
        with open(os.path.join(log, "handoff.tmp"), "w") as f:
            json.dump(servers["afdesk_pm"], f)
        os.replace(os.path.join(log, "handoff.tmp"), os.path.join(log, "handoff.json"))
        deadline = time.time() + 20
        while not os.path.exists(os.path.join(log, "go")) and time.time() < deadline:
            time.sleep(0.005)
        pm.append(["handoff", {}])
    elif scenario == "budget":
        for i in range(7):
            pm.append(["status_%d" % i, pm_tool("get_project_status", {})])
    record["pm"] = pm
if "afdesk_home" in servers and scenario == "home":
    record["tools"] = rpc("afdesk_home","tools/list")["result"]["tools"]
    record["status"] = rpc("afdesk_home","tools/call",{"name":"get_all_status","arguments":{}})["result"]
    record["message"] = rpc("afdesk_home","tools/call",{"name":"message_pm","arguments":{"projectId":ctx["projectId"],"message":"Request project status"}})["result"]
if "acp" in argv:
    forbidden = os.path.join(log,"sandbox-write")
    try:
        open(forbidden,"w").close()
        raise RuntimeError("Sandbox permitted a write outside its temporary directory")
    except PermissionError:
        pass
    emit({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":sid,"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":json.dumps(record)}}}})
    emit({"jsonrpc":"2.0","id":req["id"],"result":{"stopReason":"end_turn"}})
    for raw in sys.stdin:
        req = json.loads(raw)
        if "id" in req:
            emit({"jsonrpc":"2.0","id":req["id"],"result":{}})
        if req.get("method") == "session/close":
            break
    sys.exit(0)
tmp_path = os.path.join(log, ".call-%d.tmp" % os.getpid())
call_path = os.path.join(log, "call-%d.json" % os.getpid())
with open(tmp_path, "w") as f:
    json.dump(record, f)
os.replace(tmp_path, call_path)
if "exec" in argv:
    print(json.dumps({"type":"thread.started","thread_id":provider_sid}))
    print(json.dumps({"type":"item.completed","item":{"type":"agent_message","text":"ok"}}))
    print(json.dumps({"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}))
    sys.exit(0)
print(json.dumps({"type": "system", "subtype": "init", "session_id": provider_sid}))
print(json.dumps({"type": "assistant", "message": {"id": "m" + provider_sid, "content": [{"type": "text", "text": "ok"}]}}))
print(json.dumps({"type": "result", "subtype": "success", "session_id": provider_sid, "result": "ok"}))
"#;

const FAKE_AF_SCRIPT: &str = r#"#!/bin/sh
set -eu
root="${0%/*}"
cmd="${1:-}"
case "$cmd" in
  scope)
    [ "$2" = exec ] || exit 2
    while [ "$#" -gt 0 ] && [ "$1" != -- ]; do shift; done
    shift
    case "$1" in
      "$root/bin/claude"|"$root/bin/codex"|"$root/bin/agy"|"$root/bin/synthetic-cli") exec "$@" ;;
      *) exit 2 ;;
    esac
    ;;
  host)
    if [ "${AGENT_FLOW_STATE_ROOT:-}" = "$root/pm-start" ] && [ ! -f "$root/logs/host-go" ]; then
      : > "$root/logs/host-ready"
      i=0
      while [ ! -f "$root/logs/host-go" ] && [ "$i" -lt 4000 ]; do
        sleep 0.005
        i=$((i+1))
      done
    fi
    printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d'
    exit 0
    ;;
  state-root)
    state="$root/state-root"
    if [ -f "$root/logs/hold-host" ] && [ . -ef "$root/alpha" ]; then
      state="$root/pm-start"
    fi
    printf '{"resolved":"%s","source":"env"}\n' "$state"
    exit 0
    ;;
  start)
    if [ "$2" != "--request-id" ] || [ "${#3}" != 36 ] || ! printf '%s' "$3" | grep -Eq '^[[:xdigit:]]{8}(-[[:xdigit:]]{4}){3}-[[:xdigit:]]{12}$'; then
      printf '%s\n' 'invalid_request_id' >&2
      exit 2
    fi
    for task do :; done
    printf '%s\n' "$task" >> "$root/af-tasks.log"
    printf '%s\n' "$*" >> "$root/af-start.log"
    printf '%s\n' "${AF_HUMAN_SURFACE-unset}" >> "$root/af-start-env.log"
    while [ -f "$root/hold-start" ]; do sleep 0.02; done
    n=$(wc -l < "$root/af-start.log" | tr -d ' ')
    if [ -f "$root/fail-start-$n" ]; then exit 1; fi
    if [ -f "$root/show-started-run" ]; then
      printf '{"schema":"af-board/1","runs":[{"run":"af-run-pm-%s","request_id":"%s","desired":"live","card_state":"WORKING","waiting":{"kind":"none"}}],"requests":[],"prs":[]}' "$n" "$3" > "$root/board-${PWD##*/}.json"
    fi
    printf '{"run":"af-run-pm-%s","branch":"af/pm-%s","worktree":"%s/wt"}\n' "$n" "$n" "$root"
    exit 0
    ;;
  status)
    if [ "${2:-}" = "--project" ] && [ "${4:-}" = "--run" ] && [ "${6:-}" = "--watch" ] && [ "${7:-}" = "--events" ]; then
      printf '%s\n' "$*" >> "$root/event-reads.log"
      if [ "$5" = "run-1" ] && [ "${8:-}" != "--after-seq" ]; then
        printf '%s\n' 'resume --after-seq 4' >&2
        exit 1
      fi
      cat "$root/done-event"
      exit 0
    fi
    if [ "${2:-}" = "--all" ]; then printf 'read\n' >> "$root/board-all-reads.log"; fi
    if [ "${2:-}" = "--all" ] && [ -f "$root/board-all.fail" ]; then exit 1; fi
    if [ "${2:-}" = "--all" ] && [ -f "$root/board-all.json" ]; then
      cat "$root/board-all.json"
      exit 0
    fi
    if [ "${2:-}" = "--board" ] && [ -f "$root/queued-${PWD##*/}.json" ]; then
      cat "$root/queued-${PWD##*/}.json"
      exit 0
    fi
    if [ "${2:-}" = "--project" ]; then
      printf '%s\n' "${PWD##*/}" >> "$root/board-reads.log"
      if [ -f "$root/board-${PWD##*/}.fail" ]; then exit 1; fi
      if [ -f "$root/board-${PWD##*/}.json" ]; then
        cat "$root/board-${PWD##*/}.json"
        exit 0
      fi
    fi
    printf '%s\n' '{"schema":"af-board/1","runs":[],"requests":[],"prs":[]}'
    exit 0
    ;;
  abort)
    printf '%s\n' "$*" >> "$root/af-abort.log"
    if [ "${2:-}" = "--request" ]; then
      rm -f "$root/queued-${PWD##*/}.json"
      printf '{"schema":"af-board/1","projects":[],"global":{}}' > "$root/board-all.json"
    fi
    exit 0
    ;;
  *)
    exit 0
    ;;
esac
"#;

static GIT_TPL_SEQ: AtomicU64 = AtomicU64::new(1);

fn write_exec(path: &Path, body: &str) {
    super::test_cache::write_executable(path, body);
}

fn seed_repo_template() -> PathBuf {
    let git_cache = super::test_cache::shared_cache_subdir("git");
    let key = format!(
        "{:x}",
        Sha256::digest(b"pm-mcp-seed-v2\0main\0src/a.rs\0fn a() {}\n")
    );
    let target = git_cache.join(&key);
    if !target.is_dir() {
        let seq = GIT_TPL_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = git_cache.join(format!(".tmp.{key}.{}.{seq}", std::process::id()));
        fs::create_dir_all(tmp.join("src")).expect("seed repo dir");
        git(&tmp, &["init", "-q", "-b", "main"]);
        fs::write(tmp.join("src").join("a.rs"), "fn a() {}\n").expect("seed");
        fs::create_dir_all(tmp.join(".agent-flow")).expect("team dir");
        fs::write(
            tmp.join(".agent-flow/team.yaml"),
            "schema: 1\ncomposition:\n  id: core-stage1\n  version: 1\n",
        )
        .expect("default workflow");
        git(&tmp, &["add", "-A"]);
        git(&tmp, &["commit", "-q", "-m", "seed"]);
        if let Err(err) = fs::rename(&tmp, &target) {
            let _ = fs::remove_dir_all(&tmp);
            if !target.is_dir() {
                panic!("publish git template {}: {err}", target.display());
            }
        }
    }
    target
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("mkdir copy");
    for entry in fs::read_dir(src).expect("read_dir copy") {
        let entry = entry.expect("dir entry copy");
        let file_type = entry.file_type().expect("file_type copy");
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursive(&from, &to);
        } else if file_type.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(&from).expect("read_link"), &to)
                .expect("symlink copy");
        } else {
            fs::copy(&from, &to).expect("file copy");
        }
    }
}

fn python3_path() -> &'static str {
    static PY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PY.get_or_init(|| {
        let out = Command::new("python3")
            .args(["-c", "import sys; print(sys.executable)"])
            .output()
            .expect("python3");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    })
    .as_str()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = af_desk_server::git_env::git_std_command()
        .args([
            "-c",
            "user.name=pm-e2e",
            "-c",
            "user.email=pm-e2e@example.com",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct Fx {
    child: Child,
    port: u16,
    root: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn redact_api_payload(payload: &Value) -> String {
    let code = payload["error"]["code"]
        .as_str()
        .or_else(|| payload["code"].as_str())
        .unwrap_or("none");
    let status = payload["session"]["status"]
        .as_str()
        .or_else(|| payload["status"].as_str())
        .unwrap_or("none");
    let turns = payload["turns"].as_array().map_or(0, Vec::len);
    format!("error_code={code} status={status} turns={turns}")
}

fn acp_report(detail: &Value) -> Value {
    let text = detail["items"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find_map(|i| {
            i["item"]["text"]
                .as_str()
                .filter(|_| i["item"]["kind"] == "assistant_message")
        })
        .unwrap_or_else(|| panic!("missing ACP reply: {}", redact_api_payload(detail)));
    serde_json::from_str(text).unwrap()
}

struct Seeded {
    project_id: String,
    other_id: String,
    pm_session: String,
    same_session: String,
    provider: String,
}

#[derive(Clone, Copy)]
enum TurnSelector<'a> {
    TurnId(&'a str),
    TurnIndex(usize),
}

#[derive(Clone, Copy)]
struct TurnTarget<'a> {
    session_id: &'a str,
    selector: TurnSelector<'a>,
    prompt: &'a str,
    prior_records: Option<&'a BTreeSet<String>>,
}

impl<'a> TurnTarget<'a> {
    fn turn_id(session_id: &'a str, turn_id: &'a str, prompt: &'a str) -> Self {
        Self {
            session_id,
            selector: TurnSelector::TurnId(turn_id),
            prompt,
            prior_records: None,
        }
    }

    fn turn_index(session_id: &'a str, turn_index: usize, prompt: &'a str) -> Self {
        Self {
            session_id,
            selector: TurnSelector::TurnIndex(turn_index),
            prompt,
            prior_records: None,
        }
    }

    fn after_snapshot(mut self, prior_records: &'a BTreeSet<String>) -> Self {
        self.prior_records = Some(prior_records);
        self
    }

    fn session_id(self) -> &'a str {
        self.session_id
    }
}

fn extract_record_prompt(record: &Value) -> Option<&str> {
    let args = record["argv"].as_array()?;
    let raw = if let Some(idx) = args.iter().position(|a| a.as_str() == Some("-p")) {
        args.get(idx + 1).and_then(Value::as_str)?
    } else if args.iter().any(|a| a.as_str() == Some("exec")) {
        let last = args.last().and_then(Value::as_str)?;
        if last == "-" {
            record["stdin_prompt"].as_str()?
        } else {
            last
        }
    } else {
        return None;
    };
    let unwrapped = raw
        .rsplit_once("\n[User Message]\n")
        .map(|(_, msg)| msg)
        .or_else(|| raw.strip_prefix("[User Message]\n"))
        .unwrap_or(raw);
    Some(unwrapped.trim())
}

fn record_matches_prompt(record: &Value, prompt: &str) -> bool {
    !prompt.is_empty() && extract_record_prompt(record) == Some(prompt.trim())
}

fn detail_resume_token(detail: &Value) -> Option<&str> {
    detail["session"]["resumeToken"]
        .as_str()
        .filter(|s| !s.is_empty())
}

fn turn_failure_code(detail: &Value, target: TurnTarget<'_>) -> Option<String> {
    let turns = detail["turns"].as_array()?;
    let turn = match target.selector {
        TurnSelector::TurnId(turn_id) => turns.iter().find(|t| t["id"] == turn_id)?,
        TurnSelector::TurnIndex(turn_index) => turns.get(turn_index)?,
    };
    match turn["status"].as_str()? {
        "failed" => Some(
            turn["error"]["code"]
                .as_str()
                .filter(|c| !c.is_empty())
                .unwrap_or("unknown")
                .to_string(),
        ),
        "cancelled" => Some("cancelled".to_string()),
        "interrupted" => Some("interrupted".to_string()),
        _ => None,
    }
}

impl Fx {
    fn sub(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn db(&self) -> DeskDb {
        DeskDb::open(&self.sub("data").join("agentflow.db"), None).expect("db")
    }

    fn readonly_conn(&self) -> Connection {
        let conn = Connection::open_with_flags(
            self.sub("data").join("agentflow.db"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("readonly db");
        conn.busy_timeout(Duration::from_millis(5000))
            .expect("readonly busy_timeout");
        conn.execute_batch("PRAGMA query_only = ON;")
            .expect("readonly query_only");
        conn
    }

    async fn start(tag: &str, extra_env: &[(&str, &str)]) -> Self {
        let root = std::env::temp_dir().join(format!("af-pm-mcp-{tag}-{}", uuid::Uuid::new_v4()));
        for d in ["bin", "home", "lock", "data", "logs"] {
            fs::create_dir_all(root.join(d)).expect("mkdir");
        }
        let token_path = root.join("token.txt");
        fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("token");
        fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod");
        let stderr = fs::File::create(root.join("server.stderr")).expect("stderr");
        let mut cmd = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ));
        cmd.env(
            "AFDESK_MIGRATIONS_DIR",
            af_desk_db::test_support::migrations_dir(),
        )
        .env("HOME", root.join("home"))
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", root.join("bin").display()),
        )
        .env("AFDESK_TEST", "1")
        .env("AFDESK_ISOLATED_BIN_DIR", root.join("bin"))
        .env("AFDESK_CLAUDE_LIVE_PREFLIGHT", "1")
        .env_remove("AF_BIN")
        .env_remove("AGENT_FLOW_STATE_ROOT")
        .env_remove("AFDESK_TEST_PROVIDER_BIN")
        .env_remove("AFDESK_B_OFF")
        .env_remove("AGY_HOME")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .env_remove("ANTHROPIC_BASE_URL")
        .env_remove("ANTHROPIC_CUSTOM_HEADERS")
        .env_remove("CLAUDE_CODE_OAUTH_TOKEN")
        .env_remove("CLAUDE_CODE_USE_BEDROCK")
        .env_remove("CLAUDE_CODE_USE_VERTEX")
        .env_remove("CLAUDE_CODE_USE_FOUNDRY")
        .env_remove("ANTHROPIC_BEDROCK_BASE_URL")
        .env_remove("ANTHROPIC_VERTEX_BASE_URL")
        .env_remove("ANTHROPIC_FOUNDRY_BASE_URL")
        .env_remove("ANTHROPIC_FOUNDRY_API_KEY");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let mut child = cmd
            .args(["--host", "127.0.0.1", "--port", "0"])
            .args(["--token-file", token_path.to_str().unwrap()])
            .args(["--lock-home", root.join("lock").to_str().unwrap()])
            .args(["--data-dir", root.join("data").to_str().unwrap()])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(stderr))
            .spawn()
            .expect("spawn");
        let mut reader = BufReader::new(child.stdout.take().expect("stdout"));
        let mut line = String::new();
        assert!(reader.read_line(&mut line).expect("ready") > 0);
        let v: Value = serde_json::from_str(line.trim()).unwrap();
        let port = v["port"].as_u64().unwrap() as u16;
        std::thread::spawn(move || {
            let _ = std::io::Read::read_to_end(&mut reader, &mut Vec::new());
        });
        let fx = Self { child, port, root };
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        while tokio::time::Instant::now() < deadline {
            if fx
                .try_api(Method::GET, "/api/health", None)
                .await
                .is_some_and(|(s, _)| s == StatusCode::OK)
            {
                return fx;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("server did not become healthy");
    }

    async fn try_api(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Option<(StatusCode, Value)> {
        self.api_with_token(method, path, body, TEST_TOKEN).await
    }

    async fn api_with_token(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        token: &str,
    ) -> Option<(StatusCode, Value)> {
        let stream = TcpStream::connect(("127.0.0.1", self.port)).await.ok()?;
        let (mut tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .ok()?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let bytes = body
            .map(|v| serde_json::to_vec(&v).unwrap())
            .unwrap_or_default();
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.port))
            .header("authorization", format!("Bearer {token}"));
        if !bytes.is_empty() {
            req = req.header("content-type", "application/json");
        }
        let resp = tx
            .send_request(req.body(Full::new(Bytes::from(bytes))).unwrap())
            .await
            .ok()?;
        let st = resp.status();
        let raw = resp.into_body().collect().await.ok()?.to_bytes();
        Some((st, serde_json::from_slice(&raw).unwrap_or(Value::Null)))
    }

    async fn api(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.try_api(method, path, body).await.expect("http")
    }

    fn install_fakes(&self) {
        let host_provider = RECORDING_PROVIDER.replace("__PY__", python3_path());
        write_exec(&self.sub("bin").join("claude"), &host_provider);
        write_exec(&self.sub("bin").join("codex"), &host_provider);
        write_exec(
            &self.sub("bin").join("agy"),
            &RECORDING_PROVIDER.replace("__PY__", "/usr/bin/python3"),
        );
        let af_bin = self.sub("fake-af.sh");
        write_exec(&af_bin, FAKE_AF_SCRIPT);
        fs::write(
            self.sub("data").join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": af_bin.display().to_string() } }).to_string(),
        )
        .expect("tools lock");
    }

    fn make_repo(&self, name: &str) -> PathBuf {
        let dir = self.sub(name);
        copy_dir_recursive(&seed_repo_template(), &dir);
        dir
    }

    async fn create_project(&self, name: &str, path: &Path) -> String {
        let (st, out) = self
            .api(
                Method::POST,
                "/api/projects",
                Some(json!({ "name": name, "path": path.display().to_string() })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{}", redact_api_payload(&out));
        out["project"]["id"].as_str().unwrap().to_string()
    }

    async fn create_agent_session(&self, project_id: &str) -> String {
        let (st, out) = self
            .api(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "projectId": project_id,
                    "role": "agent",
                    "provider": "claude",
                    "purpose": "pm swarm mcp e2e"
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{}", redact_api_payload(&out));
        out["sessionId"].as_str().unwrap().to_string()
    }

    async fn seed(&self) -> Seeded {
        self.seed_provider("claude").await
    }

    async fn seed_provider(&self, provider: &str) -> Seeded {
        self.install_fakes();
        let alpha_dir = self.make_repo("alpha");
        let beta_dir = self.make_repo("beta");
        let project_id = self.create_project("Alpha", &alpha_dir).await;
        let other_id = self.create_project("Beta", &beta_dir).await;
        let same_session = self.create_agent_session(&project_id).await;
        let other_session = self.create_agent_session(&other_id).await;
        let head = git(&alpha_dir, &["rev-parse", "HEAD"]);
        fs::write(
            self.sub("logs").join("ctx.json"),
            json!({
                "projectId": project_id,
                "head": head,
                "sameSession": same_session,
                "otherSession": other_session,
            })
            .to_string(),
        )
        .expect("ctx");
        fs::write(
            self.sub("board-all.json"),
            json!({
                "schema": "af-board/1",
                "projects": [
                    {
                        "id": project_id,
                        "path": alpha_dir.display().to_string(),
                        "cards": [{"key": "card:card-1", "origin": "card:card-1", "card_state": "WORKING", "run": "run-1"}],
                        "runs": [{"run": "run-1", "desired": "live", "card_state": "WORKING", "provider": "claude", "worktree": alpha_dir.display().to_string()}]
                    },
                    {
                        "id": other_id,
                        "path": beta_dir.display().to_string(),
                        "cards": [{"key": "card:card-x", "origin": "card:card-x", "card_state": "WORKING", "run": "run-x"}],
                        "runs": [{"run": "run-x", "desired": "live", "card_state": "WORKING", "provider": "claude", "worktree": beta_dir.display().to_string()}]
                    }
                ],
                "global": {}
            })
            .to_string(),
        )
        .expect("board");
        let pm_session = self.boot_pm(&project_id, provider).await;
        Seeded {
            project_id,
            other_id,
            pm_session,
            same_session,
            provider: provider.to_owned(),
        }
    }

    async fn boot_pm(&self, project_id: &str, provider: &str) -> String {
        self.set_scenario("");
        let (status, role) = self
            .api(
                Method::POST,
                &format!("/api/orchestration/projects/{project_id}/pm"),
                Some(json!({"provider":provider})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{}", redact_api_payload(&role));
        assert_eq!(
            role["session"]["provider"],
            provider,
            "{}",
            redact_api_payload(&role)
        );
        let (st, resp) = self
            .api(
                Method::POST,
                "/api/orchestration/home/project-request",
                Some(json!({
                    "content": "bootstrap the PM session",
                    "targetProjectId": project_id,
                    "homeMessageId": format!("hm-boot-{project_id}"),
                    "requestId": format!("rq-boot-{project_id}"),
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{}", redact_api_payload(&resp));
        let pm_session = resp["sessionId"].as_str().expect("pm session").to_string();
        let boot = self.wait_idle(&pm_session, 1).await;
        if let Some(err_code) = turn_failure_code(
            &boot,
            TurnTarget::turn_index(&pm_session, 0, "bootstrap the PM session"),
        ) {
            panic!(
                "turn failed before matching record: scenario=bootstrap step=seed error_code={err_code}"
            );
        }
        self.clear_records();
        pm_session
    }

    fn write_board(&self, dir: &str, runs: usize, waiting: &str) {
        let runs: Vec<Value> = (1..=runs)
            .map(|n| {
                json!({
                    "run": format!("{dir}-run-{n}"),
                    "desired": "live",
                    "card_state": if waiting == "human" { "NEEDS_YOU" } else { "WORKING" },
                    "waiting": {"kind": waiting},
                })
            })
            .collect();
        fs::write(
            self.sub(&format!("board-{dir}.json")),
            json!({"schema": "af-board/1", "runs": runs, "requests": [], "prs": []}).to_string(),
        )
        .expect("project board");
    }

    async fn wait_board_read(&self, dir: &str) {
        self.wait_boards_read(&[dir]).await;
    }

    async fn wait_boards_read(&self, dirs: &[&str]) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let log = fs::read_to_string(self.sub("board-reads.log")).unwrap_or_default();
            if dirs.iter().all(|dir| log.lines().any(|line| line == *dir)) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the boards of {dirs:?} were not read"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    async fn fill_seven_slots(&self) {
        let boards = [("busy-1", 2), ("busy-2", 2), ("busy-3", 2), ("busy-4", 1)];
        for (dir, runs) in boards {
            self.write_board(dir, runs, "none");
            let path = self.make_repo(dir);
            self.create_project(dir, &path).await;
        }
        self.wait_boards_read(&["busy-1", "busy-2", "busy-3", "busy-4"])
            .await;
    }

    async fn approve(&self, path: &str, body: Value) -> Value {
        let (status, result) = self
            .api(Method::POST, &format!("{path}/approve"), Some(body))
            .await;
        assert_eq!(status, StatusCode::OK, "{result}");
        result
    }

    async fn second_project_batch(&self, first: &Seeded) -> (String, Value) {
        let second = Seeded {
            project_id: first.other_id.clone(),
            other_id: first.project_id.clone(),
            pm_session: self.boot_pm(&first.other_id, &first.provider).await,
            same_session: first.same_session.clone(),
            provider: first.provider.clone(),
        };
        let ctx_path = self.sub("logs").join("ctx.json");
        let mut ctx: Value =
            serde_json::from_str(&fs::read_to_string(&ctx_path).expect("ctx")).expect("ctx json");
        ctx["projectId"] = json!(second.project_id);
        ctx["head"] = json!(git(&self.sub("beta"), &["rev-parse", "HEAD"]));
        fs::write(&ctx_path, ctx.to_string()).expect("ctx");
        proposed_batch(self, &second).await
    }

    fn clear_records(&self) {
        for entry in fs::read_dir(self.sub("logs")).expect("logs").flatten() {
            if entry.file_name().to_string_lossy().starts_with("call-") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    fn set_scenario(&self, name: &str) {
        fs::write(self.sub("logs").join("scenario"), name).expect("scenario");
    }

    fn set_auth_mode(&self, mode: &str) {
        fs::write(self.sub("logs").join("auth-mode"), mode).expect("auth mode");
    }

    fn clear_auth_probes(&self) {
        let _ = fs::remove_file(self.sub("logs").join("auth-probes.log"));
    }

    fn auth_probes(&self) -> Vec<String> {
        fs::read_to_string(self.sub("logs").join("auth-probes.log"))
            .map(|s| s.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    async fn session_turn_count(&self, sid: &str) -> usize {
        self.api(Method::GET, &format!("/api/sessions/{sid}"), None)
            .await
            .1["turns"]
            .as_array()
            .map_or(0, Vec::len)
    }

    async fn target_turn_failure(&self, target: TurnTarget<'_>) -> Option<String> {
        let (st, detail) = self
            .try_api(
                Method::GET,
                &format!("/api/sessions/{}", target.session_id()),
                None,
            )
            .await?;
        if st != StatusCode::OK {
            return None;
        }
        turn_failure_code(&detail, target)
    }

    fn db_session_resume_token(&self, session_id: &str) -> Option<String> {
        self.readonly_conn()
            .query_row(
                "SELECT resume_token FROM sessions WHERE id = ?1",
                [session_id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .expect("read session resume_token")
            .flatten()
            .filter(|s| !s.is_empty())
    }

    fn record_matches_session(
        &self,
        record: &Value,
        session_id: &str,
        detail: Option<&Value>,
    ) -> bool {
        let api_token = detail.and_then(detail_resume_token);
        let candidates = [
            record["provider_session_id"]
                .as_str()
                .filter(|s| !s.is_empty()),
            record["resume_session_id"]
                .as_str()
                .filter(|s| !s.is_empty()),
        ];
        if candidates
            .into_iter()
            .flatten()
            .any(|pid| api_token == Some(pid))
        {
            return true;
        }
        let db_token = self.db_session_resume_token(session_id);
        candidates
            .into_iter()
            .flatten()
            .any(|pid| db_token.as_deref() == Some(pid))
    }

    async fn wait_idle(&self, sid: &str, min_turns: usize) -> Value {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (st, detail) = self
                    .api(Method::GET, &format!("/api/sessions/{sid}"), None)
                    .await;
                assert_eq!(st, StatusCode::OK, "{}", redact_api_payload(&detail));
                let turns_arr = detail["turns"].as_array();
                let turns = turns_arr.map_or(0, Vec::len);
                let all_settled = turns_arr.is_some_and(|ts| {
                    ts.iter().all(|t| {
                        matches!(
                            t["status"].as_str(),
                            Some("completed" | "failed" | "cancelled" | "interrupted")
                        )
                    })
                });
                if turns >= min_turns && all_settled && detail["session"]["status"] != "running" {
                    return detail;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("session idle")
    }

    fn record_entries(&self) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        for entry in fs::read_dir(self.sub("logs")).expect("logs").flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("call-")
                && let Ok(raw) = fs::read_to_string(entry.path())
                && let Ok(value) = serde_json::from_str::<Value>(&raw)
            {
                out.push((name, value));
            }
        }
        out
    }

    fn record_filenames(&self) -> BTreeSet<String> {
        self.record_entries()
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    }

    fn records(&self) -> Vec<Value> {
        self.record_entries()
            .into_iter()
            .map(|(_, value)| value)
            .collect()
    }

    fn find_matching_record<F: Fn(&Value) -> bool>(
        &self,
        target: TurnTarget<'_>,
        detail: Option<&Value>,
        pred: &F,
    ) -> Option<Value> {
        self.record_entries()
            .into_iter()
            .find(|(name, r)| {
                target
                    .prior_records
                    .is_none_or(|prior| !prior.contains(name))
                    && record_matches_prompt(r, target.prompt)
                    && self.record_matches_session(r, target.session_id(), detail)
                    && pred(r)
            })
            .map(|(_, r)| r)
    }

    async fn try_wait_record<F: Fn(&Value) -> bool>(
        &self,
        target: TurnTarget<'_>,
        scenario: &str,
        step: &str,
        pred: F,
    ) -> Result<Value, String> {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let detail = self
                    .try_api(
                        Method::GET,
                        &format!("/api/sessions/{}", target.session_id()),
                        None,
                    )
                    .await
                    .and_then(|(st, d)| (st == StatusCode::OK).then_some(d));
                if let Some(found) = self.find_matching_record(target, detail.as_ref(), &pred) {
                    return Ok(found);
                }
                if let Some(err_code) = detail
                    .as_ref()
                    .and_then(|d| turn_failure_code(d, target))
                {
                    if let Some(found) = self.find_matching_record(target, detail.as_ref(), &pred) {
                        return Ok(found);
                    }
                    return Err(format!(
                        "turn failed before matching record: scenario={scenario} step={step} error_code={err_code}"
                    ));
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            Err(format!(
                "timed out waiting for record: scenario={scenario} step={step}"
            ))
        })
    }

    async fn wait_record<F: Fn(&Value) -> bool>(
        &self,
        target: TurnTarget<'_>,
        scenario: &str,
        step: &str,
        pred: F,
    ) -> Value {
        self.try_wait_record(target, scenario, step, pred)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    async fn wait_signal_file(
        &self,
        target: TurnTarget<'_>,
        scenario: &str,
        step: &str,
        path: &Path,
    ) {
        let result = tokio::time::timeout(TIMEOUT, async {
            loop {
                if path.exists() {
                    return Ok(());
                }
                if let Some(err_code) = self.target_turn_failure(target).await {
                    if path.exists() {
                        return Ok(());
                    }
                    return Err(format!(
                        "turn failed before signal: scenario={scenario} step={step} error_code={err_code}"
                    ));
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        match result {
            Ok(Ok(())) => {}
            Ok(Err(err)) => panic!("{err}"),
            Err(_) => panic!("timed out waiting for signal: scenario={scenario} step={step}"),
        }
    }

    async fn pm_turn(&self, seeded: &Seeded, scenario: &str, text: &str) -> Value {
        self.set_scenario(scenario);
        self.clear_records();
        let prior_records = self.record_filenames();
        let prev = self.session_turn_count(&seeded.pm_session).await;
        let (st, out) = self
            .api(
                Method::POST,
                &format!("/api/sessions/{}/messages", seeded.pm_session),
                Some(json!({ "text": text })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{}", redact_api_payload(&out));
        let turn_id = out["turnId"].as_str().expect("turnId");
        if seeded.provider == "agy" {
            let detail = self.wait_idle(&seeded.pm_session, prev + 1).await;
            if let Some(err_code) = turn_failure_code(
                &detail,
                TurnTarget::turn_id(&seeded.pm_session, turn_id, text),
            ) {
                panic!(
                    "turn failed before matching record: scenario={scenario} step=acp reply error_code={err_code}"
                );
            }
            return acp_report(&detail);
        }
        let record = self
            .wait_record(
                TurnTarget::turn_id(&seeded.pm_session, turn_id, text)
                    .after_snapshot(&prior_records),
                scenario,
                "pm record",
                |r| !r["pm"].is_null(),
            )
            .await;
        self.wait_idle(&seeded.pm_session, prev + 1).await;
        record
    }

    fn af_start_env_lines(&self) -> Vec<String> {
        fs::read_to_string(self.sub("af-start-env.log"))
            .map(|s| s.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    fn af_start_lines(&self) -> Vec<String> {
        fs::read_to_string(self.sub("af-start.log"))
            .map(|s| s.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }
}

fn pm_entry<'a>(record: &'a Value, label: &str) -> &'a Value {
    record["pm"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row[0] == label))
        .map(|row| &row[1])
        .unwrap_or_else(|| panic!("missing pm entry {label}: {record}"))
}

fn envelope(response: &Value) -> Value {
    response["result"]["structuredContent"].clone()
}

fn error_code(response: &Value) -> Option<String> {
    let result = &response["result"];
    (result["isError"] == true).then(|| {
        result["structuredContent"]["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    })
}

fn assert_ok_envelope(response: &Value, schema: &str) -> Value {
    let env = envelope(response);
    assert_eq!(response["result"]["isError"], false, "{response}");
    assert_eq!(env["ok"], true, "{response}");
    assert_eq!(env["schema"], schema, "{response}");
    let text: Value = serde_json::from_str(
        response["result"]["content"][0]["text"]
            .as_str()
            .expect("dual payload text"),
    )
    .expect("text json");
    assert_eq!(text, env, "dual payload mismatch");
    env["data"].clone()
}

#[tokio::test]
async fn pm_turn_serves_five_tools_with_real_effects_and_strict_arguments() {
    let fx = Fx::start("full", &[]).await;
    let seeded = fx.seed().await;
    let same_prev = fx.session_turn_count(&seeded.same_session).await;
    let same_prior_records = fx.record_filenames();
    let record = fx.pm_turn(&seeded, "full", "run the full tool tour").await;

    let argv = record["argv"].as_array().expect("argv");
    let joined: Vec<&str> = argv.iter().filter_map(Value::as_str).collect();
    for tool in PM_TOOLS {
        assert!(
            joined
                .iter()
                .any(|a| a.contains(&format!("mcp__afdesk_pm__{tool}"))),
            "{tool} missing from allowed tools: {joined:?}"
        );
    }
    let servers = record["servers"].as_array().expect("servers");
    assert!(servers.iter().any(|n| n == "afdesk_pm"), "{record}");
    assert!(servers.iter().any(|n| n == "afdesk_ro"), "{record}");

    validate_pm_contracts(&record);

    let status = assert_ok_envelope(pm_entry(&record, "status"), "afdesk.pm-status/1");
    let rows = status["rows"].as_array().expect("rows");
    assert!(!rows.is_empty());
    assert!(rows.iter().any(|row| row["kind"] == "fleet"), "{status}");

    assert_eq!(
        error_code(pm_entry(&record, "status_unknown_key")).as_deref(),
        Some("invalid_params")
    );
    assert_eq!(
        error_code(pm_entry(&record, "start_unknown_key")).as_deref(),
        Some("invalid_params")
    );

    let digest = assert_ok_envelope(pm_entry(&record, "digest"), "afdesk.pm-worker-digest/1");
    let lines = digest["lines"].as_array().expect("lines");
    assert!(!lines.is_empty(), "{digest}");
    assert!(
        lines.iter().all(|l| l
            .as_str()
            .is_some_and(|t| t.contains("[에이전트 보고(미검증)]"))),
        "{digest}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.as_str().is_some_and(|t| t.contains("changed paths"))),
        "{digest}"
    );
    assert_eq!(
        error_code(pm_entry(&record, "digest_cross_project")).as_deref(),
        Some("cross_project_target")
    );

    let plan = assert_ok_envelope(pm_entry(&record, "plan"), "afdesk.pm-plan-slices/1");
    assert_eq!(plan["accepted"].as_array().map(Vec::len), Some(1), "{plan}");
    assert_eq!(plan["started"], false);

    let start = assert_ok_envelope(pm_entry(&record, "start"), "afdesk.pm-start-session/1");
    assert_eq!(start["run_id"], "af-run-pm-1", "{start}");
    assert_eq!(start["state"], "submitted");
    let starts = fx.af_start_lines();
    assert_eq!(starts.len(), 1, "{starts:?}");
    let slice_id = start["slice_id"].as_str().expect("slice id");
    assert!(
        starts[0].contains("--request-id 0190A1B2-C3D4-7E5F-8A9B-000000001234"),
        "{}",
        starts[0]
    );
    assert!(
        starts[0].contains(&format!("--origin card:{slice_id}")),
        "{}",
        starts[0]
    );
    assert!(starts[0].contains("--host 0190a1b2-c3d4-7e5f-8a9b-00000000f00d"));
    assert!(starts[0].contains("--provider claude"), "{}", starts[0]);
    assert_eq!(fx.af_start_env_lines(), vec!["unset".to_string()]);

    let message = assert_ok_envelope(
        pm_entry(&record, "message_session"),
        "afdesk.pm-message-session/1",
    );
    assert_eq!(message["delivered"], true, "{message}");
    assert_eq!(
        error_code(pm_entry(&record, "message_cross_project")).as_deref(),
        Some("cross_project_target")
    );
    assert_eq!(
        error_code(pm_entry(&record, "message_card")).as_deref(),
        Some("unsupported_target")
    );
    let delivered_turn = fx
        .wait_record(
            TurnTarget::turn_index(&seeded.same_session, same_prev, "hello from the PM")
                .after_snapshot(&same_prior_records),
            "full",
            "delivered session turn",
            |r| r["pm"].is_null(),
        )
        .await;
    assert!(
        !delivered_turn["servers"]
            .as_array()
            .is_some_and(|s| s.iter().any(|n| n == "afdesk_pm")),
        "{delivered_turn}"
    );
    fx.wait_idle(&seeded.same_session, same_prev + 1).await;
    let db = fx.db();
    let slices = db.list_pm_swarm_slices(&seeded.project_id).expect("slices");
    let started = slices
        .iter()
        .find(|s| s.slice_id == slice_id)
        .expect("started slice");
    assert_eq!(started.af_run_id.as_deref(), Some("af-run-pm-1"));
    assert_eq!(started.state.as_str(), "submitted");
    let delivered: Vec<(String, Option<String>)> = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT session_id, json_extract(data, '$.input.origin') FROM items
                 WHERE kind = 'user_message' AND json_extract(data, '$.input.text') = 'hello from the PM'",
            )?;
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .expect("delivered items");
    assert_eq!(delivered.len(), 1, "{delivered:?}");
    assert_eq!(
        delivered[0].1, None,
        "a PM-authored message is host input, never owner input"
    );
    assert!(
        db.session_owner_messages(&delivered[0].0)
            .expect("corpus")
            .iter()
            .all(|m| !m.text.contains("hello from the PM")),
        "the PM-delivered message is excluded from the quotable corpus"
    );
}

#[tokio::test]
async fn card_change_is_not_delivered_and_only_its_current_run_can_prove_completion() {
    let fx = Fx::start("card-evidence", &[]).await;
    let seeded = fx.seed().await;
    let path = fx.sub("board-all.json");
    let mut board: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let project = &mut board["projects"][0];
    project["cards"] = json!([
        {"key":"card:live","run":"run-live","card_state":"WORKING"},
        {"key":"card:queued","card_state":"QUEUED"},
        {"key":"card:finished","run":"run-1","card_state":"DONE"},
        {"key":"card:wrong","run":"run-2","card_state":"DONE"},
        {"key":"card:stale","run":"run-next","card_state":"DONE"},
        {"key":"card:conflict","run":"run-1","card_state":"DONE"},
        {"key":"card:shared-a","run":"run-shared","card_state":"DONE"},
        {"key":"card:shared-b","run":"run-shared","card_state":"DONE"}
    ]);
    project["runs"] = json!([
        {"run":"run-live","origin":"card:live","desired":"live","card_state":"WORKING"},
        {"run":"run-1","origin":"card:finished","desired":"done","card_state":"DONE"},
        {"run":"run-2","origin":"card:wrong","desired":"done","card_state":"DONE","provider":"UNVERIFIED_PROVIDER"},
        {"run":"run-old","origin":"card:stale","desired":"done","card_state":"DONE"},
        {"run":"run-shared","desired":"done","card_state":"DONE"}
    ]);
    fs::write(path, board.to_string()).unwrap();
    let event = r#"{"schema":"af-events/1","name":"run.done","attributes":{"agent_flow.run_id":"run-1","agent_flow.seq":5,"private":"RAW_EVENT_DATA"}}"#;
    fs::write(fx.sub("done-event"), format!("{event}\n")).unwrap();
    let prior = fx.session_turn_count(&seeded.same_session).await;
    let record = fx
        .pm_turn(
            &seeded,
            "card_report",
            "작업 중인 카드에 변경을 요청하고 반영 여부를 확인해 줘",
        )
        .await;
    let response = pm_entry(&record, "message_live");
    assert_eq!(error_code(response).as_deref(), Some("unsupported_target"));
    let error = envelope(response);
    let text = error["error"]["message"].as_str().unwrap();
    for part in ["미전달", "read_worker_digest", "검토", "승인"] {
        assert!(text.contains(part), "{text}");
    }
    for (key, code) in [
        ("message_card-x", "cross_project_target"),
        ("message_missing", "target_not_found"),
        ("card-x", "cross_project_target"),
    ] {
        assert_eq!(error_code(pm_entry(&record, key)).as_deref(), Some(code));
    }
    let digest = |key| {
        let data = assert_ok_envelope(pm_entry(&record, key), "afdesk.pm-worker-digest/1");
        let line = data["lines"][0].as_str().unwrap().to_owned();
        assert!(
            line.contains("[에이전트 보고(미검증)]") && line.contains("변경 반영 미확인"),
            "{line}"
        );
        line
    };
    let done = digest("finished");
    assert!(
        done.contains("card:finished") && done.contains("run-1"),
        "{done}"
    );
    assert!(
        done.contains(&format!(
            "run.done sha256={:x}",
            Sha256::digest(event.as_bytes())
        )),
        "{done}"
    );
    let queued = digest("queued");
    assert!(
        queued.contains("card:queued state QUEUED") && queued.contains("완료 미확인"),
        "{queued}"
    );
    assert!(queued.contains("지정 없음"));
    for key in ["stale", "conflict", "shared-a", "shared-b"] {
        let line = digest(key);
        assert!(
            line.contains("연결 미확인") && !line.contains("run-shared"),
            "{line}"
        );
    }
    for key in ["live", "wrong", "stale", "conflict", "shared-a", "shared-b"] {
        let line = digest(key);
        assert!(
            line.contains("완료 미확인") && !line.contains("run.done"),
            "{line}"
        );
        assert!(
            !line.contains("run-old") && !line.contains("run-1"),
            "{line}"
        );
    }
    let reads = fs::read_to_string(fx.sub("event-reads.log")).unwrap();
    let project = &seeded.project_id;
    assert_eq!(
        reads.lines().collect::<Vec<_>>(),
        [
            format!("status --project {project} --run run-1 --watch --events"),
            format!("status --project {project} --run run-1 --watch --events --after-seq 4"),
            format!("status --project {project} --run run-2 --watch --events"),
        ]
    );
    let results = record["pm"].to_string();
    for private in [
        "DONT_FORWARD_THIS",
        "RAW_EVENT_DATA",
        "UNVERIFIED_PROVIDER",
        "run-x",
        "run-old",
    ] {
        assert!(!results.contains(private), "{private}");
    }
    assert!(fx.af_start_lines().is_empty());
    assert_eq!(fx.session_turn_count(&seeded.same_session).await, prior);
    let db = fx.db();
    assert!(db.list_pm_swarm_slices(project).unwrap().is_empty());
    let notes: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM pm_swarm_notes WHERE project_id=?1",
                [project],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(notes, 0);
}

#[tokio::test]
async fn concurrent_start_session_in_one_user_turn_starts_exactly_one_worker() {
    let fx = Fx::start("conc", &[]).await;
    let seeded = fx.seed().await;
    let record = fx.pm_turn(&seeded, "concurrent", "start two workers").await;
    let a = pm_entry(&record, "start_a");
    let b = pm_entry(&record, "start_b");
    let (ok, refused): (Vec<&Value>, Vec<&Value>) = [a, b]
        .into_iter()
        .partition(|r| r["result"]["isError"] == false);
    assert_eq!(ok.len(), 1, "{record}");
    assert_eq!(refused.len(), 1, "{record}");
    assert_eq!(
        error_code(refused[0]).as_deref(),
        Some("stage4_approval_required")
    );
    assert_eq!(fx.af_start_lines().len(), 1, "{:?}", fx.af_start_lines());
}

#[tokio::test]
async fn agy_coding_worker_is_refused_without_calling_af() {
    let fx = Fx::start("agy", &[]).await;
    let seeded = fx.seed().await;
    let record = fx.pm_turn(&seeded, "agy", "start an agy worker").await;
    assert_eq!(
        error_code(pm_entry(&record, "start_agy")).as_deref(),
        Some("unsupported_af_coding_provider")
    );
    assert!(fx.af_start_lines().is_empty());
}

#[tokio::test]
async fn estop_set_mid_turn_refuses_start_session_with_zero_af_starts() {
    let fx = Fx::start("estop", &[]).await;
    let db = fx.db();
    let seeded = fx.seed().await;
    fx.set_scenario("estop");
    fx.clear_records();
    let prior_records = fx.record_filenames();
    let (st, out) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{}/messages", seeded.pm_session),
            Some(json!({ "text": "start a worker" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{}", redact_api_payload(&out));
    let turn_id = out["turnId"].as_str().expect("turnId");
    fx.wait_signal_file(
        TurnTarget::turn_id(&seeded.pm_session, turn_id, "start a worker"),
        "estop",
        "fake claude ready",
        &fx.sub("logs").join("ready"),
    )
    .await;
    db.set_estop(true).expect("estop");
    fs::write(fx.sub("logs").join("go"), "1").expect("go");
    let record = fx
        .wait_record(
            TurnTarget::turn_id(&seeded.pm_session, turn_id, "start a worker")
                .after_snapshot(&prior_records),
            "estop",
            "pm record",
            |r| !r["pm"].is_null(),
        )
        .await;
    fx.wait_idle(&seeded.pm_session, 2).await;
    let code = error_code(pm_entry(&record, "start_after_estop")).expect("start must be refused");
    assert!(
        code == "estop_active" || code == "estop_epoch_changed",
        "{code}"
    );
    assert!(fx.af_start_lines().is_empty(), "{:?}", fx.af_start_lines());
    let slices = db.list_pm_swarm_slices(&seeded.project_id).expect("slices");
    assert!(slices.iter().all(|s| s.af_run_id.is_none()), "{slices:?}");
}

#[cfg(feature = "synthetic-provider")]
#[tokio::test]
async fn synthetic_pm_runs_directly_without_delegation_tools() {
    let fx = Fx::start("direct", &[]).await;
    let provider = af_desk_server::providers::SupportedProvider::Synthetic;
    write_exec(
        &fx.sub("bin").join("synthetic-cli"),
        &RECORDING_PROVIDER.replace("__PY__", python3_path()),
    );
    let seeded = fx.seed_provider(provider.id()).await;
    let (st, out) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{}/messages", seeded.pm_session),
            Some(json!({"text": "inspect this project"})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{out}");
    let detail = fx.wait_idle(&seeded.pm_session, 2).await;
    assert_eq!(detail["turns"][1]["status"], "completed", "{detail}");
    let records = fx.records();
    assert_eq!(records.len(), 1);
    assert!(
        records[0]["argv"]
            .as_array()
            .unwrap()
            .contains(&json!("--no-tools"))
    );
    assert_eq!(records[0]["servers"], json!([]));
    assert!(fx.af_start_lines().is_empty());
    let claim = fx
        .db()
        .get_pm_coordination_claim(&seeded.project_id, out["turnId"].as_str().unwrap())
        .unwrap()
        .unwrap();
    assert!(claim.status.is_terminal());
    assert_eq!((claim.active_children, claim.dispatched_count), (0, 0));
}

#[tokio::test]
async fn cancelled_native_coordination_never_replays_as_a_host_start() {
    use af_protocol::pm_delegation::{
        PmCancelScope, PmDelegationReason, PmExecutionMode, PmObservability,
    };
    let fx = Fx::start("coord", &[]).await;
    let seeded = fx.seed().await;
    let db = fx.db();
    fx.set_scenario("queued");
    let path = format!("/api/sessions/{}/messages", seeded.pm_session);
    let (st, first) = fx
        .api(Method::POST, &path, Some(json!({"text":"first"})))
        .await;
    assert_eq!(st, StatusCode::OK);
    fx.wait_signal_file(
        TurnTarget::turn_id(
            &seeded.pm_session,
            first["turnId"].as_str().unwrap(),
            "first",
        ),
        "queued",
        "first turn running",
        &fx.sub("logs").join("ready"),
    )
    .await;
    let (st, queued) = fx
        .api(Method::POST, &path, Some(json!({"text":"start a worker"})))
        .await;
    assert_eq!(st, StatusCode::OK);
    let id = queued["turnId"].as_str().unwrap();
    db.claim_pm_coordination(af_desk_db::ClaimPmCoordinationInput {
        project_id: seeded.project_id.clone(),
        user_turn_id: id.to_owned(),
        pm_session_id: seeded.pm_session.clone(),
        execution_generation: 1,
        execution_mode: PmExecutionMode::NativeExclusive,
        reason: PmDelegationReason::NativeVerified,
        observability: PmObservability::Observable,
        cancel_scope: PmCancelScope::TurnOnly,
        binding_digest: "a".repeat(64),
        authorized_estop_epoch: db.get_estop_epoch().unwrap(),
        max_children: 1,
        host_harness_disabled: false,
    })
    .unwrap();
    let cancelled = db
        .request_pm_coordination_cancel(&seeded.project_id, id, &seeded.pm_session, 1)
        .unwrap();
    assert_eq!(cancelled.status, af_desk_db::PmCoordinationStatus::Aborted);
    fs::write(fx.sub("logs").join("go"), "1").unwrap();
    let detail = fx.wait_idle(&seeded.pm_session, 3).await;
    assert!(fx.af_start_lines().is_empty(), "{:?}", fx.af_start_lines());
    assert_eq!(
        turn_failure_code(
            &detail,
            TurnTarget::turn_id(&seeded.pm_session, id, "start a worker")
        )
        .as_deref(),
        Some("coordinator_already_claimed")
    );
    assert_eq!(fx.records().len(), 1);
    let record = fx.pm_turn(&seeded, "queued", "start a fresh worker").await;
    assert_ok_envelope(
        pm_entry(&record, "start_queued"),
        "afdesk.pm-start-session/1",
    );
    assert_eq!(fx.af_start_lines().len(), 1);
    assert_eq!(
        db.get_pm_coordination_claim(&seeded.project_id, id)
            .unwrap()
            .unwrap(),
        cancelled
    );
    assert!(
        db.list_pm_coordination_claims_for_session(&seeded.pm_session)
            .unwrap()
            .iter()
            .all(|c| c.status.is_terminal() && c.active_children == 0 && c.dispatched_count == 0)
    );
}

#[tokio::test]
async fn user_message_queued_behind_a_running_pm_turn_keeps_afdesk_pm_after_the_drain() {
    let fx = Fx::start("queued", &[]).await;
    let seeded = fx.seed().await;
    fx.set_scenario("queued");
    fx.clear_records();
    let path = format!("/api/sessions/{}/messages", seeded.pm_session);
    let (st, out) = fx
        .api(Method::POST, &path, Some(json!({ "text": "first" })))
        .await;
    assert_eq!(st, StatusCode::OK, "{}", redact_api_payload(&out));
    let first_turn_id = out["turnId"].as_str().expect("first turnId");
    fx.wait_signal_file(
        TurnTarget::turn_id(&seeded.pm_session, first_turn_id, "first"),
        "queued",
        "first turn running",
        &fx.sub("logs").join("ready"),
    )
    .await;
    let prior_records = fx.record_filenames();
    let (st, queued) = fx
        .api(
            Method::POST,
            &path,
            Some(json!({ "text": "start a worker" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{}", redact_api_payload(&queued));
    let queued_turn_id = queued["turnId"].as_str().expect("queued turnId");
    fs::write(fx.sub("logs").join("go"), "1").expect("go");
    let record = fx
        .wait_record(
            TurnTarget::turn_id(&seeded.pm_session, queued_turn_id, "start a worker")
                .after_snapshot(&prior_records),
            "queued",
            "queued turn record",
            |r| {
                r["pm"]
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|row| row[0] == "start_queued"))
            },
        )
        .await;
    let servers = record["servers"].as_array().expect("servers");
    assert!(servers.iter().any(|n| n == "afdesk_pm"), "{record}");
    assert_ok_envelope(
        pm_entry(&record, "start_queued"),
        "afdesk.pm-start-session/1",
    );
    fx.wait_idle(&seeded.pm_session, 3).await;
    assert_eq!(fx.af_start_lines().len(), 1, "{:?}", fx.af_start_lines());
}

#[tokio::test]
async fn estop_set_after_start_preparation_still_means_zero_af_starts() {
    let fx = Fx::start("estop-late", &[]).await;
    let db = fx.db();
    let seeded = fx.seed().await;
    fx.set_scenario("estop_late");
    fx.clear_records();
    let prior_records = fx.record_filenames();
    let (st, out) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{}/messages", seeded.pm_session),
            Some(json!({ "text": "start a worker" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{}", redact_api_payload(&out));
    let turn_id = out["turnId"].as_str().expect("turnId");
    fx.wait_signal_file(
        TurnTarget::turn_id(&seeded.pm_session, turn_id, "start a worker"),
        "estop_late",
        "host id lookup",
        &fx.sub("logs").join("host-ready"),
    )
    .await;
    assert!(fx.af_start_lines().is_empty(), "{:?}", fx.af_start_lines());
    db.set_estop(true).expect("estop");
    fs::write(fx.sub("logs").join("host-go"), "1").expect("go");
    let record = fx
        .wait_record(
            TurnTarget::turn_id(&seeded.pm_session, turn_id, "start a worker")
                .after_snapshot(&prior_records),
            "estop_late",
            "pm record",
            |r| !r["pm"].is_null(),
        )
        .await;
    fx.wait_idle(&seeded.pm_session, 2).await;
    let code = error_code(pm_entry(&record, "start_late_estop")).expect("start must fail");
    assert!(
        code == "estop_active" || code == "estop_epoch_changed",
        "{code}"
    );
    assert!(fx.af_start_lines().is_empty(), "{:?}", fx.af_start_lines());
    let slices = db.list_pm_swarm_slices(&seeded.project_id).expect("slices");
    assert!(slices.iter().all(|s| s.af_run_id.is_none()), "{slices:?}");
}

#[tokio::test]
async fn read_budget_is_shared_between_afdesk_ro_and_afdesk_pm() {
    let fx = Fx::start("budget", &[]).await;
    let seeded = fx.seed().await;
    let record = fx.pm_turn(&seeded, "budget", "read a lot").await;
    assert!(!record["ro"].is_null(), "{record}");
    for i in 0..6 {
        let response = pm_entry(&record, &format!("status_{i}"));
        assert_eq!(
            response["result"]["isError"], false,
            "status_{i}: {response}"
        );
    }
    assert_eq!(
        error_code(pm_entry(&record, "status_6")).as_deref(),
        Some("call_cap_reached"),
        "{record}"
    );
}

#[tokio::test]
async fn class_b_off_keeps_afdesk_ro_drops_afdesk_pm_and_class_a_refusals_still_hold() {
    let fx = Fx::start("boff", &[("AFDESK_B_OFF", "1")]).await;
    let seeded = fx.seed().await;
    fx.set_scenario("boff");
    fx.clear_records();
    let prior_records = fx.record_filenames();
    let (st, out) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{}/messages", seeded.pm_session),
            Some(json!({ "text": "plain turn" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{}", redact_api_payload(&out));
    let turn_id = out["turnId"].as_str().expect("turnId");
    let record = fx
        .wait_record(
            TurnTarget::turn_id(&seeded.pm_session, turn_id, "plain turn")
                .after_snapshot(&prior_records),
            "boff",
            "pm turn record",
            |r| {
                r["scenario"] == "boff"
                    && r["servers"]
                        .as_array()
                        .is_some_and(|s| s.iter().any(|n| n == "afdesk_ro"))
            },
        )
        .await;
    fx.wait_idle(&seeded.pm_session, 2).await;
    let servers = record["servers"].as_array().expect("servers");
    assert!(servers.iter().any(|n| n == "afdesk_ro"), "{record}");
    assert!(!servers.iter().any(|n| n == "afdesk_pm"), "{record}");
    assert!(!record["ro"].is_null(), "{record}");
    assert!(record["pm"].is_null());
    let joined = record["argv"].to_string();
    assert!(joined.contains("mcp__afdesk_ro__"), "{joined}");
    assert!(!joined.contains("afdesk_pm"), "{joined}");

    fx.db().set_estop(true).expect("estop");
    fx.clear_records();
    let (st, refused) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{}/messages", seeded.pm_session),
            Some(json!({ "text": "turn under estop" })),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "{}",
        redact_api_payload(&refused)
    );
    assert_eq!(
        refused["error"]["code"],
        "estop_active",
        "{}",
        redact_api_payload(&refused)
    );
    let (st, home) = fx
        .api(
            Method::POST,
            "/api/orchestration/home/project-request",
            Some(json!({
                "content": "wake under estop",
                "targetProjectId": seeded.project_id,
                "homeMessageId": "hm-estop",
                "requestId": "rq-estop",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{}", redact_api_payload(&home));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(fx.records().is_empty(), "no provider spawn under estop");
    assert!(fx.af_start_lines().is_empty());
}

async fn proposed_batch(fx: &Fx, seeded: &Seeded) -> (String, Value) {
    let record = fx
        .pm_turn(seeded, "stage4", "plan two independent changes")
        .await;
    let plan = assert_ok_envelope(pm_entry(&record, "plan"), "afdesk.pm-plan-slices/1");
    assert_eq!(plan["accepted"].as_array().unwrap().len(), 2, "{plan}");
    assert_eq!(plan["started"], false);
    assert!(fx.af_start_lines().is_empty());
    let path = format!(
        "/api/projects/{}/swarm/batches/{}",
        seeded.project_id,
        plan["plan_id"].as_str().unwrap()
    );
    let (status, pending) = fx
        .api(
            Method::GET,
            &format!("/api/projects/{}/swarm/batches", seeded.project_id),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{pending}");
    let batches = pending["batches"].as_array().unwrap();
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0]["state"], "proposed");
    assert_eq!(batches[0]["planSha"], plan["plan_sha"]);
    let displayed_plan = json!({"baseOid": batches[0]["baseOid"], "slices": batches[0]["slices"]});
    assert_eq!(
        af_redact::sha256_hex(displayed_plan.to_string().as_bytes()),
        plan["plan_sha"]
    );
    let slices = batches[0]["slices"].as_array().unwrap();
    assert_eq!(slices.len(), 2);
    for slice in slices {
        assert_eq!(
            slice["task"],
            format!("Update module {} reporting", slice["ref"].as_str().unwrap())
        );
    }
    (path, json!({"planSha": plan["plan_sha"]}))
}

#[tokio::test]
async fn stage4_approval_dispatches_each_slice_once() {
    check_stage4_approval("claude").await;
}

#[tokio::test]
async fn codex_stage4_approval_dispatches_each_slice_once() {
    check_stage4_approval("codex").await;
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn sandboxed_agy_stage4_approval_dispatches_each_slice_once() {
    check_stage4_approval("agy").await;
}

async fn check_stage4_approval(provider: &str) {
    let extra = [("AFDESK_AGY_PM_SANDBOX", "1")];
    let fx = Fx::start(
        "batch-approve",
        if provider == "agy" { &extra } else { &[] },
    )
    .await;
    let seeded = fx.seed_provider(provider).await;
    let (path, body) = proposed_batch(&fx, &seeded).await;
    let path = format!("{path}/approve");
    let plan_sha = body["planSha"].as_str().unwrap();
    for field in [
        "owner",
        "actor",
        "approved",
        "projectId",
        "slices",
        "task",
        "provider",
        "model",
        "effort",
    ] {
        let mut bad = serde_json::Map::new();
        bad.insert("planSha".to_string(), json!(plan_sha));
        bad.insert(field.to_string(), json!("tampered"));
        let (status, err) = fx.api(Method::POST, &path, Some(Value::Object(bad))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "field={field}: {err}");
        assert_eq!(
            err["error"]["code"], "invalid_request",
            "field={field}: {err}"
        );
    }
    let (status, err) = fx
        .api(Method::POST, &path, Some(json!({"planSha":"stale"})))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(err["error"]["code"], "plan_sha_mismatch");
    let (status, err) = fx
        .api(
            Method::POST,
            &path.replace(&seeded.project_id, "another-project"),
            Some(body.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{err}");
    assert_eq!(err["error"]["code"], "plan_not_found", "{err}");
    let elsewhere = fx
        .create_project("Elsewhere", &fx.make_repo("elsewhere"))
        .await;
    let (status, pair) = fx
        .api(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({"allowLoopback":true,"scope":"mobile:standard","projectIds":[elsewhere]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, device) = fx.api(Method::POST,"/api/auth/pair/exchange",Some(json!({"code":pair["code"],"env":pair["environmentId"],"deviceId":"batch-mobile","deviceName":"Batch Mobile","platform":"ios"}))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, denial) = fx
        .api_with_token(
            Method::POST,
            &path,
            Some(body.clone()),
            device["sessionToken"].as_str().unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(status, StatusCode::NOT_FOUND, "{denial}");
    assert_eq!(denial["error"]["code"], "project_not_found", "{denial}");
    assert!(fx.af_start_lines().is_empty());
    let (first, second) = tokio::join!(
        fx.api(Method::POST, &path, Some(body.clone())),
        fx.api(Method::POST, &path, Some(body.clone())),
    );
    let mut statuses = [first.0, second.0];
    statuses.sort();
    assert_eq!(
        statuses,
        [StatusCode::OK, StatusCode::CONFLICT],
        "{first:?}, {second:?}"
    );
    let conflict_body = if first.0 == StatusCode::CONFLICT {
        &first.1
    } else {
        &second.1
    };
    assert_eq!(
        conflict_body["error"]["code"], "plan_already_consumed",
        "{conflict_body}"
    );
    let (status, replay) = fx.api(Method::POST, &path, Some(body)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{replay}");
    assert_eq!(replay["error"]["code"], "plan_already_consumed", "{replay}");
    let starts = fx.af_start_lines();
    assert_eq!(starts.len(), 2);
    assert_ne!(starts[0], starts[1]);
    let log = fs::read_to_string(fx.sub("af-tasks.log")).unwrap();
    let tasks: Vec<_> = log.lines().collect();
    let stored = fx.db().list_pm_swarm_slices(&seeded.project_id).unwrap();
    for slice in stored {
        let index = starts
            .iter()
            .position(|args| args.contains(&format!("--origin card:{}", slice.slice_id)))
            .unwrap();
        assert!(starts[index].contains(&format!("--request-id {} ", slice.slice_id)));
        let (_, name) = slice.request_id.rsplit_once(':').unwrap();
        assert_eq!(tasks[index], format!("Update module {name} reporting"));
    }
    assert!(
        fx.db()
            .list_pm_swarm_slices(&seeded.project_id)
            .unwrap()
            .iter()
            .all(|s| s.state.as_str() == "submitted")
    );
}

#[tokio::test]
async fn partial_batch_dispatch_returns_receipts_and_refuses_replay() {
    let fx = Fx::start("batch-partial", &[]).await;
    let seeded = fx.seed().await;
    let (path, body) = proposed_batch(&fx, &seeded).await;
    fs::write(fx.sub("fail-start-2"), "").unwrap();
    let path = format!("{path}/approve");
    let (status, result) = fx.api(Method::POST, &path, Some(body.clone())).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["dispatchError"]["code"], "af_start_declined");
    let slices = result["slices"].as_array().unwrap();
    assert_eq!(slices.len(), 2);
    assert_eq!(slices[0]["afRunId"], "af-run-pm-1");
    assert_eq!(slices[1]["state"], "unknown");
    assert_eq!(
        fx.api(Method::POST, &path, Some(body)).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(fx.af_start_lines().len(), 2);
}

#[tokio::test]
async fn first_dispatch_failure_returns_every_consumed_slice() {
    let fx = Fx::start("batch-first-failure", &[]).await;
    let seeded = fx.seed().await;
    let (path, body) = proposed_batch(&fx, &seeded).await;
    fs::write(fx.sub("fail-start-1"), "").unwrap();
    let path = format!("{path}/approve");
    let (status, result) = fx.api(Method::POST, &path, Some(body.clone())).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["dispatchError"]["code"], "af_start_declined");
    let slices = result["slices"].as_array().unwrap();
    assert_eq!(slices.len(), 2);
    assert_eq!(slices[0]["state"], "unknown");
    assert_eq!(slices[1]["state"], "withdrawn");
    assert!(slices.iter().all(|s| s["afRunId"].is_null()));
    assert_eq!(
        fx.api(Method::POST, &path, Some(body)).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(fx.af_start_lines().len(), 1);
}

#[tokio::test]
async fn pm_start_goes_ahead_when_another_project_or_the_whole_board_cannot_be_read() {
    let fx = Fx::start("start-unreadable", &[]).await;
    fs::write(fx.sub("board-beta.fail"), "").expect("beta is unreadable");
    let seeded = fx.seed().await;
    let (path, body) = proposed_batch(&fx, &seeded).await;
    fx.wait_boards_read(&["alpha", "beta"]).await;
    fs::write(fx.sub("board-all.fail"), "").expect("no fresh board");
    let result = fx.approve(&path, body).await;
    assert!(result["dispatchError"].is_null(), "{result}");
    assert_eq!(fx.af_start_lines().len(), 2);
}

async fn run_cases<F>(cases: Vec<(&'static str, F)>)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    assert!(
        cases.len() <= 6,
        "too many concurrent test cases: {}",
        cases.len()
    );
    let handles: Vec<(&'static str, tokio::task::JoinHandle<()>)> = cases
        .into_iter()
        .map(|(label, fut)| (label, tokio::spawn(fut)))
        .collect();
    let mut failures = Vec::new();
    for (label, handle) in handles {
        if let Err(err) = handle.await {
            let detail = match err.try_into_panic() {
                Ok(payload) => payload
                    .downcast_ref::<&str>()
                    .copied()
                    .map(str::to_string)
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "panic".to_string()),
                Err(err) => err.to_string(),
            };
            failures.push(format!("{label}: {detail}"));
        }
    }
    assert!(
        failures.is_empty(),
        "case failures:\n{}",
        failures.join("\n")
    );
}

async fn check_waiting_case(waiting: &'static str, starts: usize) {
    let fx = Fx::start(
        &format!("start-{waiting}"),
        &[("AFDESK_TEST_FLEET_POLL_TICK_MS", "50")],
    )
    .await;
    fx.write_board("alpha", 2, waiting);
    let seeded = fx.seed().await;
    let (path, body) = proposed_batch(&fx, &seeded).await;
    fx.wait_board_read("alpha").await;
    let result = fx.approve(&path, body).await;
    assert_eq!(result["dispatchError"].is_null(), starts == 2, "{result}");
    if starts == 0 {
        assert_eq!(result["dispatchError"]["code"], "admission_deferred");
    }
    assert_eq!(fx.af_start_lines().len(), starts);
}

#[tokio::test]
async fn pm_start_skips_runs_waiting_for_a_person_and_defers_when_the_project_is_full() {
    run_cases(vec![
        ("human", check_waiting_case("human", 2)),
        ("none", check_waiting_case("none", 0)),
    ])
    .await;
}

async fn check_global_limit_case(provider: &'static str) {
    let fx = Fx::start(
        &format!("start-ninth-{provider}"),
        &[("AFDESK_TEST_FLEET_POLL_TICK_MS", "50")],
    )
    .await;
    let seeded = fx.seed_provider(provider).await;
    fx.fill_seven_slots().await;
    let (path, body) = proposed_batch(&fx, &seeded).await;
    fs::write(fx.sub("show-started-run"), "").expect("show the started run");
    let result = fx.approve(&path, body).await;
    assert_eq!(
        result["dispatchError"],
        json!({
            "code": "admission_deferred",
            "message": "global live run capacity is full (8/8)",
        })
    );
    assert_eq!(fx.af_start_lines().len(), 1);
}

#[tokio::test]
async fn pm_start_does_not_pass_the_global_limit_before_the_next_board_read() {
    check_global_limit_case("claude").await;
}

#[tokio::test]
async fn pm_start_in_progress_holds_the_last_slot_and_an_ended_run_gives_it_back() {
    let fx = Fx::start("start-race", &[("AFDESK_TEST_FLEET_POLL_TICK_MS", "50")]).await;
    let alpha = fx.seed().await;
    fx.fill_seven_slots().await;
    let (alpha_path, alpha_body) = proposed_batch(&fx, &alpha).await;
    let (beta_path, beta_body) = fx.second_project_batch(&alpha).await;
    fs::write(fx.sub("hold-start"), "").expect("hold the start");
    let race_beta = async {
        while fx.af_start_lines().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let beta_approval = fx.approve(&beta_path, beta_body);
        tokio::pin!(beta_approval);
        let result = loop {
            tokio::select! {
                result = &mut beta_approval => break result,
                () = tokio::time::sleep(Duration::from_millis(10)) => {
                    if fx.af_start_lines().len() > 1 {
                        let _ = fs::remove_file(fx.sub("hold-start"));
                    }
                }
            }
        };
        let starts = fx.af_start_lines().len();
        let _ = fs::remove_file(fx.sub("hold-start"));
        (result, starts)
    };
    let (alpha_result, (beta_result, starts)) =
        tokio::join!(fx.approve(&alpha_path, alpha_body), race_beta);
    assert_eq!(
        beta_result["dispatchError"]["code"], "admission_deferred",
        "{beta_result}"
    );
    assert_eq!(starts, 1);
    assert!(alpha_result["dispatchError"].is_null(), "{alpha_result}");
    assert_eq!(fx.af_start_lines().len(), 2);
}

#[tokio::test]
async fn pm_start_failure_returns_the_last_slot_at_once() {
    let fx = Fx::start("start-failed", &[("AFDESK_TEST_FLEET_POLL_TICK_MS", "50")]).await;
    let alpha = fx.seed().await;
    fx.fill_seven_slots().await;
    let (alpha_path, alpha_body) = proposed_batch(&fx, &alpha).await;
    let (beta_path, beta_body) = fx.second_project_batch(&alpha).await;
    fs::write(fx.sub("fail-start-1"), "").expect("fail the first start");
    let alpha_result = fx.approve(&alpha_path, alpha_body).await;
    assert_eq!(alpha_result["dispatchError"]["code"], "af_start_declined");
    let beta_result = fx.approve(&beta_path, beta_body).await;
    assert!(beta_result["dispatchError"].is_null(), "{beta_result}");
    assert_eq!(fx.af_start_lines().len(), 3);
}

#[tokio::test]
async fn pm_start_refuses_when_owner_cap_is_read_only() {
    let fx = Fx::start(
        "start-owner-ro",
        &[("AFDESK_TEST_FLEET_POLL_TICK_MS", "50")],
    )
    .await;
    let alpha = fx.seed().await;
    let (alpha_path, alpha_body) = proposed_batch(&fx, &alpha).await;
    fs::write(
        fx.sub("data").join("settings.json"),
        json!({ "autonomy": { "ownerCap": "read_only", "unattendedCap": "full" } }).to_string(),
    )
    .expect("write settings");
    let alpha_result = fx.approve(&alpha_path, alpha_body).await;
    assert_eq!(
        alpha_result["dispatchError"]["code"], "owner_autonomy_cap_read_only",
        "{alpha_result}"
    );
    assert!(
        alpha_result["dispatchError"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("settings.autonomy.ownerCap")),
        "{alpha_result}"
    );
    assert!(fx.af_start_lines().is_empty(), "{:?}", fx.af_start_lines());
}

struct WaitingSlice {
    slice_id: String,
    request_id: String,
    board: Value,
}

impl Fx {
    fn pm_slice(&self, project_id: &str, provider: &str) -> (String, String) {
        let db = self.db();
        let slice = db
            .create_pm_swarm_slice(NewPmSwarmSlice {
                slice_id: uuid::Uuid::new_v4().to_string(),
                project_id: project_id.to_string(),
                mode: SliceMode::Single,
                provenance: SliceProvenance::User,
                declared_owned_paths_json: json!(["src/a.rs"]).to_string(),
                plan_id: None,
                plan_sha: None,
                authorized_estop_epoch: db.get_estop_epoch().expect("epoch"),
                request_id: uuid::Uuid::new_v4().to_string(),
                pinned_provider: provider.to_string(),
                pinned_model: "any-model".to_string(),
                pinned_effort: None,
            })
            .expect("slice");
        for (from, to) in [
            (SliceState::Draft, SliceState::Scoped),
            (SliceState::Scoped, SliceState::Approved),
        ] {
            db.transition_pm_swarm_slice(&slice.slice_id, from, to)
                .expect("approve the slice");
        }
        db.claim_pm_swarm_slice_slot(&slice.slice_id)
            .expect("claim the slice");
        (slice.slice_id, slice.request_id)
    }

    async fn running_slices_batch(&self, dirs: &[&str], runs: usize, provider: &str) {
        for dir in dirs {
            self.write_board(dir, runs, "none");
            let path = self.make_repo(dir);
            let project_id = self.create_project(dir, &path).await;
            for n in 1..=runs {
                let (slice_id, _) = self.pm_slice(&project_id, provider);
                self.db()
                    .record_pm_swarm_slice_run(&slice_id, &format!("{dir}-run-{n}"))
                    .expect("record the run");
            }
        }
        self.wait_boards_read(dirs).await;
    }

    async fn waiting_slice(&self, dir: &str, provider: &str) -> WaitingSlice {
        let path = self.make_repo(dir);
        let project_id = self.create_project(dir, &path).await;
        let (slice_id, request_id) = self.pm_slice(&project_id, provider);
        self.db()
            .transition_pm_swarm_slice(&slice_id, SliceState::Submitting, SliceState::Unknown)
            .expect("the first start met a full project");
        let board = json!({
            "id": project_id,
            "path": path.display().to_string(),
            "cards": [],
            "runs": [],
            "requests": [{
                "request_id": request_id,
                "origin": format!("card:{slice_id}"),
                "host": "0190a1b2-c3d4-7e5f-8a9b-00000000f00d",
                "start_args": ["--provider", provider, "the task"],
                "exec_args": [],
                "state": "queued",
                "refused": null,
            }],
        });
        WaitingSlice {
            slice_id,
            request_id,
            board,
        }
    }

    fn write_queue(&self, waiting: &[&WaitingSlice]) {
        let projects: Vec<&Value> = waiting.iter().map(|slice| &slice.board).collect();
        fs::write(
            self.sub("board-all.json"),
            json!({"schema": "af-board/1", "projects": projects, "global": {}}).to_string(),
        )
        .expect("queue");
    }

    fn started_requests(&self) -> BTreeSet<String> {
        self.af_start_lines()
            .iter()
            .filter_map(|line| line.split(' ').nth(2).map(str::to_string))
            .collect()
    }

    async fn wait_submitted(&self, slice: &WaitingSlice) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while self
            .db()
            .get_pm_swarm_slice(&slice.slice_id)
            .expect("read the slice")
            .is_none_or(|found| found.state != SliceState::Submitted)
        {
            assert!(Instant::now() < deadline, "the queued slice did not start");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn wait_three_rounds(&self) {
        let reads = || {
            fs::read_to_string(self.sub("board-all-reads.log"))
                .unwrap_or_default()
                .lines()
                .count()
        };
        let (before, deadline) = (reads(), Instant::now() + Duration::from_secs(60));
        while reads() < before + 3 {
            assert!(Instant::now() < deadline, "the queue was not read again");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

async fn check_queued_global_cap_case(provider: &'static str) {
    let fx = Fx::start(
        &format!("queue-global-{provider}"),
        &[
            ("AFDESK_TEST_PROJECTION_POLL_MS", "50"),
            ("AFDESK_TEST_FLEET_POLL_TICK_MS", "50"),
        ],
    )
    .await;
    fx.install_fakes();
    fx.fill_seven_slots().await;
    let first = fx.waiting_slice("alpha", provider).await;
    let second = fx.waiting_slice("beta", provider).await;
    fs::write(fx.sub("show-started-run"), "").expect("show the started run");
    fx.write_queue(&[&first, &second]);

    fx.wait_submitted(&first).await;
    fx.write_queue(&[&second]);
    fx.wait_three_rounds().await;
    assert_eq!(
        fx.started_requests(),
        BTreeSet::from([first.request_id.clone()])
    );

    fx.write_board("busy-4", 0, "none");
    fx.wait_submitted(&second).await;
    assert_eq!(
        fx.started_requests(),
        BTreeSet::from([first.request_id, second.request_id])
    );
}

#[tokio::test]
async fn queued_pm_starts_of_several_projects_stop_at_the_global_cap_and_go_on_when_a_slot_frees() {
    check_queued_global_cap_case("claude").await;
}

async fn check_queued_provider_case(full: &'static str, other: &'static str) {
    let fx = Fx::start(
        &format!("queue-provider-{full}"),
        &[
            ("AFDESK_TEST_PROJECTION_POLL_MS", "50"),
            ("AFDESK_TEST_FLEET_POLL_TICK_MS", "50"),
        ],
    )
    .await;
    fx.install_fakes();
    fx.running_slices_batch(&["busy-1", "busy-2", "busy-3"], 2, full)
        .await;
    let blocked = fx.waiting_slice("alpha", full).await;
    let open = fx.waiting_slice("beta", other).await;
    fs::write(fx.sub("show-started-run"), "").expect("show the started run");
    fx.write_queue(&[&blocked, &open]);

    fx.wait_submitted(&open).await;
    fx.write_queue(&[&blocked]);
    fx.wait_three_rounds().await;
    assert_eq!(
        fx.started_requests(),
        BTreeSet::from([open.request_id.clone()])
    );

    fx.write_board("busy-1", 1, "none");
    fx.wait_submitted(&blocked).await;
    assert_eq!(
        fx.started_requests(),
        BTreeSet::from([open.request_id, blocked.request_id])
    );
}

#[tokio::test]
async fn queued_pm_start_waits_for_a_slot_of_its_provider_while_another_provider_starts() {
    check_queued_provider_case("claude", "codex").await;
}

#[tokio::test]
async fn queued_pm_start_is_recorded_again_under_the_unattended_cap() {
    for (provider, permission) in [
        ("claude", "--dangerously-skip-permissions"),
        ("codex", "--dangerously-bypass-approvals-and-sandbox"),
    ] {
        let fx = Fx::start(
            &format!("queue-cap-{provider}"),
            &[
                ("AFDESK_TEST_PROJECTION_POLL_MS", "50"),
                ("AFDESK_TEST_FLEET_POLL_TICK_MS", "50"),
            ],
        )
        .await;
        fx.install_fakes();
        let mut waiting = fx.waiting_slice("alpha", provider).await;
        waiting.board["requests"][0]["start_args"] =
            json!(["--provider", provider, "--exec-arg", permission, "the task"]);
        fs::write(fx.sub("queued-alpha.json"), waiting.board.to_string()).expect("queued board");
        let (status, patched) = fx
            .api(
                Method::PATCH,
                "/api/settings",
                Some(json!({"autonomy": {"ownerCap": "full", "unattendedCap": "supervised"}})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{patched}");
        fs::write(fx.sub("show-started-run"), "").expect("show the started run");
        fx.write_queue(&[&waiting]);
        fx.wait_submitted(&waiting).await;

        let starts = fx.af_start_lines();
        assert!(!starts.is_empty(), "the queued slice was not called again");
        assert!(!starts[0].contains("--exec-arg"), "{starts:?}");
        assert!(!starts[0].contains(&waiting.request_id), "{starts:?}");
        assert!(
            starts[0].contains(&format!("--origin card:{}", waiting.slice_id)),
            "{starts:?}"
        );
        assert_eq!(
            fs::read_to_string(fx.sub("af-abort.log")).expect("abort log"),
            format!("abort --request {}\n", waiting.request_id)
        );
    }
}

#[tokio::test]
async fn stage4_epoch_change_withdraws_the_batch() {
    check_stale_batch("claude").await;
}

#[tokio::test]
async fn codex_stage4_epoch_change_withdraws_the_batch() {
    check_stale_batch("codex").await;
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn sandboxed_agy_stage4_epoch_change_withdraws_the_batch() {
    check_stale_batch("agy").await;
}

async fn check_stale_batch(provider: &str) {
    let extra = [("AFDESK_AGY_PM_SANDBOX", "1")];
    let fx = Fx::start("batch-stale", if provider == "agy" { &extra } else { &[] }).await;
    let seeded = fx.seed_provider(provider).await;
    let (path, body) = proposed_batch(&fx, &seeded).await;
    for active in [true, false] {
        let (status, result) = fx
            .api(
                Method::POST,
                "/api/bots/estop",
                Some(json!({"active":active})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{result}");
    }
    let (status, result) = fx
        .api(Method::POST, &format!("{path}/approve"), Some(body))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{result}");
    assert_eq!(result["error"]["code"], "estop_epoch_changed");
    let slices = fx.db().list_pm_swarm_slices(&seeded.project_id).unwrap();
    assert_eq!(slices.len(), 2);
    let plan_id = slices[0].plan_id.as_deref().unwrap();
    let plan = fx.db().get_pm_plan(plan_id).unwrap().unwrap();
    assert!(
        plan.approved_at.is_none(),
        "stale proposal consumed a human approval"
    );
    assert!(plan.approved_estop_epoch.is_none());
    assert!(
        slices
            .iter()
            .all(|s| s.state.as_str() == "withdrawn" && !s.start_attempted)
    );
    assert!(fx.af_start_lines().is_empty());
}

fn validate_pm_contracts(record: &Value) {
    let listed = &pm_entry(record, "tools_list")["result"]["tools"];
    let tools = listed.as_array().expect("tools");
    assert_eq!(tools.len(), 5);
    for tool in tools {
        let name = tool["name"].as_str().expect("name");
        assert!(PM_TOOLS.contains(&name), "{name}");
        validate_codemode_tool_descriptor(tool, name).unwrap_or_else(|err| panic!("{err}"));
        let label = match name {
            "get_project_status" => "status",
            "read_worker_digest" => "digest",
            "plan_slices" => "plan",
            "start_session" => "start",
            "message_session" => "message_session",
            _ => unreachable!(),
        };
        af_desk_server::mcp_contract::validate_dual_payload_tool_call_result(
            &pm_entry(record, label)["result"],
            &tool["outputSchema"],
            name,
        )
        .unwrap();
    }
}

#[tokio::test]
async fn codex_parent_receives_all_five_live_code_mode_tools() {
    let fx = Fx::start("codex-parent", &[]).await;
    let seeded = fx.seed_provider("codex").await;
    let record = fx.pm_turn(&seeded, "full", "exercise the PM tools").await;
    assert!(
        record["argv"]
            .as_array()
            .unwrap()
            .iter()
            .any(|arg| arg == "exec")
    );
    validate_pm_contracts(&record);
    for label in ["status", "digest", "plan", "start", "message_session"] {
        assert_eq!(
            pm_entry(&record, label)["result"]["isError"],
            false,
            "{label}"
        );
    }
}

#[tokio::test]
async fn rejected_stage4_batch_can_never_start() {
    let fx = Fx::start("batch-reject", &[]).await;
    let seeded = fx.seed_provider("codex").await;
    let (path, body) = proposed_batch(&fx, &seeded).await;
    fs::rename(fx.sub("alpha"), fx.sub("moved-alpha")).unwrap();
    let (status, result) = fx
        .api(Method::POST, &format!("{path}/reject"), Some(body.clone()))
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(
        result["slices"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["state"] == "withdrawn" && s["startAttempted"] == false)
    );
    assert_eq!(
        fx.api(Method::POST, &format!("{path}/approve"), Some(body))
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert!(fx.af_start_lines().is_empty());
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn sandboxed_agy_parents_call_live_pm_and_home_tools() {
    let fx = Fx::start("agy-parent", &[("AFDESK_AGY_PM_SANDBOX", "1")]).await;
    let seeded = fx.seed_provider("agy").await;
    assert_eq!(
        fx.api(Method::GET, "/api/snapshot", None).await.1["capabilities"]["items"]["providers.agy_read_only"]
            ["state"],
        "available"
    );
    fx.set_scenario("full");
    let (status, response) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{}/messages", seeded.pm_session),
            Some(json!({"text":"exercise the PM tools"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{}", redact_api_payload(&response));
    let record = acp_report(&fx.wait_idle(&seeded.pm_session, 2).await);
    validate_pm_contracts(&record);
    for label in ["status", "digest", "plan", "start", "message_session"] {
        assert_eq!(
            pm_entry(&record, label)["result"]["isError"],
            false,
            "{label}"
        );
    }
    fx.set_scenario("home");
    let (status, role) = fx
        .api(
            Method::POST,
            "/api/orchestration/orchestrator",
            Some(json!({"provider":"agy"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{}", redact_api_payload(&role));
    let (status, home) = fx
        .api(
            Method::POST,
            "/api/orchestration/orchestrator/messages",
            Some(json!({"text":"Request project status"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{}", redact_api_payload(&home));
    let record = acp_report(&fx.wait_idle(home["sessionId"].as_str().unwrap(), 1).await);
    let tools = record["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 2);
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        validate_codemode_tool_descriptor(tool, name).unwrap();
        let result = if name == "get_all_status" {
            &record["status"]
        } else {
            &record["message"]
        };
        af_desk_server::mcp_contract::validate_dual_payload_tool_call_result(
            result,
            &tool["outputSchema"],
            name,
        )
        .unwrap();
        assert_eq!(result["isError"], false, "{result}");
    }
    assert_eq!(
        record["message"]["structuredContent"]["data"]["sessionId"],
        seeded.pm_session
    );
    assert_eq!(fx.af_start_lines().len(), 1);
}

#[tokio::test]
async fn claude_auth_status_probe_distinguishes_logged_in_logged_out_and_malformed() {
    let fx = Fx::start("auth-probe", &[]).await;
    let seeded = fx.seed().await;
    let boot_probes = fx.auth_probes();
    assert!(
        !boot_probes.is_empty() && boot_probes.iter().all(|m| m == "logged_in"),
        "{boot_probes:?}"
    );

    for (min_turns, mode, scenario, prompt, expected_code) in [
        (
            2,
            "logged_out",
            "auth_logged_out",
            "SECRET_PROMPT_LOGGED_OUT_12345",
            "account_login_required",
        ),
        (
            3,
            "malformed",
            "auth_malformed",
            "SECRET_PROMPT_MALFORMED_67890",
            "account_identity_unverified",
        ),
    ] {
        fx.set_auth_mode(mode);
        fx.set_scenario("concurrent");
        fx.clear_records();
        fx.clear_auth_probes();
        let prior_records = fx.record_filenames();
        let (st, out) = fx
            .api(
                Method::POST,
                &format!("/api/sessions/{}/messages", seeded.pm_session),
                Some(json!({ "text": prompt })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{}", redact_api_payload(&out));
        let turn_id = out["turnId"].as_str().expect("turnId");
        let started = tokio::time::Instant::now();
        let err = fx
            .try_wait_record(
                TurnTarget::turn_id(&seeded.pm_session, turn_id, prompt)
                    .after_snapshot(&prior_records),
                scenario,
                "pm record",
                |r| !r["pm"].is_null(),
            )
            .await
            .expect_err("auth failure turn must fail before matching record");
        assert!(started.elapsed() < TIMEOUT);
        assert!(
            err.contains(&format!("scenario={scenario}"))
                && err.contains("step=pm record")
                && err.contains(&format!("error_code={expected_code}")),
            "{err}"
        );
        let settled = fx.wait_idle(&seeded.pm_session, min_turns).await;
        let failed_turn = settled["turns"]
            .as_array()
            .and_then(|turns| turns.iter().find(|t| t["id"] == turn_id))
            .expect("failed turn");
        assert_eq!(failed_turn["status"], "failed");
        assert_eq!(failed_turn["error"]["code"], expected_code);
        assert!(
            failed_turn["error"]["message"]
                .as_str()
                .is_some_and(|m| !m.is_empty()),
            "missing failed turn error message"
        );
        let turn_error = failed_turn["error"].to_string();
        let stderr = fs::read_to_string(fx.sub("server.stderr")).expect("server.stderr");
        for forbidden in [
            TEST_TOKEN,
            "acct-pm-e2e-synthetic",
            "org-pm-e2e-synthetic",
            prompt,
        ] {
            assert!(!err.contains(forbidden));
            assert!(!turn_error.contains(forbidden));
            assert!(!stderr.contains(forbidden));
        }
        let probes = fx.auth_probes();
        assert!(
            !probes.is_empty() && probes.iter().all(|m| m == mode),
            "{probes:?}"
        );
        assert!(fx.records().is_empty());
        assert!(fx.af_start_lines().is_empty());
    }

    fx.set_auth_mode("logged_in");
    fx.clear_auth_probes();
    let record = fx
        .pm_turn(&seeded, "stage4", "plan after auth recovery")
        .await;
    let recovered_probes = fx.auth_probes();
    assert!(
        !recovered_probes.is_empty() && recovered_probes.iter().all(|m| m == "logged_in"),
        "{recovered_probes:?}"
    );
    assert_eq!(fx.records().len(), 1);
    let plan = assert_ok_envelope(pm_entry(&record, "plan"), "afdesk.pm-plan-slices/1");
    assert_eq!(plan["accepted"].as_array().map(Vec::len), Some(2), "{plan}");
    assert!(fx.af_start_lines().is_empty());
}
