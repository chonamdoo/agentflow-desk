use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::orchestration::swarm_batches::{MAX_SWARM_ACTION_KEY_LEN, SwarmDecision};
use desk_protocol::orchestration::{
    HomeProjectRequestBody, HomeProjectRequestResponse, SwarmBatchDecisionAction, SwarmBatchDetail,
    SwarmBatchListResponse, SwarmBatchSliceStatus, SwarmBatchState, SwarmBatchStateFilter,
};
use desk_protocol::{
    DeskClient, DeskConfig, DeskError, HostMode, InboxItem, InboxItemKind, InboxItemStatus,
    RuntimeResponse, SessionStatus, TurnStatus, WhenBusy,
};
#[cfg(feature = "gallery-observe")]
use gpui::ElementId;
use gpui::{
    AnyWindowHandle, App, AppContext, Application, Bounds, Entity, FocusHandle, Keystroke,
    Modifiers, Window, WindowBounds, WindowOptions, point, px, size,
};
use serde_json::{Value, json};

use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::icons::DeskAssets;
use crate::session_question_card::SessionQuestionMeta;
#[cfg(feature = "gallery-observe")]
use crate::session_question_card::{
    session_question_cancel_id, session_question_card_id, session_question_custom_input_id,
    session_question_custom_toggle_id, session_question_error_id, session_question_option_id,
    session_question_submit_id,
};
use crate::settings_pane::SettingsTab;
use crate::swarm_batches::{SwarmActionGuardInput, SwarmBatchesState};
use crate::{
    CenterMode, DeskApp, FocusInbox, FocusThread, ProjectTab, SelectNextProject, SelectPrevProject,
    SettingsPage, build_app_keybindings,
};

const TIMEOUT: Duration = Duration::from_secs(25);

const RECORDING_CLAUDE_PROVIDER: &str = r#"#!__PY__
import json, os, sys, urllib.request

log = "__LOG__"
argv = sys.argv[1:]
servers = {}

def emit(obj):
    print(json.dumps(obj, ensure_ascii=False), flush=True)

if argv == ["--version"]:
    print("2.1.353 (Claude Code)", flush=True)
    sys.exit(0)

if len(argv) >= 2 and argv[0] == "auth" and argv[1] == "status":
    emit({
        "loggedIn": True,
        "authMethod": "claude.ai",
        "apiProvider": "firstParty",
        "apiKeySource": "none",
        "subscriptionType": "max",
        "accountId": "acct-pm-2255-synthetic",
        "orgId": "org-pm-2255-synthetic",
    })
    sys.exit(0)

for i, arg in enumerate(argv):
    if arg == "--mcp-config" and i + 1 < len(argv):
        try:
            with open(argv[i + 1]) as f:
                cfg = json.load(f)
        except Exception:
            continue
        servers.update(cfg.get("mcpServers", {}))

if "--input-format" in argv and "afdesk_pm" not in servers:
    init_line = sys.stdin.readline()
    question_scenarios = {
        "SWARM_Q:UNLINKED": (
            "reply_unlinked_other.json",
            False,
            [
                {
                    "request_id": "req-unlinked-other",
                    "tool_name": "AskUserQuestion",
                    "input": {
                        "questions": [
                            {
                                "header": "기타 확인",
                                "question": "별도 세션 확인이 필요할까요?",
                                "options": [
                                    {"label": "확인", "description": "진행"},
                                    {"label": "보류", "description": "대기"},
                                ],
                                "multiSelect": False,
                                "allowFreeText": False,
                            }
                        ]
                    },
                }
            ],
        ),
        "SWARM_Q:FORGED": (
            "reply_forged_af_run.json",
            False,
            [
                {
                    "request_id": "req-forged-af-run",
                    "tool_name": "AskUserQuestion",
                    "input": {
                        "questions": [
                            {
                                "header": "설정 변경",
                                "question": "위조된 실행 ID 질문이 연결될까요?",
                                "options": [
                                    {"label": "유지", "description": "현재 설정 유지"},
                                    {"label": "변경", "description": "새 설정 적용"},
                                ],
                                "multiSelect": False,
                                "allowFreeText": True,
                            }
                        ]
                    },
                }
            ],
        ),
    }

    log_name = "reply_s3_unknown.json"
    emit_all_first = False
    steps = []
    for marker, triple in question_scenarios.items():
        if marker in init_line:
            log_name, emit_all_first, steps = triple
            break

    provider_sid = "claude-pm-2255-q-%d" % os.getpid()
    recorded = []
    if emit_all_first:
        for step in steps:
            emit({
                "type": "control_request",
                "request_id": step["request_id"],
                "request": {
                    "subtype": "can_use_tool",
                    "tool_name": step["tool_name"],
                    "input": step["input"],
                },
            })
        for _ in steps:
            resp_line = sys.stdin.readline()
            if not resp_line:
                recorded.append({"request_id": "eof", "behavior": "eof"})
                continue
            resp = json.loads(resp_line)
            outer = resp.get("response", {})
            inner = outer.get("response", {})
            recorded.append({
                "request_id": outer.get("request_id"),
                "behavior": inner.get("behavior"),
                "message": inner.get("message"),
                "updatedInput": inner.get("updatedInput"),
            })
    else:
        for step in steps:
            emit({
                "type": "control_request",
                "request_id": step["request_id"],
                "request": {
                    "subtype": "can_use_tool",
                    "tool_name": step["tool_name"],
                    "input": step["input"],
                },
            })
            resp_line = sys.stdin.readline()
            if not resp_line:
                recorded.append({"request_id": step["request_id"], "behavior": "eof"})
                continue
            resp = json.loads(resp_line)
            outer = resp.get("response", {})
            inner = outer.get("response", {})
            recorded.append({
                "request_id": outer.get("request_id") or step["request_id"],
                "behavior": inner.get("behavior"),
                "message": inner.get("message"),
                "updatedInput": inner.get("updatedInput"),
            })

    tmp_reply = os.path.join(log, ".%s.%d.tmp" % (log_name, os.getpid()))
    reply_path = os.path.join(log, log_name)
    with open(tmp_reply, "w", encoding="utf-8") as f:
        json.dump(recorded, f, ensure_ascii=False)
    os.replace(tmp_reply, reply_path)

    summary = json.dumps(recorded, ensure_ascii=False)
    emit({
        "type": "assistant",
        "message": {
            "id": "m-" + provider_sid,
            "content": [{"type": "text", "text": summary}],
        },
    })
    emit({
        "type": "result",
        "subtype": "success",
        "session_id": provider_sid,
        "result": summary,
    })
    sys.exit(0)

scenario_file = os.path.join(log, "scenario")
scenario = open(scenario_file).read().strip() if os.path.exists(scenario_file) else ""
ctx_file = os.path.join(log, "ctx.json")
ctx = json.load(open(ctx_file)) if os.path.exists(ctx_file) else {}
provider_sid = "claude-pm-2255-%d" % os.getpid()

opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

def rpc(name, method, params=None, rid=1):
    srv = servers[name]
    body = json.dumps({"jsonrpc": "2.0", "id": rid, "method": method, "params": params or {}}).encode()
    headers = dict(srv.get("headers", {}))
    headers["Content-Type"] = "application/json"
    req = urllib.request.Request(srv["url"], data=body, method="POST", headers=headers)
    try:
        return json.loads(opener.open(req, timeout=20).read().decode())
    except Exception as exc:
        return {"transport_error": str(exc)}

def pm_tool(tool, args):
    return rpc("afdesk_pm", "tools/call", {"name": tool, "arguments": args})

pm = []
def with_workflow(slices):
    return [{"composition": "core-stage1", **item} for item in slices]

if "afdesk_pm" in servers and scenario == "propose_three_slices":
    slices = [
        {
            "ref": "s1",
            "task": "인증 모듈 수정",
            "ownedPaths": ["src/auth/**"],
            "acceptanceCommand": "cargo test auth",
            "provider": "claude",
            "model": "claude-sonnet-4-5",
            "effort": "medium",
        },
        {
            "ref": "s2",
            "task": "API 응답 처리",
            "ownedPaths": ["src/api/**"],
            "acceptanceCommand": "cargo test api",
            "provider": "claude",
            "model": "claude-sonnet-4-5",
            "effort": "medium",
        },
        {
            "ref": "s3",
            "task": "설정 변경",
            "ownedPaths": ["src/config/**"],
            "acceptanceCommand": "cargo test config",
            "provider": "claude",
            "model": "claude-sonnet-4-5",
            "effort": "medium",
        },
    ]
    pm.append(["plan", pm_tool("plan_slices", {"baseOid": ctx["head"], "slices": with_workflow(slices)})])
elif "afdesk_pm" in servers and scenario == "propose_ui_panel_slices":
    slices = [
        {
            "ref": "u1",
            "task": "알림 정책 정리",
            "ownedPaths": ["src/notify/**"],
            "acceptanceCommand": "cargo test notify",
            "provider": "claude",
            "model": "claude-sonnet-4-5",
            "effort": "medium",
        },
        {
            "ref": "u2",
            "task": "지표 수집 보강",
            "ownedPaths": ["src/metrics/**"],
            "acceptanceCommand": "cargo test metrics",
            "provider": "claude",
            "model": "claude-sonnet-4-5",
            "effort": "medium",
        },
        {
            "ref": "u3",
            "task": "저장소 인덱스 정리",
            "ownedPaths": ["src/storage/**"],
            "acceptanceCommand": "cargo test storage",
            "provider": "claude",
            "model": "claude-sonnet-4-5",
            "effort": "medium",
        },
    ]
    pm.append(["plan", pm_tool("plan_slices", {"baseOid": ctx["head"], "slices": with_workflow(slices)})])
elif "afdesk_pm" in servers and scenario == "propose_question_slices":
    slices = [
        {
            "ref": "s1",
            "task": "인증 모듈 수정",
            "ownedPaths": ["src/q_auth/**"],
            "acceptanceCommand": "cargo test auth",
            "provider": "claude",
            "model": "claude-sonnet-4-5",
            "effort": "medium",
        },
        {
            "ref": "s2",
            "task": "API 응답 처리",
            "ownedPaths": ["src/q_api/**"],
            "acceptanceCommand": "cargo test api",
            "provider": "claude",
            "model": "claude-sonnet-4-5",
            "effort": "medium",
        },
        {
            "ref": "s3",
            "task": "설정 변경",
            "ownedPaths": ["src/q_config/**"],
            "acceptanceCommand": "cargo test config",
            "provider": "claude",
            "model": "claude-sonnet-4-5",
            "effort": "medium",
        },
    ]
    pm.append(["plan", pm_tool("plan_slices", {"baseOid": ctx["head"], "slices": with_workflow(slices)})])
elif "afdesk_pm" in servers and scenario == "propose_workflow_slices":
    slices = [
        {
            "ref": ref,
            "task": task,
            "ownedPaths": ["src/flow_%s/**" % ref],
            "acceptanceCommand": "cargo test %s" % ref,
            "provider": "claude",
            "model": "claude-sonnet-4-5",
            "effort": "medium",
        }
        for ref, task in [("w1", "결제 오류 원인 조사"), ("w2", "환불 안내 추가")]
    ]
    slices[0]["composition"] = "figure-out"
    pm.append(["plan", pm_tool("plan_slices", {"baseOid": ctx["head"], "slices": with_workflow(slices)})])
elif "afdesk_pm" in servers and scenario == "propose_work_tasks":
    slices = [
        {
            "ref": ref,
            "title": task,
            "task": task,
            "completion": "checks",
            "ownedPaths": ["tests/" + ref + "_test.rs"],
            "acceptanceCommand": "true",
            "provider": "claude",
            "model": "claude-sonnet-5",
            "effort": "medium",
        }
        for ref, task in [("t1", "결제 화면 정리"), ("t2", "환불 화면 정리")]
    ]
    pm.append(["plan", pm_tool("plan_slices", {"baseOid": ctx["head"], "slices": with_workflow(slices)})])
elif "afdesk_pm" in servers and scenario == "propose_custom_workflow_slices":
    slices = [
        {
            "ref": ref,
            "task": task,
            "ownedPaths": ["src/flow_%s/**" % ref],
            "acceptanceCommand": "cargo test %s" % ref,
            "provider": "claude",
            "model": "claude-sonnet-4-5",
            "effort": "medium",
        }
        for ref, task in [("r1", "결제 오류 원인 조사"), ("r2", "환불 안내 추가")]
    ]
    slices[0]["composition"] = ".agent-flow/compositions/demo-flow.yaml"
    pm.append(["plan", pm_tool("plan_slices", {"baseOid": ctx["head"], "slices": with_workflow(slices)})])
elif "afdesk_pm" in servers and scenario == "read_fleet_status":
    pm.append(["fleet", pm_tool("get_project_status", {"filter": "fleet"})])

record = {
    "argv": argv,
    "servers": sorted(servers),
    "pm": pm,
    "scenario": scenario,
    "provider_session_id": provider_sid,
}
tmp_path = os.path.join(log, ".call-%d.tmp" % os.getpid())
call_path = os.path.join(log, "call-%d.json" % os.getpid())
with open(tmp_path, "w") as f:
    json.dump(record, f)
os.replace(tmp_path, call_path)

emit({"type": "system", "subtype": "init", "session_id": provider_sid})
emit({"type": "assistant", "message": {"id": "m-" + provider_sid, "content": [{"type": "text", "text": "ok"}]}})
emit({"type": "result", "subtype": "success", "session_id": provider_sid, "result": "ok"})
"#;

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn shutdown(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn python3_path() -> String {
    let out = Command::new("python3")
        .args(["-c", "import sys; print(sys.executable)"])
        .output()
        .expect("locate python3");
    assert!(
        out.status.success(),
        "python3 probe failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn write_recording_claude_provider(bin_dir: &Path, logs_dir: &Path) -> PathBuf {
    std::fs::create_dir_all(bin_dir).expect("create bin dir");
    std::fs::create_dir_all(logs_dir).expect("create logs dir");
    let claude_bin = bin_dir.join("claude");
    let body = RECORDING_CLAUDE_PROVIDER
        .replace("__PY__", &python3_path())
        .replace("__LOG__", &logs_dir.display().to_string());
    std::fs::write(&claude_bin, body).expect("write recording claude provider");
    std::fs::set_permissions(&claude_bin, std::fs::Permissions::from_mode(0o755))
        .expect("chmod recording claude provider");
    claude_bin
}

const SYNTHETIC_AF_CLI: &str = r#"#!/bin/sh
set -eu
PY_BIN="__PY__"
BOARD_FILE="__BOARD__"
BOARD_SEQ_FILE="__SEQ__"
PROJECTS_MAP="__PROJECTS_MAP__"
AF_WORKTREES_DIR="__AF_WORKTREES__"
START_LOG="__START_LOG__"
ACT_LOG="__ACT_LOG__"
project_arg=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --project)
      if [ "$#" -lt 2 ]; then
        printf '%s\n' 'missing_project' >&2
        exit 2
      fi
      project_arg="$2"
      shift 2
      ;;
    --project=*)
      project_arg="${1#--project=}"
      shift
      ;;
    *)
      break
      ;;
  esac
done
cmd="${1:-}"
case "$cmd" in
  host)
    printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d'
    exit 0
    ;;
  decl)
    printf '%s\n' '{"ok":true,"expanded":{"nodes":[{"name":"work","kind":"agent_step"},{"name":"done","kind":"done","params":{"disposition":"pr"}}],"edges":[]},"errors":[]}'
    exit 0
    ;;
  state-root)
    exit 1
    ;;
  status)
    shift
    is_watch=0
    is_all=0
    while [ "$#" -gt 0 ]; do
      case "$1" in
        --watch)
          is_watch=1
          shift
          ;;
        --all)
          is_all=1
          shift
          ;;
        --project)
          if [ "$#" -lt 2 ]; then
            printf '%s\n' 'missing_project' >&2
            exit 2
          fi
          project_arg="$2"
          shift 2
          ;;
        --project=*)
          project_arg="${1#--project=}"
          shift
          ;;
        *)
          shift
          ;;
      esac
    done
    if [ "$is_watch" = "1" ]; then
      last_seq=""
      while true; do
        cur_seq=$(cat "$BOARD_SEQ_FILE" 2>/dev/null || printf '0')
        if [ "$cur_seq" != "$last_seq" ]; then
          last_seq="$cur_seq"
          printf '{"watch_seq":%s,"event":"run.updated"}\n' "$cur_seq"
        fi
        sleep 0.05
      done
    fi
    if [ "$is_all" = "0" ] && [ -n "$project_arg" ]; then
      "$PY_BIN" -c 'import json, sys
b = json.load(open(sys.argv[1]))
p = next((x.get("board", {}) for x in b.get("projects", []) if x.get("id") == sys.argv[2]), {})
print(json.dumps({
    "schema": b.get("schema", "af-board/1"),
    "cards": p.get("cards", []),
    "runs": p.get("runs", []),
    "requests": p.get("requests", []),
    "prs": p.get("prs", []),
}))' "$BOARD_FILE" "$project_arg"
      exit 0
    fi
    cat "$BOARD_FILE"
    exit 0
    ;;
  start)
    raw_args="$*"
    shift
    req_id=""
    origin_arg=""
    provider_arg=""
    model_arg=""
    host_arg=""
    while [ "$#" -gt 0 ]; do
      case "$1" in
        --request-id)
          if [ "$#" -ge 2 ]; then
            req_id="$2"
            shift 2
          else
            req_id=""
            shift
          fi
          ;;
        --request-id=*)
          req_id="${1#--request-id=}"
          shift
          ;;
        --origin)
          if [ "$#" -ge 2 ]; then
            origin_arg="$2"
            shift 2
          else
            shift
          fi
          ;;
        --origin=*)
          origin_arg="${1#--origin=}"
          shift
          ;;
        --provider)
          if [ "$#" -ge 2 ]; then
            provider_arg="$2"
            shift 2
          else
            shift
          fi
          ;;
        --provider=*)
          provider_arg="${1#--provider=}"
          shift
          ;;
        --model)
          if [ "$#" -ge 2 ]; then
            model_arg="$2"
            shift 2
          else
            shift
          fi
          ;;
        --model=*)
          model_arg="${1#--model=}"
          shift
          ;;
        --host)
          if [ "$#" -ge 2 ]; then
            host_arg="$2"
            shift 2
          else
            shift
          fi
          ;;
        --host=*)
          host_arg="${1#--host=}"
          shift
          ;;
        --project)
          if [ "$#" -ge 2 ]; then
            project_arg="$2"
            shift 2
          else
            shift
          fi
          ;;
        --project=*)
          project_arg="${1#--project=}"
          shift
          ;;
        *)
          shift
          ;;
      esac
    done
    if [ "${#req_id}" != 36 ] || ! printf '%s' "$req_id" | grep -Eq '^[[:xdigit:]]{8}(-[[:xdigit:]]{4}){3}-[[:xdigit:]]{12}$'; then
      printf '%s\n' 'invalid_request_id' >&2
      exit 2
    fi
    run_id="af-run-2255-$req_id"
    run_worktree="$AF_WORKTREES_DIR/$run_id"
    printf '%s %s\n' "$run_id" "$raw_args" >> "$START_LOG"
    "$PY_BIN" -c 'import fcntl, json, os, subprocess, sys
board_file, seq_file, projects_map_file = sys.argv[1:4]
run_id, req_id, project_arg, origin, provider, model_arg, host_id, repo_cwd, worktree = sys.argv[4:13]
model_observed = model_arg.split("=", 1)[1] if model_arg.startswith("worker=") else model_arg
lock_path = board_file + ".lock"
with open(lock_path, "a+") as lock_f:
    fcntl.flock(lock_f.fileno(), fcntl.LOCK_EX)
    try:
        board = json.load(open(board_file)) if os.path.exists(board_file) else {}
    except Exception:
        board = {}
    board.setdefault("schema", "af-board/1")
    projects = board.setdefault("projects", [])
    pmap = []
    if os.path.exists(projects_map_file):
        try:
            pmap = json.load(open(projects_map_file))
        except Exception:
            pmap = []
    repo_real = os.path.realpath(repo_cwd)
    proj_id = project_arg
    proj_path = repo_cwd
    if proj_id:
        for entry in pmap:
            if entry.get("id") == proj_id and entry.get("path"):
                proj_path = entry["path"]
                break
    else:
        for entry in pmap:
            p = entry.get("path")
            if p and os.path.realpath(p) == repo_real and entry.get("id"):
                proj_id = entry["id"]
                proj_path = p
                break
    if not proj_id:
        for existing in projects:
            p = existing.get("path")
            if p and os.path.realpath(p) == repo_real and existing.get("id"):
                proj_id = existing["id"]
                proj_path = p
                break
    if not proj_id:
        proj_id = os.path.basename(repo_cwd) or "default"
    os.makedirs(os.path.dirname(worktree), exist_ok=True)
    if not os.path.exists(worktree):
        subprocess.run(
            ["git", "-C", proj_path, "worktree", "add", "--detach", worktree, "HEAD"],
            check=True,
            stdout=subprocess.DEVNULL,
        )
    proj = next((p for p in projects if p.get("id") == proj_id), None)
    if proj is None:
        proj = {
            "id": proj_id,
            "path": proj_path,
            "board": {"cards": [], "runs": [], "requests": [], "prs": []},
        }
        projects.append(proj)
    else:
        proj.setdefault("path", proj_path)
        b_obj = proj.setdefault("board", {})
        b_obj.setdefault("cards", [])
        b_obj.setdefault("runs", [])
        b_obj.setdefault("requests", [])
        b_obj.setdefault("prs", [])
    run_entry = {
        "run": run_id,
        "desired": "live",
        "card_state": "running",
        "waiting": {"kind": "none"},
        "worktree": worktree,
    }
    if origin:
        run_entry["origin"] = origin
    if host_id:
        run_entry["host"] = host_id
    if provider:
        run_entry["provider"] = provider
    if model_observed:
        run_entry["model_observed"] = model_observed
    runs = proj["board"]["runs"]
    runs[:] = [r for r in runs if r.get("run") != run_id]
    runs.append(run_entry)
    tmp_board = board_file + ".tmp." + str(os.getpid())
    with open(tmp_board, "w") as f:
        json.dump(board, f)
    os.replace(tmp_board, board_file)
    cur_seq = 0
    if os.path.exists(seq_file):
        try:
            cur_seq = int(open(seq_file).read().strip() or "0")
        except Exception:
            cur_seq = 0
    tmp_seq = seq_file + ".tmp." + str(os.getpid())
    with open(tmp_seq, "w") as f:
        f.write(str(cur_seq + 1) + "\n")
    os.replace(tmp_seq, seq_file)
' "$BOARD_FILE" "$BOARD_SEQ_FILE" "$PROJECTS_MAP" "$run_id" "$req_id" "$project_arg" "$origin_arg" "$provider_arg" "$model_arg" "$host_arg" "$PWD" "$run_worktree"
    printf '{"run":"%s","branch":"af/run-%s","worktree":"%s"}\n' "$run_id" "$req_id" "$run_worktree"
    exit 0
    ;;
  decision)
    "$PY_BIN" -c 'import fcntl, json, os, sys
board_file, seq_file, act_log = sys.argv[1:4]
argv = sys.argv[4:]
if len(argv) < 2 or argv[0] != "decision" or argv[1] != "answer":
    sys.stderr.write("invalid_decision_argv\n")
    sys.exit(2)
run_id = ""
worktree = ""
option = None
decision_id = ""
if_unanswered = False
text_stdin = False
i = 2
while i < len(argv):
    tok = argv[i]
    if tok == "--worktree" and i + 1 < len(argv):
        worktree = argv[i + 1]
        i += 2
    elif tok == "--run" and i + 1 < len(argv):
        run_id = argv[i + 1]
        i += 2
    elif tok == "--option" and i + 1 < len(argv):
        option = argv[i + 1]
        i += 2
    elif tok == "--id" and i + 1 < len(argv):
        decision_id = argv[i + 1]
        i += 2
    elif tok == "--if-unanswered":
        if_unanswered = True
        i += 1
    elif tok == "--text-stdin":
        text_stdin = True
        i += 1
    elif tok == "--" and i + 1 < len(argv):
        decision_id = argv[i + 1]
        i += 2
    else:
        sys.stderr.write("unexpected_arg:" + tok + "\n")
        sys.exit(2)
stdin_text = sys.stdin.read() if text_stdin else None
human_env = os.environ.get("AF_HUMAN_SURFACE")
human_flag = human_env == "1"
if not run_id or not decision_id:
    sys.stderr.write("missing_run_or_decision\n")
    sys.exit(2)
if text_stdin and (stdin_text is None or not stdin_text.strip()):
    sys.stderr.write("empty_text_stdin\n")
    sys.exit(2)
lock_path = board_file + ".lock"
with open(lock_path, "a+") as lock_f:
    fcntl.flock(lock_f.fileno(), fcntl.LOCK_EX)
    board = json.load(open(board_file)) if os.path.exists(board_file) else {}
    found_proj = None
    found_run = None
    found_idx = None
    for proj in board.get("projects", []):
        b = proj.get("board", {})
        for r in b.get("runs", []):
            if r.get("run") == run_id:
                actions = r.get("actions") or []
                for idx, a in enumerate(actions):
                    if a.get("op") != "decide" or a.get("decision") != decision_id:
                        continue
                    if text_stdin:
                        if a.get("input") == "text" and a.get("argv") == argv:
                            found_proj = proj
                            found_run = r
                            found_idx = idx
                            break
                    else:
                        choices = a.get("choices") or []
                        if any(c.get("argv") == argv for c in choices):
                            found_proj = proj
                            found_run = r
                            found_idx = idx
                            break
            if found_run is not None:
                break
        if found_run is not None:
            break
    if found_run is None or found_idx is None:
        sys.stderr.write("decision_not_open\n")
        sys.exit(1)
    actions = found_run.get("actions") or []
    del actions[found_idx]
    if not actions:
        found_run["actions"] = []
        found_run["desired"] = "live"
        found_run["card_state"] = "running"
        found_run["waiting"] = {"kind": "none"}
        for c in found_proj.get("board", {}).get("cards", []):
            if c.get("run") == run_id and c.get("card_state") == "NEEDS_YOU":
                c["card_state"] = "running"
    tmp_board = board_file + ".tmp." + str(os.getpid())
    with open(tmp_board, "w", encoding="utf-8") as f:
        json.dump(board, f, ensure_ascii=False)
    os.replace(tmp_board, board_file)
    cur_seq = 0
    if os.path.exists(seq_file):
        try:
            cur_seq = int(open(seq_file).read().strip() or "0")
        except Exception:
            cur_seq = 0
    tmp_seq = seq_file + ".tmp." + str(os.getpid())
    with open(tmp_seq, "w", encoding="utf-8") as f:
        f.write(str(cur_seq + 1) + "\n")
    os.replace(tmp_seq, seq_file)
    record = {
        "argv": argv,
        "run": run_id,
        "worktree": worktree,
        "decision": decision_id,
        "option": option,
        "if_unanswered": if_unanswered,
        "text_stdin": text_stdin,
        "stdin": stdin_text,
        "human": human_flag,
        "af_human_surface": human_env,
    }
    with open(act_log, "a", encoding="utf-8") as lf:
        lf.write(json.dumps(record, ensure_ascii=False) + "\n")
' "$BOARD_FILE" "$BOARD_SEQ_FILE" "$ACT_LOG" "$@"
    printf '{"ok":true}\n'
    exit 0
    ;;
  *)
    printf '{}\n'
    exit 0
    ;;
esac
"#;

fn write_synthetic_af_cli(
    bin_dir: &Path,
    data_dir: &Path,
    state_files: (&Path, &Path, &Path),
    af_worktrees_dir: &Path,
    logs: (&Path, &Path),
) -> PathBuf {
    let (board_file, board_seq_file, projects_map_file) = state_files;
    let (start_log, act_log) = logs;
    std::fs::create_dir_all(bin_dir).expect("create bin dir");
    std::fs::create_dir_all(data_dir).expect("create data dir");
    std::fs::create_dir_all(af_worktrees_dir).expect("create af worktrees dir");
    let af_bin = bin_dir.join("af");
    let empty_board = json!({
        "schema": "af-board/1",
        "state_root": data_dir.display().to_string(),
        "projects": []
    });
    std::fs::write(board_file, empty_board.to_string()).expect("init empty board");
    std::fs::write(board_seq_file, "0\n").expect("init board seq");
    std::fs::write(projects_map_file, "[]").expect("init projects map");
    let script = SYNTHETIC_AF_CLI
        .replace("__PY__", &python3_path())
        .replace("__BOARD__", &board_file.display().to_string())
        .replace("__SEQ__", &board_seq_file.display().to_string())
        .replace("__PROJECTS_MAP__", &projects_map_file.display().to_string())
        .replace("__AF_WORKTREES__", &af_worktrees_dir.display().to_string())
        .replace("__START_LOG__", &start_log.display().to_string())
        .replace("__ACT_LOG__", &act_log.display().to_string());
    std::fs::write(&af_bin, script).expect("write synthetic af");
    std::fs::set_permissions(&af_bin, std::fs::Permissions::from_mode(0o755))
        .expect("chmod synthetic af");
    std::fs::write(
        data_dir.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": af_bin.display().to_string() } }).to_string(),
    )
    .expect("write tools.lock.json with af path");
    af_bin
}

fn write_synthetic_af_projects_map(projects_map_file: &Path, entries: &[(&str, &Path)]) {
    let payload: Vec<Value> = entries
        .iter()
        .map(|(id, path)| json!({ "id": id, "path": path.display().to_string() }))
        .collect();
    let tmp_path = projects_map_file.with_extension("json.tmp");
    std::fs::write(&tmp_path, Value::Array(payload).to_string()).expect("write temp projects map");
    std::fs::rename(&tmp_path, projects_map_file).expect("rename projects map");
}

fn init_temp_git_repo(repo_dir: &Path) -> String {
    std::fs::create_dir_all(repo_dir.join("src/auth")).expect("mkdir src/auth");
    std::fs::create_dir_all(repo_dir.join("src/api")).expect("mkdir src/api");
    std::fs::create_dir_all(repo_dir.join("src/config")).expect("mkdir src/config");
    std::fs::create_dir_all(repo_dir.join("src/notify")).expect("mkdir src/notify");
    std::fs::create_dir_all(repo_dir.join("src/metrics")).expect("mkdir src/metrics");
    std::fs::create_dir_all(repo_dir.join("src/storage")).expect("mkdir src/storage");
    std::fs::create_dir_all(repo_dir.join("src/q_auth")).expect("mkdir src/q_auth");
    std::fs::create_dir_all(repo_dir.join("src/q_api")).expect("mkdir src/q_api");
    std::fs::create_dir_all(repo_dir.join("src/q_config")).expect("mkdir src/q_config");
    std::fs::write(repo_dir.join("src/auth/mod.rs"), "pub fn auth() {}\n").expect("write auth");
    std::fs::write(repo_dir.join("src/api/mod.rs"), "pub fn api() {}\n").expect("write api");
    std::fs::write(repo_dir.join("src/config/mod.rs"), "pub fn cfg() {}\n").expect("write cfg");
    std::fs::write(repo_dir.join("src/notify/mod.rs"), "pub fn notify() {}\n")
        .expect("write notify");
    std::fs::write(repo_dir.join("src/metrics/mod.rs"), "pub fn metrics() {}\n")
        .expect("write metrics");
    std::fs::write(repo_dir.join("src/storage/mod.rs"), "pub fn storage() {}\n")
        .expect("write storage");
    std::fs::write(repo_dir.join("src/q_auth/mod.rs"), "pub fn q_auth() {}\n")
        .expect("write q_auth");
    std::fs::write(repo_dir.join("src/q_api/mod.rs"), "pub fn q_api() {}\n").expect("write q_api");
    std::fs::write(repo_dir.join("src/q_config/mod.rs"), "pub fn q_cfg() {}\n")
        .expect("write q_cfg");
    for name in ["w1", "w2"] {
        let dir = repo_dir.join(format!("src/flow_{name}"));
        std::fs::create_dir_all(&dir).expect("create workflow plan dir");
        std::fs::write(dir.join("mod.rs"), "pub fn flow() {}\n").expect("write workflow plan file");
    }
    for args in [
        vec!["init", "-b", "main"],
        vec!["config", "user.email", "test@example.com"],
        vec!["config", "user.name", "Test User"],
        vec!["add", "."],
        vec!["commit", "-m", "initial"],
    ] {
        let out = Command::new("git")
            .current_dir(repo_dir)
            .args(&args)
            .output()
            .expect("run git in temp repo");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let rev = Command::new("git")
        .current_dir(repo_dir)
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("git rev-parse HEAD");
    assert!(rev.status.success());
    String::from_utf8_lossy(&rev.stdout).trim().to_string()
}

fn add_detached_git_worktree(repo_dir: &Path, name: &str) -> PathBuf {
    let worktrees_root = repo_dir.join(".worktrees");
    std::fs::create_dir_all(&worktrees_root).expect("create test worktrees dir");
    let worktree_dir = worktrees_root.join(name);
    let out = Command::new("git")
        .current_dir(repo_dir)
        .args(["worktree", "add", "--detach"])
        .arg(&worktree_dir)
        .arg("HEAD")
        .output()
        .expect("run git worktree add");
    assert!(
        out.status.success(),
        "git worktree add --detach {} failed: {}",
        worktree_dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    worktree_dir
}

fn ensure_af_run_worktree(repo_dir: &Path, worktrees_root: &Path, run_id: &str) -> String {
    std::fs::create_dir_all(worktrees_root).expect("create af worktrees parent dir");
    let worktree_dir = worktrees_root.join(run_id);
    if !worktree_dir.exists() {
        let out = Command::new("git")
            .current_dir(repo_dir)
            .args(["worktree", "add", "--detach"])
            .arg(&worktree_dir)
            .arg("HEAD")
            .output()
            .expect("run git worktree add for af run");
        assert!(
            out.status.success(),
            "git worktree add --detach {} failed: {}",
            worktree_dir.display(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    worktree_dir.display().to_string()
}

fn start_isolated_desk_server(
    root: &Path,
    bin_dir: &Path,
    af_bin: &Path,
    token: &str,
    port: u16,
) -> (String, PathBuf, ChildGuard) {
    let bin = crate::test_server_bin::af_desk_server_bin();
    let migrations_dir = crate::test_server_bin::migrations_dir();
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );
    let home_dir = root.join("home");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let xdg_config = root.join(".config");
    let xdg_data = root.join(".local/share");
    let xdg_state = root.join(".local/state");
    let xdg_cache = root.join(".cache");
    let codeden_home = root.join(".codeden");
    for dir in [
        &home_dir,
        &lock_dir,
        &data_dir,
        &xdg_config,
        &xdg_data,
        &xdg_state,
        &xdg_cache,
        &codeden_home,
    ] {
        std::fs::create_dir_all(dir).expect("create isolated server dir");
    }
    let mut cmd = Command::new(&bin);
    cmd.env("HOME", &home_dir)
        .env("AFDESK_HOME", root)
        .env("AF_DESK_HOME", root)
        .env("XDG_CONFIG_HOME", &xdg_config)
        .env("XDG_DATA_HOME", &xdg_data)
        .env("XDG_STATE_HOME", &xdg_state)
        .env("XDG_CACHE_HOME", &xdg_cache)
        .env("CODEDEN_HOME", &codeden_home)
        .env("PATH", format!("{}:/usr/bin:/bin", bin_dir.display()))
        .env("AFDESK_ISOLATED_BIN_DIR", bin_dir)
        .env("AFDESK_CLAUDE_LIVE_PREFLIGHT", "1")
        .env(
            "AFDESK_TAILSCALE_BIN",
            "/nonexistent/af-privacy-guard-tailscale",
        )
        .env("AFDESK_TEST", "1")
        .env("AF_BIN", af_bin)
        .env("AGENT_FLOW_STATE_ROOT", &data_dir)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
        .env("AFDESK_DISABLE_STORAGE_MAINTENANCE", "1")
        .env("NO_PROXY", "127.0.0.1,localhost,::1")
        .env("no_proxy", "127.0.0.1,localhost,::1")
        .env("AFDESK_TOKEN", token)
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
        .env_remove("ANTHROPIC_FOUNDRY_API_KEY")
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg(port.to_string())
        .arg("--lock-home")
        .arg(&lock_dir)
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--migrations-dir")
        .arg(&migrations_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());

    let child = cmd.spawn().expect("spawn af-desk-server");

    let mut server = ChildGuard(Some(child));
    let stdout = server
        .0
        .as_mut()
        .expect("spawned server")
        .stdout
        .take()
        .expect("server stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let mut bound_url = None;
    for _ in 0..40 {
        line.clear();
        let n = reader.read_line(&mut line).expect("read server ready line");
        if n == 0 {
            break;
        }
        if let Ok(val) = serde_json::from_str::<Value>(line.trim())
            && val.get("ready").and_then(Value::as_bool) == Some(true)
            && let Some(u) = val.get("url").and_then(Value::as_str)
        {
            bound_url = Some(u.to_string());
            break;
        }
    }
    std::thread::spawn(move || {
        let _ = reader.read_to_end(&mut Vec::new());
    });
    let url = bound_url.expect("af-desk-server did not emit ready JSON");
    (url, data_dir, server)
}

fn post_json_curl(base_url: &str, token: &str, path: &str, body: &Value) -> Value {
    let payload = body.to_string();
    let out = Command::new("curl")
        .args(["--disable", "--noproxy", "*"])
        .arg("-fsS")
        .arg("-X")
        .arg("POST")
        .arg("-H")
        .arg(format!("Authorization: Bearer {token}"))
        .arg("-H")
        .arg("Content-Type: application/json")
        .arg("-d")
        .arg(&payload)
        .arg(format!("{base_url}{path}"))
        .output()
        .unwrap_or_else(|err| panic!("POST {path} via curl failed: {err}"));
    assert!(
        out.status.success(),
        "POST {path} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|err| panic!("parse POST {path} JSON: {err}"))
}

fn create_local_project(base_url: &str, token: &str, name: &str, repo_dir: &Path) -> String {
    let created = post_json_curl(
        base_url,
        token,
        "/api/projects",
        &json!({
            "name": name,
            "source": { "type": "local", "path": repo_dir.to_str().expect("project path utf8") }
        }),
    );
    created
        .get("project")
        .and_then(|p| p.get("id"))
        .or_else(|| created.get("id"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .expect("created project id")
}

fn bind_project_pm_claude(base_url: &str, token: &str, project_id: &str) {
    let role = post_json_curl(
        base_url,
        token,
        &format!("/api/orchestration/projects/{project_id}/pm"),
        &json!({ "provider": "claude" }),
    );
    assert_eq!(role["session"]["provider"], "claude", "pm role: {role}");
}

fn create_project_mobile_client(base_url: &str, owner_token: &str, project: &str) -> DeskClient {
    pair_mobile_client(
        base_url,
        owner_token,
        &json!({ "allowLoopback": true, "scope": "mobile:standard", "projectIds": [project] }),
    )
}

fn pair_mobile_client(base_url: &str, owner_token: &str, request: &Value) -> DeskClient {
    let pair = post_json_curl(base_url, owner_token, "/api/network/mobile-pair", request);
    let device = post_json_curl(
        base_url,
        owner_token,
        "/api/auth/pair/exchange",
        &json!({
            "code": pair["code"],
            "env": pair["environmentId"],
            "deviceId": "batch-2255-mobile",
            "deviceName": "Batch 2255 Mobile",
            "platform": "ios"
        }),
    );
    let session_token = device["sessionToken"]
        .as_str()
        .expect("mobile sessionToken")
        .to_string();
    let cfg = DeskConfig::new(base_url, session_token).expect("mobile config");
    DeskClient::new(cfg).expect("mobile client")
}

async fn wait_session_idle(client: &DeskClient, session_id: &str, min_turns: usize) {
    tokio::time::timeout(TIMEOUT, async {
        loop {
            let snap = client
                .get_session_snapshot(session_id, None)
                .await
                .expect("get session snapshot");
            let all_settled = snap.turns.iter().all(|t| {
                matches!(
                    t.status,
                    TurnStatus::Completed | TurnStatus::Failed | TurnStatus::Interrupted
                )
            });
            if snap.turns.len() >= min_turns
                && all_settled
                && snap.session.status != SessionStatus::Running
            {
                let latest = snap.turns.last().expect("latest turn");
                assert_eq!(
                    latest.status,
                    TurnStatus::Completed,
                    "PM turn did not complete cleanly: {latest:?}"
                );
                return;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("timed out waiting for PM session to become idle");
}

fn clear_call_records(logs_dir: &Path) {
    if let Ok(entries) = std::fs::read_dir(logs_dir) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with("call-") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

fn read_pm_tool_record(logs_dir: &Path, tool_key: &str) -> Value {
    let deadline = Instant::now() + TIMEOUT;
    while Instant::now() < deadline {
        if let Ok(entries) = std::fs::read_dir(logs_dir) {
            for entry in entries.flatten() {
                if entry.file_name().to_string_lossy().starts_with("call-")
                    && let Ok(raw) = std::fs::read_to_string(entry.path())
                    && let Ok(val) = serde_json::from_str::<Value>(&raw)
                    && val["pm"].as_array().is_some_and(|rows| {
                        rows.iter()
                            .any(|row| row.get(0).and_then(Value::as_str) == Some(tool_key))
                    })
                {
                    return val;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    panic!("timed out waiting for PM {tool_key} call record");
}

fn read_plan_record(logs_dir: &Path) -> Value {
    read_pm_tool_record(logs_dir, "plan")
}

fn format_plan_envelope_error(response: &Value) -> String {
    let transport_err = response
        .get("transport_error")
        .and_then(Value::as_str)
        .unwrap_or("none");
    let rpc_err_code = response.pointer("/error/code").and_then(Value::as_i64);
    let is_error = response.pointer("/result/isError").and_then(Value::as_bool);
    let env = &response["result"]["structuredContent"];
    let ok = env.get("ok").and_then(Value::as_bool);
    let schema = env.get("schema").and_then(Value::as_str).unwrap_or("none");
    let err_code = env
        .pointer("/error/code")
        .and_then(Value::as_str)
        .unwrap_or("none");
    let err_msg = env
        .pointer("/error/message")
        .and_then(Value::as_str)
        .unwrap_or("none");
    format!(
        "transport_error={transport_err}, rpc_error_code={rpc_err_code:?}, isError={is_error:?}, ok={ok:?}, schema={schema}, error_code={err_code}, error_message={err_msg}"
    )
}

fn format_plan_rejection_diagnostics(plan: &Value) -> String {
    let accepted_refs: Vec<&str> = plan["accepted"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row.get("ref").and_then(Value::as_str))
                .collect()
        })
        .unwrap_or_default();
    let rejected_summary: Vec<String> = plan["rejected"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .map(|row| {
                    let slice_ref = row.get("ref").and_then(Value::as_str).unwrap_or("?");
                    let reasons: Vec<&str> = row
                        .get("reasons")
                        .and_then(Value::as_array)
                        .map(|list| list.iter().filter_map(Value::as_str).collect())
                        .unwrap_or_default();
                    format!("{slice_ref}:[{}]", reasons.join(","))
                })
                .collect()
        })
        .unwrap_or_default();
    let stage = plan["stage"].as_str().unwrap_or("unknown");
    let started = plan["started"].as_bool();
    format!(
        "stage={stage}, started={started:?}, accepted={}({accepted_refs:?}), rejected=[{}]",
        accepted_refs.len(),
        rejected_summary.join(", ")
    )
}

fn assert_ok_plan_envelope(record: &Value) -> Value {
    let response = record["pm"]
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .find(|row| row.get(0).and_then(Value::as_str) == Some("plan"))
        })
        .and_then(|row| row.get(1))
        .unwrap_or_else(|| {
            panic!(
                "missing plan MCP entry for scenario={:?}",
                record.get("scenario").and_then(Value::as_str)
            )
        });
    let env = &response["result"]["structuredContent"];
    assert_eq!(
        response["result"]["isError"],
        false,
        "plan_slices MCP error: {}",
        format_plan_envelope_error(response)
    );
    assert_eq!(
        env["ok"],
        true,
        "plan_slices envelope not ok: {}",
        format_plan_envelope_error(response)
    );
    assert_eq!(
        env["schema"],
        "afdesk.pm-plan-slices/1",
        "plan_slices schema mismatch: {}",
        format_plan_envelope_error(response)
    );
    let text_json: Value = serde_json::from_str(
        response["result"]["content"][0]["text"]
            .as_str()
            .expect("dual payload text"),
    )
    .expect("parse dual payload text");
    assert_eq!(&text_json, env, "dual payload mismatch");
    env["data"].clone()
}

fn run_pm_scenario(
    runtime: &tokio::runtime::Runtime,
    client: &DeskClient,
    logs_dir: &Path,
    pm_session_id: &str,
    scenario: &str,
    prompt: &str,
) {
    clear_call_records(logs_dir);
    std::fs::write(logs_dir.join("scenario"), scenario).expect("write scenario");
    let prev_turns = runtime
        .block_on(client.get_session_snapshot(pm_session_id, None))
        .expect("get PM snapshot before turn")
        .turns
        .len();
    runtime
        .block_on(client.send_session_message(pm_session_id, prompt, WhenBusy::Queue))
        .expect("send PM message");
    runtime.block_on(wait_session_idle(client, pm_session_id, prev_turns + 1));
}

fn wait_until_server_counts_no_live_run(
    runtime: &tokio::runtime::Runtime,
    client: &DeskClient,
    logs_dir: &Path,
    pm_session_id: &str,
) {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        run_pm_scenario(
            runtime,
            client,
            logs_dir,
            pm_session_id,
            "read_fleet_status",
            "read how many runs the server counts",
        );
        let record = read_pm_tool_record(logs_dir, "fleet");
        let row = &record["pm"][0][1]["result"]["structuredContent"]["data"]["rows"][0];
        if row["state"] == "healthy" && row["summary"] == "live runs 0, queued 0" {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the server still counts live runs: {record}"
        );
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn propose_plan_for_scenario(
    runtime: &tokio::runtime::Runtime,
    client: &DeskClient,
    logs_dir: &Path,
    pm_session_id: &str,
    scenario: &str,
    prompt: &str,
    slice_count: usize,
) -> (String, String) {
    run_pm_scenario(runtime, client, logs_dir, pm_session_id, scenario, prompt);
    let record = read_plan_record(logs_dir);
    let plan = assert_ok_plan_envelope(&record);
    let accepted_len = plan["accepted"].as_array().expect("accepted").len();
    assert_eq!(
        accepted_len,
        slice_count,
        "plan_slices ({scenario}) rejected slices: {}",
        format_plan_rejection_diagnostics(&plan)
    );
    assert_eq!(plan["started"], false);
    let plan_id = plan["plan_id"].as_str().expect("plan_id").to_string();
    let plan_sha = plan["plan_sha"].as_str().expect("plan_sha").to_string();
    (plan_id, plan_sha)
}

fn propose_three_slice_plan_for_scenario(
    runtime: &tokio::runtime::Runtime,
    client: &DeskClient,
    logs_dir: &Path,
    pm_session_id: &str,
    scenario: &str,
    prompt: &str,
) -> (String, String) {
    propose_plan_for_scenario(
        runtime,
        client,
        logs_dir,
        pm_session_id,
        scenario,
        prompt,
        3,
    )
}

fn propose_three_slice_plan(
    runtime: &tokio::runtime::Runtime,
    client: &DeskClient,
    logs_dir: &Path,
    pm_session_id: &str,
    prompt: &str,
) -> (String, String) {
    propose_three_slice_plan_for_scenario(
        runtime,
        client,
        logs_dir,
        pm_session_id,
        "propose_three_slices",
        prompt,
    )
}

fn read_log_lines(path: &Path) -> Vec<String> {
    if !path.exists() {
        return Vec::new();
    }
    std::fs::read_to_string(path)
        .expect("read log file")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

fn read_act_records(path: &Path) -> Vec<Value> {
    read_log_lines(path)
        .into_iter()
        .map(|line| {
            serde_json::from_str::<Value>(&line)
                .unwrap_or_else(|err| panic!("parse act_log JSON line ({line}): {err}"))
        })
        .collect()
}

fn af_choice_action_key(decision_id: &str) -> String {
    json!([
        "decide",
        Value::Null,
        Value::Null,
        Value::Null,
        decision_id,
        Value::Null
    ])
    .to_string()
}

fn af_text_action_key(decision_id: &str, argv: &[String]) -> String {
    json!([
        "decide",
        Value::Null,
        Value::Null,
        Value::Null,
        decision_id,
        argv,
        "text"
    ])
    .to_string()
}

fn make_choice_decision_action(
    label: &str,
    question: &str,
    decision_id: &str,
    worktree: &str,
    run_id: &str,
    options: &[(&str, &str)],
) -> Value {
    let choices: Vec<Value> = options
        .iter()
        .enumerate()
        .map(|(idx, (opt_label, opt_value))| {
            json!({
                "label": opt_label,
                "value": opt_value,
                "argv": [
                    "decision",
                    "answer",
                    "--worktree",
                    worktree,
                    "--run",
                    run_id,
                    "--option",
                    (idx + 1).to_string(),
                    "--if-unanswered",
                    "--",
                    decision_id
                ]
            })
        })
        .collect();
    json!({
        "op": "decide",
        "label": label,
        "question": question,
        "decision": decision_id,
        "choices": choices
    })
}

fn make_text_decision_argv(worktree: &str, run_id: &str, decision_id: &str) -> Vec<String> {
    vec![
        "decision".to_string(),
        "answer".to_string(),
        "--worktree".to_string(),
        worktree.to_string(),
        "--run".to_string(),
        run_id.to_string(),
        "--id".to_string(),
        decision_id.to_string(),
        "--text-stdin".to_string(),
    ]
}

fn make_text_decision_action(
    label: &str,
    question: &str,
    decision_id: &str,
    argv: &[String],
) -> Value {
    json!({
        "op": "decide",
        "label": label,
        "question": question,
        "decision": decision_id,
        "input": "text",
        "argv": argv
    })
}

struct BoardProjectFixture<'a> {
    id: &'a str,
    repo_dir: &'a Path,
    cards: Value,
    runs: Value,
}

fn write_board_state_with_projects(
    board_file: &Path,
    board_seq_file: &Path,
    data_dir: &Path,
    fixtures: &[BoardProjectFixture<'_>],
) {
    let projects: Vec<Value> = fixtures
        .iter()
        .map(|fixture| {
            json!({
                "id": fixture.id,
                "path": fixture.repo_dir.display().to_string(),
                "board": {
                    "cards": fixture.cards,
                    "runs": fixture.runs,
                    "requests": [],
                    "prs": []
                }
            })
        })
        .collect();
    let payload = json!({
        "schema": "af-board/1",
        "state_root": data_dir.display().to_string(),
        "projects": projects
    });
    publish_board(board_file, board_seq_file, &payload);
}

fn finish_live_runs(board_file: &Path, board_seq_file: &Path) {
    let raw = std::fs::read_to_string(board_file).expect("read board json");
    let mut board: Value = serde_json::from_str(&raw).expect("parse board json");
    for project in board["projects"].as_array_mut().expect("board projects") {
        for run in project["board"]["runs"].as_array_mut().expect("board runs") {
            if run["desired"] == "live" {
                run["desired"] = json!("done");
                run["card_state"] = json!("done");
            }
        }
    }
    publish_board(board_file, board_seq_file, &board);
}

fn publish_board(board_file: &Path, board_seq_file: &Path, payload: &Value) {
    let tmp_path = board_file.with_extension("json.tmp");
    std::fs::write(&tmp_path, payload.to_string()).expect("write temp board json");
    std::fs::rename(&tmp_path, board_file).expect("rename board json");
    let next_seq = next_board_seq(board_seq_file);
    let tmp_seq_path = board_seq_file.with_extension("txt.tmp");
    std::fs::write(&tmp_seq_path, format!("{next_seq}\n")).expect("write temp board seq");
    std::fs::rename(&tmp_seq_path, board_seq_file).expect("rename board seq");
}

fn next_board_seq(board_seq_file: &Path) -> u64 {
    std::fs::read_to_string(board_seq_file)
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .unwrap_or(0)
        + 1
}

fn write_board_state(
    board_files: (&Path, &Path),
    data_dir: &Path,
    project_id: &str,
    repo_dir: &Path,
    extra_projects: &[(&str, &Path)],
    cards: Value,
    runs: Value,
) {
    let (board_file, board_seq_file) = board_files;
    let mut fixtures = Vec::with_capacity(1 + extra_projects.len());
    fixtures.push(BoardProjectFixture {
        id: project_id,
        repo_dir,
        cards,
        runs,
    });
    for (extra_id, extra_path) in extra_projects {
        fixtures.push(BoardProjectFixture {
            id: extra_id,
            repo_dir: extra_path,
            cards: json!([]),
            runs: json!([]),
        });
    }
    write_board_state_with_projects(board_file, board_seq_file, data_dir, &fixtures);
}

fn format_drift_entry(d: &Value) -> String {
    let kind = d.get("kind").and_then(Value::as_str).unwrap_or("?");
    if let Some(p) = d
        .get("path")
        .or_else(|| d.get("relative_path"))
        .or_else(|| d.get("relativePath"))
        .and_then(Value::as_str)
        .filter(|p| !p.is_empty())
    {
        return format!("{kind}:{p}");
    }
    if let Some(paths) = d.get("paths").and_then(Value::as_array) {
        let rels: Vec<&str> = paths
            .iter()
            .filter_map(Value::as_str)
            .filter(|p| !p.is_empty())
            .collect();
        if !rels.is_empty() {
            return format!("{kind}:[{}]", rels.join(","));
        }
    }
    kind.to_string()
}

fn format_batch_diagnostics(detail: &SwarmBatchDetail) -> String {
    let scope_summary = match detail.scope.as_ref() {
        Some(scope) => {
            let drift_entries: Vec<String> =
                scope.scope_drift.iter().map(format_drift_entry).collect();
            format!(
                "completion_withheld={}, degraded={:?}, conflicts={}, scope_drift={}({drift_entries:?})",
                scope.completion_withheld,
                scope.degraded,
                scope.conflicts.len(),
                scope.scope_drift.len()
            )
        }
        None => "none".to_string(),
    };
    let slices_summary: Vec<String> = detail
        .slices
        .iter()
        .map(|s| {
            let slice_drift_entries: Vec<String> =
                s.scope_drift.iter().map(format_drift_entry).collect();
            format!(
                "{}(state={},status={:?},has_run={},scope_ok={:?},drift={slice_drift_entries:?},board_card={:?},board_desired={:?},retryable={})",
                s.slice_ref,
                s.state,
                s.status,
                s.trimmed_af_run_id().is_some(),
                s.scope_matches_approved,
                s.board_card_state,
                s.board_desired,
                s.retryable
            )
        })
        .collect();
    format!(
        "batch_state={:?}, board_available={:?}, scope=({scope_summary}), slices=[{}]",
        detail.state,
        detail.board_available,
        slices_summary.join(", ")
    )
}

async fn wait_for_board_question_in_inbox(
    client: &DeskClient,
    project_id: &str,
    expected_id: &str,
) -> (Vec<InboxItem>, InboxItem) {
    tokio::time::timeout(TIMEOUT, async {
        loop {
            let inbox = client.list_inbox().await.expect("GET /api/inbox");
            if let Some(found) = inbox.iter().find(|item| {
                item.id == expected_id
                    && item.kind == InboxItemKind::Question
                    && item.status == InboxItemStatus::Open
                    && item.project_id.as_deref() == Some(project_id)
            }) {
                return (inbox.clone(), found.clone());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!("timed out waiting for producer-generated inbox question {expected_id}")
    })
}

async fn wait_for_ui<F>(cx: &mut gpui::AsyncApp, label: &str, mut predicate: F)
where
    F: FnMut(&mut gpui::AsyncApp) -> bool,
{
    let deadline = Instant::now();
    loop {
        if predicate(cx) {
            return;
        }
        assert!(
            deadline.elapsed() < TIMEOUT,
            "timed out waiting for {label}"
        );
        cx.background_executor()
            .timer(Duration::from_millis(15))
            .await;
    }
}

async fn wait_for_ui_with_diag<F, D>(
    cx: &mut gpui::AsyncApp,
    label: &str,
    mut predicate: F,
    mut diag: D,
) where
    F: FnMut(&mut gpui::AsyncApp) -> bool,
    D: FnMut(&mut gpui::AsyncApp) -> String,
{
    let deadline = Instant::now();
    loop {
        if predicate(cx) {
            return;
        }
        if deadline.elapsed() >= TIMEOUT {
            let details = diag(cx);
            panic!("timed out waiting for {label}: {details}");
        }
        cx.background_executor()
            .timer(Duration::from_millis(15))
            .await;
    }
}

async fn resize_window_and_draw(
    cx: &mut gpui::AsyncApp,
    window: AnyWindowHandle,
    width: f32,
    height: f32,
    label: &str,
) {
    let target = size(px(width), px(height));
    window
        .update(cx, |_, win, _| {
            win.resize(target);
        })
        .unwrap_or_else(|err| panic!("resize window ({label}): {err}"));
    wait_for_ui(cx, label, |cx| {
        window
            .update(cx, |_, win, _| win.viewport_size() == target)
            .unwrap_or_else(|err| panic!("read viewport size ({label}): {err}"))
    })
    .await;
    window
        .update(cx, |_, win, cx| {
            assert_eq!(
                win.viewport_size(),
                target,
                "window viewport did not settle before draw ({label})"
            );
            win.refresh();
            win.draw(cx).clear();
        })
        .unwrap_or_else(|err| panic!("draw resized window ({label}): {err}"));
}

fn http_json(
    base_url: &str,
    method: &str,
    path: &str,
    token: &str,
    body: Option<&Value>,
) -> (u16, Value) {
    let addr = base_url.strip_prefix("http://").expect("http:// base_url");
    let mut stream = TcpStream::connect(addr).expect("connect server");
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .expect("set timeout");
    let payload = body
        .map(|v| serde_json::to_vec(v).expect("encode body"))
        .unwrap_or_default();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nAuthorization: Bearer {token}\r\n"
    );
    if !payload.is_empty() {
        req.push_str("Content-Type: application/json\r\n");
        req.push_str(&format!("Content-Length: {}\r\n", payload.len()));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).expect("write headers");
    if !payload.is_empty() {
        stream.write_all(&payload).expect("write payload");
    }
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read response");
    let text = String::from_utf8_lossy(&raw);
    let (head, body_raw) = text.split_once("\r\n\r\n").expect("split HTTP response");
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .expect("parse HTTP status");
    let trimmed = body_raw.trim();
    let parsed = if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        let mut decoded = String::new();
        let mut rest = body_raw;
        while let Some((size_hex, after)) = rest.split_once("\r\n") {
            let chunk_len = usize::from_str_radix(size_hex.trim(), 16).unwrap_or(0);
            if chunk_len == 0 || after.len() < chunk_len {
                break;
            }
            decoded.push_str(&after[..chunk_len]);
            rest = after[chunk_len..]
                .strip_prefix("\r\n")
                .unwrap_or(&after[chunk_len..]);
        }
        serde_json::from_str(&decoded).unwrap_or(Value::Null)
    } else {
        serde_json::from_str(trimmed).unwrap_or(Value::Null)
    };
    (status, parsed)
}

fn create_supervised_worker_session(
    base_url: &str,
    token: &str,
    project_id: &str,
    cwd: &Path,
    title: &str,
    af_run: Option<&str>,
) -> String {
    let mut body = json!({
        "projectId": project_id,
        "provider": "claude",
        "role": "worker",
        "autonomy": "supervised",
        "title": title,
        "cwd": cwd.display().to_string(),
    });
    if let Some(run_id) = af_run {
        body["startMeta"] = json!({
            "af_run": run_id,
            "meta": { "af_run": run_id },
        });
    }
    let (status, created) = http_json(base_url, "POST", "/api/sessions", token, Some(&body));
    assert!(
        matches!(status, 200 | 201),
        "create supervised worker session {title} HTTP {status}: {created}"
    );
    created["sessionId"]
        .as_str()
        .or_else(|| created["session"]["id"].as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| panic!("missing sessionId in {created}"))
}

fn send_worker_message(base_url: &str, token: &str, sid: &str, text: &str) {
    let (status, resp) = http_json(
        base_url,
        "POST",
        &format!("/api/sessions/{sid}/messages"),
        token,
        Some(&json!({ "text": text })),
    );
    assert_eq!(
        status, 200,
        "send worker message to {sid} failed HTTP {status}: {resp}"
    );
}

struct OpenAfDecisionSpec<'a> {
    base_url: &'a str,
    token: &'a str,
    project_id: &'a str,
    expected_inbox_id: &'a str,
    expected_run_id: &'a str,
    expected_decision_id: &'a str,
    expected_action_key: &'a str,
}

async fn wait_for_open_af_decision_in_inbox(
    cx: &mut gpui::AsyncApp,
    spec: &OpenAfDecisionSpec<'_>,
) -> InboxItem {
    let started = Instant::now();
    loop {
        let url_bg = spec.base_url.to_string();
        let tok_bg = spec.token.to_string();
        let (status, body) = cx
            .background_executor()
            .spawn(
                async move { http_json(&url_bg, "GET", "/api/inbox?status=open", &tok_bg, None) },
            )
            .await;
        if status == 200
            && let Some(items) = body.as_array()
            && let Some(found) = items.iter().find(|it| {
                it["id"] == spec.expected_inbox_id
                    && it["kind"] == "question"
                    && it["status"] == "open"
                    && it["projectId"] == spec.project_id
                    && it.pointer("/resolution/af/run").and_then(Value::as_str)
                        == Some(spec.expected_run_id)
                    && it
                        .pointer("/resolution/af/action/decision")
                        .and_then(Value::as_str)
                        == Some(spec.expected_decision_id)
                    && it
                        .pointer("/resolution/af/body/action_key")
                        .and_then(Value::as_str)
                        == Some(spec.expected_action_key)
            })
        {
            return serde_json::from_value::<InboxItem>(found.clone())
                .unwrap_or_else(|err| panic!("deserialize InboxItem from {found}: {err}"));
        }
        assert!(
            started.elapsed() < TIMEOUT,
            "timed out waiting for open AF inbox decision ({}, {}): HTTP {status} {body}",
            spec.expected_inbox_id,
            spec.expected_decision_id
        );
        cx.background_executor()
            .timer(Duration::from_millis(30))
            .await;
    }
}

async fn wait_for_af_decision_cleared_in_inbox(
    cx: &mut gpui::AsyncApp,
    base_url: &str,
    token: &str,
    expected_run_id: &str,
    expected_action_key: &str,
) {
    let started = Instant::now();
    loop {
        let url_bg = base_url.to_string();
        let tok_bg = token.to_string();
        let (status, body) = cx
            .background_executor()
            .spawn(
                async move { http_json(&url_bg, "GET", "/api/inbox?status=open", &tok_bg, None) },
            )
            .await;
        if status == 200
            && let Some(items) = body.as_array()
            && !items.iter().any(|it| {
                it.pointer("/resolution/af/run").and_then(Value::as_str) == Some(expected_run_id)
                    && it
                        .pointer("/resolution/af/body/action_key")
                        .and_then(Value::as_str)
                        == Some(expected_action_key)
            })
        {
            return;
        }
        assert!(
            started.elapsed() < TIMEOUT,
            "timed out waiting for AF decision ({expected_run_id}, {expected_action_key}) to clear from inbox: HTTP {status} {body}"
        );
        cx.background_executor()
            .timer(Duration::from_millis(30))
            .await;
    }
}

async fn wait_for_open_inbox_question(
    cx: &mut gpui::AsyncApp,
    base_url: &str,
    token: &str,
    session_id: &str,
    request_id: &str,
) -> Value {
    let started = Instant::now();
    loop {
        let url_bg = base_url.to_string();
        let tok_bg = token.to_string();
        let (status, body) = cx
            .background_executor()
            .spawn(
                async move { http_json(&url_bg, "GET", "/api/inbox?status=open", &tok_bg, None) },
            )
            .await;
        if status == 200
            && let Some(items) = body.as_array()
            && let Some(found) = items.iter().find(|it| {
                it["kind"] == "question"
                    && it["status"] == "open"
                    && it["sessionId"] == session_id
                    && it["requestId"] == request_id
            })
        {
            return found.clone();
        }
        assert!(
            started.elapsed() < TIMEOUT,
            "timed out waiting for open inbox question ({session_id}, {request_id}): HTTP {status} {body}"
        );
        cx.background_executor()
            .timer(Duration::from_millis(30))
            .await;
    }
}

fn trigger_inspect_swarm_batch(
    cx: &mut gpui::AsyncApp,
    app_entity: &Entity<DeskApp>,
    batch_id: &str,
) {
    let batch_id = batch_id.to_string();
    app_entity
        .update(cx, |app, cx| {
            let pid = app
                .swarm_batches_state
                .active_project_id()
                .expect("active project")
                .to_string();
            let project_gen = app.swarm_batches_state.project_generation();
            let epoch = app.swarm_batches_state.sync_epoch(&pid);
            app.backend
                .inspect_swarm_batch(pid, batch_id, project_gen, epoch);
            cx.notify();
        })
        .expect("trigger inspect_swarm_batch");
}

fn keystroke(key: &str, platform: bool) -> Keystroke {
    Keystroke {
        modifiers: Modifiers {
            platform,
            ..Modifiers::default()
        },
        key: key.to_string(),
        key_char: None,
    }
}

fn text_keystroke(ch: char) -> Keystroke {
    let s = ch.to_string();
    Keystroke {
        modifiers: Modifiers::default(),
        key: s.clone(),
        key_char: Some(s),
    }
}

#[cfg(feature = "gallery-observe")]
fn element_id_name(id: ElementId) -> String {
    match id {
        ElementId::Name(name) => name.to_string(),
        other => format!("{other:?}"),
    }
}

#[cfg(feature = "gallery-observe")]
fn expected_swarm_question_card_selectors(
    meta: &SessionQuestionMeta,
    custom_open_qid: Option<&str>,
    expect_error: bool,
    expect_custom_toggle: bool,
    expect_cancel: bool,
) -> Vec<String> {
    let mut ids = vec![element_id_name(session_question_card_id(
        "swarm",
        &meta.request_id,
    ))];
    for q in &meta.questions {
        for opt in &q.options {
            ids.push(element_id_name(session_question_option_id(
                "swarm",
                &meta.request_id,
                &q.id,
                &opt.id,
            )));
        }
        if q.allow_free_text {
            if expect_custom_toggle {
                ids.push(element_id_name(session_question_custom_toggle_id(
                    "swarm",
                    &meta.request_id,
                    &q.id,
                )));
            }
            if custom_open_qid == Some(q.id.as_str()) {
                ids.push(element_id_name(session_question_custom_input_id(
                    "swarm",
                    &meta.request_id,
                    &q.id,
                )));
            }
        }
    }
    if expect_error {
        ids.push(element_id_name(session_question_error_id(
            "swarm",
            &meta.request_id,
        )));
    }
    if expect_cancel {
        ids.push(element_id_name(session_question_cancel_id(
            "swarm",
            &meta.request_id,
        )));
    }
    ids.push(element_id_name(session_question_submit_id(
        "swarm",
        &meta.request_id,
    )));
    ids
}

struct SwarmQuestionControlCheck<'a> {
    meta: &'a SessionQuestionMeta,
    custom_open_qid: Option<&'a str>,
    expect_error: bool,
    forbidden_request_ids: &'a [&'a str],
}

fn verify_swarm_question_card_controls(
    window: AnyWindowHandle,
    app_entity: &Entity<DeskApp>,
    check: &SwarmQuestionControlCheck<'_>,
    cx: &mut gpui::AsyncApp,
) {
    let meta = check.meta;
    let surface_ok = app_entity
        .read_with(cx, |app, _| {
            app.center_mode == CenterMode::Project
                && app.project_tab == ProjectTab::Chat
                && app.thread_pending_questions.is_empty()
                && app.swarm_batches_state.has_trusted_question_proof(
                    &app.swarm_inbox_snapshot,
                    &meta.session_id,
                    &meta.request_id,
                )
        })
        .expect("read swarm question surface state");
    assert!(
        surface_ok,
        "swarm question card must stay in Project/Chat with empty thread_pending_questions and trusted proof"
    );
    #[cfg(feature = "gallery-observe")]
    let observed_nodes = window
        .update(cx, |_, win, cx| {
            win.refresh();
            win.observe_begin();
            win.draw(cx).clear();
            win.observe_take()
        })
        .expect("observe swarm question card");
    #[cfg(not(feature = "gallery-observe"))]
    window
        .update(cx, |_, win, cx| {
            win.refresh();
            win.draw(cx).clear();
        })
        .expect("draw swarm question card");

    app_entity
        .read_with(cx, |app, _| {
            let key = meta.draft_key();
            for (q_ix, q) in meta.questions.iter().enumerate() {
                for opt_ix in 0..q.options.len() {
                    assert!(
                        app.swarm_question_drafts
                            .option_focus_handle(&key, q_ix, opt_ix)
                            .is_some(),
                        "missing GPUI option focus handle ({q_ix}, {opt_ix}) for {}",
                        meta.request_id
                    );
                }
                if q.allow_free_text && q.options.is_empty() {
                    assert!(
                        app.swarm_question_drafts
                            .custom_toggle_focus_handle(&key, q_ix)
                            .is_none(),
                        "pure input:text swarm decision must not mount custom toggle for {}",
                        meta.request_id
                    );
                    assert!(
                        app.swarm_question_drafts
                            .custom_input_focus_handle(&key, &q.id)
                            .is_some(),
                        "pure input:text swarm decision must mount custom input directly for {}",
                        meta.request_id
                    );
                } else if q.allow_free_text {
                    assert!(
                        app.swarm_question_drafts
                            .custom_toggle_focus_handle(&key, q_ix)
                            .is_some(),
                        "free-text swarm decision with choices must mount custom toggle for {}",
                        meta.request_id
                    );
                    if check.custom_open_qid == Some(q.id.as_str()) {
                        assert!(
                            app.swarm_question_drafts
                                .custom_input_focus_handle(&key, &q.id)
                                .is_some(),
                            "open custom input focus handle missing for {}",
                            meta.request_id
                        );
                    }
                } else {
                    assert!(
                        app.swarm_question_drafts
                            .custom_toggle_focus_handle(&key, q_ix)
                            .is_none(),
                        "choice-only swarm decision must not mount custom toggle for {}",
                        meta.request_id
                    );
                    assert!(
                        app.swarm_question_drafts
                            .custom_input_focus_handle(&key, &q.id)
                            .is_none(),
                        "choice-only swarm decision must not mount custom input for {}",
                        meta.request_id
                    );
                }
            }
            assert!(
                app.swarm_question_drafts
                    .cancel_focus_handle(&key)
                    .is_none(),
                "swarm decision card must not mount cancel control for {}",
                meta.request_id
            );
            assert!(
                app.swarm_question_drafts
                    .submit_focus_handle(&key)
                    .is_some(),
                "swarm decision card must mount submit control for {}",
                meta.request_id
            );
            let actual_error = app
                .swarm_question_drafts
                .inline_error(&meta.session_id, &meta.request_id);
            assert_eq!(
                actual_error.is_some(),
                check.expect_error,
                "inline error mismatch for {} (expect_error={}, actual={actual_error:?})",
                meta.request_id,
                check.expect_error
            );
            let guard = live_swarm_guard(app);
            let presentations = app
                .swarm_batches_state
                .present_visible_batches(&app.swarm_inbox_snapshot, guard);
            for rid in check.forbidden_request_ids {
                assert!(
                    !app.swarm_batches_state
                        .selected_decisions(&app.swarm_inbox_snapshot)
                        .iter()
                        .any(|d| d.action_key == *rid),
                    "forbidden request_id leaked into selected_decisions: {rid}"
                );
                assert!(
                    presentations.iter().all(|p| {
                        p.slices
                            .iter()
                            .all(|s| s.linked_questions.iter().all(|q| q.meta.request_id != *rid))
                    }),
                    "forbidden request_id leaked into linked_questions: {rid}"
                );
            }
        })
        .expect("verify mounted swarm question controls and state");

    #[cfg(feature = "gallery-observe")]
    {
        let has_custom_toggle = meta
            .questions
            .first()
            .is_some_and(|q| q.allow_free_text && !q.options.is_empty());
        let effective_custom_open = check.custom_open_qid.or_else(|| {
            meta.questions
                .first()
                .filter(|q| q.allow_free_text && q.options.is_empty())
                .map(|q| q.id.as_str())
        });
        let expected_ids = expected_swarm_question_card_selectors(
            meta,
            effective_custom_open,
            check.expect_error,
            has_custom_toggle,
            false,
        );
        assert!(
            !expected_ids.is_empty(),
            "empty expected selectors for swarm/{}",
            meta.request_id
        );
        let expected_surface_token = format!("-swarm-{}", meta.request_id);
        for id in &expected_ids {
            assert!(
                id.starts_with("session-question-") && id.contains(&expected_surface_token),
                "swarm question element id must use surface swarm and request_id: {id}"
            );
        }
        let forbidden_ids: Vec<String> = check
            .forbidden_request_ids
            .iter()
            .map(|rid| element_id_name(session_question_card_id("swarm", rid)))
            .collect();
        for fid in &forbidden_ids {
            assert!(
                !expected_ids.contains(fid),
                "forbidden selector {fid} overlapped expected swarm selectors"
            );
        }
        let mut missing = Vec::new();
        for id in &expected_ids {
            let rendered = observed_nodes.iter().any(|n| {
                n.id.as_deref() == Some(id.as_str())
                    && n.bounds.size.width > px(0.0)
                    && n.bounds.size.height > px(0.0)
            });
            if !rendered {
                missing.push(id.as_str());
            }
        }
        assert!(
            missing.is_empty(),
            "missing rendered swarm question selectors for {}: {}",
            meta.request_id,
            missing.join(",")
        );
        for q in &meta.questions {
            if q.allow_free_text && q.options.is_empty() {
                let forbidden_toggle_id = element_id_name(session_question_custom_toggle_id(
                    "swarm",
                    &meta.request_id,
                    &q.id,
                ));
                assert!(
                    !observed_nodes
                        .iter()
                        .any(|n| n.id.as_deref() == Some(forbidden_toggle_id.as_str())),
                    "pure input:text swarm decision must not render custom toggle: {forbidden_toggle_id}"
                );
            }
        }
        for fid in &forbidden_ids {
            assert!(
                !observed_nodes
                    .iter()
                    .any(|n| n.id.as_deref() == Some(fid.as_str())),
                "unlinked/forbidden question rendered on swarm surface: {fid}"
            );
        }
        for rid in check.forbidden_request_ids {
            let forbidden_token = format!("-swarm-{rid}");
            assert!(
                !observed_nodes.iter().any(|n| {
                    n.id.as_deref().is_some_and(|nid| {
                        nid.starts_with("session-question-") && nid.contains(&forbidden_token)
                    })
                }),
                "unlinked/forbidden question controls rendered on swarm surface for {rid}"
            );
        }
    }
}

fn verify_no_swarm_question_controls(
    window: AnyWindowHandle,
    app_entity: &Entity<DeskApp>,
    batch_id: &str,
    forbidden_request_ids: &[&str],
    cx: &mut gpui::AsyncApp,
) {
    assert!(!batch_id.is_empty(), "batch_id must be non-empty");
    assert!(
        !forbidden_request_ids.is_empty(),
        "forbidden_request_ids must be non-empty"
    );
    app_entity
        .read_with(cx, |app, _| {
            assert_eq!(app.center_mode, CenterMode::Project);
            assert_eq!(app.project_tab, ProjectTab::Chat);
            assert!(app.thread_pending_questions.is_empty());
            assert_eq!(app.swarm_batches_state.selected_batch_id(), Some(batch_id));
            assert!(
                app.swarm_batches_state
                    .selected_decisions(&app.swarm_inbox_snapshot)
                    .is_empty(),
                "expected zero selected decisions on {batch_id}"
            );
            let guard = live_swarm_guard(app);
            let presentations = app
                .swarm_batches_state
                .present_visible_batches(&app.swarm_inbox_snapshot, guard);
            let pres = presentations
                .iter()
                .find(|p| p.batch_id == batch_id)
                .unwrap_or_else(|| panic!("missing batch presentation for {batch_id}"));
            assert!(
                pres.slices.iter().all(|s| s.linked_questions.is_empty()),
                "expected no linked questions on {batch_id}"
            );
        })
        .expect("read swarm state before verifying absent controls");
    window
        .update(cx, |_, win, cx| {
            let stops = collect_swarm_card_tab_stops(win, app_entity, cx);
            assert!(
                stops.is_empty(),
                "expected zero focusable swarm question controls on {batch_id}, found {}",
                stops.len()
            );
        })
        .expect("verify zero focusable swarm question controls");
    #[cfg(feature = "gallery-observe")]
    {
        window
            .update(cx, |_, win, cx| {
                win.refresh();
                win.observe_begin();
                win.draw(cx).clear();
                let nodes = win.observe_take();
                let card_id = format!("swarm-batch-card-{batch_id}");
                assert!(
                    nodes.iter().any(|n| {
                        n.id.as_deref() == Some(card_id.as_str())
                            && n.bounds.size.width > px(0.0)
                            && n.bounds.size.height > px(0.0)
                    }),
                    "expected swarm batch card {card_id} rendered"
                );
                for rid in forbidden_request_ids {
                    let forbidden_token = format!("-swarm-{rid}");
                    assert!(
                        !nodes.iter().any(|n| {
                            n.id.as_deref().is_some_and(|nid| {
                                nid.starts_with("session-question-")
                                    && nid.contains(&forbidden_token)
                            })
                        }),
                        "forbidden question control rendered on swarm surface for {rid}"
                    );
                }
                assert!(
                    !nodes.iter().any(|n| {
                        n.id.as_deref().is_some_and(|nid| {
                            nid.starts_with("session-question-card-swarm-")
                                || nid.starts_with("session-question-opt-swarm-")
                                || nid.starts_with("session-question-custom-toggle-swarm-")
                                || nid.starts_with("session-question-custom-input-swarm-")
                                || nid.starts_with("session-question-submit-swarm-")
                                || nid.starts_with("session-question-cancel-swarm-")
                        })
                    }),
                    "unexpected swarm question answer control rendered when no questions are linked"
                );
            })
            .expect("observe absent swarm question controls");
    }
}

fn advance_tab_step(win: &mut Window, cx: &mut App) {
    let before = win.focused(cx);
    win.dispatch_keystroke(keystroke("tab", false), cx);
    if win.focused(cx) == before {
        win.focus_next();
    }
    win.refresh();
    win.draw(cx).clear();
}

fn collect_swarm_card_tab_stops(
    win: &mut Window,
    app_entity: &Entity<DeskApp>,
    cx: &mut App,
) -> Vec<FocusHandle> {
    const MAX_TAB_STEPS: usize = 256;
    win.refresh();
    win.draw(cx).clear();
    win.blur();
    let mut visited: Vec<FocusHandle> = Vec::new();
    let mut card_stops: Vec<FocusHandle> = Vec::new();
    for _ in 0..MAX_TAB_STEPS {
        advance_tab_step(win, cx);
        let Some(current) = win.focused(cx) else {
            break;
        };
        if visited.contains(&current) {
            break;
        }
        visited.push(current.clone());
        if app_entity
            .read(cx)
            .swarm_panel_scroll
            .contains_focused(win, cx)
        {
            card_stops.push(current);
        }
    }
    card_stops
}

fn focus_handle_via_tab(win: &mut Window, target: &FocusHandle, label: &str, cx: &mut App) {
    const MAX_TAB_STEPS: usize = 256;
    if target.is_focused(win) && win.focused(cx).as_ref() == Some(target) {
        win.refresh();
        win.draw(cx).clear();
        if target.is_focused(win) && win.focused(cx).as_ref() == Some(target) {
            return;
        }
    }
    for _ in 0..MAX_TAB_STEPS {
        advance_tab_step(win, cx);
        if target.is_focused(win) && win.focused(cx).as_ref() == Some(target) {
            return;
        }
    }
    panic!("tab traversal did not reach {label} within {MAX_TAB_STEPS} steps");
}

fn settle_and_assert_narrow_focus(
    win: &mut Window,
    app_entity: &Entity<DeskApp>,
    target: &FocusHandle,
    #[cfg(feature = "gallery-observe")] element_id: &str,
    label: &str,
    cx: &mut App,
) {
    let expected_viewport = size(px(520.0), px(700.0));
    assert_eq!(
        win.viewport_size(),
        expected_viewport,
        "{label}: expected 520x700 viewport"
    );
    for _ in 0..2 {
        win.refresh();
        win.draw(cx).clear();
    }
    assert!(
        target.is_focused(win) && win.focused(cx).as_ref() == Some(target),
        "{label}: focus did not settle on target control"
    );
    assert!(
        app_entity
            .read(cx)
            .swarm_panel_scroll
            .contains_focused(win, cx),
        "{label}: focused control is outside swarm_panel_scroll at 520x700"
    );
    #[cfg(feature = "gallery-observe")]
    {
        win.refresh();
        win.observe_begin();
        win.draw(cx).clear();
        let nodes = win.observe_take();
        let node = nodes
            .iter()
            .find(|n| n.id.as_deref() == Some(element_id))
            .unwrap_or_else(|| panic!("{label}: missing observed node {element_id} at 520x700"));
        let b = node.bounds;
        let c = node.clip;
        assert!(
            b.size.width > px(0.0)
                && b.size.height > px(0.0)
                && c.size.width > px(0.0)
                && c.size.height > px(0.0)
                && b.left() >= px(0.0)
                && b.top() >= px(0.0)
                && b.right() <= expected_viewport.width
                && b.bottom() <= expected_viewport.height
                && b.left() >= c.left()
                && b.top() >= c.top()
                && b.right() <= c.right()
                && b.bottom() <= c.bottom(),
            "{label}: {element_id} not fully visible within viewport and clip at 520x700: bounds={b:?} clip={c:?} viewport={expected_viewport:?}"
        );
    }
}

fn find_linked_swarm_question_meta(
    app: &DeskApp,
    batch_id: &str,
    slice_index: usize,
    request_id: &str,
) -> Option<SessionQuestionMeta> {
    let guard = live_swarm_guard(app);
    let presentations = app
        .swarm_batches_state
        .present_visible_batches(&app.swarm_inbox_snapshot, guard);
    let pres = presentations.iter().find(|p| p.batch_id == batch_id)?;
    let slice = pres.slices.get(slice_index)?;
    slice
        .linked_questions
        .iter()
        .find(|q| q.meta.request_id == request_id)
        .map(|q| q.meta.clone())
}

fn live_swarm_guard(app: &DeskApp) -> SwarmActionGuardInput {
    SwarmActionGuardInput {
        connected: app.surface_state.connection.connected,
        host_mode: app.surface_state.host_mode.mode,
        can_start_work: app.surface_state.can_start_work(),
        bots_estop: app.bots_estop,
    }
}

struct SwarmQuestionSyncSpec<'a> {
    project_id: &'a str,
    batch_id: &'a str,
    expected_request_ids: &'a [&'a str],
    expected_unlinked_count: usize,
    label: &'a str,
}

async fn wait_for_swarm_questions_synced(
    cx: &mut gpui::AsyncApp,
    app_entity: &Entity<DeskApp>,
    spec: &SwarmQuestionSyncSpec<'_>,
) -> Vec<SessionQuestionMeta> {
    wait_for_ui_with_diag(
        cx,
        spec.label,
        |cx| {
            app_entity
                .read_with(cx, |app, _| {
                    if app.swarm_batches_state.active_project_id() != Some(spec.project_id) {
                        return false;
                    }
                    let all_metas_present = spec.expected_request_ids.iter().all(|rid| {
                        find_linked_swarm_question_meta(app, spec.batch_id, 2, rid).is_some()
                    });
                    if !all_metas_present {
                        return false;
                    }
                    let guard = live_swarm_guard(app);
                    let presentations = app
                        .swarm_batches_state
                        .present_visible_batches(&app.swarm_inbox_snapshot, guard);
                    let Some(pres) = presentations.iter().find(|p| p.batch_id == spec.batch_id)
                    else {
                        return false;
                    };
                    pres.state != SwarmBatchState::Completed
                        && !pres.integration_ready
                        && pres.unlinked_open_project_questions == spec.expected_unlinked_count
                        && pres.slices.len() == 3
                        && pres.slices[0].linked_questions.is_empty()
                        && pres.slices[1].linked_questions.is_empty()
                        && pres.slices[2].linked_questions.len() == spec.expected_request_ids.len()
                        && pres.slices[2].waiting_for_answer
                        && pres.slices[2].badge.label == "답변 대기"
                })
                .unwrap_or(false)
        },
        |cx| {
            app_entity
                .read_with(cx, |app, _| {
                    let guard = live_swarm_guard(app);
                    let presentations = app
                        .swarm_batches_state
                        .present_visible_batches(&app.swarm_inbox_snapshot, guard);
                    let pres_summary = presentations
                        .iter()
                        .find(|p| p.batch_id == spec.batch_id)
                        .map(|p| {
                            format!(
                                "state={:?} ready={} unlinked={} s0_q={} s1_q={} s2_q={} s2_wait={} s2_badge={}",
                                p.state,
                                p.integration_ready,
                                p.unlinked_open_project_questions,
                                p.slices.first().map_or(0, |s| s.linked_questions.len()),
                                p.slices.get(1).map_or(0, |s| s.linked_questions.len()),
                                p.slices.get(2).map_or(0, |s| s.linked_questions.len()),
                                p.slices.get(2).is_some_and(|s| s.waiting_for_answer),
                                p.slices.get(2).map_or("none", |s| s.badge.label),
                            )
                        })
                        .unwrap_or_else(|| "batch_missing".to_string());
                    let open_inbox: Vec<String> = app
                        .swarm_inbox_snapshot
                        .iter()
                        .filter(|it| {
                            it.kind == InboxItemKind::Question
                                && it.status == InboxItemStatus::Open
                        })
                        .map(|it| {
                            format!(
                                "(id={},req={:?},sid={:?},meta_ok={},af_dec={})",
                                it.id,
                                it.request_id,
                                it.session_id,
                                SessionQuestionMeta::from_inbox_item(it).is_some(),
                                SwarmDecision::from_inbox(it).is_some()
                            )
                        })
                        .collect();
                    format!(
                        "active_proj={:?}, pres=({pres_summary}), open_inbox=[{}]",
                        app.swarm_batches_state.active_project_id(),
                        open_inbox.join(", ")
                    )
                })
                .unwrap_or_else(|_| "read_failed".to_string())
        },
    )
    .await;

    app_entity
        .read_with(cx, |app, _| {
            spec.expected_request_ids
                .iter()
                .map(|rid| {
                    find_linked_swarm_question_meta(app, spec.batch_id, 2, rid)
                        .unwrap_or_else(|| panic!("missing synced question meta for {rid}"))
                })
                .collect()
        })
        .expect("collect synced swarm question metas")
}

struct SwarmQuestionJourneyContext {
    any_win: AnyWindowHandle,
    app_entity: Entity<DeskApp>,
    ui_tx: async_channel::Sender<BackendMsg>,
    runtime: Arc<tokio::runtime::Runtime>,
    base_url: String,
    token: String,
    mobile_client: DeskClient,
    proj_a: String,
    proj_b: String,
    pm_session_id: String,
    logs_dir: PathBuf,
    board_file: PathBuf,
    board_seq_file: PathBuf,
    server_data_dir: PathBuf,
    af_worktrees_dir: PathBuf,
    repo_a: PathBuf,
    repo_b: PathBuf,
    start_log: PathBuf,
    act_log: PathBuf,
    prev_run_s1: String,
    prev_run_s2: String,
    prev_retried_run_id: String,
    prev_run_s3: String,
}

fn assert_act_record(
    record: &Value,
    expected_argv: &[String],
    expected_stdin: Option<&str>,
    label: &str,
) {
    assert_eq!(
        record["human"], true,
        "{label}: AF_HUMAN_SURFACE human flag must be true: {record}"
    );
    assert_eq!(
        record["af_human_surface"], "1",
        "{label}: AF_HUMAN_SURFACE env must equal 1: {record}"
    );
    let actual_argv: Vec<String> = record["argv"]
        .as_array()
        .unwrap_or_else(|| panic!("{label}: missing argv array in act record: {record}"))
        .iter()
        .map(|v| {
            v.as_str()
                .unwrap_or_else(|| panic!("{label}: non-string argv element: {v}"))
                .to_string()
        })
        .collect();
    assert_eq!(
        actual_argv, expected_argv,
        "{label}: unexpected af decision argv: {record}"
    );
    match expected_stdin {
        Some(want) => {
            assert_eq!(
                record["text_stdin"], true,
                "{label}: expected text_stdin=true: {record}"
            );
            assert_eq!(
                record["stdin"].as_str(),
                Some(want),
                "{label}: stdin mismatch: {record}"
            );
        }
        None => {
            assert_eq!(
                record["text_stdin"], false,
                "{label}: expected text_stdin=false: {record}"
            );
            assert!(
                record["stdin"].is_null(),
                "{label}: expected null stdin for choice action: {record}"
            );
        }
    }
}

async fn run_swarm_third_task_question_journey(
    cx: &mut gpui::AsyncApp,
    ctx: SwarmQuestionJourneyContext,
) {
    resize_window_and_draw(
        cx,
        ctx.any_win,
        1440.0,
        1100.0,
        "resize window for third-task swarm question journey",
    )
    .await;

    let rt_plan = Arc::clone(&ctx.runtime);
    let url_plan = ctx.base_url.clone();
    let tok_plan = ctx.token.clone();
    let logs_plan = ctx.logs_dir.clone();
    let pm_sid_plan = ctx.pm_session_id.clone();
    let proj_a_plan = ctx.proj_a.clone();
    let (plan_q_id, q_run_s1, q_run_s2, q_run_s3, q_s3_slice_id) = cx
        .background_executor()
        .spawn(async move {
            let cfg = DeskConfig::new(url_plan, tok_plan).expect("plan_q client config");
            let client = DeskClient::new(cfg).expect("plan_q client");
            let (plan_q_id, sha_q) = propose_three_slice_plan_for_scenario(
                &rt_plan,
                &client,
                &logs_plan,
                &pm_sid_plan,
                "propose_question_slices",
                "propose fourth three-slice batch for live third-task questions",
            );
            let approve_resp = rt_plan
                .block_on(client.decide_shown_swarm_batch(
                    &proj_a_plan,
                    &plan_q_id,
                    &sha_q,
                    SwarmBatchDecisionAction::Approve,
                    true,
                ))
                .expect("approve plan_q_id");
            assert!(
                approve_resp.dispatch_error.is_none(),
                "approve plan_q_id dispatch_error: {:?}",
                approve_resp.dispatch_error
            );
            let detail = rt_plan
                .block_on(client.inspect_swarm_batch(&proj_a_plan, &plan_q_id))
                .expect("inspect plan_q_id");
            assert_eq!(detail.slices.len(), 3);
            let run1 = detail.slices[0]
                .trimmed_af_run_id()
                .expect("q_run_s1")
                .to_string();
            let run2 = detail.slices[1]
                .trimmed_af_run_id()
                .expect("q_run_s2")
                .to_string();
            let run3 = detail.slices[2]
                .trimmed_af_run_id()
                .expect("q_run_s3")
                .to_string();
            let s3_id = detail.slices[2].slice_id.clone();
            (plan_q_id, run1, run2, run3, s3_id)
        })
        .await;
    assert!(
        !q_s3_slice_id.trim().is_empty() && q_s3_slice_id != "s3",
        "third slice must carry actual server sliceId, not sliceRef: {q_s3_slice_id}"
    );
    assert_eq!(read_log_lines(&ctx.start_log).len(), 7);

    let q_s3_card_key = format!("card:{q_s3_slice_id}");
    let q_s3_af_q0 = format!("af:{}:{q_s3_card_key}:question:0", ctx.proj_a);
    let q_s3_af_q1 = format!("af:{}:{q_s3_card_key}:question:1", ctx.proj_a);
    let obsolete_card_key = "card:obsolete-prev-s2";
    let obsolete_af_q_id = format!("af:{}:{obsolete_card_key}:question:0", ctx.proj_a);
    let obsolete_decision_id = "cfg-obsolete-attempt";
    let obsolete_action_key = af_choice_action_key(obsolete_decision_id);
    let proj_b_run_id = "af-run-2255-proj-b-other";
    let proj_b_card_key = "card:proj-b-other";
    let proj_b_af_q_id = format!("af:{}:{proj_b_card_key}:question:0", ctx.proj_b);
    let proj_b_decision_id = "cfg-proj-b-other";
    let proj_b_action_key = af_choice_action_key(proj_b_decision_id);

    let prev_run_s1_wt =
        ensure_af_run_worktree(&ctx.repo_a, &ctx.af_worktrees_dir, &ctx.prev_run_s1);
    let prev_run_s2_wt =
        ensure_af_run_worktree(&ctx.repo_a, &ctx.af_worktrees_dir, &ctx.prev_run_s2);
    let prev_retried_wt =
        ensure_af_run_worktree(&ctx.repo_a, &ctx.af_worktrees_dir, &ctx.prev_retried_run_id);
    let prev_run_s3_wt =
        ensure_af_run_worktree(&ctx.repo_a, &ctx.af_worktrees_dir, &ctx.prev_run_s3);
    let q_run_s1_wt = ensure_af_run_worktree(&ctx.repo_a, &ctx.af_worktrees_dir, &q_run_s1);
    let q_run_s2_wt = ensure_af_run_worktree(&ctx.repo_a, &ctx.af_worktrees_dir, &q_run_s2);
    let q_run_s3_wt = ensure_af_run_worktree(&ctx.repo_a, &ctx.af_worktrees_dir, &q_run_s3);
    let proj_b_run_wt = ensure_af_run_worktree(&ctx.repo_b, &ctx.af_worktrees_dir, proj_b_run_id);

    let write_q_board = |q_s3_actions: Vec<Value>, q_s3_request_id: &str| {
        let mut cards_a = vec![json!({
            "key": obsolete_card_key,
            "origin": obsolete_card_key,
            "title": "이전 시도 확인",
            "provider": "claude",
            "host": "host-1",
            "request_id": "req-af-obsolete-attempt",
            "run": ctx.prev_run_s2,
            "card_state": "NEEDS_YOU"
        })];
        let q_s3_run_entry = if q_s3_actions.is_empty() {
            json!({
                "run": q_run_s3,
                "desired": "live",
                "card_state": "running",
                "waiting": { "kind": "none" },
                "provider": "claude",
                "model_observed": "claude-sonnet-4-5",
                "worktree": q_run_s3_wt
            })
        } else {
            cards_a.push(json!({
                "key": q_s3_card_key,
                "origin": q_s3_card_key,
                "title": "설정 변경",
                "provider": "claude",
                "host": "host-1",
                "request_id": q_s3_request_id,
                "run": q_run_s3,
                "card_state": "NEEDS_YOU"
            }));
            json!({
                "run": q_run_s3,
                "desired": "paused",
                "card_state": "NEEDS_YOU",
                "provider": "claude",
                "model_observed": "claude-sonnet-4-5",
                "worktree": q_run_s3_wt,
                "waiting": { "kind": "human", "since": 1_797_811_400 },
                "actions": q_s3_actions
            })
        };
        let runs_a = json!([
            {
                "run": ctx.prev_run_s1,
                "desired": "done",
                "card_state": "done",
                "waiting": { "kind": "none" },
                "provider": "claude",
                "model_observed": "claude-sonnet-4-5",
                "worktree": prev_run_s1_wt
            },
            {
                "run": ctx.prev_run_s2,
                "desired": "paused",
                "card_state": "NEEDS_YOU",
                "provider": "claude",
                "model_observed": "claude-sonnet-4-5",
                "worktree": prev_run_s2_wt,
                "waiting": { "kind": "human", "since": 1_797_811_350 },
                "actions": [make_choice_decision_action(
                    "이전 시도 확인",
                    "폐기된 시도의 설정을 유지할까요?",
                    obsolete_decision_id,
                    &prev_run_s2_wt,
                    &ctx.prev_run_s2,
                    &[("유지", "keep"), ("변경", "change")],
                )]
            },
            {
                "run": ctx.prev_retried_run_id,
                "desired": "live",
                "card_state": "running",
                "waiting": { "kind": "none" },
                "provider": "claude",
                "model_observed": "claude-sonnet-4-5",
                "worktree": prev_retried_wt
            },
            {
                "run": ctx.prev_run_s3,
                "desired": "aborted",
                "card_state": "aborted",
                "waiting": { "kind": "none" },
                "provider": "claude",
                "model_observed": "claude-sonnet-4-5",
                "worktree": prev_run_s3_wt
            },
            {
                "run": q_run_s1,
                "desired": "done",
                "card_state": "done",
                "waiting": { "kind": "none" },
                "provider": "claude",
                "model_observed": "claude-sonnet-4-5",
                "worktree": q_run_s1_wt
            },
            {
                "run": q_run_s2,
                "desired": "live",
                "card_state": "running",
                "waiting": { "kind": "none" },
                "provider": "claude",
                "model_observed": "claude-sonnet-4-5",
                "worktree": q_run_s2_wt
            },
            q_s3_run_entry
        ]);
        let cards_b = json!([
            {
                "key": proj_b_card_key,
                "origin": proj_b_card_key,
                "title": "프로젝트 B 설정",
                "provider": "claude",
                "host": "host-1",
                "request_id": "req-af-proj-b-other",
                "run": proj_b_run_id,
                "card_state": "NEEDS_YOU"
            }
        ]);
        let runs_b = json!([
            {
                "run": proj_b_run_id,
                "desired": "paused",
                "card_state": "NEEDS_YOU",
                "provider": "claude",
                "model_observed": "claude-sonnet-4-5",
                "worktree": proj_b_run_wt,
                "waiting": { "kind": "human", "since": 1_797_811_410 },
                "actions": [make_choice_decision_action(
                    "프로젝트 B 설정",
                    "프로젝트 B 구성을 유지할까요?",
                    proj_b_decision_id,
                    &proj_b_run_wt,
                    proj_b_run_id,
                    &[("유지", "keep"), ("변경", "change")],
                )]
            }
        ]);
        write_board_state_with_projects(
            &ctx.board_file,
            &ctx.board_seq_file,
            &ctx.server_data_dir,
            &[
                BoardProjectFixture {
                    id: &ctx.proj_a,
                    repo_dir: &ctx.repo_a,
                    cards: Value::Array(cards_a),
                    runs: runs_a,
                },
                BoardProjectFixture {
                    id: &ctx.proj_b,
                    repo_dir: &ctx.repo_b,
                    cards: cards_b,
                    runs: runs_b,
                },
            ],
        );
    };

    write_q_board(Vec::new(), "req-none");

    let _ = wait_for_open_af_decision_in_inbox(
        cx,
        &OpenAfDecisionSpec {
            base_url: &ctx.base_url,
            token: &ctx.token,
            project_id: &ctx.proj_a,
            expected_inbox_id: &obsolete_af_q_id,
            expected_run_id: &ctx.prev_run_s2,
            expected_decision_id: obsolete_decision_id,
            expected_action_key: &obsolete_action_key,
        },
    )
    .await;
    let _ = wait_for_open_af_decision_in_inbox(
        cx,
        &OpenAfDecisionSpec {
            base_url: &ctx.base_url,
            token: &ctx.token,
            project_id: &ctx.proj_b,
            expected_inbox_id: &proj_b_af_q_id,
            expected_run_id: proj_b_run_id,
            expected_decision_id: proj_b_decision_id,
            expected_action_key: &proj_b_action_key,
        },
    )
    .await;

    ctx.app_entity
        .update(cx, |app, cx| {
            let (pid, project_gen, epoch) = app
                .swarm_batches_state
                .begin_refresh_active()
                .expect("begin refresh for plan_q_id");
            app.backend.load_swarm_batches(pid, project_gen, epoch);
            cx.notify();
        })
        .expect("refresh swarm batches for plan_q_id");

    wait_for_ui(cx, "plan_q_id loaded into DeskApp", |cx| {
        ctx.app_entity
            .read_with(cx, |app, _| {
                !app.swarm_batches_state.is_loading()
                    && app.swarm_batches_state.load_error().is_none()
                    && app
                        .swarm_batches_state
                        .visible_batches()
                        .iter()
                        .any(|b| b.batch_id == plan_q_id)
            })
            .unwrap_or(false)
    })
    .await;

    ctx.app_entity
        .update(cx, |app, cx| {
            app.swarm_batches_state.select_batch(&plan_q_id);
            cx.notify();
        })
        .expect("select plan_q_id");
    trigger_inspect_swarm_batch(cx, &ctx.app_entity, &plan_q_id);

    wait_for_ui_with_diag(
        cx,
        "plan_q_id selected with initial board state and negative AF controls hydrated",
        |cx| {
            ctx.app_entity
                .read_with(cx, |app, _| {
                    let selected_ready = app.swarm_batches_state.selected_batch_id()
                        == Some(plan_q_id.as_str())
                        && app.swarm_batches_state.visible_batches().iter().any(|b| {
                            b.batch_id == plan_q_id
                                && b.slices.len() == 3
                                && b.slices[0].status == SwarmBatchSliceStatus::Done
                                && b.slices[1].status == SwarmBatchSliceStatus::Running
                                && b.slices[2].status == SwarmBatchSliceStatus::Running
                        });
                    let has_obsolete_af = app.swarm_inbox_snapshot.iter().any(|it| {
                        it.id == obsolete_af_q_id
                            && it.kind == InboxItemKind::Question
                            && it.status == InboxItemStatus::Open
                            && SwarmDecision::from_inbox(it).is_some()
                    });
                    let has_proj_b_af = app.swarm_inbox_snapshot.iter().any(|it| {
                        it.id == proj_b_af_q_id
                            && it.kind == InboxItemKind::Question
                            && it.status == InboxItemStatus::Open
                            && SwarmDecision::from_inbox(it).is_some()
                    });
                    let no_linked_yet = app
                        .swarm_batches_state
                        .selected_decisions(&app.swarm_inbox_snapshot)
                        .is_empty();
                    selected_ready && has_obsolete_af && has_proj_b_af && no_linked_yet
                })
                .unwrap_or(false)
        },
        |cx| {
            ctx.app_entity
                .read_with(cx, |app, _| {
                    format!(
                        "selected={:?}, selected_decisions={}, inbox_len={}",
                        app.swarm_batches_state.selected_batch_id(),
                        app.swarm_batches_state
                            .selected_decisions(&app.swarm_inbox_snapshot)
                            .len(),
                        app.swarm_inbox_snapshot.len()
                    )
                })
                .unwrap_or_else(|_| "read_failed".to_string())
        },
    )
    .await;

    let url_ctrl = ctx.base_url.clone();
    let tok_ctrl = ctx.token.clone();
    let proj_ctrl = ctx.proj_a.clone();
    let repo_ctrl = ctx.repo_a.clone();
    let run3_forged = q_run_s3.clone();
    let (sid_s1_control, sid_unlinked_other, sid_forged_af_run) = cx
        .background_executor()
        .spawn(async move {
            let s1_control_worktree = add_detached_git_worktree(&repo_ctrl, "s1-control");
            let unlinked_worktree = add_detached_git_worktree(&repo_ctrl, "unlinked-control");
            let forged_worktree = add_detached_git_worktree(&repo_ctrl, "forged-control");
            let sid_s1 = create_supervised_worker_session(
                &url_ctrl,
                &tok_ctrl,
                &proj_ctrl,
                &s1_control_worktree,
                "인증 모듈 완료 대조 세션",
                None,
            );
            let sid_unlinked = create_supervised_worker_session(
                &url_ctrl,
                &tok_ctrl,
                &proj_ctrl,
                &unlinked_worktree,
                "미연결 일반 세션",
                None,
            );
            send_worker_message(
                &url_ctrl,
                &tok_ctrl,
                &sid_unlinked,
                "SWARM_Q:UNLINKED 별도 세션 확인",
            );
            let sid_forged = create_supervised_worker_session(
                &url_ctrl,
                &tok_ctrl,
                &proj_ctrl,
                &forged_worktree,
                "설정 변경 · 위조 세션",
                Some(&run3_forged),
            );
            send_worker_message(
                &url_ctrl,
                &tok_ctrl,
                &sid_forged,
                "SWARM_Q:FORGED 위조 실행 ID 확인",
            );
            (sid_s1, sid_unlinked, sid_forged)
        })
        .await;

    let _ = wait_for_open_inbox_question(
        cx,
        &ctx.base_url,
        &ctx.token,
        &sid_unlinked_other,
        "req-unlinked-other",
    )
    .await;
    let _ = wait_for_open_inbox_question(
        cx,
        &ctx.base_url,
        &ctx.token,
        &sid_forged_af_run,
        "req-forged-af-run",
    )
    .await;

    let url_snap = ctx.base_url.clone();
    let tok_snap = ctx.token.clone();
    let sid_forged_snap = sid_forged_af_run.clone();
    let run3_snap = q_run_s3.clone();
    cx.background_executor()
        .spawn(async move {
            let (status, snap) = http_json(&url_snap, "GET", "/api/snapshot", &tok_snap, None);
            assert_eq!(status, 200, "GET /api/snapshot failed: {snap}");
            let forged = snap["sessions"]
                .as_array()
                .and_then(|rows| rows.iter().find(|s| s["id"] == sid_forged_snap))
                .unwrap_or_else(|| panic!("forged session {sid_forged_snap} missing in snapshot"));
            assert!(
                forged.get("afRun").and_then(Value::as_str).is_none(),
                "startMeta.af_run forgery must never populate trusted afRun column: {forged}"
            );
            if let Some(compat) = forged.get("af_run").and_then(Value::as_str) {
                assert_eq!(
                    compat, run3_snap,
                    "unexpected af_run compat value on forged session: {forged}"
                );
            }
        })
        .await;

    trigger_inspect_swarm_batch(cx, &ctx.app_entity, &plan_q_id);

    wait_for_ui_with_diag(
        cx,
        "plan_q_id hydrated with obsolete AF attempt, board B, unlinked session, and forged startMeta.af_run question",
        |cx| {
            ctx.app_entity
                .read_with(cx, |app, _| {
                    let selected_ready = app.swarm_batches_state.selected_batch_id()
                        == Some(plan_q_id.as_str())
                        && app.swarm_batches_state.visible_batches().iter().any(|b| {
                            b.batch_id == plan_q_id
                                && b.slices.len() == 3
                                && b.slices[0].status == SwarmBatchSliceStatus::Done
                                && b.slices[1].status == SwarmBatchSliceStatus::Running
                                && b.slices[2].status == SwarmBatchSliceStatus::Running
                        });
                    let has_s1_ctrl = app.sessions_meta.contains_key(&sid_s1_control);
                    let has_unlinked_sess = app.sessions_meta.contains_key(&sid_unlinked_other);
                    let has_forged_sess = app.sessions_meta.contains_key(&sid_forged_af_run);
                    let has_obsolete_af = app.swarm_inbox_snapshot.iter().any(|it| {
                        it.id == obsolete_af_q_id
                            && it.kind == InboxItemKind::Question
                            && it.status == InboxItemStatus::Open
                            && SwarmDecision::from_inbox(it).is_some()
                    });
                    let has_proj_b_af = app.swarm_inbox_snapshot.iter().any(|it| {
                        it.id == proj_b_af_q_id
                            && it.kind == InboxItemKind::Question
                            && it.status == InboxItemStatus::Open
                            && SwarmDecision::from_inbox(it).is_some()
                    });
                    let has_unlinked_q = app.swarm_inbox_snapshot.iter().any(|it| {
                        it.session_id.as_deref() == Some(sid_unlinked_other.as_str())
                            && it.request_id.as_deref() == Some("req-unlinked-other")
                            && it.kind == InboxItemKind::Question
                            && it.status == InboxItemStatus::Open
                            && !it.is_af_managed()
                    });
                    let has_forged_q = app.swarm_inbox_snapshot.iter().any(|it| {
                        it.session_id.as_deref() == Some(sid_forged_af_run.as_str())
                            && it.request_id.as_deref() == Some("req-forged-af-run")
                            && SessionQuestionMeta::from_inbox_item(it).is_some()
                    });
                    selected_ready
                        && has_s1_ctrl
                        && has_unlinked_sess
                        && has_forged_sess
                        && has_obsolete_af
                        && has_proj_b_af
                        && has_unlinked_q
                        && has_forged_q
                })
                .unwrap_or(false)
        },
        |cx| {
            ctx.app_entity
                .read_with(cx, |app, _| {
                    format!(
                        "selected={:?}, sessions_len={}, inbox_len={}",
                        app.swarm_batches_state.selected_batch_id(),
                        app.sessions_meta.len(),
                        app.swarm_inbox_snapshot.len()
                    )
                })
                .unwrap_or_else(|_| "read_failed".to_string())
        },
    )
    .await;

    let forbidden_unlinked = [
        obsolete_action_key.as_str(),
        proj_b_action_key.as_str(),
        "req-unlinked-other",
        "req-forged-af-run",
    ];

    let baseline_unlinked_count = ctx
        .app_entity
        .read_with(cx, |app, _| {
            let guard = live_swarm_guard(app);
            let presentations = app
                .swarm_batches_state
                .present_visible_batches(&app.swarm_inbox_snapshot, guard);
            let detail = app
                .swarm_batches_state
                .visible_batches()
                .into_iter()
                .find(|b| b.batch_id == plan_q_id)
                .expect("plan_q_id batch detail");
            let pres = presentations
                .iter()
                .find(|p| p.batch_id == plan_q_id)
                .expect("plan_q_id presentation");
            assert_eq!(
                pres.state,
                SwarmBatchState::Active,
                "plan_q_id presentation state mismatch: {}",
                format_batch_diagnostics(detail)
            );
            assert!(!pres.integration_ready);
            assert_eq!(pres.slices[0].title, "인증 모듈 수정");
            assert_eq!(pres.slices[0].owned_paths, vec!["src/q_auth/**".to_string()]);
            assert_eq!(pres.slices[0].badge.label, "완료");
            assert_eq!(pres.slices[1].title, "API 응답 처리");
            assert_eq!(pres.slices[1].owned_paths, vec!["src/q_api/**".to_string()]);
            assert_eq!(pres.slices[1].badge.label, "진행 중");
            assert_eq!(pres.slices[2].title, "설정 변경");
            assert_eq!(
                pres.slices[2].owned_paths,
                vec!["src/q_config/**".to_string()]
            );
            assert!(!pres.slices[2].waiting_for_answer);
            assert_eq!(pres.slices[2].badge.label, "진행 중");
            assert!(pres.slices.iter().all(|s| s.linked_questions.is_empty()));
            assert!(
                app.swarm_batches_state
                    .selected_decisions(&app.swarm_inbox_snapshot)
                    .is_empty(),
                "obsolete attempt, board B, unlinked, and forged items must yield 0 selected decisions"
            );
            assert!(!app.swarm_batches_state.has_trusted_question_proof(
                &app.swarm_inbox_snapshot,
                &ctx.prev_run_s2,
                &obsolete_action_key,
            ));
            assert!(!app.swarm_batches_state.has_trusted_question_proof(
                &app.swarm_inbox_snapshot,
                proj_b_run_id,
                &proj_b_action_key,
            ));
            assert!(!app.swarm_batches_state.has_trusted_question_proof(
                &app.swarm_inbox_snapshot,
                &sid_forged_af_run,
                "req-forged-af-run",
            ));
            assert!(!app.swarm_batches_state.has_trusted_question_proof(
                &app.swarm_inbox_snapshot,
                &q_run_s3,
                "req-forged-af-run",
            ));
            assert_eq!(
                pres.unlinked_open_project_questions, 3,
                "expected obsolete AF attempt + unlinked session + forged startMeta.af_run questions (excluding proj_b), got {}",
                pres.unlinked_open_project_questions
            );
            let forged_meta = app
                .swarm_inbox_snapshot
                .iter()
                .find_map(|it| {
                    let meta = SessionQuestionMeta::from_inbox_item(it)?;
                    (meta.session_id == sid_forged_af_run && meta.request_id == "req-forged-af-run")
                        .then_some(meta)
                })
                .expect("forged question must remain a valid open #2254 inbox item");
            assert!(forged_meta.questions[0].allow_free_text);
            let forged_key = forged_meta.draft_key();
            assert!(
                app.swarm_question_drafts
                    .option_focus_handle(&forged_key, 0, 0)
                    .is_none()
                    && app
                        .swarm_question_drafts
                        .option_focus_handle(&forged_key, 0, 1)
                        .is_none()
                    && app
                        .swarm_question_drafts
                        .custom_toggle_focus_handle(&forged_key, 0)
                        .is_none()
                    && app
                        .swarm_question_drafts
                        .cancel_focus_handle(&forged_key)
                        .is_none()
                    && app
                        .swarm_question_drafts
                        .submit_focus_handle(&forged_key)
                        .is_none(),
                "forged startMeta.af_run question must never register answer control focus handles on swarm surface"
            );
            pres.unlinked_open_project_questions
        })
        .expect("verify initial plan_q_id unlinked, board A/B, obsolete, and forgery-rejected presentation");

    verify_no_swarm_question_controls(
        ctx.any_win,
        &ctx.app_entity,
        &plan_q_id,
        &forbidden_unlinked,
        cx,
    );

    let forged_card_stops = ctx
        .any_win
        .update(cx, |_, win, cx| {
            collect_swarm_card_tab_stops(win, &ctx.app_entity, cx)
        })
        .expect("collect swarm card tab stops with negative controls open");
    assert!(
        forged_card_stops.is_empty(),
        "negative controls must expose zero focusable answer controls on swarm surface, found {}",
        forged_card_stops.len()
    );

    let ambiguous_decision_id = "cfg-ambiguous";
    let ambiguous_action_key = af_choice_action_key(ambiguous_decision_id);
    let ambiguous_action = make_choice_decision_action(
        "설정 변경",
        "중복된 결정이 연결될까요?",
        ambiguous_decision_id,
        &q_run_s3_wt,
        &q_run_s3,
        &[("유지", "keep"), ("변경", "change")],
    );
    write_q_board(
        vec![ambiguous_action.clone(), ambiguous_action],
        "req-af-ambiguous",
    );
    let _ = wait_for_open_af_decision_in_inbox(
        cx,
        &OpenAfDecisionSpec {
            base_url: &ctx.base_url,
            token: &ctx.token,
            project_id: &ctx.proj_a,
            expected_inbox_id: &q_s3_af_q0,
            expected_run_id: &q_run_s3,
            expected_decision_id: ambiguous_decision_id,
            expected_action_key: &ambiguous_action_key,
        },
    )
    .await;
    let _ = wait_for_open_af_decision_in_inbox(
        cx,
        &OpenAfDecisionSpec {
            base_url: &ctx.base_url,
            token: &ctx.token,
            project_id: &ctx.proj_a,
            expected_inbox_id: &q_s3_af_q1,
            expected_run_id: &q_run_s3,
            expected_decision_id: ambiguous_decision_id,
            expected_action_key: &ambiguous_action_key,
        },
    )
    .await;
    trigger_inspect_swarm_batch(cx, &ctx.app_entity, &plan_q_id);
    wait_for_ui(
        cx,
        "ambiguous duplicate AF decisions hydrated in GPUI",
        |cx| {
            ctx.app_entity
                .read_with(cx, |app, _| {
                    app.swarm_inbox_snapshot
                        .iter()
                        .filter(|it| {
                            SwarmDecision::from_inbox(it).is_some_and(|d| {
                                d.run_id == q_run_s3 && d.action_key == ambiguous_action_key
                            })
                        })
                        .count()
                        == 2
                })
                .unwrap_or(false)
        },
    )
    .await;

    ctx.app_entity
        .read_with(cx, |app, _| {
            let guard = live_swarm_guard(app);
            let presentations = app
                .swarm_batches_state
                .present_visible_batches(&app.swarm_inbox_snapshot, guard);
            let pres = presentations
                .iter()
                .find(|p| p.batch_id == plan_q_id)
                .expect("plan_q_id presentation during ambiguous check");
            assert!(
                pres.slices.iter().all(|s| s.linked_questions.is_empty()),
                "ambiguous duplicate action_key must fail closed and never link"
            );
            assert!(!pres.slices[2].waiting_for_answer);
            assert_eq!(
                pres.unlinked_open_project_questions,
                baseline_unlinked_count + 2
            );
            assert!(
                app.swarm_batches_state
                    .selected_decisions(&app.swarm_inbox_snapshot)
                    .is_empty()
            );
            assert!(!app.swarm_batches_state.has_trusted_question_proof(
                &app.swarm_inbox_snapshot,
                &q_run_s3,
                &ambiguous_action_key,
            ));
        })
        .expect("assert ambiguous duplicate AF action_key fails closed");

    let forbidden_with_ambiguous = [
        obsolete_action_key.as_str(),
        proj_b_action_key.as_str(),
        ambiguous_action_key.as_str(),
        "req-unlinked-other",
        "req-forged-af-run",
    ];
    verify_no_swarm_question_controls(
        ctx.any_win,
        &ctx.app_entity,
        &plan_q_id,
        &forbidden_with_ambiguous,
        cx,
    );
    let ambiguous_stops = ctx
        .any_win
        .update(cx, |_, win, cx| {
            collect_swarm_card_tab_stops(win, &ctx.app_entity, cx)
        })
        .expect("collect swarm card tab stops with ambiguous AF decisions");
    assert!(
        ambiguous_stops.is_empty(),
        "ambiguous duplicate AF decisions must expose zero focusable answer controls, found {}",
        ambiguous_stops.len()
    );

    let url_amb = ctx.base_url.clone();
    let tok_amb = ctx.token.clone();
    let proj_amb = ctx.proj_a.clone();
    let run_amb = q_run_s3.clone();
    let key_amb = ambiguous_action_key.clone();
    let (st_amb, resp_amb) = cx
        .background_executor()
        .spawn(async move {
            http_json(
                &url_amb,
                "POST",
                "/api/af/act",
                &tok_amb,
                Some(&json!({
                    "project": proj_amb,
                    "run": run_amb,
                    "op": "decide",
                    "index": 0,
                    "action_key": key_amb,
                    "choice": "유지"
                })),
            )
        })
        .await;
    assert_eq!(
        st_amb, 409,
        "ambiguous duplicate action_key must return 409 from /api/af/act: {resp_amb}"
    );
    assert_eq!(resp_amb["error"]["code"], "action_unavailable");
    assert_eq!(read_act_records(&ctx.act_log).len(), 1);

    let keep_decision_id = "cfg-keep";
    let keep_action_key = af_choice_action_key(keep_decision_id);
    let keep_expected_argv = vec![
        "decision".to_string(),
        "answer".to_string(),
        "--worktree".to_string(),
        q_run_s3_wt.clone(),
        "--run".to_string(),
        q_run_s3.clone(),
        "--option".to_string(),
        "1".to_string(),
        "--if-unanswered".to_string(),
        "--".to_string(),
        keep_decision_id.to_string(),
    ];
    write_q_board(
        vec![make_choice_decision_action(
            "설정 변경",
            "기존 설정을 유지할까요?",
            keep_decision_id,
            &q_run_s3_wt,
            &q_run_s3,
            &[("유지", "keep"), ("변경", "change")],
        )],
        "req-af-s3-keep",
    );
    let keep_inbox_item = wait_for_open_af_decision_in_inbox(
        cx,
        &OpenAfDecisionSpec {
            base_url: &ctx.base_url,
            token: &ctx.token,
            project_id: &ctx.proj_a,
            expected_inbox_id: &q_s3_af_q0,
            expected_run_id: &q_run_s3,
            expected_decision_id: keep_decision_id,
            expected_action_key: &keep_action_key,
        },
    )
    .await;
    let keep_decision =
        SwarmDecision::from_inbox(&keep_inbox_item).expect("parse keep SwarmDecision");
    assert_eq!(keep_decision.inbox_id, q_s3_af_q0);
    assert_eq!(keep_decision.project_id, ctx.proj_a);
    assert_eq!(keep_decision.run_id, q_run_s3);
    assert_eq!(keep_decision.action_key, keep_action_key);
    assert_eq!(keep_decision.prompt.id, "decision");
    assert!(!keep_decision.prompt.allow_free_text);
    assert!(!keep_decision.prompt.multi_select);
    assert_eq!(keep_decision.prompt.options.len(), 2);
    assert_eq!(keep_decision.prompt.options[0].id, "choice-0");
    assert_eq!(keep_decision.prompt.options[0].label, "유지");
    assert_eq!(keep_decision.prompt.options[1].id, "choice-1");
    assert_eq!(keep_decision.prompt.options[1].label, "변경");

    trigger_inspect_swarm_batch(cx, &ctx.app_entity, &plan_q_id);

    let keep_metas = wait_for_swarm_questions_synced(
        cx,
        &ctx.app_entity,
        &SwarmQuestionSyncSpec {
            project_id: &ctx.proj_a,
            batch_id: &plan_q_id,
            expected_request_ids: &[keep_action_key.as_str()],
            expected_unlinked_count: baseline_unlinked_count,
            label: "cfg-keep AF decision linked to third slice",
        },
    )
    .await;
    let keep_meta = &keep_metas[0];
    assert_eq!(keep_meta.inbox_id, q_s3_af_q0);
    assert_eq!(keep_meta.session_id, q_run_s3);
    assert_eq!(keep_meta.request_id, keep_action_key);
    assert_eq!(keep_meta.item_id, keep_action_key);
    assert_eq!(keep_meta.questions, vec![keep_decision.prompt.clone()]);

    ctx.app_entity
        .read_with(cx, |app, _| {
            assert!(app.swarm_batches_state.has_trusted_question_proof(
                &app.swarm_inbox_snapshot,
                &q_run_s3,
                &keep_action_key,
            ));
            let selected = app
                .swarm_batches_state
                .selected_decisions(&app.swarm_inbox_snapshot);
            assert_eq!(selected, vec![keep_decision.clone()]);
        })
        .expect("verify selected_decisions and has_trusted_question_proof for cfg-keep");

    let rt_mob = Arc::clone(&ctx.runtime);
    let mob_client = ctx.mobile_client.clone();
    let keep_dec_mob = keep_decision.clone();
    let mob_err = cx
        .background_executor()
        .spawn(async move {
            let mut answers = BTreeMap::new();
            answers.insert("decision".to_string(), vec!["choice-0".to_string()]);
            rt_mob.block_on(
                mob_client
                    .answer_swarm_decision(&keep_dec_mob, &RuntimeResponse::Answer { answers }),
            )
        })
        .await
        .expect_err("a phone limited to another project must be forbidden on /api/af/act");
    assert!(matches!(mob_err, DeskError::HttpStatus { status: 403, .. }));
    assert_eq!(read_act_records(&ctx.act_log).len(), 1);

    verify_swarm_question_card_controls(
        ctx.any_win,
        &ctx.app_entity,
        &SwarmQuestionControlCheck {
            meta: keep_meta,
            custom_open_qid: None,
            expect_error: false,
            forbidden_request_ids: &forbidden_unlinked,
        },
        cx,
    );

    ctx.any_win
        .update(cx, |_, win, cx| {
            let prev_mode = ctx.app_entity.update(cx, |app, cx| {
                let prev = app.surface_state.host_mode.mode;
                app.surface_state.host_mode.mode = HostMode::Quarantine;
                cx.notify();
                prev
            });
            let ro_stops =
                collect_swarm_card_tab_stops(win, &ctx.app_entity, cx);
            assert!(
                ro_stops.is_empty(),
                "read-only Quarantine mode must block swarm question card focus/interaction, found {}",
                ro_stops.len()
            );
            ctx.app_entity.update(cx, |app, cx| {
                app.surface_state.host_mode.mode = prev_mode;
                cx.notify();
            });
            win.refresh();
            win.draw(cx).clear();
        })
        .expect("verify read-only guard on live swarm question card");

    let keep_stops = ctx
        .any_win
        .update(cx, |_, win, cx| {
            collect_swarm_card_tab_stops(win, &ctx.app_entity, cx)
        })
        .expect("collect keep card tab stops");
    let (keep_opt0, keep_opt1, keep_submit) = ctx
        .app_entity
        .read_with(cx, |app, _| {
            let key = keep_meta.draft_key();
            assert!(
                app.swarm_question_drafts
                    .custom_toggle_focus_handle(&key, 0)
                    .is_none(),
                "choice AF decision must not render free-text custom toggle"
            );
            let opt0 = app
                .swarm_question_drafts
                .option_focus_handle(&key, 0, 0)
                .expect("keep opt0 focus");
            let opt1 = app
                .swarm_question_drafts
                .option_focus_handle(&key, 0, 1)
                .expect("keep opt1 focus");
            let submit = app
                .swarm_question_drafts
                .submit_focus_handle(&key)
                .expect("keep submit focus");
            let has_cancel = app
                .swarm_question_drafts
                .cancel_focus_handle(&key)
                .is_some();
            let expected_count = 2 + usize::from(has_cancel) + 1;
            assert_eq!(
                keep_stops.len(),
                expected_count,
                "unexpected tab stop count for choice decision card"
            );
            assert!(keep_stops.contains(&opt0));
            assert!(keep_stops.contains(&opt1));
            assert!(keep_stops.contains(&submit));
            (opt0, opt1, submit)
        })
        .expect("resolve keep card focus handles");

    ctx.any_win
        .update(cx, |_, win, cx| {
            focus_handle_via_tab(win, &keep_submit, "cfg-keep submit empty", cx);
            win.dispatch_keystroke(keystroke("enter", false), cx);
            win.refresh();
            win.draw(cx).clear();
        })
        .expect("dispatch empty submit on cfg-keep");

    ctx.app_entity
        .read_with(cx, |app, _| {
            assert!(
                !app.swarm_question_drafts
                    .is_in_flight(&q_run_s3, &keep_action_key),
                "empty submit must not mark cfg-keep in-flight"
            );
            assert!(
                find_linked_swarm_question_meta(app, &plan_q_id, 2, &keep_action_key).is_some(),
                "empty submit must keep cfg-keep open"
            );
        })
        .expect("assert empty submit blocked on cfg-keep");
    assert_eq!(read_act_records(&ctx.act_log).len(), 1);

    verify_swarm_question_card_controls(
        ctx.any_win,
        &ctx.app_entity,
        &SwarmQuestionControlCheck {
            meta: keep_meta,
            custom_open_qid: None,
            expect_error: true,
            forbidden_request_ids: &forbidden_unlinked,
        },
        cx,
    );

    ctx.any_win
        .update(cx, |_, win, cx| {
            focus_handle_via_tab(win, &keep_opt0, "cfg-keep opt0 유지", cx);
            win.dispatch_keystroke(keystroke("space", false), cx);
            win.refresh();
            win.draw(cx).clear();
            win.dispatch_keystroke(keystroke("down", false), cx);
            win.refresh();
            win.draw(cx).clear();
            assert_eq!(
                win.focused(cx).as_ref(),
                Some(&keep_opt1),
                "down arrow must move focus from 유지 to 변경"
            );
            win.dispatch_keystroke(keystroke("up", false), cx);
            win.refresh();
            win.draw(cx).clear();
            assert_eq!(
                win.focused(cx).as_ref(),
                Some(&keep_opt0),
                "up arrow must return focus to 유지"
            );
            focus_handle_via_tab(win, &keep_submit, "cfg-keep submit", cx);
            win.dispatch_keystroke(keystroke("enter", false), cx);
            win.dispatch_keystroke(keystroke("enter", false), cx);
            win.refresh();
            win.draw(cx).clear();
        })
        .expect("select 유지 and single-flight submit via GPUI keyboard routing");

    wait_for_ui(cx, "cfg-keep settled and cleared from swarm panel", |cx| {
        ctx.app_entity
            .read_with(cx, |app, _| {
                find_linked_swarm_question_meta(app, &plan_q_id, 2, &keep_action_key).is_none()
            })
            .unwrap_or(false)
    })
    .await;
    wait_for_af_decision_cleared_in_inbox(
        cx,
        &ctx.base_url,
        &ctx.token,
        &q_run_s3,
        &keep_action_key,
    )
    .await;

    let act_after_keep = read_act_records(&ctx.act_log);
    assert_eq!(
        act_after_keep.len(),
        2,
        "double-Enter submit must execute af decision answer exactly once: {act_after_keep:?}"
    );
    assert_act_record(&act_after_keep[1], &keep_expected_argv, None, "cfg-keep");

    let url_conflict = ctx.base_url.clone();
    let tok_conflict = ctx.token.clone();
    let proj_conflict = ctx.proj_a.clone();
    let run_conflict = q_run_s3.clone();
    let key_conflict = keep_action_key.clone();
    let (st_conflict, conflict_resp, st_raw_argv, raw_argv_resp) = cx
        .background_executor()
        .spawn(async move {
            let (st1, r1) = http_json(
                &url_conflict,
                "POST",
                "/api/af/act",
                &tok_conflict,
                Some(&json!({
                    "project": proj_conflict,
                    "run": run_conflict,
                    "op": "decide",
                    "index": 0,
                    "action_key": key_conflict,
                    "choice": "변경"
                })),
            );
            let (st2, r2) = http_json(
                &url_conflict,
                "POST",
                "/api/af/act",
                &tok_conflict,
                Some(&json!({
                    "project": proj_conflict,
                    "run": run_conflict,
                    "op": "decide",
                    "index": 0,
                    "action_key": key_conflict,
                    "choice": "유지",
                    "argv": ["decision", "answer"]
                })),
            );
            (st1, r1, st2, r2)
        })
        .await;
    assert_eq!(
        st_conflict, 409,
        "conflicting replay after AF settlement must return 409: {conflict_resp}"
    );
    assert_eq!(conflict_resp["error"]["code"], "action_unavailable");
    assert_eq!(
        st_raw_argv, 400,
        "client-supplied argv must be rejected with 400: {raw_argv_resp}"
    );
    assert_eq!(raw_argv_resp["error"]["code"], "invalid_request");
    assert_eq!(read_act_records(&ctx.act_log).len(), 2);

    let change_decision_id = "cfg-change";
    let change_action_key = af_choice_action_key(change_decision_id);
    let change_expected_argv = vec![
        "decision".to_string(),
        "answer".to_string(),
        "--worktree".to_string(),
        q_run_s3_wt.clone(),
        "--run".to_string(),
        q_run_s3.clone(),
        "--option".to_string(),
        "2".to_string(),
        "--if-unanswered".to_string(),
        "--".to_string(),
        change_decision_id.to_string(),
    ];
    write_q_board(
        vec![make_choice_decision_action(
            "설정 변경",
            "기존 설정을 유지할까요?",
            change_decision_id,
            &q_run_s3_wt,
            &q_run_s3,
            &[("유지", "keep"), ("변경", "change")],
        )],
        "req-af-s3-change",
    );
    let change_inbox_item = wait_for_open_af_decision_in_inbox(
        cx,
        &OpenAfDecisionSpec {
            base_url: &ctx.base_url,
            token: &ctx.token,
            project_id: &ctx.proj_a,
            expected_inbox_id: &q_s3_af_q0,
            expected_run_id: &q_run_s3,
            expected_decision_id: change_decision_id,
            expected_action_key: &change_action_key,
        },
    )
    .await;
    let change_decision =
        SwarmDecision::from_inbox(&change_inbox_item).expect("parse change SwarmDecision");
    assert_eq!(change_decision.action_key, change_action_key);
    assert!(!change_decision.prompt.allow_free_text);

    let url_bad_choice = ctx.base_url.clone();
    let tok_bad_choice = ctx.token.clone();
    let proj_bad_choice = ctx.proj_a.clone();
    let run_bad_choice = q_run_s3.clone();
    let key_bad_choice = change_action_key.clone();
    let (st_id_wire, resp_id_wire, st_text_on_choice, resp_text_on_choice) = cx
        .background_executor()
        .spawn(async move {
            let (st1, r1) = http_json(
                &url_bad_choice,
                "POST",
                "/api/af/act",
                &tok_bad_choice,
                Some(&json!({
                    "project": proj_bad_choice,
                    "run": run_bad_choice,
                    "op": "decide",
                    "index": 0,
                    "action_key": key_bad_choice,
                    "choice": "choice-1"
                })),
            );
            let (st2, r2) = http_json(
                &url_bad_choice,
                "POST",
                "/api/af/act",
                &tok_bad_choice,
                Some(&json!({
                    "project": proj_bad_choice,
                    "run": run_bad_choice,
                    "op": "decide",
                    "index": 0,
                    "action_key": key_bad_choice,
                    "text": "비허용 자유 입력"
                })),
            );
            (st1, r1, st2, r2)
        })
        .await;
    assert_eq!(
        st_id_wire, 409,
        "wire option id choice-1 instead of listed label must be rejected: {resp_id_wire}"
    );
    assert_eq!(resp_id_wire["error"]["code"], "action_unavailable");
    assert_eq!(
        st_text_on_choice, 400,
        "free text on choice action must be rejected: {resp_text_on_choice}"
    );
    assert_eq!(resp_text_on_choice["error"]["code"], "invalid_request");
    assert_eq!(read_act_records(&ctx.act_log).len(), 2);

    trigger_inspect_swarm_batch(cx, &ctx.app_entity, &plan_q_id);

    let change_metas = wait_for_swarm_questions_synced(
        cx,
        &ctx.app_entity,
        &SwarmQuestionSyncSpec {
            project_id: &ctx.proj_a,
            batch_id: &plan_q_id,
            expected_request_ids: &[change_action_key.as_str()],
            expected_unlinked_count: baseline_unlinked_count,
            label: "cfg-change AF decision linked to third slice",
        },
    )
    .await;
    let change_meta = &change_metas[0];
    assert_eq!(change_meta.session_id, q_run_s3);
    assert_eq!(change_meta.request_id, change_action_key);

    verify_swarm_question_card_controls(
        ctx.any_win,
        &ctx.app_entity,
        &SwarmQuestionControlCheck {
            meta: change_meta,
            custom_open_qid: None,
            expect_error: false,
            forbidden_request_ids: &forbidden_unlinked,
        },
        cx,
    );

    let change_stops = ctx
        .any_win
        .update(cx, |_, win, cx| {
            collect_swarm_card_tab_stops(win, &ctx.app_entity, cx)
        })
        .expect("collect change card tab stops");
    let (change_opt1, change_submit) = ctx
        .app_entity
        .read_with(cx, |app, _| {
            let key = change_meta.draft_key();
            let opt1 = app
                .swarm_question_drafts
                .option_focus_handle(&key, 0, 1)
                .expect("change opt1 focus");
            let submit = app
                .swarm_question_drafts
                .submit_focus_handle(&key)
                .expect("change submit focus");
            assert!(change_stops.contains(&opt1));
            assert!(change_stops.contains(&submit));
            (opt1, submit)
        })
        .expect("resolve change card focus handles");

    ctx.any_win
        .update(cx, |_, win, cx| {
            focus_handle_via_tab(win, &change_opt1, "cfg-change opt1 변경", cx);
            win.dispatch_keystroke(keystroke("enter", false), cx);
            win.refresh();
            win.draw(cx).clear();
            focus_handle_via_tab(win, &change_submit, "cfg-change submit", cx);
            win.dispatch_keystroke(keystroke("space", false), cx);
            win.refresh();
            win.draw(cx).clear();
        })
        .expect("select 변경 and submit via GPUI keyboard routing");

    wait_for_ui(
        cx,
        "cfg-change settled and cleared from swarm panel",
        |cx| {
            ctx.app_entity
                .read_with(cx, |app, _| {
                    find_linked_swarm_question_meta(app, &plan_q_id, 2, &change_action_key)
                        .is_none()
                })
                .unwrap_or(false)
        },
    )
    .await;
    wait_for_af_decision_cleared_in_inbox(
        cx,
        &ctx.base_url,
        &ctx.token,
        &q_run_s3,
        &change_action_key,
    )
    .await;

    let act_after_change = read_act_records(&ctx.act_log);
    assert_eq!(
        act_after_change.len(),
        3,
        "unexpected act_log after cfg-change: {act_after_change:?}"
    );
    assert_act_record(
        &act_after_change[2],
        &change_expected_argv,
        None,
        "cfg-change",
    );

    let custom_decision_id = "cfg-custom";
    let custom_expected_argv = make_text_decision_argv(&q_run_s3_wt, &q_run_s3, custom_decision_id);
    let custom_action_key = af_text_action_key(custom_decision_id, &custom_expected_argv);
    assert!(
        custom_action_key.len() > 256 && custom_action_key.len() <= MAX_SWARM_ACTION_KEY_LEN,
        "text decision action_key with actual worktree must exceed 256 bytes and fit MAX_SWARM_ACTION_KEY_LEN ({MAX_SWARM_ACTION_KEY_LEN}): len={}",
        custom_action_key.len()
    );
    write_q_board(
        vec![make_text_decision_action(
            "설정 변경",
            "기존 설정을 유지할까요?",
            custom_decision_id,
            &custom_expected_argv,
        )],
        "req-af-s3-custom",
    );
    let custom_inbox_item = wait_for_open_af_decision_in_inbox(
        cx,
        &OpenAfDecisionSpec {
            base_url: &ctx.base_url,
            token: &ctx.token,
            project_id: &ctx.proj_a,
            expected_inbox_id: &q_s3_af_q0,
            expected_run_id: &q_run_s3,
            expected_decision_id: custom_decision_id,
            expected_action_key: &custom_action_key,
        },
    )
    .await;
    let custom_decision =
        SwarmDecision::from_inbox(&custom_inbox_item).expect("parse custom SwarmDecision");
    assert_eq!(custom_decision.action_key, custom_action_key);
    assert_eq!(custom_decision.prompt.id, "decision");
    assert!(custom_decision.prompt.options.is_empty());
    assert!(custom_decision.prompt.allow_free_text);
    assert!(!custom_decision.prompt.multi_select);

    trigger_inspect_swarm_batch(cx, &ctx.app_entity, &plan_q_id);

    let custom_metas = wait_for_swarm_questions_synced(
        cx,
        &ctx.app_entity,
        &SwarmQuestionSyncSpec {
            project_id: &ctx.proj_a,
            batch_id: &plan_q_id,
            expected_request_ids: &[custom_action_key.as_str()],
            expected_unlinked_count: baseline_unlinked_count,
            label: "cfg-custom input:text AF decision linked to third slice",
        },
    )
    .await;
    let custom_meta = &custom_metas[0];
    assert_eq!(custom_meta.session_id, q_run_s3);
    assert_eq!(custom_meta.request_id, custom_action_key);
    assert_eq!(custom_meta.item_id, custom_action_key);
    assert_eq!(custom_meta.questions, vec![custom_decision.prompt.clone()]);

    resize_window_and_draw(
        cx,
        ctx.any_win,
        520.0,
        700.0,
        "resize narrow with live swarm input:text card",
    )
    .await;
    verify_swarm_question_card_controls(
        ctx.any_win,
        &ctx.app_entity,
        &SwarmQuestionControlCheck {
            meta: custom_meta,
            custom_open_qid: Some("decision"),
            expect_error: false,
            forbidden_request_ids: &forbidden_unlinked,
        },
        cx,
    );
    let narrow_custom_key = custom_meta.draft_key();
    let (narrow_custom_input, narrow_custom_submit) = ctx
        .app_entity
        .read_with(cx, |app, _| {
            assert!(
                app.swarm_question_drafts
                    .custom_toggle_focus_handle(&narrow_custom_key, 0)
                    .is_none(),
                "pure input:text swarm decision must not expose custom toggle at 520x700"
            );
            let input = app
                .swarm_question_drafts
                .custom_input_focus_handle(&narrow_custom_key, "decision")
                .cloned()
                .expect("narrow custom input focus handle");
            let submit = app
                .swarm_question_drafts
                .submit_focus_handle(&narrow_custom_key)
                .expect("narrow custom submit focus handle");
            (input, submit)
        })
        .expect("read narrow custom input and submit focus handles");
    #[cfg(feature = "gallery-observe")]
    let narrow_custom_input_id = element_id_name(session_question_custom_input_id(
        "swarm",
        &custom_meta.request_id,
        "decision",
    ));
    #[cfg(feature = "gallery-observe")]
    let narrow_custom_submit_id =
        element_id_name(session_question_submit_id("swarm", &custom_meta.request_id));
    ctx.any_win
        .update(cx, |_, win, cx| {
            win.blur();
            focus_handle_via_tab(
                win,
                &narrow_custom_input,
                "narrow cfg-custom text input",
                cx,
            );
            settle_and_assert_narrow_focus(
                win,
                &ctx.app_entity,
                &narrow_custom_input,
                #[cfg(feature = "gallery-observe")]
                &narrow_custom_input_id,
                "narrow cfg-custom text input",
                cx,
            );
            focus_handle_via_tab(win, &narrow_custom_submit, "narrow cfg-custom submit", cx);
            settle_and_assert_narrow_focus(
                win,
                &ctx.app_entity,
                &narrow_custom_submit,
                #[cfg(feature = "gallery-observe")]
                &narrow_custom_submit_id,
                "narrow cfg-custom submit",
                cx,
            );
        })
        .expect(
            "verify narrow 520x700 tab routing and focus settlement for custom input and submit",
        );
    resize_window_and_draw(
        cx,
        ctx.any_win,
        1440.0,
        1100.0,
        "restore wide viewport for custom answer interaction",
    )
    .await;

    let custom_key = custom_meta.draft_key();
    verify_swarm_question_card_controls(
        ctx.any_win,
        &ctx.app_entity,
        &SwarmQuestionControlCheck {
            meta: custom_meta,
            custom_open_qid: Some("decision"),
            expect_error: false,
            forbidden_request_ids: &forbidden_unlinked,
        },
        cx,
    );

    let custom_stops_open = ctx
        .any_win
        .update(cx, |_, win, cx| {
            collect_swarm_card_tab_stops(win, &ctx.app_entity, cx)
        })
        .expect("collect custom card tab stops with input open");
    let (custom_input_focus, custom_submit_focus) = ctx
        .app_entity
        .read_with(cx, |app, _| {
            assert!(
                app.swarm_question_drafts
                    .custom_toggle_focus_handle(&custom_key, 0)
                    .is_none(),
                "pure input:text swarm decision must not mount custom toggle"
            );
            assert!(
                app.swarm_question_drafts
                    .cancel_focus_handle(&custom_key)
                    .is_none(),
                "pure input:text swarm decision must not mount cancel control"
            );
            let input = app
                .swarm_question_drafts
                .custom_input_focus_handle(&custom_key, "decision")
                .cloned()
                .expect("custom input focus handle directly mounted");
            let submit = app
                .swarm_question_drafts
                .submit_focus_handle(&custom_key)
                .expect("custom submit focus handle");
            assert_eq!(
                custom_stops_open.len(),
                2,
                "pure input:text swarm decision must expose only input and submit tab stops"
            );
            assert!(custom_stops_open.contains(&input));
            assert!(custom_stops_open.contains(&submit));
            (input, submit)
        })
        .expect("resolve custom input and submit focus handles");

    ctx.any_win
        .update(cx, |_, win, cx| {
            focus_handle_via_tab(
                win,
                &custom_submit_focus,
                "cfg-custom submit with empty text",
                cx,
            );
            win.dispatch_keystroke(keystroke("enter", false), cx);
            win.refresh();
            win.draw(cx).clear();
        })
        .expect("attempt empty custom submit");
    assert_eq!(read_act_records(&ctx.act_log).len(), 3);

    verify_swarm_question_card_controls(
        ctx.any_win,
        &ctx.app_entity,
        &SwarmQuestionControlCheck {
            meta: custom_meta,
            custom_open_qid: Some("decision"),
            expect_error: true,
            forbidden_request_ids: &forbidden_unlinked,
        },
        cx,
    );

    let custom_line_one = "포트만 8080 유지";
    let custom_line_two = "로그 레벨은 유지";
    let expected_custom_text = format!("{custom_line_one}\n{custom_line_two}");

    ctx.any_win
        .update(cx, |_, win, cx| {
            focus_handle_via_tab(win, &custom_input_focus, "cfg-custom text input", cx);
            win.refresh();
            win.draw(cx).clear();
            for ch in custom_line_one.chars() {
                win.dispatch_keystroke(text_keystroke(ch), cx);
            }
            win.draw(cx).clear();
            win.dispatch_keystroke(keystroke("enter", false), cx);
            win.draw(cx).clear();
            for ch in custom_line_two.chars() {
                win.dispatch_keystroke(text_keystroke(ch), cx);
            }
            win.refresh();
            win.draw(cx).clear();
        })
        .expect("type multiline Korean custom answer before same-project refresh");

    ctx.app_entity
        .read_with(cx, |app, _| {
            let typed_draft = app
                .swarm_question_drafts
                .draft_for(&custom_key)
                .and_then(|d| d.per_question.get("decision"))
                .map(|q| q.custom_text.as_str());
            assert_eq!(
                typed_draft,
                Some(expected_custom_text.as_str()),
                "multiline custom draft must match typed text before same-project refresh"
            );
        })
        .expect("verify typed multiline draft before same-project refresh");
    assert_eq!(read_act_records(&ctx.act_log).len(), 3);

    let (prev_epoch, realtime_event) = ctx
        .app_entity
        .read_with(cx, |app, _| {
            assert_eq!(
                app.swarm_batches_state.active_project_id(),
                Some(ctx.proj_a.as_str()),
                "active project mismatch before SwarmBatchRealtime"
            );
            let batch = app
                .swarm_batches_state
                .visible_batches()
                .into_iter()
                .find(|b| b.batch_id == plan_q_id)
                .expect("active batch missing before SwarmBatchRealtime");
            assert_eq!(
                batch.slices.get(2).and_then(|s| s.trimmed_af_run_id()),
                Some(q_run_s3.as_str()),
                "third slice run mismatch before SwarmBatchRealtime"
            );
            let prev_epoch = app.swarm_batches_state.sync_epoch(&ctx.proj_a);
            let event = desk_protocol::SwarmBatchRealtimeEvent {
                action: "updated".to_string(),
                project_id: ctx.proj_a.clone(),
                batch_id: batch.batch_id.clone(),
                plan_sha: batch.plan_sha.clone(),
                state: batch.state,
                at: batch
                    .updated_at
                    .clone()
                    .unwrap_or_else(|| "2026-12-21T00:00:00Z".to_string()),
            };
            (prev_epoch, event)
        })
        .expect("capture pre-realtime epoch and active batch event");

    ctx.ui_tx
        .try_send(BackendMsg::SwarmBatchRealtime(realtime_event))
        .expect("deliver SwarmBatchRealtime on ui_tx");

    wait_for_ui_with_diag(
        cx,
        "same-project SwarmBatchRealtime refresh hydrated while preserving multiline custom draft",
        |cx| {
            ctx.app_entity
                .read_with(cx, |app, _| {
                    app.swarm_batches_state.active_project_id() == Some(ctx.proj_a.as_str())
                        && app.swarm_batches_state.sync_epoch(&ctx.proj_a) > prev_epoch
                        && !app.swarm_batches_state.is_loading()
                        && app.swarm_batches_state.load_error().is_none()
                        && app
                            .swarm_batches_state
                            .can_mutate(live_swarm_guard(app))
                            .is_ok()
                        && app.swarm_batches_state.selected_batch_id()
                            == Some(plan_q_id.as_str())
                        && find_linked_swarm_question_meta(
                            app,
                            &plan_q_id,
                            2,
                            &custom_action_key,
                        )
                        .is_some()
                })
                .unwrap_or(false)
        },
        |cx| {
            ctx.app_entity
                .read_with(cx, |app, _| {
                    let guard = live_swarm_guard(app);
                    let visible_states: Vec<String> = app
                        .swarm_batches_state
                        .visible_batches()
                        .iter()
                        .map(|b| format!("{}:{:?}", b.batch_id, b.state))
                        .collect();
                    let linked_custom_key = find_linked_swarm_question_meta(
                        app,
                        &plan_q_id,
                        2,
                        &custom_action_key,
                    )
                    .is_some();
                    let inbox_open_key = app.swarm_inbox_snapshot.iter().any(|it| {
                        it.kind == InboxItemKind::Question
                            && it.status == InboxItemStatus::Open
                            && SwarmDecision::from_inbox(it)
                                .is_some_and(|d| d.action_key == custom_action_key)
                    });
                    format!(
                        "prev_epoch={prev_epoch}, curr_epoch={}, is_loading={}, can_mutate={:?}, project_match={}, trusted={}, load_error={:?}, selected={:?}, target={}, visible_states=[{}], linked_custom_key={linked_custom_key}, inbox_open_key={inbox_open_key}, guard={guard:?}",
                        app.swarm_batches_state.sync_epoch(&ctx.proj_a),
                        app.swarm_batches_state.is_loading(),
                        app.swarm_batches_state.can_mutate(guard),
                        app.swarm_batches_state.active_project_id() == Some(ctx.proj_a.as_str()),
                        app.swarm_batches_state.has_trusted_batch_snapshot(),
                        app.swarm_batches_state.load_error(),
                        app.swarm_batches_state.selected_batch_id(),
                        plan_q_id,
                        visible_states.join(", "),
                    )
                })
                .unwrap_or_else(|_| "read_ok=false".to_string())
        },
    )
    .await;

    ctx.app_entity
        .read_with(cx, |app, _| {
            assert!(
                app.swarm_batches_state.sync_epoch(&ctx.proj_a) > prev_epoch,
                "SwarmBatchRealtime must advance sync epoch"
            );
        })
        .expect("verify sync epoch advanced after SwarmBatchRealtime");

    verify_swarm_question_card_controls(
        ctx.any_win,
        &ctx.app_entity,
        &SwarmQuestionControlCheck {
            meta: custom_meta,
            custom_open_qid: Some("decision"),
            expect_error: false,
            forbidden_request_ids: &forbidden_unlinked,
        },
        cx,
    );

    let retained_input_focus = ctx
        .app_entity
        .read_with(cx, |app, _| {
            let retained_draft = app
                .swarm_question_drafts
                .draft_for(&custom_key)
                .and_then(|d| d.per_question.get("decision"))
                .map(|q| q.custom_text.as_str());
            assert_eq!(
                retained_draft,
                Some(expected_custom_text.as_str()),
                "multiline custom draft must be preserved verbatim after same-project refresh hydration"
            );
            assert!(
                app.swarm_question_drafts
                    .custom_toggle_focus_handle(&custom_key, 0)
                    .is_none(),
                "pure input:text swarm decision must remain toggle-free after same-project refresh"
            );
            app.swarm_question_drafts
                .custom_input_focus_handle(&custom_key, "decision")
                .cloned()
                .expect("custom input focus handle preserved after same-project refresh")
        })
        .expect("verify retained multiline draft after same-project refresh");
    assert_eq!(read_act_records(&ctx.act_log).len(), 3);

    ctx.any_win
        .update(cx, |_, win, cx| {
            focus_handle_via_tab(
                win,
                &retained_input_focus,
                "cfg-custom retained text input for submit",
                cx,
            );
            win.refresh();
            win.draw(cx).clear();
            win.dispatch_keystroke(keystroke("enter", true), cx);
            win.refresh();
            win.draw(cx).clear();
        })
        .expect("submit retained multiline Korean custom answer via Cmd+Enter");

    wait_for_ui(
        cx,
        "cfg-custom settled and cleared from swarm panel",
        |cx| {
            ctx.app_entity
                .read_with(cx, |app, _| {
                    find_linked_swarm_question_meta(app, &plan_q_id, 2, &custom_action_key)
                        .is_none()
                })
                .unwrap_or(false)
        },
    )
    .await;
    wait_for_af_decision_cleared_in_inbox(
        cx,
        &ctx.base_url,
        &ctx.token,
        &q_run_s3,
        &custom_action_key,
    )
    .await;

    let act_after_custom = read_act_records(&ctx.act_log);
    assert_eq!(
        act_after_custom.len(),
        4,
        "unexpected act_log after cfg-custom: {act_after_custom:?}"
    );
    assert_act_record(
        &act_after_custom[3],
        &custom_expected_argv,
        Some(&expected_custom_text),
        "cfg-custom",
    );
    assert_eq!(act_after_custom[3]["worktree"], q_run_s3_wt.as_str());

    let multi_a_decision_id = "cfg-multi-a";
    let multi_b_decision_id = "cfg-multi-b";
    let multi_a_action_key = af_choice_action_key(multi_a_decision_id);
    let multi_b_action_key = af_choice_action_key(multi_b_decision_id);
    let multi_a_expected_argv = vec![
        "decision".to_string(),
        "answer".to_string(),
        "--worktree".to_string(),
        q_run_s3_wt.clone(),
        "--run".to_string(),
        q_run_s3.clone(),
        "--option".to_string(),
        "2".to_string(),
        "--if-unanswered".to_string(),
        "--".to_string(),
        multi_a_decision_id.to_string(),
    ];
    let multi_b_expected_argv = vec![
        "decision".to_string(),
        "answer".to_string(),
        "--worktree".to_string(),
        q_run_s3_wt.clone(),
        "--run".to_string(),
        q_run_s3.clone(),
        "--option".to_string(),
        "2".to_string(),
        "--if-unanswered".to_string(),
        "--".to_string(),
        multi_b_decision_id.to_string(),
    ];
    write_q_board(
        vec![
            make_choice_decision_action(
                "설정 변경",
                "기존 설정을 유지할까요?",
                multi_a_decision_id,
                &q_run_s3_wt,
                &q_run_s3,
                &[("유지", "keep"), ("변경", "change")],
            ),
            make_choice_decision_action(
                "배포 단계",
                "배포 단계를 선택해 주세요",
                multi_b_decision_id,
                &q_run_s3_wt,
                &q_run_s3,
                &[
                    ("즉시 배포", "now"),
                    ("검토 후 배포", "review"),
                    ("보류", "hold"),
                ],
            ),
        ],
        "req-af-s3-multi",
    );
    let _ = wait_for_open_af_decision_in_inbox(
        cx,
        &OpenAfDecisionSpec {
            base_url: &ctx.base_url,
            token: &ctx.token,
            project_id: &ctx.proj_a,
            expected_inbox_id: &q_s3_af_q0,
            expected_run_id: &q_run_s3,
            expected_decision_id: multi_a_decision_id,
            expected_action_key: &multi_a_action_key,
        },
    )
    .await;
    let _ = wait_for_open_af_decision_in_inbox(
        cx,
        &OpenAfDecisionSpec {
            base_url: &ctx.base_url,
            token: &ctx.token,
            project_id: &ctx.proj_a,
            expected_inbox_id: &q_s3_af_q1,
            expected_run_id: &q_run_s3,
            expected_decision_id: multi_b_decision_id,
            expected_action_key: &multi_b_action_key,
        },
    )
    .await;
    trigger_inspect_swarm_batch(cx, &ctx.app_entity, &plan_q_id);

    let multi_metas = wait_for_swarm_questions_synced(
        cx,
        &ctx.app_entity,
        &SwarmQuestionSyncSpec {
            project_id: &ctx.proj_a,
            batch_id: &plan_q_id,
            expected_request_ids: &[multi_a_action_key.as_str(), multi_b_action_key.as_str()],
            expected_unlinked_count: baseline_unlinked_count,
            label: "cfg-multi-a and cfg-multi-b both linked to third slice",
        },
    )
    .await;
    let multi_a_meta = &multi_metas[0];
    let multi_b_meta = &multi_metas[1];
    assert_eq!(multi_a_meta.session_id, q_run_s3);
    assert_eq!(multi_b_meta.session_id, q_run_s3);
    assert_ne!(multi_a_meta.request_id, multi_b_meta.request_id);
    assert_ne!(multi_a_meta.inbox_id, multi_b_meta.inbox_id);
    assert_ne!(multi_a_meta.item_id, multi_b_meta.item_id);
    ctx.app_entity
        .read_with(cx, |app, _| {
            assert_eq!(
                app.swarm_batches_state
                    .selected_decisions(&app.swarm_inbox_snapshot)
                    .len(),
                2
            );
        })
        .expect("verify 2 selected decisions for multi-question slice");

    verify_swarm_question_card_controls(
        ctx.any_win,
        &ctx.app_entity,
        &SwarmQuestionControlCheck {
            meta: multi_a_meta,
            custom_open_qid: None,
            expect_error: false,
            forbidden_request_ids: &forbidden_unlinked,
        },
        cx,
    );
    verify_swarm_question_card_controls(
        ctx.any_win,
        &ctx.app_entity,
        &SwarmQuestionControlCheck {
            meta: multi_b_meta,
            custom_open_qid: None,
            expect_error: false,
            forbidden_request_ids: &forbidden_unlinked,
        },
        cx,
    );

    let all_multi_stops = ctx
        .any_win
        .update(cx, |_, win, cx| {
            collect_swarm_card_tab_stops(win, &ctx.app_entity, cx)
        })
        .expect("collect all multi-question card tab stops");
    let (multi_b_opt1, multi_b_submit) = ctx
        .app_entity
        .read_with(cx, |app, _| {
            let key_a = multi_a_meta.draft_key();
            let key_b = multi_b_meta.draft_key();
            let a_opt0 = app
                .swarm_question_drafts
                .option_focus_handle(&key_a, 0, 0)
                .expect("multi_a opt0");
            let a_opt1 = app
                .swarm_question_drafts
                .option_focus_handle(&key_a, 0, 1)
                .expect("multi_a opt1");
            let a_submit = app
                .swarm_question_drafts
                .submit_focus_handle(&key_a)
                .expect("multi_a submit");
            let b_opt0 = app
                .swarm_question_drafts
                .option_focus_handle(&key_b, 0, 0)
                .expect("multi_b opt0");
            let b_opt1 = app
                .swarm_question_drafts
                .option_focus_handle(&key_b, 0, 1)
                .expect("multi_b opt1");
            let b_opt2 = app
                .swarm_question_drafts
                .option_focus_handle(&key_b, 0, 2)
                .expect("multi_b opt2");
            let b_submit = app
                .swarm_question_drafts
                .submit_focus_handle(&key_b)
                .expect("multi_b submit");
            for handle in [
                &a_opt0, &a_opt1, &a_submit, &b_opt0, &b_opt1, &b_opt2, &b_submit,
            ] {
                assert!(all_multi_stops.contains(handle));
            }
            assert_ne!(a_submit, b_submit);
            assert_ne!(a_opt1, b_opt1);
            (b_opt1, b_submit)
        })
        .expect("identify distinct multi-question card focus handles without list order");

    ctx.any_win
        .update(cx, |_, win, cx| {
            focus_handle_via_tab(win, &multi_b_opt1, "cfg-multi-b opt1 검토 후 배포", cx);
            win.dispatch_keystroke(keystroke("space", false), cx);
            win.refresh();
            win.draw(cx).clear();
            focus_handle_via_tab(win, &multi_b_submit, "cfg-multi-b submit", cx);
            win.dispatch_keystroke(keystroke("enter", false), cx);
            win.refresh();
            win.draw(cx).clear();
        })
        .expect("submit cfg-multi-b first via GPUI keyboard routing");

    wait_for_ui(
        cx,
        "cfg-multi-b cleared while cfg-multi-a stays open",
        |cx| {
            ctx.app_entity
                .read_with(cx, |app, _| {
                    let b_gone =
                        find_linked_swarm_question_meta(app, &plan_q_id, 2, &multi_b_action_key)
                            .is_none();
                    let a_open =
                        find_linked_swarm_question_meta(app, &plan_q_id, 2, &multi_a_action_key)
                            .is_some();
                    let guard = live_swarm_guard(app);
                    let presentations = app
                        .swarm_batches_state
                        .present_visible_batches(&app.swarm_inbox_snapshot, guard);
                    let slice_ok = presentations
                        .iter()
                        .find(|p| p.batch_id == plan_q_id)
                        .is_some_and(|p| {
                            p.slices[2].linked_questions.len() == 1
                                && p.slices[2].waiting_for_answer
                                && p.unlinked_open_project_questions == baseline_unlinked_count
                        });
                    b_gone && a_open && slice_ok
                })
                .unwrap_or(false)
        },
    )
    .await;
    wait_for_af_decision_cleared_in_inbox(
        cx,
        &ctx.base_url,
        &ctx.token,
        &q_run_s3,
        &multi_b_action_key,
    )
    .await;

    let act_after_multi_b = read_act_records(&ctx.act_log);
    assert_eq!(
        act_after_multi_b.len(),
        5,
        "unexpected act_log after cfg-multi-b: {act_after_multi_b:?}"
    );
    assert_act_record(
        &act_after_multi_b[4],
        &multi_b_expected_argv,
        None,
        "cfg-multi-b",
    );

    ctx.any_win
        .update(cx, |_, window, cx| {
            let focus = ctx
                .app_entity
                .read(cx)
                .task_pane
                .read(cx)
                .focus_handle
                .clone();
            focus.focus(window);
            window.draw(cx).clear();
            window.dispatch_action(Box::new(SelectNextProject), cx);
        })
        .expect("switch to proj_b while cfg-multi-a is open");

    wait_for_ui(
        cx,
        "proj_b active with no leaked swarm question cards",
        |cx| {
            ctx.app_entity
                .read_with(cx, |app, _| {
                    app.active_project_id.as_deref() == Some(ctx.proj_b.as_str())
                        && app.swarm_batches_state.active_project_id() == Some(ctx.proj_b.as_str())
                        && !app.swarm_batches_state.is_loading()
                        && app.swarm_batches_state.batches().is_empty()
                        && app
                            .swarm_batches_state
                            .selected_decisions(&app.swarm_inbox_snapshot)
                            .is_empty()
                })
                .unwrap_or(false)
        },
    )
    .await;

    ctx.any_win
        .update(cx, |_, window, cx| {
            let focus = ctx
                .app_entity
                .read(cx)
                .task_pane
                .read(cx)
                .focus_handle
                .clone();
            focus.focus(window);
            window.draw(cx).clear();
            window.dispatch_action(Box::new(SelectPrevProject), cx);
        })
        .expect("switch back to proj_a");

    let proj_a_restore_diag = |cx: &mut gpui::AsyncApp, expect_pm: bool| -> String {
        ctx.app_entity
            .read_with(cx, |app, _| {
                let primary_id = app
                    .projects
                    .iter()
                    .find(|p| p.id == ctx.proj_a)
                    .and_then(|p| p.primary_session_id.as_deref())
                    .filter(|id| !id.is_empty());
                let session_ok = if expect_pm {
                    app.active_session_id.as_deref() == Some(ctx.pm_session_id.as_str())
                } else {
                    primary_id.is_some() && app.active_session_id.as_deref() == primary_id
                };
                format!(
                    "mode={:?}/{:?}, proj_ok={}, session_ok={}, draft={}, swarm_proj_ok={}, loading={}, has_plan_q={}",
                    app.center_mode,
                    app.project_tab,
                    app.active_project_id.as_deref() == Some(ctx.proj_a.as_str()),
                    session_ok,
                    app.new_task_draft_mode,
                    app.swarm_batches_state.active_project_id() == Some(ctx.proj_a.as_str()),
                    app.swarm_batches_state.is_loading(),
                    app.swarm_batches_state
                        .visible_batches()
                        .iter()
                        .any(|b| b.batch_id == plan_q_id),
                )
            })
            .unwrap_or_else(|_| "read_failed".to_string())
    };

    wait_for_ui_with_diag(
        cx,
        "proj_a primary restored after project switch",
        |cx| {
            ctx.app_entity
                .read_with(cx, |app, _| {
                    let proj_a_primary_id = app
                        .projects
                        .iter()
                        .find(|p| p.id == ctx.proj_a)
                        .and_then(|p| p.primary_session_id.as_deref())
                        .filter(|id| !id.is_empty());
                    app.center_mode == CenterMode::Project
                        && app.project_tab == ProjectTab::Chat
                        && app.active_project_id.as_deref() == Some(ctx.proj_a.as_str())
                        && proj_a_primary_id.is_some()
                        && app.active_session_id.as_deref() == proj_a_primary_id
                        && !app.new_task_draft_mode
                        && app.swarm_batches_state.active_project_id() == Some(ctx.proj_a.as_str())
                        && !app.swarm_batches_state.is_loading()
                        && app
                            .swarm_batches_state
                            .visible_batches()
                            .iter()
                            .any(|b| b.batch_id == plan_q_id)
                })
                .unwrap_or(false)
        },
        |cx| proj_a_restore_diag(cx, false),
    )
    .await;

    ctx.app_entity
        .read_with(cx, |app, _| {
            assert_eq!(app.center_mode, CenterMode::Project);
            assert_eq!(app.project_tab, ProjectTab::Chat);
            assert_eq!(app.active_project_id.as_deref(), Some(ctx.proj_a.as_str()));
            assert!(!app.new_task_draft_mode);
            assert_eq!(
                app.swarm_batches_state.active_project_id(),
                Some(ctx.proj_a.as_str())
            );
            assert!(!app.swarm_batches_state.is_loading());
            assert!(
                app.swarm_batches_state
                    .visible_batches()
                    .iter()
                    .any(|b| b.batch_id == plan_q_id),
                "plan_q_id missing from proj_a visible batches after project switch"
            );
            let proj_a_entry = app
                .projects
                .iter()
                .find(|p| p.id == ctx.proj_a)
                .expect("proj_a present in app.projects after project switch");
            let proj_a_primary_id = proj_a_entry
                .primary_session_id
                .as_deref()
                .filter(|id| !id.is_empty())
                .expect("proj_a primary_session_id must be nonempty after project switch");
            assert_eq!(
                app.active_session_id.as_deref(),
                Some(proj_a_primary_id),
                "SelectPrevProject must activate current proj_a primary session"
            );
            assert!(
                proj_a_entry
                    .tasks
                    .iter()
                    .any(|t| t.session_id.as_deref() == Some(ctx.pm_session_id.as_str())),
                "proj_a must contain the existing PM task before explicit selection"
            );
            *app.pending_project_task_slot
                .lock()
                .expect("pending_project_task_slot") =
                Some((ctx.proj_a.clone(), Some(ctx.pm_session_id.clone())));
        })
        .expect("verify proj_a primary restore and select existing PM task");
    ctx.ui_tx
        .try_send(BackendMsg::SelectProject(ctx.proj_a.clone()))
        .expect("dispatch SelectProject for explicit PM task selection");

    wait_for_ui_with_diag(
        cx,
        "proj_a restored after project switch",
        |cx| {
            ctx.app_entity
                .read_with(cx, |app, _| {
                    app.center_mode == CenterMode::Project
                        && app.project_tab == ProjectTab::Chat
                        && app.active_project_id.as_deref() == Some(ctx.proj_a.as_str())
                        && app.active_session_id.as_deref() == Some(ctx.pm_session_id.as_str())
                        && !app.new_task_draft_mode
                        && app.swarm_batches_state.active_project_id() == Some(ctx.proj_a.as_str())
                        && !app.swarm_batches_state.is_loading()
                        && app
                            .swarm_batches_state
                            .visible_batches()
                            .iter()
                            .any(|b| b.batch_id == plan_q_id)
                })
                .unwrap_or(false)
        },
        |cx| proj_a_restore_diag(cx, true),
    )
    .await;

    ctx.app_entity
        .update(cx, |app, cx| {
            app.swarm_batches_state.select_batch(&plan_q_id);
            cx.notify();
        })
        .expect("reselect plan_q_id after project switch");
    trigger_inspect_swarm_batch(cx, &ctx.app_entity, &plan_q_id);

    wait_for_ui(cx, "plan_q_id reselected with cfg-multi-a open", |cx| {
        ctx.app_entity
            .read_with(cx, |app, _| {
                app.swarm_batches_state.selected_batch_id() == Some(plan_q_id.as_str())
                    && find_linked_swarm_question_meta(app, &plan_q_id, 2, &multi_a_action_key)
                        .is_some()
            })
            .unwrap_or(false)
    })
    .await;

    let remaining_stops = ctx
        .any_win
        .update(cx, |_, win, cx| {
            collect_swarm_card_tab_stops(win, &ctx.app_entity, cx)
        })
        .expect("collect cfg-multi-a tab stops after project switch");
    let (multi_a_opt1, multi_a_submit) = ctx
        .app_entity
        .read_with(cx, |app, _| {
            let key_a = multi_a_meta.draft_key();
            let opt1 = app
                .swarm_question_drafts
                .option_focus_handle(&key_a, 0, 1)
                .expect("multi_a opt1 after project switch");
            let submit = app
                .swarm_question_drafts
                .submit_focus_handle(&key_a)
                .expect("multi_a submit after project switch");
            let has_cancel = app
                .swarm_question_drafts
                .cancel_focus_handle(&key_a)
                .is_some();
            assert_eq!(remaining_stops.len(), 2 + usize::from(has_cancel) + 1);
            assert!(remaining_stops.contains(&opt1));
            assert!(remaining_stops.contains(&submit));
            (opt1, submit)
        })
        .expect("resolve cfg-multi-a focus handles after project switch");

    ctx.any_win
        .update(cx, |_, win, cx| {
            focus_handle_via_tab(win, &multi_a_opt1, "cfg-multi-a opt1 변경", cx);
            win.dispatch_keystroke(keystroke("space", false), cx);
            win.refresh();
            win.draw(cx).clear();
            focus_handle_via_tab(win, &multi_a_submit, "cfg-multi-a submit", cx);
            win.dispatch_keystroke(keystroke("enter", false), cx);
            win.refresh();
            win.draw(cx).clear();
        })
        .expect("submit cfg-multi-a via GPUI keyboard routing");

    wait_for_ui(
        cx,
        "cfg-multi-a cleared and third slice linked questions empty",
        |cx| {
            ctx.app_entity
                .read_with(cx, |app, _| {
                    let a_gone =
                        find_linked_swarm_question_meta(app, &plan_q_id, 2, &multi_a_action_key)
                            .is_none();
                    let guard = live_swarm_guard(app);
                    let presentations = app
                        .swarm_batches_state
                        .present_visible_batches(&app.swarm_inbox_snapshot, guard);
                    let slice_clear = presentations
                        .iter()
                        .find(|p| p.batch_id == plan_q_id)
                        .is_some_and(|p| {
                            p.slices[2].linked_questions.is_empty()
                                && !p.slices[2].waiting_for_answer
                                && p.slices[2].badge.label == "진행 중"
                                && p.unlinked_open_project_questions == baseline_unlinked_count
                        });
                    a_gone && slice_clear
                })
                .unwrap_or(false)
        },
    )
    .await;
    wait_for_af_decision_cleared_in_inbox(
        cx,
        &ctx.base_url,
        &ctx.token,
        &q_run_s3,
        &multi_a_action_key,
    )
    .await;

    let act_after_multi_a = read_act_records(&ctx.act_log);
    assert_eq!(
        act_after_multi_a.len(),
        6,
        "unexpected act_log after cfg-multi-a: {act_after_multi_a:?}"
    );
    assert_act_record(
        &act_after_multi_a[5],
        &multi_a_expected_argv,
        None,
        "cfg-multi-a",
    );

    verify_no_swarm_question_controls(
        ctx.any_win,
        &ctx.app_entity,
        &plan_q_id,
        &forbidden_unlinked,
        cx,
    );

    let rt_verify = Arc::clone(&ctx.runtime);
    let url_verify = ctx.base_url.clone();
    let tok_verify = ctx.token.clone();
    let proj_a_verify = ctx.proj_a.clone();
    let proj_b_verify = ctx.proj_b.clone();
    let plan_verify = plan_q_id.clone();
    let run1_verify = q_run_s1.clone();
    let run3_verify = q_run_s3.clone();
    let multi_a_key_verify = multi_a_action_key.clone();
    let sid_s1_verify = sid_s1_control.clone();
    let sid_unlinked_verify = sid_unlinked_other.clone();
    let sid_forged_verify = sid_forged_af_run.clone();
    let (
        final_detail,
        st_cross,
        cross_resp,
        st_stale_act,
        stale_act_resp,
        st_done_act,
        done_act_resp,
        st_wrong_proj_act,
        wrong_proj_act_resp,
        s1_snap,
        open_inbox,
    ) = cx
        .background_executor()
        .spawn(async move {
            let cfg = DeskConfig::new(url_verify.clone(), tok_verify.clone())
                .expect("verify client config");
            let client = DeskClient::new(cfg).expect("verify client");
            let detail = rt_verify
                .block_on(client.inspect_swarm_batch(&proj_a_verify, &plan_verify))
                .expect("final inspect plan_q_id");
            let (st_cross, cross_resp) = http_json(
                &url_verify,
                "POST",
                &format!("/api/sessions/{sid_s1_verify}/respond"),
                &tok_verify,
                Some(&json!({
                    "requestId": "req-unlinked-other",
                    "response": {
                        "kind": "answer",
                        "answers": { "q0": ["q0_o0"] }
                    }
                })),
            );
            let (st_stale_act, stale_act_resp) = http_json(
                &url_verify,
                "POST",
                "/api/af/act",
                &tok_verify,
                Some(&json!({
                    "project": proj_a_verify,
                    "run": run3_verify,
                    "op": "decide",
                    "index": 0,
                    "action_key": multi_a_key_verify,
                    "choice": "유지"
                })),
            );
            let (st_done_act, done_act_resp) = http_json(
                &url_verify,
                "POST",
                "/api/af/act",
                &tok_verify,
                Some(&json!({
                    "project": proj_a_verify,
                    "run": run1_verify,
                    "op": "decide",
                    "index": 0,
                    "action_key": multi_a_key_verify,
                    "choice": "유지"
                })),
            );
            let (st_wrong_proj_act, wrong_proj_act_resp) = http_json(
                &url_verify,
                "POST",
                "/api/af/act",
                &tok_verify,
                Some(&json!({
                    "project": proj_b_verify,
                    "run": run3_verify,
                    "op": "decide",
                    "index": 0,
                    "action_key": multi_a_key_verify,
                    "choice": "유지"
                })),
            );
            let (st_s1, s1_snap) = http_json(
                &url_verify,
                "GET",
                &format!("/api/sessions/{sid_s1_verify}"),
                &tok_verify,
                None,
            );
            assert_eq!(st_s1, 200, "GET control session failed: {s1_snap}");
            let (st_inbox, open_inbox) = http_json(
                &url_verify,
                "GET",
                "/api/inbox?status=open",
                &tok_verify,
                None,
            );
            assert_eq!(st_inbox, 200, "GET open inbox failed: {open_inbox}");
            (
                detail,
                st_cross,
                cross_resp,
                st_stale_act,
                stale_act_resp,
                st_done_act,
                done_act_resp,
                st_wrong_proj_act,
                wrong_proj_act_resp,
                s1_snap,
                open_inbox,
            )
        })
        .await;

    assert_eq!(
        st_cross, 404,
        "cross-session respond must fail closed: {cross_resp}"
    );
    assert_eq!(cross_resp["error"]["code"], "request_not_found");
    assert_eq!(
        st_stale_act, 409,
        "stale settled AF decision must fail closed: {stale_act_resp}"
    );
    assert_eq!(stale_act_resp["error"]["code"], "action_unavailable");
    assert_eq!(
        st_done_act, 409,
        "done slice AF decision must fail closed: {done_act_resp}"
    );
    assert_eq!(done_act_resp["error"]["code"], "action_unavailable");
    assert_eq!(
        st_wrong_proj_act, 409,
        "cross-project AF decision must fail closed: {wrong_proj_act_resp}"
    );
    assert_eq!(wrong_proj_act_resp["error"]["code"], "action_unavailable");

    assert_eq!(final_detail.slices[0].status, SwarmBatchSliceStatus::Done);
    assert_eq!(
        final_detail.slices[0].trimmed_af_run_id(),
        Some(q_run_s1.as_str())
    );
    assert_eq!(final_detail.slices[0].attempt_count, 1);
    assert_eq!(
        final_detail.slices[1].status,
        SwarmBatchSliceStatus::Running
    );
    assert_eq!(
        final_detail.slices[1].trimmed_af_run_id(),
        Some(q_run_s2.as_str())
    );
    assert_eq!(final_detail.slices[1].attempt_count, 1);
    assert_eq!(
        final_detail.slices[2].status,
        SwarmBatchSliceStatus::Running
    );
    assert_eq!(
        final_detail.slices[2].trimmed_af_run_id(),
        Some(q_run_s3.as_str())
    );
    assert_eq!(final_detail.slices[2].attempt_count, 1);
    if let Some(scope) = final_detail.scope.as_ref() {
        assert!(!scope.completion_withheld);
        assert!(scope.conflicts.is_empty());
        assert!(scope.scope_drift.is_empty());
    }
    assert_eq!(read_log_lines(&ctx.start_log).len(), 7);
    let final_act_records = read_act_records(&ctx.act_log);
    assert_eq!(final_act_records.len(), 6);
    assert!(
        final_act_records
            .iter()
            .all(|r| r["human"] == true && r["af_human_surface"] == "1"),
        "every af decision invocation must carry AF_HUMAN_SURFACE=1: {final_act_records:?}"
    );
    assert!(
        s1_snap["turns"].as_array().is_some_and(Vec::is_empty),
        "other task control session must remain untouched: {s1_snap}"
    );
    let open_items = open_inbox
        .as_array()
        .expect("open inbox response must be JSON array");
    assert!(
        open_items.iter().any(|it| it["id"] == obsolete_af_q_id),
        "obsolete attempt AF board question {obsolete_af_q_id} must remain open and untouched"
    );
    assert!(
        open_items.iter().any(|it| it["id"] == proj_b_af_q_id),
        "project B AF board question {proj_b_af_q_id} must remain open and untouched"
    );
    assert!(
        open_items.iter().any(|it| {
            it["sessionId"] == sid_unlinked_verify && it["requestId"] == "req-unlinked-other"
        }),
        "unlinked non-slice session question req-unlinked-other must remain open and untouched"
    );
    assert!(
        open_items.iter().any(|it| {
            it["sessionId"] == sid_forged_verify && it["requestId"] == "req-forged-af-run"
        }),
        "forged startMeta.af_run question req-forged-af-run must remain open and untouched"
    );

    let completed_cards_a = json!([
        {
            "key": obsolete_card_key,
            "origin": obsolete_card_key,
            "title": "이전 시도 확인",
            "provider": "claude",
            "host": "host-1",
            "request_id": "req-af-obsolete-attempt",
            "run": ctx.prev_run_s2,
            "card_state": "NEEDS_YOU"
        }
    ]);
    let completed_runs_a = json!([
        {
            "run": ctx.prev_run_s1,
            "desired": "done",
            "card_state": "done",
            "waiting": { "kind": "none" },
            "provider": "claude",
            "model_observed": "claude-sonnet-4-5",
            "worktree": prev_run_s1_wt
        },
        {
            "run": ctx.prev_run_s2,
            "desired": "paused",
            "card_state": "NEEDS_YOU",
            "provider": "claude",
            "model_observed": "claude-sonnet-4-5",
            "worktree": prev_run_s2_wt,
            "waiting": { "kind": "human", "since": 1_797_811_350 },
            "actions": [make_choice_decision_action(
                "이전 시도 확인",
                "폐기된 시도의 설정을 유지할까요?",
                obsolete_decision_id,
                &prev_run_s2_wt,
                &ctx.prev_run_s2,
                &[("유지", "keep"), ("변경", "change")],
            )]
        },
        {
            "run": ctx.prev_retried_run_id,
            "desired": "live",
            "card_state": "running",
            "waiting": { "kind": "none" },
            "provider": "claude",
            "model_observed": "claude-sonnet-4-5",
            "worktree": prev_retried_wt
        },
        {
            "run": ctx.prev_run_s3,
            "desired": "aborted",
            "card_state": "aborted",
            "waiting": { "kind": "none" },
            "provider": "claude",
            "model_observed": "claude-sonnet-4-5",
            "worktree": prev_run_s3_wt
        },
        {
            "run": q_run_s1,
            "desired": "done",
            "card_state": "done",
            "waiting": { "kind": "none" },
            "provider": "claude",
            "model_observed": "claude-sonnet-4-5",
            "worktree": q_run_s1_wt
        },
        {
            "run": q_run_s2,
            "desired": "done",
            "card_state": "done",
            "waiting": { "kind": "none" },
            "provider": "claude",
            "model_observed": "claude-sonnet-4-5",
            "worktree": q_run_s2_wt
        },
        {
            "run": q_run_s3,
            "desired": "done",
            "card_state": "done",
            "waiting": { "kind": "none" },
            "provider": "claude",
            "model_observed": "claude-sonnet-4-5",
            "worktree": q_run_s3_wt
        }
    ]);
    let completed_cards_b = json!([
        {
            "key": proj_b_card_key,
            "origin": proj_b_card_key,
            "title": "프로젝트 B 설정",
            "provider": "claude",
            "host": "host-1",
            "request_id": "req-af-proj-b-other",
            "run": proj_b_run_id,
            "card_state": "NEEDS_YOU"
        }
    ]);
    let completed_runs_b = json!([
        {
            "run": proj_b_run_id,
            "desired": "paused",
            "card_state": "NEEDS_YOU",
            "provider": "claude",
            "model_observed": "claude-sonnet-4-5",
            "worktree": proj_b_run_wt,
            "waiting": { "kind": "human", "since": 1_797_811_410 },
            "actions": [make_choice_decision_action(
                "프로젝트 B 설정",
                "프로젝트 B 구성을 유지할까요?",
                proj_b_decision_id,
                &proj_b_run_wt,
                proj_b_run_id,
                &[("유지", "keep"), ("변경", "change")],
            )]
        }
    ]);
    write_board_state_with_projects(
        &ctx.board_file,
        &ctx.board_seq_file,
        &ctx.server_data_dir,
        &[
            BoardProjectFixture {
                id: &ctx.proj_a,
                repo_dir: &ctx.repo_a,
                cards: completed_cards_a,
                runs: completed_runs_a,
            },
            BoardProjectFixture {
                id: &ctx.proj_b,
                repo_dir: &ctx.repo_b,
                cards: completed_cards_b,
                runs: completed_runs_b,
            },
        ],
    );

    ctx.app_entity
        .update(cx, |app, cx| {
            let (pid, project_gen, epoch) = app
                .swarm_batches_state
                .begin_refresh_active()
                .expect("begin refresh for completed plan_q_id");
            app.backend.load_swarm_batches(pid, project_gen, epoch);
            cx.notify();
        })
        .expect("refresh swarm batches for completed plan_q_id");

    wait_for_ui_with_diag(
        cx,
        "plan_q_id transitioned to Completed on DeskApp from real server",
        |cx| {
            ctx.app_entity
                .read_with(cx, |app, _| {
                    app.swarm_batches_state.active_project_id() == Some(ctx.proj_a.as_str())
                        && !app.swarm_batches_state.is_loading()
                        && app.swarm_batches_state.load_error().is_none()
                        && app.swarm_batches_state.selected_batch_id()
                            == Some(plan_q_id.as_str())
                        && app.swarm_batches_state.visible_batches().iter().any(|b| {
                            b.batch_id == plan_q_id && b.state == SwarmBatchState::Completed
                        })
                })
                .unwrap_or(false)
        },
        |cx| {
            ctx.app_entity
                .read_with(cx, |app, _| {
                    let summary: Vec<String> = app
                        .swarm_batches_state
                        .visible_batches()
                        .iter()
                        .map(|b| format_batch_diagnostics(b))
                        .collect();
                    format!(
                        "active_project={:?}, selected={:?}, loading={}, load_error={:?}, visible=[{}]",
                        app.swarm_batches_state.active_project_id(),
                        app.swarm_batches_state.selected_batch_id(),
                        app.swarm_batches_state.is_loading(),
                        app.swarm_batches_state.load_error(),
                        summary.join(" | "),
                    )
                })
                .unwrap_or_else(|_| "read_ok=false".to_string())
        },
    )
    .await;

    ctx.any_win
        .update(cx, |_, window, cx| {
            window.draw(cx).clear();
        })
        .expect("draw DeskApp with Completed plan_q_id");

    ctx.app_entity
        .read_with(cx, |app, _| {
            let visible = app.swarm_batches_state.visible_batches();
            let completed_batch = visible
                .iter()
                .copied()
                .find(|b| b.batch_id == plan_q_id)
                .expect("completed plan_q_id visible on DeskApp");
            assert_eq!(
                completed_batch.state,
                SwarmBatchState::Completed,
                "completed batch state mismatch: {}",
                format_batch_diagnostics(completed_batch)
            );
            assert_eq!(completed_batch.slices.len(), 3);
            assert_eq!(
                completed_batch.slices[0].trimmed_af_run_id(),
                Some(q_run_s1.as_str())
            );
            assert_eq!(
                completed_batch.slices[1].trimmed_af_run_id(),
                Some(q_run_s2.as_str())
            );
            assert_eq!(
                completed_batch.slices[2].trimmed_af_run_id(),
                Some(q_run_s3.as_str())
            );
            for slice in &completed_batch.slices {
                assert_eq!(slice.status, SwarmBatchSliceStatus::Done);
                assert_eq!(slice.included_in_integration, Some(true));
                assert!(!slice.retryable);
            }
            let integration = completed_batch
                .integration
                .as_ref()
                .expect("completed batch integration payload");
            assert!(integration.ready);
            assert!(!integration.completion_withheld);
            let expected_included: BTreeSet<&str> = completed_batch
                .slices
                .iter()
                .map(|s| s.slice_id.as_str())
                .collect();
            let actual_included: BTreeSet<&str> = integration
                .included_slice_ids
                .iter()
                .map(String::as_str)
                .collect();
            assert_eq!(actual_included, expected_included);
            assert!(integration.excluded_cancelled_slice_ids.is_empty());
            assert!(integration.running_slice_ids.is_empty());
            assert!(integration.failed_slice_ids.is_empty());
            assert!(integration.unknown_slice_ids.is_empty());
            if let Some(scope) = completed_batch.scope.as_ref() {
                assert!(!scope.completion_withheld);
                assert!(scope.conflicts.is_empty());
                assert!(scope.scope_drift.is_empty());
                assert!(scope.degraded.is_none());
            }

            let guard = live_swarm_guard(app);
            let presentations = app
                .swarm_batches_state
                .present_visible_batches(&app.swarm_inbox_snapshot, guard);
            let completed_pres = presentations
                .iter()
                .find(|p| p.batch_id == plan_q_id)
                .expect("completed plan_q_id presentation on DeskApp");
            assert_eq!(completed_pres.state, SwarmBatchState::Completed);
            assert!(completed_pres.integration_ready);
            assert_eq!(completed_pres.title, "묶음 통합 준비 완료");
            assert_eq!(completed_pres.badge.glyph, "✓");
            assert_eq!(completed_pres.badge.label, "통합 가능");
            assert_eq!(completed_pres.integration_label, "통합 가능");
            assert!(completed_pres.completion_withheld_reason.is_none());
            assert!(!completed_pres.is_proposed);
            assert!(!completed_pres.can_approve);
            assert!(!completed_pres.can_reject);
            assert!(completed_pres.bulk_retry_refs.is_empty());
            assert!(completed_pres.selected_retry_refs.is_empty());
            assert_eq!(completed_pres.excluded_cancelled_count, 0);
            assert_eq!(completed_pres.unknown_count, 0);
            assert_eq!(completed_pres.slices.len(), 3);
            for slice in &completed_pres.slices {
                assert_eq!(slice.badge.glyph, "✓");
                assert_eq!(slice.badge.label, "완료");
                assert_ne!(slice.badge.label, completed_pres.badge.label);
                assert_ne!(slice.badge.label, completed_pres.integration_label);
                assert!(!slice.waiting_for_answer);
                assert!(!slice.retryable);
                assert!(slice.linked_questions.is_empty());
            }
            assert!(presentations.iter().any(|p| {
                p.batch_id != plan_q_id
                    && p.state == SwarmBatchState::Active
                    && !p.integration_ready
            }));
            assert!(
                app.swarm_batches_state
                    .selected_decisions(&app.swarm_inbox_snapshot)
                    .is_empty()
            );
        })
        .expect(
            "verify Completed plan_q_id integration readiness and per-run vs batch labels on DeskApp",
        );
    assert_eq!(read_log_lines(&ctx.start_log).len(), 7);
    assert_eq!(read_act_records(&ctx.act_log).len(), 6);
    approve_a_plan_with_a_workflow(cx, &ctx).await;
    open_the_environment_of_the_blocked_project(cx, &ctx).await;
}

async fn open_the_environment_of_the_blocked_project(
    cx: &mut gpui::AsyncApp,
    ctx: &SwarmQuestionJourneyContext,
) {
    let started_before = read_log_lines(&ctx.start_log).len();
    finish_live_runs(&ctx.board_file, &ctx.board_seq_file);
    let runtime = Arc::clone(&ctx.runtime);
    let config = DeskConfig::new(ctx.base_url.clone(), ctx.token.clone())
        .expect("blocked plan client config");
    let logs_dir = ctx.logs_dir.clone();
    let pm_session_id = ctx.pm_session_id.clone();
    let (batch_id, plan_sha) = cx
        .background_executor()
        .spawn(async move {
            let client = DeskClient::new(config).expect("blocked plan client");
            wait_until_server_counts_no_live_run(&runtime, &client, &logs_dir, &pm_session_id);
            propose_plan_for_scenario(
                &runtime,
                &client,
                &logs_dir,
                &pm_session_id,
                "propose_work_tasks",
                "propose two development tasks",
                2,
            )
        })
        .await;
    resize_window_and_draw(
        cx,
        ctx.any_win,
        1440.0,
        1100.0,
        "show the plan and the work tasks side by side",
    )
    .await;
    refresh_plans(cx, ctx);
    wait_for_ui(cx, "DeskApp warns about the plan before approval", |cx| {
        ctx.app_entity
            .read_with(cx, |app, _| {
                !app.swarm_batches_state.is_loading()
                    && app
                        .swarm_batches_state
                        .visible_batches()
                        .iter()
                        .any(|batch| {
                            batch.batch_id == batch_id
                                && batch.state == SwarmBatchState::Proposed
                                && batch.warnings.iter().any(|warning| {
                                    warning.code == "worker_permission"
                                        && warning.unblock.as_deref() == Some("project_permission")
                                })
                        })
            })
            .unwrap_or(false)
    })
    .await;
    ctx.app_entity
        .update(cx, |app, cx| {
            app.swarm_batches_state.select_batch(&batch_id);
            cx.notify();
        })
        .expect("select the blocked plan");
    press_unblock(cx, ctx, "swarm-batch-unblock-0", |app| {
        app.swarm_batches_state.active_project_id()
    })
    .await;

    ctx.app_entity
        .update(cx, |app, cx| {
            app.decide_swarm_plan(&batch_id, &plan_sha, SwarmBatchDecisionAction::Approve, cx);
        })
        .expect("approve the blocked plan from DeskApp");
    let mut blocked_task = None;
    wait_for_ui_with_diag(
        cx,
        "DeskApp shows the approved tasks as blocked",
        |cx| {
            blocked_task = ctx
                .app_entity
                .read_with(cx, |app, _| {
                    let list = app.pm_work_tasks_state.list.as_ref()?;
                    let blocked: Vec<_> = list
                        .tasks
                        .iter()
                        .filter(|task| {
                            task.reason.as_deref() == Some("worker_permission")
                                && task.unblock.as_deref() == Some("project_permission")
                        })
                        .collect();
                    (blocked.len() == 2).then(|| blocked[0].id.clone())
                })
                .ok()
                .flatten();
            blocked_task.is_some()
        },
        |cx| {
            ctx.app_entity
                .read_with(cx, |app, _| {
                    format!(
                        "tasks={:?} error={:?} notice={:?}",
                        app.pm_work_tasks_state.list,
                        app.pm_work_tasks_state.error,
                        app.swarm_batches_state
                            .action_notice()
                            .map(|notice| &notice.message)
                    )
                })
                .unwrap_or_default()
        },
    )
    .await;
    let blocked_task = blocked_task.expect("blocked task id");
    press_unblock(
        cx,
        ctx,
        &format!("pm-work-task-unblock-{blocked_task}"),
        |app| app.pm_work_tasks_state.project_id.as_deref(),
    )
    .await;
    assert_eq!(
        read_log_lines(&ctx.start_log).len(),
        started_before,
        "a task without permission must not call af start"
    );
}

fn refresh_plans(cx: &mut gpui::AsyncApp, ctx: &SwarmQuestionJourneyContext) {
    ctx.app_entity
        .update(cx, |app, cx| {
            let (project_id, generation, epoch) = app
                .swarm_batches_state
                .begin_refresh_active()
                .expect("begin refresh of the plans");
            app.backend
                .load_swarm_batches(project_id, generation, epoch);
            cx.notify();
        })
        .expect("refresh plans in DeskApp");
}

async fn press_unblock(
    cx: &mut gpui::AsyncApp,
    ctx: &SwarmQuestionJourneyContext,
    button: &str,
    shown_project: fn(&DeskApp) -> Option<&str>,
) {
    ctx.app_entity
        .update(cx, |app, cx| {
            assert_eq!(shown_project(app), Some(ctx.proj_a.as_str()), "{button}");
            app.settings_pane.update(cx, |pane, cx| {
                pane.select_project(Some(ctx.proj_b.clone()), cx);
            });
        })
        .expect("leave the other project selected in settings");
    ctx.any_win
        .update(cx, |_, window, cx| {
            #[cfg(feature = "gallery-observe")]
            click_observed(window, button, cx);
            #[cfg(not(feature = "gallery-observe"))]
            {
                window.draw(cx).clear();
                let press = ctx.app_entity.update(cx, |app, cx| {
                    DeskApp::unblock_action(shown_project(app).map(str::to_owned), cx)
                });
                press("project_permission".to_string(), window, cx);
            }
        })
        .expect("press the unblock button");
    wait_for_ui(cx, "the environment of the blocked project opens", |cx| {
        ctx.app_entity
            .read_with(cx, |app, cx| {
                app.settings_open
                    && app.settings_page == SettingsPage::Native(SettingsTab::Environment)
                    && app.settings_pane.read(cx).selected_project_id.as_deref()
                        == Some(ctx.proj_a.as_str())
            })
            .unwrap_or(false)
    })
    .await;
    ctx.any_win
        .update(cx, |_, window, cx| {
            ctx.app_entity.update(cx, |app, cx| {
                app.close_settings_overlay(Some(window), cx);
            });
            window.draw(cx).clear();
        })
        .expect("close settings");
}

#[cfg(feature = "gallery-observe")]
fn scroll_to_observed(window: &mut Window, id: &str, cx: &mut App) -> gpui::Point<gpui::Pixels> {
    for _ in 0..8 {
        window.refresh();
        window.observe_begin();
        window.draw(cx).clear();
        let nodes = window.observe_take();
        let node = nodes
            .iter()
            .find(|node| node.id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("{id} is not on the screen"));
        let (target, view) = (node.bounds.center(), node.clip);
        if target.y > view.top() && target.y < view.bottom() {
            return target;
        }
        window.observe_dispatch_event(
            gpui::PlatformInput::ScrollWheel(gpui::ScrollWheelEvent {
                position: view.center(),
                delta: gpui::ScrollDelta::Pixels(point(px(0.0), view.center().y - target.y)),
                modifiers: Modifiers::default(),
                touch_phase: gpui::TouchPhase::Moved,
            }),
            cx,
        );
    }
    panic!("{id} never scrolled into view");
}

#[cfg(feature = "gallery-observe")]
fn click_observed(window: &mut Window, id: &str, cx: &mut App) {
    let position = scroll_to_observed(window, id, cx);
    window.observe_dispatch_event(
        gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
            button: gpui::MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }),
        cx,
    );
    window.observe_dispatch_event(
        gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
            button: gpui::MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
        }),
        cx,
    );
}

async fn approve_a_plan_with_a_workflow(
    cx: &mut gpui::AsyncApp,
    ctx: &SwarmQuestionJourneyContext,
) {
    let started_before = read_log_lines(&ctx.start_log).len();
    finish_live_runs(&ctx.board_file, &ctx.board_seq_file);
    let runtime = Arc::clone(&ctx.runtime);
    let config = DeskConfig::new(ctx.base_url.clone(), ctx.token.clone())
        .expect("workflow plan client config");
    let logs_dir = ctx.logs_dir.clone();
    let pm_session_id = ctx.pm_session_id.clone();
    let (batch_id, plan_sha) = cx
        .background_executor()
        .spawn(async move {
            let client = DeskClient::new(config).expect("workflow plan client");
            wait_until_server_counts_no_live_run(&runtime, &client, &logs_dir, &pm_session_id);
            propose_plan_for_scenario(
                &runtime,
                &client,
                &logs_dir,
                &pm_session_id,
                "propose_workflow_slices",
                "propose a batch that names a workflow",
                2,
            )
        })
        .await;

    ctx.app_entity
        .update(cx, |app, cx| {
            let (project_id, generation, epoch) = app
                .swarm_batches_state
                .begin_refresh_active()
                .expect("begin refresh for the workflow plan");
            app.backend
                .load_swarm_batches(project_id, generation, epoch);
            cx.notify();
        })
        .expect("refresh plans in DeskApp");
    wait_for_ui(cx, "DeskApp shows the plan that names a workflow", |cx| {
        ctx.app_entity
            .read_with(cx, |app, _| {
                !app.swarm_batches_state.is_loading()
                    && app
                        .swarm_batches_state
                        .visible_batches()
                        .iter()
                        .any(|batch| {
                            batch.batch_id == batch_id && batch.state == SwarmBatchState::Proposed
                        })
            })
            .unwrap_or(false)
    })
    .await;

    ctx.app_entity
        .update(cx, |app, cx| {
            app.swarm_batches_state.select_batch(&batch_id);
            cx.notify();
        })
        .expect("select the workflow plan");
    ctx.any_win
        .update(cx, |_, window, cx| window.draw(cx).clear())
        .expect("draw the workflow plan");
    ctx.app_entity
        .update(cx, |app, cx| {
            let guard = app.swarm_action_guard();
            let shown = app
                .swarm_batches_state
                .present_visible_batches(&app.swarm_inbox_snapshot, guard);
            let plan = shown
                .iter()
                .find(|plan| plan.batch_id == batch_id)
                .expect("workflow plan card");
            let named: Vec<Option<&str>> = plan
                .slices
                .iter()
                .map(|slice| {
                    slice
                        .workflow
                        .as_ref()
                        .map(|workflow| workflow.name.as_str())
                })
                .collect();
            assert_eq!(
                named,
                [
                    Some("작업 흐름: 조사 보고서 · 보고서로 끝남"),
                    Some("작업 흐름: 기본 개발 흐름 · PR로 끝남")
                ]
            );
            assert!(plan.can_approve);
            app.decide_swarm_plan(&batch_id, &plan_sha, SwarmBatchDecisionAction::Approve, cx);
        })
        .expect("approve the workflow plan from DeskApp");
    wait_for_ui(
        cx,
        "the server answered the approval sent by DeskApp",
        |cx| {
            ctx.app_entity
                .read_with(cx, |app, _| !app.swarm_batches_state.has_in_flight())
                .unwrap_or(false)
        },
    )
    .await;
    ctx.app_entity
        .read_with(cx, |app, _| {
            let notice = app.swarm_batches_state.action_notice();
            assert!(
                notice.is_some_and(|notice| !notice.is_error),
                "approving a plan with a workflow was refused: {:?}",
                notice.map(|notice| &notice.message)
            );
        })
        .expect("read the approval notice");
    let started = read_log_lines(&ctx.start_log).split_off(started_before);
    let arguments_for = |task: &str| {
        started
            .iter()
            .find(|line| line.contains(task))
            .unwrap_or_else(|| panic!("no start for {task}: {started:?}"))
    };
    assert_eq!(started.len(), 2, "{started:?}");
    assert!(arguments_for("결제 오류 원인 조사").contains(" --composition figure-out "));
    assert!(arguments_for("환불 안내 추가").contains(" --composition core-stage1 "));
    refuse_and_restore_changed_workflow(cx, ctx).await;
}

fn seed_custom_workflow_in_repo(repo_dir: &Path, rel_path: &str) -> (PathBuf, String) {
    let initial_yaml = [
        "id: demo-flow",
        "version: 1",
        "kind: graph",
        "description: initial workflow for desk-gpui refusal journey",
        "entry: spec",
        "nodes:",
        "  spec:       {kind: spec, phase: spec_pending}",
        "  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}",
        "  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: policy.review_rounds_max}",
        "  verify:     {kind: verify, phase: verifying, scope: run}",
        "  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}",
        "  spec_check: {kind: spec_check, phase: verifying}",
        "  done:       {kind: done, disposition: pr}",
        "routes:",
        "  spec:       {baselined: plan}",
        "  plan:       {validated: work}",
        "  work:       {exited: verify}",
        "  verify:     {green: review, fail: work, error: '@blocked'}",
        "  review:     {approve: spec_check, request-changes: work}",
        "  spec_check: {met: done, unmet: plan}",
        "",
    ]
    .join("\n");
    let workflow_path = repo_dir.join(rel_path);
    std::fs::create_dir_all(workflow_path.parent().expect("workflow parent"))
        .expect("create compositions dir");
    std::fs::write(&workflow_path, &initial_yaml).expect("write custom workflow yaml");
    for name in ["r1", "r2"] {
        let dir = repo_dir.join(format!("src/flow_{name}"));
        std::fs::create_dir_all(&dir).expect("create custom workflow plan dir");
        std::fs::write(dir.join("mod.rs"), "pub fn flow() {}\n")
            .expect("write custom workflow plan file");
    }
    for args in [
        vec!["add", rel_path, "src/flow_r1", "src/flow_r2"],
        vec!["commit", "-m", "add demo-flow"],
    ] {
        let out = Command::new("git")
            .current_dir(repo_dir)
            .args(&args)
            .output()
            .expect("commit custom workflow yaml");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let kit_dir = repo_dir.join(".git/agent-flow/kit");
    std::fs::create_dir_all(&kit_dir).expect("create kit dir");
    std::fs::write(
        kit_dir.join("kit.json"),
        json!({ "kit": { "version": "0.2.0", "capabilities": ["run", "afdesk/5"] } }).to_string(),
    )
    .expect("write kit.json");
    (workflow_path, initial_yaml)
}

async fn refuse_and_restore_changed_workflow(
    cx: &mut gpui::AsyncApp,
    ctx: &SwarmQuestionJourneyContext,
) {
    let rel_path = ".agent-flow/compositions/demo-flow.yaml";
    let (workflow_path, initial_yaml) = seed_custom_workflow_in_repo(&ctx.repo_a, rel_path);
    let started_before = read_log_lines(&ctx.start_log).len();
    finish_live_runs(&ctx.board_file, &ctx.board_seq_file);
    let runtime = Arc::clone(&ctx.runtime);
    let config = DeskConfig::new(ctx.base_url.clone(), ctx.token.clone())
        .expect("custom workflow plan client config");
    let logs_dir = ctx.logs_dir.clone();
    let pm_session_id = ctx.pm_session_id.clone();
    let (batch_id, plan_sha) = cx
        .background_executor()
        .spawn(async move {
            let client = DeskClient::new(config).expect("custom workflow plan client");
            wait_until_server_counts_no_live_run(&runtime, &client, &logs_dir, &pm_session_id);
            propose_plan_for_scenario(
                &runtime,
                &client,
                &logs_dir,
                &pm_session_id,
                "propose_custom_workflow_slices",
                "propose a batch with a custom workflow",
                2,
            )
        })
        .await;

    ctx.app_entity
        .update(cx, |app, cx| {
            let (project_id, generation, epoch) = app
                .swarm_batches_state
                .begin_refresh_active()
                .expect("begin refresh for custom workflow plan");
            app.backend
                .load_swarm_batches(project_id, generation, epoch);
            cx.notify();
        })
        .expect("refresh custom workflow plan in DeskApp");
    wait_for_ui(cx, "DeskApp shows the custom workflow plan", |cx| {
        ctx.app_entity
            .read_with(cx, |app, _| {
                !app.swarm_batches_state.is_loading()
                    && app
                        .swarm_batches_state
                        .visible_batches()
                        .iter()
                        .any(|batch| {
                            batch.batch_id == batch_id && batch.state == SwarmBatchState::Proposed
                        })
            })
            .unwrap_or(false)
    })
    .await;

    let changed_yaml = initial_yaml.replace(
        "initial workflow for desk-gpui refusal journey",
        "modified workflow before approval",
    );
    std::fs::write(&workflow_path, changed_yaml).expect("mutate workflow file before approval");

    ctx.app_entity
        .update(cx, |app, cx| {
            app.swarm_batches_state.select_batch(&batch_id);
            app.decide_swarm_plan(&batch_id, &plan_sha, SwarmBatchDecisionAction::Approve, cx);
        })
        .expect("attempt approval after workflow change");
    wait_for_ui(cx, "DeskApp receives workflow change refusal", |cx| {
        ctx.app_entity
            .read_with(cx, |app, _| {
                !app.swarm_batches_state.has_in_flight() && !app.swarm_batches_state.is_loading()
            })
            .unwrap_or(false)
    })
    .await;

    ctx.app_entity
        .update(cx, |app, _| {
            let ko_notice = app
                .swarm_batches_state
                .action_notice()
                .expect("refusal notice in Korean");
            assert!(ko_notice.is_error, "{ko_notice:?}");
            assert!(
                ko_notice.message.contains("되돌리고 다시 승인"),
                "{}",
                ko_notice.message
            );
            assert!(
                !ko_notice.message.contains("start_session"),
                "{}",
                ko_notice.message
            );

            assert!(
                app.swarm_batches_state
                    .set_display_lang(crate::ui_components::nara::NaraDisplayLang::En)
            );
            let en_notice = app
                .swarm_batches_state
                .action_notice()
                .expect("refusal notice in English");
            assert!(
                en_notice
                    .message
                    .contains("Restore the workflow file and approve again"),
                "{}",
                en_notice.message
            );
            assert!(
                !en_notice.message.contains("start_session"),
                "{}",
                en_notice.message
            );

            assert!(
                app.swarm_batches_state
                    .set_display_lang(crate::ui_components::nara::NaraDisplayLang::Ko)
            );
        })
        .expect("verify Ko/En refusal notices on real server response");

    assert_eq!(read_log_lines(&ctx.start_log).len(), started_before);

    std::fs::write(&workflow_path, &initial_yaml).expect("restore workflow yaml");
    ctx.app_entity
        .update(cx, |app, cx| {
            app.decide_swarm_plan(&batch_id, &plan_sha, SwarmBatchDecisionAction::Approve, cx);
        })
        .expect("approve after restoring workflow file");
    wait_for_ui(cx, "DeskApp approves restored workflow plan", |cx| {
        ctx.app_entity
            .read_with(cx, |app, _| !app.swarm_batches_state.has_in_flight())
            .unwrap_or(false)
    })
    .await;

    ctx.app_entity
        .read_with(cx, |app, _| {
            let notice = app.swarm_batches_state.action_notice();
            assert!(
                notice.is_some_and(|n| !n.is_error),
                "approving restored workflow plan failed: {:?}",
                notice.map(|n| &n.message)
            );
        })
        .expect("verify restored workflow approval succeeded");

    let started = read_log_lines(&ctx.start_log).split_off(started_before);
    assert_eq!(started.len(), 2, "{started:?}");
    assert!(started.iter().any(|line| line.contains(rel_path)));
}

pub fn run() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "af-2255-gpui-pm-batch-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).expect("create temp root");
    let tmp_guard = Arc::new(Mutex::new(Some(TempDirGuard(root.clone()))));

    if !std::env::args().any(|arg| arg == "--isolated-client") {
        let mut child = Command::new(std::env::current_exe().expect("journey executable"));
        child
            .arg("--isolated-client")
            .env("HOME", root.join("home"))
            .env("AFDESK_HOME", &root)
            .env("AF_DESK_HOME", &root)
            .env("CODEDEN_HOME", root.join(".codeden"))
            .env("XDG_CONFIG_HOME", root.join(".config"))
            .env("XDG_DATA_HOME", root.join(".local/share"))
            .env("XDG_STATE_HOME", root.join(".local/state"))
            .env("XDG_CACHE_HOME", root.join(".cache"))
            .env("NO_PROXY", "127.0.0.1,localhost,::1")
            .env("no_proxy", "127.0.0.1,localhost,::1")
            .env_remove("AFDESK_TEST_PROVIDER_BIN")
            .env_remove("AGY_HOME")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .env_remove("ANTHROPIC_API_KEY")
            .env_remove("ANTHROPIC_AUTH_TOKEN")
            .env_remove("ANTHROPIC_BASE_URL")
            .env_remove("ANTHROPIC_CUSTOM_HEADERS")
            .env_remove("CLAUDE_CODE_OAUTH_TOKEN");
        let result = child.status().expect("start isolated client journey");
        assert!(result.success(), "isolated client journey: {result}");
        return;
    }

    let token = format!("af-2255-gpui-token-{nanos}");
    let bin_dir = root.join("bin");
    let data_dir = root.join("data");
    let logs_dir = root.join("logs");
    let board_file = root.join("board.json");
    let board_seq_file = root.join("board_seq.txt");
    let projects_map_file = root.join("af_projects.json");
    let af_worktrees_dir = root.join("af-worktrees");
    let start_log = root.join("af_start.log");
    let act_log = root.join("af_act.log");

    let _claude_bin = write_recording_claude_provider(&bin_dir, &logs_dir);
    let af_bin = write_synthetic_af_cli(
        &bin_dir,
        &data_dir,
        (&board_file, &board_seq_file, &projects_map_file),
        &af_worktrees_dir,
        (&start_log, &act_log),
    );
    let (base_url, server_data_dir, server_guard) =
        start_isolated_desk_server(&root, &bin_dir, &af_bin, &token, 0);
    let server_guard = Arc::new(Mutex::new(Some(server_guard)));

    let panic_server_guard = Arc::clone(&server_guard);
    let panic_tmp_guard = Arc::clone(&tmp_guard);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Ok(mut guard) = panic_server_guard.lock() {
            drop(guard.take());
        }
        if let Ok(mut guard) = panic_tmp_guard.lock() {
            drop(guard.take());
        }
        default_hook(info);
        std::process::exit(1);
    }));

    let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
    let config = DeskConfig::new(base_url.clone(), token.clone()).expect("desk config");
    let client = DeskClient::new(config).expect("desk client");
    runtime
        .block_on(client.complete_setup())
        .expect("complete setup");

    let repo_a = root.join("repo-a");
    let repo_b = root.join("repo-b");
    let base_oid_a = init_temp_git_repo(&repo_a);
    let _base_oid_b = init_temp_git_repo(&repo_b);

    let proj_a = create_local_project(&base_url, &token, "Swarm Project A", &repo_a);
    let proj_b = create_local_project(&base_url, &token, "Swarm Project B", &repo_b);
    write_synthetic_af_projects_map(
        &projects_map_file,
        &[(&proj_a, &repo_a), (&proj_b, &repo_b)],
    );

    std::fs::write(
        logs_dir.join("ctx.json"),
        json!({ "projectId": proj_a, "head": base_oid_a }).to_string(),
    )
    .expect("write PM ctx.json");
    std::fs::write(logs_dir.join("scenario"), "bootstrap").expect("write bootstrap scenario");

    bind_project_pm_claude(&base_url, &token, &proj_a);
    let boot_resp = runtime
        .block_on(client.send_home_project_request(&HomeProjectRequestBody {
            content: "bootstrap the PM session".to_string(),
            target_project_id: Some(proj_a.clone()),
            project_name: None,
            target_epoch: None,
            home_message_id: Some("hm-boot-2255".to_string()),
            request_id: Some("rq-boot-2255".to_string()),
            when_busy: None,
            model_selection: None,
        }))
        .expect("bootstrap PM via home project-request");
    let pm_session_id = match boot_resp {
        HomeProjectRequestResponse::DirectRouted { session_id, .. } => session_id,
        other => panic!("expected DirectRouted for PM bootstrap, got {other:?}"),
    };
    runtime.block_on(wait_session_idle(&client, &pm_session_id, 1));

    let (plan_reject_id, sha_reject) = propose_three_slice_plan(
        &runtime,
        &client,
        &logs_dir,
        &pm_session_id,
        "propose first three-slice batch for rejection",
    );
    let (plan_approve_id, sha_approve) = propose_three_slice_plan(
        &runtime,
        &client,
        &logs_dir,
        &pm_session_id,
        "propose second three-slice batch for approval",
    );
    assert_ne!(plan_reject_id, plan_approve_id);
    assert_eq!(read_log_lines(&start_log).len(), 0);

    let guard_ok = SwarmActionGuardInput {
        connected: true,
        host_mode: HostMode::Normal,
        can_start_work: true,
        bots_estop: false,
    };

    let mut swarm_state = SwarmBatchesState::default();
    let (pid_a, gen_a, epoch_a) = swarm_state
        .select_project(Some(proj_a.clone()))
        .expect("select proj_a");
    let listed_initial = runtime
        .block_on(client.list_swarm_batches(&pid_a, SwarmBatchStateFilter::All, Some(20)))
        .expect("GET proposed batches");
    assert!(swarm_state.apply_list_result(&pid_a, gen_a, epoch_a, Ok(listed_initial)));
    assert_eq!(swarm_state.visible_batches().len(), 2);
    assert!(
        swarm_state
            .visible_batches()
            .iter()
            .all(|b| b.state == SwarmBatchState::Proposed)
    );
    assert_eq!(read_log_lines(&start_log).len(), 0);

    let stale_err = runtime
        .block_on(client.decide_shown_swarm_batch(
            &proj_a,
            &plan_approve_id,
            "stale-sha-0000",
            SwarmBatchDecisionAction::Approve,
            true,
        ))
        .expect_err("stale planSha must be rejected");
    assert!(matches!(
        stale_err,
        DeskError::HttpStatus { status: 409, .. }
    ));
    assert_eq!(read_log_lines(&start_log).len(), 0);

    let mobile_client = create_project_mobile_client(&base_url, &token, &proj_b);
    let other_project_err = runtime
        .block_on(mobile_client.decide_shown_swarm_batch(
            &proj_a,
            &plan_approve_id,
            &sha_approve,
            SwarmBatchDecisionAction::Approve,
            true,
        ))
        .expect_err("a phone limited to another project must not decide this plan");
    assert!(matches!(
        &other_project_err,
        DeskError::HttpStatus { status: 404, message } if message.contains("project_not_found")
    ));
    assert_eq!(read_log_lines(&start_log).len(), 0);

    let reject_req = swarm_state
        .begin_decision(
            &plan_reject_id,
            &sha_reject,
            SwarmBatchDecisionAction::Reject,
            guard_ok,
        )
        .expect("begin reject");
    let reject_resp = runtime
        .block_on(client.decide_swarm_batch(
            &reject_req.project_id,
            &reject_req.batch_id,
            &reject_req.plan_sha,
            reject_req.action,
        ))
        .expect("reject batch");
    let _ = swarm_state.finish_decision(
        &reject_req.project_id,
        &reject_req.batch_id,
        reject_req.action,
        reject_req.generation,
        Ok(reject_resp),
    );
    assert_eq!(read_log_lines(&start_log).len(), 0);

    let approve_rejected_err = runtime
        .block_on(client.decide_shown_swarm_batch(
            &proj_a,
            &plan_reject_id,
            &sha_reject,
            SwarmBatchDecisionAction::Approve,
            true,
        ))
        .expect_err("rejected batch can never start");
    assert!(matches!(
        approve_rejected_err,
        DeskError::HttpStatus { status: 409, .. }
    ));
    assert_eq!(read_log_lines(&start_log).len(), 0);

    let listed_after_reject = runtime
        .block_on(client.list_swarm_batches(&proj_a, SwarmBatchStateFilter::All, Some(20)))
        .expect("GET batches after reject");
    let (pid_r, gen_r, epoch_r) = swarm_state.begin_refresh_active().expect("refresh active");
    assert!(swarm_state.apply_list_result(&pid_r, gen_r, epoch_r, Ok(listed_after_reject)));
    assert_eq!(swarm_state.visible_batches().len(), 1);
    assert_eq!(swarm_state.visible_batches()[0].batch_id, plan_approve_id);

    let approve_req = swarm_state
        .begin_decision(
            &plan_approve_id,
            &sha_approve,
            SwarmBatchDecisionAction::Approve,
            guard_ok,
        )
        .expect("begin approve");
    assert!(
        swarm_state
            .begin_decision(
                &plan_approve_id,
                &sha_approve,
                SwarmBatchDecisionAction::Approve,
                guard_ok,
            )
            .is_err()
    );
    let (first_approve, second_approve) = runtime.block_on(async {
        tokio::join!(
            client.decide_shown_swarm_batch(
                &approve_req.project_id,
                &approve_req.batch_id,
                &approve_req.plan_sha,
                approve_req.action,
                true,
            ),
            client.decide_shown_swarm_batch(
                &approve_req.project_id,
                &approve_req.batch_id,
                &approve_req.plan_sha,
                approve_req.action,
                true,
            ),
        )
    });
    let approve_resp = match (first_approve, second_approve) {
        (Ok(resp), Err(DeskError::HttpStatus { status: 409, .. }))
        | (Err(DeskError::HttpStatus { status: 409, .. }), Ok(resp)) => resp,
        (a, b) => panic!("expected one OK and one 409 on concurrent approve, got ({a:?}, {b:?})"),
    };
    assert!(
        approve_resp.dispatch_error.is_none(),
        "concurrent approve returned dispatch_error: {:?}, slice_states: {:?}",
        approve_resp.dispatch_error,
        approve_resp
            .slices
            .iter()
            .map(|s| (&s.slice_id, &s.state, s.af_run_id.is_some()))
            .collect::<Vec<_>>()
    );
    assert_eq!(approve_resp.slices.len(), 3);
    let approved_run_ids: BTreeSet<String> = approve_resp
        .slices
        .iter()
        .map(|slice| {
            assert_eq!(
                slice.state, "submitted",
                "approved slice {} expected submitted, got {}",
                slice.slice_id, slice.state
            );
            slice
                .af_run_id
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .unwrap_or_else(|| panic!("approved slice {} missing af_run_id", slice.slice_id))
                .to_string()
        })
        .collect();
    assert_eq!(
        approved_run_ids.len(),
        3,
        "expected 3 distinct approved run IDs, got {approved_run_ids:?}"
    );
    let start_lines = read_log_lines(&start_log);
    assert_eq!(
        start_lines.len(),
        3,
        "expected 3 af start log lines, got {} (dispatch_error={:?})",
        start_lines.len(),
        approve_resp.dispatch_error
    );
    let started_log_run_ids: BTreeSet<String> = start_lines
        .iter()
        .map(|line| {
            line.split_whitespace()
                .next()
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    assert_eq!(
        started_log_run_ids, approved_run_ids,
        "start_log run IDs must match the 3 distinct approved slice run IDs"
    );
    let _ = swarm_state.finish_decision(
        &approve_req.project_id,
        &approve_req.batch_id,
        approve_req.action,
        approve_req.generation,
        Ok(approve_resp),
    );

    let dup_approve_err = runtime
        .block_on(client.decide_shown_swarm_batch(
            &proj_a,
            &plan_approve_id,
            &sha_approve,
            SwarmBatchDecisionAction::Approve,
            true,
        ))
        .expect_err("duplicate approve must fail");
    assert!(matches!(
        dup_approve_err,
        DeskError::HttpStatus { status: 409, .. }
    ));
    assert_eq!(read_log_lines(&start_log).len(), 3);

    let approved_detail = runtime
        .block_on(client.inspect_swarm_batch(&proj_a, &plan_approve_id))
        .expect("inspect approved batch");
    assert_eq!(
        approved_detail.state,
        SwarmBatchState::Active,
        "approved batch inspect state mismatch: {}",
        format_batch_diagnostics(&approved_detail)
    );
    assert!(approved_detail.approved_at.is_some());
    assert!(approved_detail.consumed_at.is_some());
    assert_eq!(approved_detail.slices.len(), 3);
    assert!(
        approved_detail
            .slices
            .iter()
            .all(|s| s.state == "submitted" && s.status == SwarmBatchSliceStatus::Running),
        "approved batch slices expected submitted/Running: {}",
        format_batch_diagnostics(&approved_detail)
    );
    let run_s1 = approved_detail.slices[0]
        .trimmed_af_run_id()
        .expect("s1 run_id")
        .to_string();
    let run_s2 = approved_detail.slices[1]
        .trimmed_af_run_id()
        .expect("s2 run_id")
        .to_string();
    let run_s3 = approved_detail.slices[2]
        .trimmed_af_run_id()
        .expect("s3 run_id")
        .to_string();
    let persisted_run_ids: BTreeSet<String> = [run_s1.clone(), run_s2.clone(), run_s3.clone()]
        .into_iter()
        .collect();
    assert_eq!(
        persisted_run_ids, approved_run_ids,
        "persisted inspect run IDs must match approved start run IDs"
    );
    let s3_slice_id = approved_detail.slices[2].slice_id.clone();
    let s3_card_key = format!("card:{s3_slice_id}");
    let run_s1_wt = ensure_af_run_worktree(&repo_a, &af_worktrees_dir, &run_s1);
    let run_s2_wt = ensure_af_run_worktree(&repo_a, &af_worktrees_dir, &run_s2);
    let run_s3_wt = ensure_af_run_worktree(&repo_a, &af_worktrees_dir, &run_s3);

    write_board_state(
        (&board_file, &board_seq_file),
        &server_data_dir,
        &proj_a,
        &repo_a,
        &[(&proj_b, &repo_b)],
        json!([
            {
                "key": s3_card_key,
                "origin": s3_card_key,
                "title": "설정 변경",
                "provider": "claude",
                "host": "host-1",
                "request_id": "req-s3-config",
                "run": run_s3,
                "card_state": "NEEDS_YOU"
            }
        ]),
        json!([
            {
                "run": run_s1,
                "desired": "done",
                "card_state": "done",
                "waiting": { "kind": "none" },
                "provider": "claude",
                "model_observed": "claude-sonnet-4-5",
                "worktree": run_s1_wt
            },
            {
                "run": run_s2,
                "desired": "live",
                "card_state": "running",
                "waiting": { "kind": "none" },
                "provider": "claude",
                "model_observed": "claude-sonnet-4-5",
                "worktree": run_s2_wt
            },
            {
                "run": run_s3,
                "desired": "paused",
                "card_state": "NEEDS_YOU",
                "provider": "claude",
                "model_observed": "claude-sonnet-4-5",
                "worktree": run_s3_wt,
                "waiting": { "kind": "human", "since": 1_797_811_200 },
                "actions": [{
                    "op": "decide",
                    "label": "설정 변경",
                    "question": "기존 설정을 유지할까요?",
                    "decision": "config-policy",
                    "choices": [
                        {
                            "label": "유지",
                            "value": "keep",
                            "argv": [
                                "decision", "answer", "--worktree", run_s3_wt,
                                "--run", run_s3, "--option", "1", "--if-unanswered", "--", "config-policy"
                            ]
                        },
                        {
                            "label": "변경",
                            "value": "change",
                            "argv": [
                                "decision", "answer", "--worktree", run_s3_wt,
                                "--run", run_s3, "--option", "2", "--if-unanswered", "--", "config-policy"
                            ]
                        }
                    ]
                }]
            }
        ]),
    );

    let active_detail = runtime
        .block_on(client.inspect_swarm_batch(&proj_a, &plan_approve_id))
        .expect("inspect active batch");
    assert_eq!(
        active_detail.state,
        SwarmBatchState::Active,
        "active batch inspect state mismatch: {}",
        format_batch_diagnostics(&active_detail)
    );
    assert_eq!(
        active_detail.slices[0].status,
        SwarmBatchSliceStatus::Done,
        "s1 expected Done: {}",
        format_batch_diagnostics(&active_detail)
    );
    assert_eq!(
        active_detail.slices[1].status,
        SwarmBatchSliceStatus::Running,
        "s2 expected Running: {}",
        format_batch_diagnostics(&active_detail)
    );
    assert_eq!(
        active_detail.slices[2].status,
        SwarmBatchSliceStatus::Running,
        "s3 expected Running: {}",
        format_batch_diagnostics(&active_detail)
    );

    let expected_question_id = format!("af:{proj_a}:{s3_card_key}:question:0");
    let (real_inbox, produced_question) = runtime.block_on(wait_for_board_question_in_inbox(
        &client,
        &proj_a,
        &expected_question_id,
    ));
    assert_eq!(produced_question.title, "설정 변경");
    assert_eq!(
        produced_question.body.as_deref(),
        Some("기존 설정을 유지할까요?")
    );
    assert_eq!(
        produced_question.request_id.as_deref(),
        Some("req-s3-config")
    );
    assert!(produced_question.is_af_managed());
    let af_resolution = produced_question
        .resolution
        .as_ref()
        .and_then(|r| r.get("af"))
        .expect("af resolution payload");
    assert_eq!(
        af_resolution.get("run").and_then(Value::as_str),
        Some(run_s3.as_str())
    );

    let expected_s3_action_key = af_resolution
        .get("body")
        .and_then(|b| b.get("action_key"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .expect("af act action_key from server inbox")
        .to_string();
    let s3_decision =
        SwarmDecision::from_inbox(&produced_question).expect("valid typed SwarmDecision for s3");
    assert_eq!(s3_decision.inbox_id, expected_question_id);
    assert_eq!(s3_decision.project_id, proj_a);
    assert_eq!(s3_decision.run_id, run_s3);
    assert_eq!(s3_decision.action_key, expected_s3_action_key);
    assert_eq!(s3_decision.prompt.id, "decision");
    assert_eq!(s3_decision.prompt.header.as_deref(), Some("설정 변경"));
    assert_eq!(s3_decision.prompt.question, "기존 설정을 유지할까요?");
    assert!(!s3_decision.prompt.multi_select);
    assert!(!s3_decision.prompt.allow_free_text);
    assert_eq!(s3_decision.prompt.options.len(), 2);
    assert_eq!(s3_decision.prompt.options[0].id, "choice-0");
    assert_eq!(s3_decision.prompt.options[0].label, "유지");
    assert_eq!(s3_decision.prompt.options[1].id, "choice-1");
    assert_eq!(s3_decision.prompt.options[1].label, "변경");

    let mut trusted_s3_state = SwarmBatchesState::default();
    let (ts_pid, ts_gen, ts_epoch) = trusted_s3_state
        .select_project(Some(proj_a.clone()))
        .expect("select proj_a for trusted s3 state");
    assert!(trusted_s3_state.apply_list_result(
        &ts_pid,
        ts_gen,
        ts_epoch,
        Ok(SwarmBatchListResponse {
            batches: vec![active_detail.clone()],
        }),
    ));
    let mut active_presentations = trusted_s3_state.present_visible_batches(&real_inbox, guard_ok);
    assert_eq!(active_presentations.len(), 1);
    let active_pres = active_presentations.pop().expect("active presentation");
    assert_ne!(active_pres.state, SwarmBatchState::Completed);
    assert!(!active_pres.integration_ready);
    assert_eq!(active_pres.unlinked_open_project_questions, 0);
    assert!(active_pres.slices[0].linked_questions.is_empty());
    assert!(!active_pres.slices[0].waiting_for_answer);
    assert!(active_pres.slices[1].linked_questions.is_empty());
    assert!(!active_pres.slices[1].waiting_for_answer);
    assert!(active_pres.slices[2].waiting_for_answer);
    assert_eq!(active_pres.slices[2].badge.glyph, "?");
    assert_eq!(active_pres.slices[2].badge.label, "답변 대기");
    assert_eq!(active_pres.slices[2].linked_questions.len(), 1);
    let s3_linked_meta = &active_pres.slices[2].linked_questions[0].meta;
    assert_eq!(s3_linked_meta.inbox_id, s3_decision.inbox_id);
    assert_eq!(s3_linked_meta.session_id, s3_decision.run_id);
    assert_eq!(s3_linked_meta.request_id, s3_decision.action_key);
    assert_eq!(s3_linked_meta.item_id, s3_decision.action_key);
    assert_eq!(s3_linked_meta.title, "설정 변경");
    assert_eq!(s3_linked_meta.body, "기존 설정을 유지할까요?");
    assert_eq!(s3_linked_meta.questions, vec![s3_decision.prompt.clone()]);

    assert!(trusted_s3_state.has_trusted_question_proof(
        &real_inbox,
        &s3_decision.run_id,
        &s3_decision.action_key,
    ));
    assert_eq!(
        trusted_s3_state.selected_decisions(&real_inbox),
        vec![s3_decision.clone()]
    );

    let mut malformed_question = produced_question.clone();
    if let Some(af_obj) = malformed_question
        .resolution
        .as_mut()
        .and_then(Value::as_object_mut)
        .and_then(|r| r.get_mut("af"))
        .and_then(Value::as_object_mut)
        .and_then(|af| af.get_mut("action"))
        .and_then(Value::as_object_mut)
    {
        af_obj.remove("choices");
    }
    assert!(SwarmDecision::from_inbox(&malformed_question).is_none());
    let malformed_inbox = vec![malformed_question];
    let mut malformed_presentations =
        trusted_s3_state.present_visible_batches(&malformed_inbox, guard_ok);
    assert_eq!(malformed_presentations.len(), 1);
    let malformed_pres = malformed_presentations
        .pop()
        .expect("malformed presentation");
    assert_eq!(malformed_pres.unlinked_open_project_questions, 1);
    assert!(
        malformed_pres
            .slices
            .iter()
            .all(|s| s.linked_questions.is_empty() && !s.waiting_for_answer)
    );
    assert!(!trusted_s3_state.has_trusted_question_proof(
        &malformed_inbox,
        &s3_decision.run_id,
        &s3_decision.action_key,
    ));
    assert!(
        trusted_s3_state
            .selected_decisions(&malformed_inbox)
            .is_empty()
    );

    let mut unknown_run_question = produced_question.clone();
    if let Some(af_obj) = unknown_run_question
        .resolution
        .as_mut()
        .and_then(Value::as_object_mut)
        .and_then(|r| r.get_mut("af"))
        .and_then(Value::as_object_mut)
    {
        af_obj.insert("run".to_string(), json!("run-unknown-unapproved"));
        if let Some(body_obj) = af_obj.get_mut("body").and_then(Value::as_object_mut) {
            body_obj.insert("run".to_string(), json!("run-unknown-unapproved"));
        }
    }
    let unknown_run_decision = SwarmDecision::from_inbox(&unknown_run_question)
        .expect("unknown run decision parses syntactically");
    assert_eq!(unknown_run_decision.run_id, "run-unknown-unapproved");
    let unknown_run_inbox = vec![unknown_run_question];
    let mut unknown_run_presentations =
        trusted_s3_state.present_visible_batches(&unknown_run_inbox, guard_ok);
    assert_eq!(unknown_run_presentations.len(), 1);
    let unknown_run_pres = unknown_run_presentations
        .pop()
        .expect("unknown run presentation");
    assert_eq!(unknown_run_pres.unlinked_open_project_questions, 1);
    assert!(
        unknown_run_pres
            .slices
            .iter()
            .all(|s| s.linked_questions.is_empty() && !s.waiting_for_answer)
    );
    assert!(!trusted_s3_state.has_trusted_question_proof(
        &unknown_run_inbox,
        &unknown_run_decision.run_id,
        &unknown_run_decision.action_key,
    ));
    assert!(
        trusted_s3_state
            .selected_decisions(&unknown_run_inbox)
            .is_empty()
    );

    let mut done_slice_question = produced_question.clone();
    if let Some(af_obj) = done_slice_question
        .resolution
        .as_mut()
        .and_then(Value::as_object_mut)
        .and_then(|r| r.get_mut("af"))
        .and_then(Value::as_object_mut)
    {
        af_obj.insert("run".to_string(), json!(run_s1.clone()));
        if let Some(body_obj) = af_obj.get_mut("body").and_then(Value::as_object_mut) {
            body_obj.insert("run".to_string(), json!(run_s1.clone()));
        }
    }
    let done_slice_decision = SwarmDecision::from_inbox(&done_slice_question)
        .expect("done slice decision parses syntactically");
    let done_slice_inbox = vec![done_slice_question];
    let mut done_slice_presentations =
        trusted_s3_state.present_visible_batches(&done_slice_inbox, guard_ok);
    assert_eq!(done_slice_presentations.len(), 1);
    let done_slice_pres = done_slice_presentations
        .pop()
        .expect("done slice presentation");
    assert_eq!(done_slice_pres.unlinked_open_project_questions, 1);
    assert!(
        done_slice_pres
            .slices
            .iter()
            .all(|s| s.linked_questions.is_empty() && !s.waiting_for_answer)
    );
    assert!(!trusted_s3_state.has_trusted_question_proof(
        &done_slice_inbox,
        &done_slice_decision.run_id,
        &done_slice_decision.action_key,
    ));

    let mut overlapping_detail = active_detail.clone();
    overlapping_detail.slices[1].af_run_id = Some(run_s3.clone());
    let mut intra_overlap_state = SwarmBatchesState::default();
    let (io_pid, io_gen, io_epoch) = intra_overlap_state
        .select_project(Some(proj_a.clone()))
        .expect("select proj_a for intra-batch overlap state");
    assert!(intra_overlap_state.apply_list_result(
        &io_pid,
        io_gen,
        io_epoch,
        Ok(SwarmBatchListResponse {
            batches: vec![overlapping_detail],
        }),
    ));
    let mut overlapping_presentations =
        intra_overlap_state.present_visible_batches(&real_inbox, guard_ok);
    assert_eq!(overlapping_presentations.len(), 1);
    let overlapping_pres = overlapping_presentations
        .pop()
        .expect("overlapping presentation");
    assert_eq!(overlapping_pres.unlinked_open_project_questions, 1);
    assert!(
        overlapping_pres
            .slices
            .iter()
            .all(|s| s.linked_questions.is_empty() && !s.waiting_for_answer)
    );

    let mut second_overlap_batch = active_detail.clone();
    second_overlap_batch.batch_id = format!("{plan_approve_id}-overlap");
    let mut overlap_state = SwarmBatchesState::default();
    let (ov_pid, ov_gen, ov_epoch) = overlap_state
        .select_project(Some(proj_a.clone()))
        .expect("select proj_a for overlap state");
    assert!(overlap_state.apply_list_result(
        &ov_pid,
        ov_gen,
        ov_epoch,
        Ok(SwarmBatchListResponse {
            batches: vec![active_detail.clone(), second_overlap_batch],
        }),
    ));
    assert!(!overlap_state.has_trusted_question_proof(
        &real_inbox,
        &s3_decision.run_id,
        &s3_decision.action_key,
    ));
    assert!(overlap_state.selected_decisions(&real_inbox).is_empty());
    let overlap_presentations = overlap_state.present_visible_batches(&real_inbox, guard_ok);
    assert_eq!(overlap_presentations.len(), 2);
    for pres in &overlap_presentations {
        assert_eq!(pres.unlinked_open_project_questions, 1);
        assert!(
            pres.slices
                .iter()
                .all(|s| s.linked_questions.is_empty() && !s.waiting_for_answer)
        );
    }

    let mut act_body = af_resolution
        .get("body")
        .cloned()
        .expect("af act body from server inbox");
    act_body["choice"] = json!("유지");
    let _act_resp = post_json_curl(&base_url, &token, "/api/af/act", &act_body);
    let act_records = read_act_records(&act_log);
    assert_eq!(act_records.len(), 1);
    let expected_config_policy_argv = vec![
        "decision".to_string(),
        "answer".to_string(),
        "--worktree".to_string(),
        run_s3_wt.clone(),
        "--run".to_string(),
        run_s3.clone(),
        "--option".to_string(),
        "1".to_string(),
        "--if-unanswered".to_string(),
        "--".to_string(),
        "config-policy".to_string(),
    ];
    assert_act_record(
        &act_records[0],
        &expected_config_policy_argv,
        None,
        "config-policy",
    );
    assert_eq!(act_records[0]["run"], run_s3.as_str());
    assert_eq!(act_records[0]["worktree"], run_s3_wt.as_str());
    assert_eq!(act_records[0]["decision"], "config-policy");
    assert_eq!(act_records[0]["option"], "1");
    assert_eq!(act_records[0]["if_unanswered"], true);

    write_board_state(
        (&board_file, &board_seq_file),
        &server_data_dir,
        &proj_a,
        &repo_a,
        &[(&proj_b, &repo_b)],
        json!([]),
        json!([
            {
                "run": run_s1,
                "desired": "done",
                "card_state": "done",
                "waiting": { "kind": "none" },
                "provider": "claude",
                "model_observed": "claude-sonnet-4-5",
                "worktree": run_s1_wt
            },
            {
                "run": run_s2,
                "desired": "paused",
                "card_state": "failed",
                "waiting": { "kind": "none" },
                "provider": "claude",
                "model_observed": "claude-sonnet-4-5",
                "worktree": run_s2_wt
            },
            {
                "run": run_s3,
                "desired": "aborted",
                "card_state": "aborted",
                "waiting": { "kind": "none" },
                "provider": "claude",
                "model_observed": "claude-sonnet-4-5",
                "worktree": run_s3_wt
            }
        ]),
    );
    let partial_list = runtime
        .block_on(client.list_swarm_batches(&proj_a, SwarmBatchStateFilter::All, Some(20)))
        .expect("list partial_failure batches");
    let (pid_p, gen_p, epoch_p) = swarm_state.begin_refresh_active().expect("refresh partial");
    assert!(swarm_state.apply_list_result(&pid_p, gen_p, epoch_p, Ok(partial_list)));
    let partial_batch = swarm_state
        .batches()
        .iter()
        .find(|b| b.batch_id == plan_approve_id)
        .expect("partial batch");
    assert_eq!(
        partial_batch.state,
        SwarmBatchState::PartialFailure,
        "partial batch state mismatch: {}",
        format_batch_diagnostics(partial_batch)
    );
    assert_eq!(partial_batch.excluded_cancelled_count(), 1);
    assert!(!swarm_state.toggle_retry_slice_ref(&plan_approve_id, "s1"));
    assert!(!swarm_state.toggle_retry_slice_ref(&plan_approve_id, "s3"));
    assert!(swarm_state.toggle_retry_slice_ref(&plan_approve_id, "s2"));

    let retry_req = swarm_state
        .begin_retry(&plan_approve_id, None, guard_ok)
        .expect("begin selective retry");
    assert_eq!(retry_req.slice_refs, vec!["s2".to_string()]);
    let retry_resp = runtime
        .block_on(client.retry_swarm_batch(
            &retry_req.project_id,
            &retry_req.batch_id,
            &retry_req.plan_sha,
            &retry_req.slice_refs,
        ))
        .expect("retry s2");
    assert!(
        retry_resp.dispatch_error.is_none(),
        "selective retry returned dispatch_error: {:?}",
        retry_resp.dispatch_error
    );
    assert_eq!(retry_resp.retried.len(), 1);
    assert_eq!(retry_resp.preserved.len(), 1);
    assert_eq!(retry_resp.excluded_cancelled.len(), 1);
    let s2_retried_slice_id = if retry_resp.retried[0].slice_id.trim().is_empty() {
        approved_detail.slices[1].slice_id.clone()
    } else {
        retry_resp.retried[0].slice_id.clone()
    };
    let retried_run_id = retry_resp.retried[0]
        .af_run_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .expect("retried slice af_run_id")
        .to_string();
    assert!(!approved_run_ids.contains(&retried_run_id));
    let retry_start_lines = read_log_lines(&start_log);
    assert_eq!(retry_start_lines.len(), 4);
    assert_eq!(
        retry_start_lines[3].split_whitespace().next(),
        Some(retried_run_id.as_str())
    );
    let _ = swarm_state.finish_retry(
        &retry_req.project_id,
        &retry_req.batch_id,
        retry_req.generation,
        Ok(retry_resp),
    );

    let (pid_b, gen_b, epoch_b) = swarm_state
        .select_project(Some(proj_b.clone()))
        .expect("switch to proj_b");
    assert!(!swarm_state.apply_list_result(
        &proj_a,
        gen_p,
        epoch_p,
        Ok(SwarmBatchListResponse {
            batches: vec![active_detail.clone()],
        })
    ));
    assert!(swarm_state.batches().is_empty());
    let list_b = runtime
        .block_on(client.list_swarm_batches(&pid_b, SwarmBatchStateFilter::All, Some(20)))
        .expect("list proj_b");
    assert!(swarm_state.apply_list_result(&pid_b, gen_b, epoch_b, Ok(list_b)));
    assert!(swarm_state.batches().is_empty());

    let s2_card_key = format!("card:{s2_retried_slice_id}");
    let retried_run_wt = ensure_af_run_worktree(&repo_a, &af_worktrees_dir, &retried_run_id);
    write_board_state(
        (&board_file, &board_seq_file),
        &server_data_dir,
        &proj_a,
        &repo_a,
        &[(&proj_b, &repo_b)],
        json!([
            {
                "key": s2_card_key,
                "origin": s2_card_key,
                "title": "API 응답 처리",
                "provider": "claude",
                "host": "host-1",
                "request_id": "req-s2-retried",
                "run": retried_run_id,
                "card_state": "NEEDS_YOU"
            }
        ]),
        json!([
            {
                "run": run_s1,
                "desired": "done",
                "card_state": "done",
                "waiting": { "kind": "none" },
                "provider": "claude",
                "model_observed": "claude-sonnet-4-5",
                "worktree": run_s1_wt
            },
            {
                "run": retried_run_id,
                "desired": "paused",
                "card_state": "NEEDS_YOU",
                "provider": "claude",
                "model_observed": "claude-sonnet-4-5",
                "worktree": retried_run_wt,
                "waiting": { "kind": "human", "since": 1_797_811_300 },
                "actions": [{
                    "op": "decide",
                    "label": "API 응답 처리",
                    "question": "재시도 응답 형식을 유지할까요?",
                    "decision": "api-retry-policy",
                    "choices": [
                        {
                            "label": "유지",
                            "value": "keep",
                            "argv": [
                                "decision", "answer", "--worktree", retried_run_wt,
                                "--run", retried_run_id, "--option", "1", "--if-unanswered", "--", "api-retry-policy"
                            ]
                        },
                        {
                            "label": "변경",
                            "value": "change",
                            "argv": [
                                "decision", "answer", "--worktree", retried_run_wt,
                                "--run", retried_run_id, "--option", "2", "--if-unanswered", "--", "api-retry-policy"
                            ]
                        }
                    ]
                }]
            },
            {
                "run": run_s3,
                "desired": "aborted",
                "card_state": "aborted",
                "waiting": { "kind": "none" },
                "provider": "claude",
                "model_observed": "claude-sonnet-4-5",
                "worktree": run_s3_wt
            }
        ]),
    );
    let retried_question_id = format!("af:{proj_a}:{s2_card_key}:question:0");
    let (_, retried_question) = runtime.block_on(wait_for_board_question_in_inbox(
        &client,
        &proj_a,
        &retried_question_id,
    ));
    assert_eq!(retried_question.title, "API 응답 처리");
    assert_eq!(
        retried_question.request_id.as_deref(),
        Some("req-s2-retried")
    );

    let (plan_app_id, sha_app) = propose_three_slice_plan_for_scenario(
        &runtime,
        &client,
        &logs_dir,
        &pm_session_id,
        "propose_ui_panel_slices",
        "propose third three-slice batch for DeskApp PM panel",
    );
    assert_ne!(plan_app_id, plan_approve_id);
    assert_ne!(plan_app_id, plan_reject_id);
    assert_eq!(read_log_lines(&start_log).len(), 4);

    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx.clone()));
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    let args = <Args as clap::Parser>::parse_from(["desk-gpui"]);

    Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut App| {
            cx.bind_keys(build_app_keybindings());
            let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
            let backend_win = Arc::clone(&backend);
            let bench_win = Arc::clone(&bench);
            let args_win = args.clone();
            let ui_rx_win = ui_rx.clone();
            let app_entity_slot: Arc<Mutex<Option<Entity<DeskApp>>>> = Arc::new(Mutex::new(None));
            let app_slot_init = Arc::clone(&app_entity_slot);

            let win = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        show: false,
                        focus: false,
                        ..Default::default()
                    },
                    move |window, cx| {
                        let entity = cx.new(|cx| {
                            DeskApp::new(
                                window,
                                cx,
                                &args_win,
                                backend_win,
                                bench_win,
                                ui_rx_win,
                                None,
                                ConnectionMode::Local {
                                    is_standalone: true,
                                    identity: None,
                                },
                                Some(HostMode::Normal),
                                None,
                            )
                        });
                        *app_slot_init.lock().expect("app_slot") = Some(entity.clone());
                        entity
                    },
                )
                .expect("open hidden DeskApp window");

            let app_entity = app_entity_slot
                .lock()
                .expect("app_slot")
                .take()
                .expect("DeskApp entity");
            let any_win: AnyWindowHandle = win.into();
            let backend_flow = Arc::clone(&backend);
            let runtime_flow = Arc::clone(&runtime);
            let server_guard_exit = Arc::clone(&server_guard);
            let tmp_guard_exit = Arc::clone(&tmp_guard);
            let ui_tx_flow = ui_tx.clone();
            let proj_a_flow = proj_a.clone();
            let proj_b_flow = proj_b.clone();
            let pm_session_id_flow = pm_session_id.clone();
            let plan_reject_id_flow = plan_reject_id.clone();
            let plan_approve_id_flow = plan_approve_id.clone();
            let plan_app_id_flow = plan_app_id.clone();
            let sha_app_flow = sha_app.clone();
            let run_s1_flow = run_s1.clone();
            let run_s2_flow = run_s2.clone();
            let run_s3_flow = run_s3.clone();
            let mobile_client_flow = create_project_mobile_client(&base_url, &token, &proj_b);
            let retried_run_id_flow = retried_run_id.clone();
            let retried_question_id_flow = retried_question_id.clone();
            let active_detail_flow = active_detail.clone();
            let start_log_flow = start_log.clone();
            let act_log_flow = act_log.clone();
            let logs_dir_flow = logs_dir.clone();
            let board_file_flow = board_file.clone();
            let board_seq_file_flow = board_seq_file.clone();
            let server_data_dir_flow = server_data_dir.clone();
            let af_worktrees_dir_flow = af_worktrees_dir.clone();
            let repo_a_flow = repo_a.clone();
            let repo_b_flow = repo_b.clone();
            let base_url_flow = base_url.clone();
            let token_flow = token.clone();

            cx.spawn(async move |cx| {
                let cfg = DeskConfig::new(base_url_flow.clone(), token_flow.clone())
                    .expect("client config");
                let flow_client = DeskClient::new(cfg).expect("desk client");
                backend_flow.connect_client(flow_client);

                wait_for_ui_with_diag(
                    cx,
                    "DeskApp hydrated projects, PM session, connection, and inbox question",
                    |cx| {
                        app_entity
                            .read_with(cx, |app, _| {
                                app.has_project(&proj_a_flow)
                                    && app.has_project(&proj_b_flow)
                                    && app.surface_state.connection.connected
                                    && app.surface_state.host_mode.mode == HostMode::Normal
                                    && app.surface_state.can_start_work()
                                    && app
                                        .sessions_meta
                                        .get(&pm_session_id_flow)
                                        .is_some_and(|meta| {
                                            meta.project_id.as_deref() == Some(proj_a_flow.as_str())
                                        })
                                    && app.projects.iter().any(|p| {
                                        p.id == proj_a_flow
                                            && p.primary_session_id.as_deref()
                                                == Some(pm_session_id_flow.as_str())
                                            && p.tasks.iter().any(|t| {
                                                t.session_id.as_deref()
                                                    == Some(pm_session_id_flow.as_str())
                                            })
                                    })
                                    && app.swarm_inbox_snapshot.iter().any(|it| {
                                        it.id == retried_question_id_flow
                                            && it.kind == InboxItemKind::Question
                                            && it.status == InboxItemStatus::Open
                                            && it.project_id.as_deref()
                                                == Some(proj_a_flow.as_str())
                                    })
                            })
                            .unwrap_or(false)
                    },
                    |cx| {
                        app_entity
                            .read_with(cx, |app, _| {
                                let has_proj_a = app.has_project(&proj_a_flow);
                                let has_proj_b = app.has_project(&proj_b_flow);
                                let connected = app.surface_state.connection.connected;
                                let host_mode = app.surface_state.host_mode.mode;
                                let host_mode_normal = host_mode == HostMode::Normal;
                                let can_start_work = app.surface_state.can_start_work();
                                let sessions_meta_has_pm = app
                                    .sessions_meta
                                    .get(&pm_session_id_flow)
                                    .is_some_and(|meta| {
                                        meta.project_id.as_deref() == Some(proj_a_flow.as_str())
                                    });
                                let proj_a_entry =
                                    app.projects.iter().find(|p| p.id == proj_a_flow);
                                let proj_a_primary_session_id = proj_a_entry
                                    .and_then(|p| p.primary_session_id.as_deref());
                                let proj_a_primary_eq_pm = proj_a_primary_session_id
                                    == Some(pm_session_id_flow.as_str());
                                let proj_a_has_pm_task = proj_a_entry.is_some_and(|p| {
                                    p.tasks.iter().any(|t| {
                                        t.session_id.as_deref() == Some(pm_session_id_flow.as_str())
                                    })
                                });
                                let swarm_inbox_has_id = app
                                    .swarm_inbox_snapshot
                                    .iter()
                                    .any(|it| it.id == retried_question_id_flow);
                                let swarm_inbox_matches = app.swarm_inbox_snapshot.iter().any(|it| {
                                    it.id == retried_question_id_flow
                                        && it.kind == InboxItemKind::Question
                                        && it.status == InboxItemStatus::Open
                                        && it.project_id.as_deref() == Some(proj_a_flow.as_str())
                                });
                                let project_ids: Vec<&str> =
                                    app.projects.iter().map(|p| p.id.as_str()).collect();
                                let swarm_inbox_summary: Vec<String> = app
                                    .swarm_inbox_snapshot
                                    .iter()
                                    .map(|it| {
                                        format!(
                                            "(id={},id_eq={},kind={:?},status={:?},proj_eq_a={})",
                                            it.id,
                                            it.id == retried_question_id_flow,
                                            it.kind,
                                            it.status,
                                            it.project_id.as_deref() == Some(proj_a_flow.as_str())
                                        )
                                    })
                                    .collect();
                                format!(
                                    "read_ok=true, has_proj_a={has_proj_a}, has_proj_b={has_proj_b}, project_ids={project_ids:?}, connected={connected}, host_mode={host_mode:?}, host_mode_normal={host_mode_normal}, can_start_work={can_start_work}, connection_gen={}, has_server_error={}, sessions_meta_len={}, sessions_meta_has_pm={sessions_meta_has_pm}, expected_pm_id={pm_session_id_flow}, proj_a_primary_session_id={proj_a_primary_session_id:?}, proj_a_primary_eq_pm={proj_a_primary_eq_pm}, proj_a_has_pm_task={proj_a_has_pm_task}, expected_question_id={retried_question_id_flow}, swarm_inbox_len={}, swarm_inbox_has_id={swarm_inbox_has_id}, swarm_inbox_matches={swarm_inbox_matches}, swarm_inbox=[{}]",
                                    app.backend.connection_generation(),
                                    app.server_error.is_some(),
                                    app.sessions_meta.len(),
                                    app.swarm_inbox_snapshot.len(),
                                    swarm_inbox_summary.join(", "),
                                )
                            })
                            .unwrap_or_else(|_| "read_ok=false".to_string())
                    },
                )
                .await;

                app_entity
                    .read_with(cx, |app, _| {
                        *app.pending_project_task_slot
                            .lock()
                            .expect("pending_project_task_slot") =
                            Some((proj_a_flow.clone(), Some(pm_session_id_flow.clone())));
                    })
                    .expect("set project PM entry target");
                let _ = ui_tx_flow.try_send(BackendMsg::SelectProject(proj_a_flow.clone()));

                wait_for_ui(
                    cx,
                    "DeskApp entered proj_a PM chat and loaded real swarm batches",
                    |cx| {
                        app_entity
                            .read_with(cx, |app, _| {
                                app.center_mode == CenterMode::Project
                                    && app.project_tab == ProjectTab::Chat
                                    && app.active_project_id.as_deref()
                                        == Some(proj_a_flow.as_str())
                                    && app.active_session_id.as_deref()
                                        == Some(pm_session_id_flow.as_str())
                                    && !app.new_task_draft_mode
                                    && app.swarm_batches_state.active_project_id()
                                        == Some(proj_a_flow.as_str())
                                    && !app.swarm_batches_state.is_loading()
                                    && !app.swarm_batches_state.is_unsupported_server()
                                    && app.swarm_batches_state.load_error().is_none()
                                    && app.swarm_batches_state.visible_batches().len() == 2
                            })
                            .unwrap_or(false)
                    },
                )
                .await;

                any_win
                    .update(cx, |_, window, cx| {
                        window.draw(cx).clear();
                    })
                    .expect("draw DeskApp proj_a PM view with live swarm panel");

                app_entity
                    .read_with(cx, |app, _| {
                        let visible = app.swarm_batches_state.visible_batches();
                        assert!(
                            visible.iter().all(|b| b.batch_id != plan_reject_id_flow),
                            "rejected batch must remain hidden in DeskApp PM panel"
                        );
                        let live_approved = visible
                            .iter()
                            .find(|b| b.batch_id == plan_approve_id_flow)
                            .expect("approved batch loaded in DeskApp");
                        assert_eq!(
                            live_approved.state,
                            SwarmBatchState::Active,
                            "post-retry batch in DeskApp: {}",
                            format_batch_diagnostics(live_approved)
                        );
                        assert_eq!(live_approved.slices.len(), 3);
                        assert_eq!(live_approved.slices[0].status, SwarmBatchSliceStatus::Done);
                        assert_eq!(
                            live_approved.slices[0].trimmed_af_run_id(),
                            Some(run_s1_flow.as_str())
                        );
                        assert_eq!(
                            live_approved.slices[1].status,
                            SwarmBatchSliceStatus::Running
                        );
                        assert_eq!(
                            live_approved.slices[1].trimmed_af_run_id(),
                            Some(retried_run_id_flow.as_str())
                        );
                        assert!(live_approved.slices[1].attempt_count >= 2);
                        assert_eq!(
                            live_approved.slices[2].status,
                            SwarmBatchSliceStatus::Cancelled
                        );
                        assert_eq!(live_approved.excluded_cancelled_count(), 1);

                        let live_proposed = visible
                            .iter()
                            .find(|b| b.batch_id == plan_app_id_flow)
                            .expect("proposed batch loaded in DeskApp");
                        assert_eq!(live_proposed.state, SwarmBatchState::Proposed);
                        assert_eq!(live_proposed.plan_sha, sha_app_flow);
                        assert_eq!(live_proposed.slices.len(), 3);

                        let live_guard = SwarmActionGuardInput {
                            connected: app.surface_state.connection.connected,
                            host_mode: app.surface_state.host_mode.mode,
                            can_start_work: app.surface_state.can_start_work(),
                            bots_estop: app.bots_estop,
                        };
                        assert!(app.swarm_batches_state.can_mutate(live_guard).is_ok());
                        let live_presentations = app
                            .swarm_batches_state
                            .present_visible_batches(&app.swarm_inbox_snapshot, live_guard);
                        let retried_item = app
                            .swarm_inbox_snapshot
                            .iter()
                            .find(|it| it.id == retried_question_id_flow)
                            .expect("retried s2 question in DeskApp inbox snapshot");
                        let retried_decision = SwarmDecision::from_inbox(retried_item)
                            .expect("valid typed SwarmDecision for retried s2");
                        assert_eq!(retried_decision.inbox_id, retried_question_id_flow);
                        assert_eq!(retried_decision.project_id, proj_a_flow);
                        assert_eq!(retried_decision.run_id, retried_run_id_flow);
                        assert_eq!(retried_decision.prompt.id, "decision");
                        assert_eq!(
                            retried_decision.prompt.header.as_deref(),
                            Some("API 응답 처리")
                        );
                        assert_eq!(
                            retried_decision.prompt.question,
                            "재시도 응답 형식을 유지할까요?"
                        );
                        assert!(!retried_decision.prompt.multi_select);
                        assert!(!retried_decision.prompt.allow_free_text);
                        assert_eq!(retried_decision.prompt.options.len(), 2);
                        assert_eq!(retried_decision.prompt.options[0].id, "choice-0");
                        assert_eq!(retried_decision.prompt.options[0].label, "유지");
                        assert_eq!(retried_decision.prompt.options[1].id, "choice-1");
                        assert_eq!(retried_decision.prompt.options[1].label, "변경");
                        assert!(app.swarm_batches_state.has_trusted_question_proof(
                            &app.swarm_inbox_snapshot,
                            &retried_decision.run_id,
                            &retried_decision.action_key,
                        ));

                        let approved_pres = live_presentations
                            .iter()
                            .find(|p| p.batch_id == plan_approve_id_flow)
                            .expect("approved batch presentation");
                        assert_eq!(approved_pres.state, SwarmBatchState::Active);
                        assert!(!approved_pres.integration_ready);
                        assert_eq!(approved_pres.excluded_cancelled_count, 1);
                        assert_eq!(approved_pres.unlinked_open_project_questions, 0);
                        assert!(approved_pres.slices[0].linked_questions.is_empty());
                        assert!(!approved_pres.slices[0].waiting_for_answer);
                        assert!(approved_pres.slices[1].waiting_for_answer);
                        assert_eq!(approved_pres.slices[1].badge.glyph, "?");
                        assert_eq!(approved_pres.slices[1].badge.label, "답변 대기");
                        assert_eq!(approved_pres.slices[1].linked_questions.len(), 1);
                        let s2_linked_meta = &approved_pres.slices[1].linked_questions[0].meta;
                        assert_eq!(s2_linked_meta.inbox_id, retried_decision.inbox_id);
                        assert_eq!(s2_linked_meta.session_id, retried_decision.run_id);
                        assert_eq!(s2_linked_meta.request_id, retried_decision.action_key);
                        assert_eq!(s2_linked_meta.item_id, retried_decision.action_key);
                        assert_eq!(s2_linked_meta.title, "API 응답 처리");
                        assert_eq!(s2_linked_meta.body, "재시도 응답 형식을 유지할까요?");
                        assert_eq!(
                            s2_linked_meta.questions,
                            vec![retried_decision.prompt.clone()]
                        );
                        assert!(approved_pres.slices[2].linked_questions.is_empty());
                        assert!(!approved_pres.slices[2].waiting_for_answer);
                        assert_eq!(approved_pres.slices[0].title, "인증 모듈 수정");
                        assert_eq!(approved_pres.slices[1].title, "API 응답 처리");
                        assert_eq!(approved_pres.slices[2].title, "설정 변경");
                        assert_eq!(
                            approved_pres.slices[1].af_run_id.as_deref(),
                            Some(retried_run_id_flow.as_str())
                        );

                        let mut obsolete_s2_item = retried_item.clone();
                        if let Some(af_obj) = obsolete_s2_item
                            .resolution
                            .as_mut()
                            .and_then(Value::as_object_mut)
                            .and_then(|r| r.get_mut("af"))
                            .and_then(Value::as_object_mut)
                        {
                            af_obj.insert("run".to_string(), json!(run_s2_flow.clone()));
                            if let Some(body_obj) =
                                af_obj.get_mut("body").and_then(Value::as_object_mut)
                            {
                                body_obj.insert("run".to_string(), json!(run_s2_flow.clone()));
                            }
                        }
                        let obsolete_s2_decision = SwarmDecision::from_inbox(&obsolete_s2_item)
                            .expect("obsolete s2 attempt decision parses syntactically");
                        assert_eq!(obsolete_s2_decision.run_id, run_s2_flow);
                        let obsolete_s2_inbox = vec![obsolete_s2_item];
                        assert!(!app.swarm_batches_state.has_trusted_question_proof(
                            &obsolete_s2_inbox,
                            &obsolete_s2_decision.run_id,
                            &obsolete_s2_decision.action_key,
                        ));
                        let obsolete_presentations = app
                            .swarm_batches_state
                            .present_visible_batches(&obsolete_s2_inbox, live_guard);
                        let obsolete_approved = obsolete_presentations
                            .iter()
                            .find(|p| p.batch_id == plan_approve_id_flow)
                            .expect("approved batch presentation for obsolete s2 attempt");
                        assert_eq!(obsolete_approved.unlinked_open_project_questions, 1);
                        assert!(
                            obsolete_approved
                                .slices
                                .iter()
                                .all(|s| s.linked_questions.is_empty() && !s.waiting_for_answer)
                        );

                        let proposed_pres = live_presentations
                            .iter()
                            .find(|p| p.batch_id == plan_app_id_flow)
                            .expect("proposed batch presentation");
                        assert!(proposed_pres.is_proposed);
                        assert!(proposed_pres.can_approve);
                        assert!(proposed_pres.can_reject);
                        assert_eq!(proposed_pres.unlinked_open_project_questions, 1);
                        assert!(
                            proposed_pres
                                .slices
                                .iter()
                                .all(|s| s.linked_questions.is_empty() && !s.waiting_for_answer)
                        );
                        assert_eq!(proposed_pres.slices[0].slice_ref, "u1");
                        assert_eq!(proposed_pres.slices[0].title, "알림 정책 정리");
                        assert_eq!(
                            proposed_pres.slices[0].owned_paths,
                            vec!["src/notify/**".to_string()]
                        );
                        assert_eq!(
                            proposed_pres.slices[0].acceptance_command,
                            "cargo test notify"
                        );
                        assert_eq!(proposed_pres.slices[1].slice_ref, "u2");
                        assert_eq!(proposed_pres.slices[1].title, "지표 수집 보강");
                        assert_eq!(
                            proposed_pres.slices[1].owned_paths,
                            vec!["src/metrics/**".to_string()]
                        );
                        assert_eq!(
                            proposed_pres.slices[1].acceptance_command,
                            "cargo test metrics"
                        );
                        assert_eq!(proposed_pres.slices[2].slice_ref, "u3");
                        assert_eq!(proposed_pres.slices[2].title, "저장소 인덱스 정리");
                        assert_eq!(
                            proposed_pres.slices[2].owned_paths,
                            vec!["src/storage/**".to_string()]
                        );
                        assert_eq!(
                            proposed_pres.slices[2].acceptance_command,
                            "cargo test storage"
                        );

                        let readonly_guard = SwarmActionGuardInput {
                            connected: live_guard.connected,
                            host_mode: HostMode::Quarantine,
                            can_start_work: false,
                            bots_estop: live_guard.bots_estop,
                        };
                        assert!(app.swarm_batches_state.can_mutate(readonly_guard).is_err());
                        let readonly_presentations = app
                            .swarm_batches_state
                            .present_visible_batches(&app.swarm_inbox_snapshot, readonly_guard);
                        let readonly_proposed = readonly_presentations
                            .iter()
                            .find(|p| p.batch_id == plan_app_id_flow)
                            .expect("readonly proposed presentation");
                        assert!(!readonly_proposed.can_approve);
                        assert!(!readonly_proposed.can_reject);

                        let estop_guard = SwarmActionGuardInput {
                            bots_estop: true,
                            ..live_guard
                        };
                        assert!(app.swarm_batches_state.can_mutate(estop_guard).is_err());
                        let offline_guard = SwarmActionGuardInput {
                            connected: false,
                            ..live_guard
                        };
                        assert!(app.swarm_batches_state.can_mutate(offline_guard).is_err());
                    })
                    .expect("verify DeskApp PM panel batch data, question links, and guards");

                app_entity
                    .update(cx, |app, cx| {
                        app.swarm_batches_state.select_batch(&plan_app_id_flow);
                        let pid = app
                            .swarm_batches_state
                            .active_project_id()
                            .expect("active project")
                            .to_string();
                        let project_gen = app.swarm_batches_state.project_generation();
                        let epoch = app.swarm_batches_state.sync_epoch(&pid);
                        app.backend.inspect_swarm_batch(
                            pid,
                            plan_app_id_flow.clone(),
                            project_gen,
                            epoch,
                        );
                        cx.notify();
                    })
                    .expect("select proposed batch in DeskApp");

                wait_for_ui(cx, "selected proposed batch hydrated in DeskApp", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.swarm_batches_state.selected_batch_id()
                                == Some(plan_app_id_flow.as_str())
                                && app.swarm_batches_state.load_error().is_none()
                                && app.swarm_batches_state.visible_batches().iter().any(|b| {
                                    b.batch_id == plan_app_id_flow
                                        && b.plan_sha == sha_app_flow
                                        && b.state == SwarmBatchState::Proposed
                                })
                        })
                        .unwrap_or(false)
                })
                .await;

                app_entity
                    .update(cx, |app, cx| {
                        let live_guard = SwarmActionGuardInput {
                            connected: app.surface_state.connection.connected,
                            host_mode: app.surface_state.host_mode.mode,
                            can_start_work: app.surface_state.can_start_work(),
                            bots_estop: app.bots_estop,
                        };
                        let readonly_guard = SwarmActionGuardInput {
                            host_mode: HostMode::Quarantine,
                            can_start_work: false,
                            ..live_guard
                        };
                        assert!(
                            app.swarm_batches_state
                                .begin_decision(
                                    &plan_app_id_flow,
                                    &sha_app_flow,
                                    SwarmBatchDecisionAction::Reject,
                                    readonly_guard,
                                )
                                .is_err()
                        );
                        let req = app
                            .swarm_batches_state
                            .begin_decision(
                                &plan_app_id_flow,
                                &sha_app_flow,
                                SwarmBatchDecisionAction::Reject,
                                live_guard,
                            )
                            .expect("begin guarded reject in DeskApp");
                        app.backend.decide_swarm_batch(
                            req.project_id,
                            req.batch_id,
                            req.plan_sha,
                            req.action,
                            req.generation,
                            req.compositions_shown,
                        );
                        cx.notify();
                    })
                    .expect("dispatch guarded reject from DeskApp");

                wait_for_ui(
                    cx,
                    "DeskApp guarded reject and post-decision server refresh settled",
                    |cx| {
                        app_entity
                            .read_with(cx, |app, _| {
                                !app.swarm_batches_state.has_in_flight()
                                    && !app.swarm_batches_state.is_loading()
                                    && app.swarm_batches_state.load_error().is_none()
                                    && app
                                        .swarm_batches_state
                                        .action_notice()
                                        .is_some_and(|n| !n.is_error)
                                    && app.swarm_batches_state.visible_batches().len() == 1
                                    && app.swarm_batches_state.visible_batches()[0].batch_id
                                        == plan_approve_id_flow
                                    && app.swarm_batches_state.selected_batch_id()
                                        == Some(plan_approve_id_flow.as_str())
                            })
                            .unwrap_or(false)
                    },
                )
                .await;
                assert_eq!(read_log_lines(&start_log_flow).len(), 4);

                app_entity
                    .read_with(cx, |app, _| {
                        let selected = app
                            .swarm_batches_state
                            .selected_decisions(&app.swarm_inbox_snapshot);
                        assert_eq!(selected.len(), 1);
                        assert_eq!(selected[0].inbox_id, retried_question_id_flow);
                        assert_eq!(selected[0].project_id, proj_a_flow);
                        assert_eq!(selected[0].run_id, retried_run_id_flow);
                        assert_eq!(selected[0].prompt.id, "decision");
                    })
                    .expect("verify selected_decisions on active approved batch in DeskApp");

                app_entity
                    .update(cx, |app, cx| {
                        let (pid, project_gen, epoch) = app
                            .swarm_batches_state
                            .begin_refresh_active()
                            .expect("begin real server refresh in DeskApp");
                        app.backend.load_swarm_batches(pid, project_gen, epoch);
                        cx.notify();
                    })
                    .expect("trigger real server refresh in DeskApp");

                wait_for_ui(cx, "DeskApp real server refresh completed", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            !app.swarm_batches_state.is_loading()
                                && app.swarm_batches_state.load_error().is_none()
                                && app.swarm_batches_state.visible_batches().len() == 1
                                && app.swarm_batches_state.selected_batch_id()
                                    == Some(plan_approve_id_flow.as_str())
                                && app.swarm_batches_state.visible_batches()[0]
                                    .slices
                                    .get(1)
                                    .and_then(|s| s.trimmed_af_run_id())
                                    == Some(retried_run_id_flow.as_str())
                        })
                        .unwrap_or(false)
                })
                .await;

                any_win
                    .update(cx, |_, window, cx| {
                        let focus = app_entity.read(cx).thread_pane.read(cx).focus_handle.clone();
                        focus.focus(window);
                        window.draw(cx).clear();
                        window.dispatch_action(Box::new(FocusInbox), cx);
                    })
                    .expect("dispatch FocusInbox via GPUI action");

                wait_for_ui(cx, "FocusInbox navigated DeskApp to Confirm view", |cx| {
                    app_entity
                        .read_with(cx, |app, _| app.center_mode == CenterMode::Confirm)
                        .unwrap_or(false)
                })
                .await;

                any_win
                    .update(cx, |_, window, cx| {
                        let focus = app_entity.read(cx).task_pane.read(cx).focus_handle.clone();
                        focus.focus(window);
                        window.draw(cx).clear();
                        window.dispatch_action(Box::new(FocusThread), cx);
                    })
                    .expect("dispatch FocusThread via GPUI action");

                wait_for_ui(cx, "FocusThread returned DeskApp to proj_a PM chat", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Project
                                && app.project_tab == ProjectTab::Chat
                                && app.active_project_id.as_deref() == Some(proj_a_flow.as_str())
                                && app.active_session_id.as_deref()
                                    == Some(pm_session_id_flow.as_str())
                        })
                        .unwrap_or(false)
                })
                .await;

                let (stale_gen_a, stale_epoch_a) = app_entity
                    .read_with(cx, |app, _| {
                        (
                            app.swarm_batches_state.project_generation(),
                            app.swarm_batches_state.sync_epoch(&proj_a_flow),
                        )
                    })
                    .expect("capture proj_a generation and epoch");

                any_win
                    .update(cx, |_, window, cx| {
                        let focus = app_entity.read(cx).task_pane.read(cx).focus_handle.clone();
                        focus.focus(window);
                        window.draw(cx).clear();
                        window.dispatch_action(Box::new(SelectNextProject), cx);
                    })
                    .expect("dispatch SelectNextProject via GPUI action");

                wait_for_ui(cx, "SelectNextProject switched DeskApp to proj_b", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.active_project_id.as_deref() == Some(proj_b_flow.as_str())
                                && app.swarm_batches_state.active_project_id()
                                    == Some(proj_b_flow.as_str())
                                && !app.swarm_batches_state.is_loading()
                                && app.swarm_batches_state.load_error().is_none()
                                && app.swarm_batches_state.batches().is_empty()
                        })
                        .unwrap_or(false)
                })
                .await;

                let gen_b_live = app_entity
                    .read_with(cx, |app, _| app.swarm_batches_state.project_generation())
                    .expect("read proj_b generation");
                let _ = ui_tx_flow.try_send(BackendMsg::SwarmBatchesLoaded {
                    project_id: proj_a_flow.clone(),
                    generation: stale_gen_a,
                    read_epoch: stale_epoch_a,
                    result: Ok(SwarmBatchListResponse {
                        batches: vec![active_detail_flow.clone()],
                    }),
                });
                let _ = ui_tx_flow.try_send(BackendMsg::SwarmBatchDetailLoaded {
                    project_id: proj_a_flow.clone(),
                    batch_id: active_detail_flow.batch_id.clone(),
                    generation: stale_gen_a,
                    read_epoch: stale_epoch_a,
                    result: Ok(active_detail_flow.clone()),
                });
                let _ = ui_tx_flow.try_send(BackendMsg::SwarmBatchesLoaded {
                    project_id: proj_b_flow.clone(),
                    generation: gen_b_live.saturating_sub(1),
                    read_epoch: 0,
                    result: Ok(SwarmBatchListResponse {
                        batches: vec![active_detail_flow.clone()],
                    }),
                });
                app_entity
                    .update(cx, |app, cx| {
                        let (pid, project_gen, epoch) = app
                            .swarm_batches_state
                            .begin_refresh_active()
                            .expect("refresh proj_b after stale responses");
                        app.backend.load_swarm_batches(pid, project_gen, epoch);
                        cx.notify();
                    })
                    .expect("trigger proj_b refresh to drain stale responses");

                wait_for_ui(
                    cx,
                    "proj_b refresh settled with stale app responses discarded",
                    |cx| {
                        app_entity
                            .read_with(cx, |app, _| {
                                app.swarm_batches_state.active_project_id()
                                    == Some(proj_b_flow.as_str())
                                    && !app.swarm_batches_state.is_loading()
                                    && app.swarm_batches_state.load_error().is_none()
                            })
                            .unwrap_or(false)
                    },
                )
                .await;
                app_entity
                    .read_with(cx, |app, _| {
                        assert!(
                            app.swarm_batches_state.batches().is_empty(),
                            "stale SwarmBatchesLoaded/Detail responses must not leak into proj_b"
                        );
                        assert!(app.swarm_batches_state.selected_batch_id().is_none());
                    })
                    .expect("assert proj_b remained empty after stale responses");

                any_win
                    .update(cx, |_, window, cx| {
                        let focus = app_entity.read(cx).task_pane.read(cx).focus_handle.clone();
                        focus.focus(window);
                        window.draw(cx).clear();
                        window.dispatch_action(Box::new(SelectPrevProject), cx);
                    })
                    .expect("dispatch SelectPrevProject via GPUI action");

                wait_for_ui(
                    cx,
                    "SelectPrevProject returned DeskApp to proj_a with fresh post-retry data",
                    |cx| {
                        app_entity
                            .read_with(cx, |app, _| {
                                app.center_mode == CenterMode::Project
                                    && app.project_tab == ProjectTab::Chat
                                    && app.active_project_id.as_deref()
                                        == Some(proj_a_flow.as_str())
                                    && app.active_session_id.as_deref()
                                        == Some(pm_session_id_flow.as_str())
                                    && app.swarm_batches_state.active_project_id()
                                        == Some(proj_a_flow.as_str())
                                    && !app.swarm_batches_state.is_loading()
                                    && app.swarm_batches_state.load_error().is_none()
                                    && app.swarm_batches_state.visible_batches().len() == 1
                                    && app.swarm_batches_state.visible_batches()[0].batch_id
                                        == plan_approve_id_flow
                                    && app.swarm_batches_state.selected_batch_id()
                                        == Some(plan_approve_id_flow.as_str())
                                    && app.swarm_batches_state.visible_batches()[0]
                                        .slices
                                        .get(1)
                                        .and_then(|s| s.trimmed_af_run_id())
                                        == Some(retried_run_id_flow.as_str())
                            })
                            .unwrap_or(false)
                    },
                )
                .await;

                resize_window_and_draw(
                    cx,
                    any_win,
                    520.0,
                    700.0,
                    "draw DeskApp proj_a PM panel in narrow window",
                )
                .await;

                let base_url_batch4 = base_url_flow.clone();
                let token_batch4 = token_flow.clone();
                let proj_a_batch4 = proj_a_flow.clone();
                let pm_session_id_batch4 = pm_session_id_flow.clone();
                let repo_a_batch4 = repo_a_flow.clone();
                let server_data_dir_batch4 = server_data_dir_flow.clone();
                let runtime_batch4 = Arc::clone(&runtime_flow);

                run_swarm_third_task_question_journey(
                    cx,
                    SwarmQuestionJourneyContext {
                        any_win,
                        app_entity: app_entity.clone(),
                        ui_tx: ui_tx_flow,
                        runtime: runtime_flow,
                        base_url: base_url_flow,
                        token: token_flow,
                        mobile_client: mobile_client_flow,
                        proj_a: proj_a_flow,
                        proj_b: proj_b_flow,
                        pm_session_id: pm_session_id_flow,
                        logs_dir: logs_dir_flow,
                        board_file: board_file_flow,
                        board_seq_file: board_seq_file_flow,
                        server_data_dir: server_data_dir_flow,
                        af_worktrees_dir: af_worktrees_dir_flow,
                        repo_a: repo_a_flow,
                        repo_b: repo_b_flow,
                        start_log: start_log_flow,
                        act_log: act_log_flow,
                        prev_run_s1: run_s1_flow,
                        prev_run_s2: run_s2_flow,
                        prev_retried_run_id: retried_run_id_flow,
                        prev_run_s3: run_s3_flow,
                    },
                )
                .await;

                let verify_client = desk_protocol::DeskClient::new(
                    desk_protocol::DeskConfig::new(&base_url_batch4, &token_batch4)
                        .expect("batch4 verify client config"),
                )
                .expect("batch4 verify client");
                let skill_dir = repo_a_batch4.join(".agent-flow/skills/batch4-verify");
                std::fs::create_dir_all(&skill_dir).expect("create project skill dir");
                let skill_file = skill_dir.join("SKILL.md");
                std::fs::write(
                    &skill_file,
                    "---\nname: batch4-verify\ndescription: batch4 real-server skill\n---\nInitial body\n",
                )
                .expect("write initial SKILL.md");
                let skills_resp = runtime_batch4
                    .block_on(verify_client.get_agent_config_skills(Some(&proj_a_batch4)))
                    .expect("GET /api/agent-config/skills with projectId");
                let trust_before = skills_resp
                    .project_trust
                    .as_ref()
                    .expect("owner GET /api/agent-config/skills?projectId=... must expose projectTrust");
                let cand_before = trust_before
                    .candidates
                    .iter()
                    .find(|c| c.approval.slug == "batch4-verify")
                    .expect("project skill candidate discovered")
                    .clone();
                assert!(!cand_before.approved);
                let v0 = trust_before.version.expect("projectTrust version");
                let raw_proj_cmds = runtime_batch4
                    .block_on(verify_client.list_project_slash_commands(&proj_a_batch4, None))
                    .expect("list project slash commands");
                let global_cmds = runtime_batch4
                    .block_on(verify_client.list_global_slash_commands(None))
                    .expect("list global slash commands");
                assert!(raw_proj_cmds.iter().all(|c| c.name != "batch4-verify"));
                let filtered_unapproved =
                    crate::thread_pane::slash_commands::filter_slash_commands_by_project_trust(
                        raw_proj_cmds,
                        Some(&skills_resp),
                        Some(&global_cmds),
                    );
                assert!(
                    filtered_unapproved.iter().all(|c| c.name != "batch4-verify"),
                    "unapproved project skill must not leak into slash autocomplete"
                );
                runtime_batch4
                    .block_on(verify_client.patch_project_approved_skills(
                        &proj_a_batch4,
                        std::slice::from_ref(&cand_before.approval),
                        v0,
                    ))
                    .expect("save project skill approval");
                let skills_after = runtime_batch4
                    .block_on(verify_client.get_agent_config_skills(Some(&proj_a_batch4)))
                    .expect("reload project skills after approval");
                let trust_after = skills_after
                    .project_trust
                    .as_ref()
                    .expect("projectTrust after approval");
                let v1 = trust_after.version.expect("updated version");
                assert!(v1 > v0);
                assert!(
                    trust_after
                        .candidates
                        .iter()
                        .any(|c| c.approval.slug == "batch4-verify" && c.approved)
                );
                let approved_cmds = runtime_batch4
                    .block_on(verify_client.list_project_slash_commands(&proj_a_batch4, None))
                    .expect("reload commands after approval");
                assert!(approved_cmds.iter().any(|c| c.name == "batch4-verify"));
                let filtered_approved =
                    crate::thread_pane::slash_commands::filter_slash_commands_by_project_trust(
                        approved_cmds,
                        Some(&skills_after),
                        Some(&global_cmds),
                    );
                assert!(
                    filtered_approved.iter().any(|c| c.name == "batch4-verify"),
                    "approved project skill must be available in slash autocomplete"
                );
                let stale_err = runtime_batch4
                    .block_on(verify_client.patch_project_approved_skills(
                        &proj_a_batch4,
                        std::slice::from_ref(&cand_before.approval),
                        v0,
                    ))
                    .expect_err("stale version must fail with 409 version conflict");
                assert_eq!(
                    stale_err.api_error_code().as_deref(),
                    Some(desk_protocol::PROJECT_SKILL_APPROVAL_VERSION_CONFLICT_CODE)
                );
                std::fs::write(
                    &skill_file,
                    "---\nname: batch4-verify\ndescription: batch4 real-server skill\n---\nModified body\n",
                )
                .expect("mutate SKILL.md for needs_reapproval");
                let skills_modified = runtime_batch4
                    .block_on(verify_client.get_agent_config_skills(Some(&proj_a_batch4)))
                    .expect("reload project skills after mutation");
                let trust_modified = skills_modified
                    .project_trust
                    .as_ref()
                    .expect("projectTrust after mutation");
                let cand_modified = trust_modified
                    .candidates
                    .iter()
                    .find(|c| c.approval.slug == "batch4-verify")
                    .expect("modified candidate");
                assert_ne!(cand_modified.approval.sha256, cand_before.approval.sha256);
                assert!(!cand_modified.approved);
                let modified_cmds = runtime_batch4
                    .block_on(verify_client.list_project_slash_commands(&proj_a_batch4, None))
                    .expect("reload commands after mutation");
                assert!(modified_cmds.iter().all(|c| c.name != "batch4-verify"));
                let filtered_modified =
                    crate::thread_pane::slash_commands::filter_slash_commands_by_project_trust(
                        modified_cmds,
                        Some(&skills_modified),
                        Some(&global_cmds),
                    );
                assert!(
                    filtered_modified.iter().all(|c| c.name != "batch4-verify"),
                    "mutated project skill requiring reapproval must fail closed in slash autocomplete"
                );
                let _ = runtime_batch4.block_on(verify_client.patch_project_approved_skills(
                    &proj_a_batch4,
                    &[],
                    v1,
                ));
                let _ = std::fs::remove_dir_all(repo_a_batch4.join(".agent-flow/skills"));

                let initial_submit = crate::new_session_modal::NewSessionSubmit {
                    project_id: Some(proj_a_batch4.clone()),
                    provider: Some("claude".to_string()),
                    model: None,
                    effort: None,
                    account_id: None,
                    text: "/skill:write-for-work /skill:rust-check\n    let x  =  1;".to_string(),
                    attachments: Vec::new(),
                    work_key: Some("b4-work-key-1".to_string()),
                    issue: None,
                    autonomy: None,
                    pinned_skills: Vec::new(),
                };
                let mut multi_req =
                    crate::backend::build_new_session_start_request(initial_submit.clone());
                multi_req.create_worktree = Some(false);
                multi_req.title = Some("batch4 pinned skills & resume".to_string());
                assert_eq!(
                    multi_req.pinned_skills,
                    vec!["write-for-work".to_string(), "rust-check".to_string()]
                );
                assert_eq!(multi_req.text.as_deref(), Some("    let x  =  1;"));
                let pinned_start = runtime_batch4
                    .block_on(verify_client.start_session(&multi_req))
                    .expect("start_session with 2 pinnedSkills");
                let started_sid = match pinned_start {
                    desk_protocol::StartSessionOutcome::Started { session_id, .. }
                    | desk_protocol::StartSessionOutcome::Queued { session_id, .. }
                    | desk_protocol::StartSessionOutcome::Joined { session_id } => session_id,
                    other => panic!("unexpected start_session outcome: {other:?}"),
                };
                let mut retry_submit = initial_submit;
                retry_submit.work_key = None;
                retry_submit.text = multi_req.text.clone().unwrap_or_default();
                retry_submit.pinned_skills = multi_req.pinned_skills.clone();
                let mut retry_req = crate::backend::build_new_session_start_request(retry_submit);
                retry_req.create_worktree = Some(false);
                assert_eq!(retry_req.work_key, None);
                assert_eq!(
                    retry_req.pinned_skills,
                    vec!["write-for-work".to_string(), "rust-check".to_string()]
                );
                assert_eq!(retry_req.text.as_deref(), Some("    let x  =  1;"));
                let pinned_retry_outcome = runtime_batch4
                    .block_on(verify_client.start_session(&retry_req))
                    .expect("retry start_session preserving pinnedSkills");
                let retry_sid = match pinned_retry_outcome {
                    desk_protocol::StartSessionOutcome::Started { session_id, .. }
                    | desk_protocol::StartSessionOutcome::Queued { session_id, .. }
                    | desk_protocol::StartSessionOutcome::Joined { session_id } => session_id,
                    other => panic!("unexpected retry start_session outcome: {other:?}"),
                };
                let read_session_start_meta = |sid: &str| -> serde_json::Value {
                    let db_path = std::fs::read_dir(&server_data_dir_batch4)
                        .expect("read server_data_dir")
                        .filter_map(Result::ok)
                        .map(|e| e.path())
                        .find(|p| {
                            p.extension()
                                .and_then(|e| e.to_str())
                                .is_some_and(|e| matches!(e, "db" | "sqlite" | "sqlite3"))
                        })
                        .expect("server sqlite db in server_data_dir");
                    let out = std::process::Command::new("sqlite3")
                        .arg("-readonly")
                        .arg("-bail")
                        .arg(&db_path)
                        .arg(format!(
                            "SELECT COALESCE(start_meta, '') FROM sessions WHERE id = '{}';",
                            sid.replace('\'', "''")
                        ))
                        .output()
                        .expect("query sessions.start_meta via sqlite3");
                    assert!(
                        out.status.success(),
                        "sqlite3 start_meta query failed: {}",
                        String::from_utf8_lossy(&out.stderr)
                    );
                    let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    serde_json::from_str(&raw).unwrap_or_else(|e| {
                        panic!("expected valid start_meta JSON for {sid}, got {raw:?}: {e}")
                    })
                };
                let started_meta = read_session_start_meta(&started_sid);
                assert_eq!(
                    started_meta.get("pinnedSkills"),
                    Some(&serde_json::json!(["write-for-work", "rust-check"])),
                    "real server must persist startMeta.pinnedSkills on initial start_session: {started_meta}"
                );
                let retry_meta = read_session_start_meta(&retry_sid);
                assert_eq!(
                    retry_meta.get("pinnedSkills"),
                    Some(&serde_json::json!(["write-for-work", "rust-check"])),
                    "real server must persist startMeta.pinnedSkills on conflict-retry start_session: {retry_meta}"
                );
                let _ = runtime_batch4.block_on(verify_client.stop_session(&retry_sid));
                let _ = runtime_batch4.block_on(verify_client.stop_session(&started_sid));
                let resume_resp = runtime_batch4
                    .block_on(verify_client.resume_session_recovery(&started_sid))
                    .expect("POST /api/sessions/:id/resume-recovery on real server");
                assert!(
                    resume_resp.ok || resume_resp.turn_id.is_some(),
                    "resume-recovery must acknowledge or create turn: {resume_resp:?}"
                );
                let _ = runtime_batch4.block_on(verify_client.stop_session(&started_sid));

                let b4_bot = runtime_batch4
                    .block_on(verify_client.create_bot(&desk_protocol::CreateBotRequest {
                        slug: "batch4-skill-guard-bot".to_string(),
                        display_name: "Batch4 Skill Guard Bot".to_string(),
                        kind: "desk".to_string(),
                        role: "assistant".to_string(),
                        autonomy_level: 1,
                        write_mode: None,
                        instructions_md: None,
                        execution_mode: None,
                        origin_template_id: None,
                        exec_host_id: None,
                        agent_harness: None,
                        account_id: None,
                        capabilities: None,
                        avatar_seed: None,
                        subagent_config: None,
                    }))
                    .expect("create bot for #5170 real-server verification");
                let withdrawn_install_res = runtime_batch4.block_on(
                    verify_client.install_bot_skill_release(
                        &b4_bot.bot_id,
                        &desk_protocol::InstallBotSkillReleaseRequest {
                            id: "grilling".to_string(),
                            version: "1.0.0".to_string(),
                            expected_tree_sha256:
                                "c430f457b15fd1ae711eaebc7a11aed3d0ae4e961562b6ef7b1d3def7f0bc6ef"
                                    .to_string(),
                        },
                    ),
                );
                let withdrawn_err = withdrawn_install_res.expect_err(
                    "real server must reject installing withdrawn skill release grilling@1.0.0",
                );
                assert_eq!(
                    withdrawn_err.api_error_code().as_deref(),
                    Some("release_revoked"),
                    "withdrawn release with real tree_sha256 must fail with release_revoked, got {withdrawn_err:?}"
                );
                let real_bot_skills = runtime_batch4
                    .block_on(verify_client.list_bot_skills(&b4_bot.bot_id))
                    .expect("GET /api/bots/:id/skills on real server");
                assert!(
                    real_bot_skills.iter().all(|s| s.skill_id != "grilling"),
                    "withdrawn skill must not appear pinned after rejected install"
                );
                let mut wf_guard = crate::features::workflows::workflow_modal::WorkflowModalState::default();
                wf_guard.set_capabilities(Some(desk_protocol::Capabilities {
                    schema: desk_protocol::CAPABILITIES_SCHEMA,
                    items: std::collections::BTreeMap::from([(
                        desk_protocol::CapabilityId::BotsWorkflowTriggersSkills
                            .id()
                            .to_string(),
                        desk_protocol::CapabilityState::Available,
                    )]),
                    ..Default::default()
                }));
                wf_guard.reset_for_bot(
                    b4_bot.bot_id.clone(),
                    None,
                    desk_protocol::HostMode::Normal,
                    false,
                );
                assert!(!wf_guard.can_toggle_skill("grilling"));
                wf_guard.set_available_skills(vec![desk_protocol::BotSkillItem {
                    bot_id: b4_bot.bot_id.clone(),
                    skill_id: "grilling".to_string(),
                    name: "Grilling".to_string(),
                    description: String::new(),
                    version: Some("1.0.0".to_string()),
                    origin: "reviewed".to_string(),
                    tree_sha256: String::new(),
                    instructions_bytes: 0,
                    pinned_at: 0,
                    triggers: Vec::new(),
                    allowed_tools: Vec::new(),
                    withdrawn: Some(desk_protocol::BotSkillWithdrawn {
                        reason: "withdrawn_release".to_string(),
                        replacement: Some("plan-review-v2".to_string()),
                    }),
                }]);
                wf_guard
                    .name_composer
                    .replace_text_in_range(None, "철회 차단 검증 흐름");
                assert!(!wf_guard.can_toggle_skill("grilling"));
                wf_guard.skill_ids.push("grilling".to_string());
                let withdrawn_wf_err = wf_guard
                    .build_payload()
                    .expect_err("withdrawn skill must fail build_payload");
                assert!(
                    withdrawn_wf_err.contains("철회"),
                    "workflow modal must reject specifically for withdrawn skill, got: {withdrawn_wf_err}"
                );
                assert!(wf_guard.can_toggle_skill("grilling"));
                wf_guard.toggle_skill("grilling");
                assert!(wf_guard.skill_ids.is_empty());
                assert!(
                    wf_guard.build_payload().is_ok(),
                    "unpinning withdrawn skill must allow saving workflow"
                );
                let _ = runtime_batch4.block_on(verify_client.delete_bot(&b4_bot.bot_id));

                let work_tasks_list = runtime_batch4
                    .block_on(verify_client.get_pm_work_tasks(&pm_session_id_batch4))
                    .expect("GET /api/sessions/:id/work-tasks");
                assert_eq!(work_tasks_list.schema, desk_protocol::WORK_TASKS_SCHEMA);
                assert!(desk_protocol::is_empty_plan_body("{}"));
                assert!(desk_protocol::is_empty_plan_body("{\"allowedPrompts\":[]}"));
                assert!(!desk_protocol::is_empty_plan_body("1. 단계별 계획"));
                assert_eq!(
                    crate::pm_work_tasks::sanitize_pm_display_text(
                        "/Users/alice/My Project/file.rs alice@example.com"
                    ),
                    "[경로 숨김] [계정 숨김]"
                );

                backend_flow.shutdown();
                if let Ok(mut guard) = server_guard_exit.lock() {
                    drop(guard.take());
                }
                if let Ok(mut guard) = tmp_guard_exit.lock() {
                    drop(guard.take());
                }
                println!(
                    "pm_batch_swarm_real_server_journey: PASSED reject_zero_starts=true approve_once=true producer_question=true selective_retry=true stale_project_discard=true desk_app_pm_panel=true swarm_question_keep=true swarm_question_change=true swarm_question_custom=true swarm_question_multi=true unlinked_controls_preserved=true af_run_forgery_rejected=true batch_completed=true plan_workflow_approved=true blocked_project_environment=true"
                );
                cx.update(|cx| cx.quit()).ok();
                std::process::exit(0);
            })
            .detach();
        });
}
