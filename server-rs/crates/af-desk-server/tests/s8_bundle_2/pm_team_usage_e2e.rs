#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use af_desk_db::write_usage::{
    CodexCumulativeContext, UsageStage, move_running_usage_on_conn,
    record_turn_usage_and_limits_on_conn,
};
use af_desk_db::{DeskDb, RecordTurnUsageInput, ThreadOrigin, ThreadTotal, TokenCells};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::c51_todo_subagent_lifecycle::{
    http_req, http_req_with_token, migrations_dir, shutdown_subagent_server,
    spawn_subagent_server_with_env, unique_temp_dir, write_executable,
};

const SCRIPTED_CLI: &str = r#"#!/usr/bin/env python3
import json, os, re, secrets, sys, time
from datetime import datetime, timezone
from pathlib import Path

here = Path(sys.argv[0]).parent
home = Path(os.environ["HOME"])
turns = json.loads((here / "turns.json").read_text())
provider = (here / "provider").read_text()
notes = here if os.access(here, os.W_OK) else Path(os.environ["TMPDIR"])

def thread_id(name):
    path = here / "ids.json"
    ids = json.loads(path.read_text()) if path.exists() else {}
    if name not in ids:
        raw = "%012x7%03x8%015x" % (int(time.time() * 1000), secrets.randbits(12), secrets.randbits(60))
        ids[name] = "-".join((raw[:8], raw[8:12], raw[12:16], raw[16:20], raw[20:]))
        path.write_text(json.dumps(ids))
    return ids[name]

def fill(value):
    now = datetime.now(timezone.utc)
    text = json.dumps(value).replace("@now", now.strftime("%Y-%m-%dT%H:%M:%S.%fZ"))
    text = text.replace("@second", now.strftime("%Y-%m-%dT%H:%M:%SZ"))
    return json.loads(re.sub(r"@id:(\w+)", lambda found: thread_id(found[1]), text))

def flag(name, default):
    return Path(sys.argv[sys.argv.index(name) + 1]) if name in sys.argv else default

def place(path):
    kind, _, rest = path.partition(":")
    if kind == "rollout":
        made = thread_id(rest)
        day = datetime.fromtimestamp(int(made.replace("-", "")[:12], 16) / 1000)
        return home / ".codex/sessions" / day.strftime("%Y/%m/%d") / f"rollout-{made}.jsonl".replace("rollout-", "rollout-t-")
    if kind == "brain":
        return flag("--gemini-dir", home / ".gemini") / flag("--app-data-dir", Path("antigravity-cli")) / "brain" / rest
    return home / path

def send(row):
    print(json.dumps(fill(row)), flush=True)

def send_answer():
    send({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": lead,
            "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "answer"}}}})

def play(steps):
    for kind, *args in steps:
        if kind == "send":
            send(args[0])
        elif kind == "write":
            path = place(args[0])
            path.parent.mkdir(parents=True, exist_ok=True)
            with path.open("a") as out:
                out.writelines(json.dumps(fill(row)) + "\n" for row in args[1])
        elif kind == "gate":
            (notes / "reached").write_text(args[0])
            until = time.monotonic() + 40
            while not (here / args[0]).exists() and time.monotonic() < until:
                time.sleep(0.05)
        elif kind == "delivery":
            incoming = json.loads(sys.stdin.readline())
            with (notes / "delivered").open("a") as out:
                out.write(json.dumps(incoming) + "\n")
            if args[0] == "silent":
                continue
            if args[0] in ("late", "late-reject"):
                time.sleep(5.6)
            if provider == "claude":
                assert "--replay-user-messages" in sys.argv and "--input-format" in sys.argv
                send(dict(incoming, isReplay=True))
            elif args[0] in ("reject", "late-reject"):
                send({"jsonrpc":"2.0","id":incoming["id"],"error":{"code":-32602,"message":"rejected"}})
            else:
                reply(incoming["id"], {"stopReason":"end_turn","usage":args[1]})
        elif kind == "after-primary":
            send_answer()
            reply(rid, {"stopReason":"end_turn","usage":args[0]})
            send(args[1])
            if len(args) > 2:
                reply(incoming["id"], {"stopReason":"end_turn","usage":args[2]})
            else:
                os.close(0)
                send({"jsonrpc":"2.0","id":313,"method":"unsupported","params":{}})
                time.sleep(0.3)
            sys.exit(0)
        elif kind == "stdin":
            assert json.loads(sys.stdin.readline())["type"] == "user"
        elif kind == "working":
            import select
            assert not select.select([sys.stdin], [], [], 4.2)[0]
        elif kind == "eof":
            import select
            start = time.monotonic()
            ready = select.select([sys.stdin], [], [], 7)[0]
            assert ready and sys.stdin.readline() == ""
            (notes / "elapsed").write_text(str(time.monotonic() - start))
        elif kind == "exit":
            sys.exit(args[0])

def next_turn():
    path = notes / "played"
    played = len(path.read_text()) if path.exists() else 0
    path.write_text("x" * (played + 1))
    return turns[min(played, len(turns) - 1)]

if provider in ("claude", "codex"):
    play(next_turn())
    sys.exit(0)

lead = (here / "lead").read_text()

def reply(rid, result):
    send({"jsonrpc": "2.0", "id": rid, "result": result})

for raw in sys.stdin:
    msg = json.loads(raw)
    method, rid = msg.get("method"), msg.get("id")
    if method == "initialize":
        reply(rid, {"protocolVersion": 1, "agentCapabilities": {"mcpCapabilities": {"http": True}}})
    elif method in ("session/new", "session/load", "session/resume"):
        reply(rid, {"sessionId": lead, "configOptions": [],
            "modes": {"availableModes": [{"id": "default"}, {"id": "plan"}]},
            "models": {"currentModelId": "gemini-4-neon-high",
                "availableModels": [{"modelId": "gemini-4-neon-high"}]}})
    elif method == "session/prompt":
        steps = next_turn()
        play([step for step in steps if step[0] not in ("answer", "whole")])
        whole = next((step[1] for step in steps if step[0] == "whole"), {})
        send_answer()
        reply(rid, next(step[1] for step in steps if step[0] == "answer"))
    elif method == "_x.ai/hooks/list":
        reply(rid, {"result": {"hooks": [
            {"name": "plugin/desk-ask-first/", "matcher": matcher, "disabled": False}
            for matcher in ("^Bash$", "^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$")]}})
    elif method in ("session/set_mode", "session/set_config_option") and provider == "agy":
        asked = msg["params"].get("modeId") or msg["params"].get("value")
        reply(rid, {"configOptions": [{"id": "mode", "type": "select", "currentValue": asked,
            "options": [{"value": "code"}, {"value": "plan"}]}]})
    elif method == "_x.ai/session/usage":
        reply(rid, {"usage": whole})
    elif method is not None and rid is not None:
        reply(rid, {})
"#;

fn recorded() -> Value {
    serde_json::from_str(include_str!("../fixtures/recorded_team_usage.json"))
        .expect("recorded team usage")
}

fn list(rows: &Value) -> &[Value] {
    rows.as_array().expect("recorded rows")
}

fn sends(rows: &[Value]) -> Vec<Value> {
    rows.iter().map(|row| json!(["send", row])).collect()
}

fn claude_records(recording: &Value, leader: usize, mates: &[usize]) -> Vec<Value> {
    let lead = recording["lead"].as_str().expect("claude session");
    let dir = format!(".claude/projects/work/{lead}");
    let mut steps = vec![json!([
        "write",
        format!("{dir}.jsonl"),
        list(&recording["leader"])[..leader]
    ])];
    let recorded = recording["mates"].as_object().expect("teammate records");
    for ((name, rows), count) in recorded.iter().zip(mates) {
        let path = format!("{dir}/subagents/{name}");
        steps.push(json!(["write", path, list(rows)[..*count]]));
    }
    steps
}

fn codex_opening(thread: &str) -> Vec<Value> {
    sends(&[
        json!({"type": "thread.started", "thread_id": format!("@id:{thread}")}),
        json!({"type": "turn.started"}),
    ])
}

fn codex_usage(tokens: i64) -> Value {
    json!({"input_tokens": tokens, "cached_input_tokens": 0, "cache_write_input_tokens": 0,
        "output_tokens": 0, "reasoning_output_tokens": 0, "total_tokens": tokens})
}

fn codex_count(usage: &Value) -> Value {
    json!({"timestamp": "@now", "type": "event_msg", "payload": {"type": "token_count",
        "info": {"total_token_usage": usage}}})
}

fn codex_closing(usage: &Value) -> Vec<Value> {
    sends(&[
        json!({"type": "item.completed", "item": {"id": "item_9", "type": "agent_message",
            "text": "answer"}}),
        json!({"type": "turn.completed", "usage": usage}),
    ])
}

fn codex_finished(tokens: i64) -> Vec<Value> {
    let usage = codex_usage(tokens);
    let mut steps = codex_opening("lead");
    steps.push(json!(["write", "rollout:lead", [codex_count(&usage)]]));
    steps.extend(codex_closing(&usage));
    steps
}

fn codex_cut(tokens: i64) -> Vec<Value> {
    let mut steps = codex_opening("lead");
    let count = codex_count(&codex_usage(tokens));
    steps.push(json!(["write", "rollout:lead", [count]]));
    steps.push(json!(["exit", 1]));
    steps
}

fn codex_cut_at_limit(tokens: i64) -> Vec<Value> {
    let mut steps = codex_opening("lead");
    let count = codex_count(&codex_usage(tokens));
    steps.push(json!(["write", "rollout:lead", [count]]));
    steps.push(json!(["gate", "never"]));
    steps
}

fn cut_by_share(tokens: i64) -> Vec<Value> {
    let mut steps = codex_opening("lead");
    steps.push(json!(["send", {"type": "token_count",
        "info": {"last_token_usage": codex_usage(tokens)}}]));
    steps.push(json!(["exit", 1]));
    steps
}

fn codex_team(recording: &Value, hold: bool) -> Vec<Value> {
    let mut steps = codex_opening("lead");
    steps.push(json!(["write", "rollout:lead", recording["leader"]]));
    for (index, rows) in list(&recording["mates"]).iter().enumerate() {
        let mate = format!("mate{index}");
        let call = |stage: &str, status: &str| {
            json!({"type": stage, "item": {"id": format!("spawn{index}"),
                "type": "collab_tool_call", "tool": "spawn_agent",
                "sender_thread_id": "@id:lead", "receiver_thread_ids": [format!("@id:{mate}")],
                "prompt": null, "agents_states": {}, "status": status}})
        };
        steps.extend(sends(&[
            call("item.started", "in_progress"),
            call("item.completed", "completed"),
        ]));
        steps.push(json!(["write", format!("rollout:{mate}"), rows]));
    }
    if hold {
        steps.push(json!(["gate", "release"]));
    }
    let last = list(&recording["leader"])
        .iter()
        .rev()
        .find_map(|row| row.pointer("/payload/info/total_token_usage"))
        .expect("leader total");
    steps.extend(codex_closing(last));
    steps
}

fn codex_with_mate(lead: i64, mate: i64, gate: Option<&str>) -> Vec<Value> {
    let spawned = |stage: &str, status: &str| {
        json!({"type": stage, "item": {"id": "spawn0", "type": "collab_tool_call",
            "tool": "spawn_agent", "sender_thread_id": "@id:lead",
            "receiver_thread_ids": ["@id:mate0"], "prompt": null, "agents_states": {},
            "status": status}})
    };
    let usage = codex_usage(lead);
    let mut steps = codex_opening("lead");
    steps.push(json!(["write", "rollout:lead", [codex_count(&usage)]]));
    steps.extend(sends(&[
        spawned("item.started", "in_progress"),
        spawned("item.completed", "completed"),
    ]));
    let started = |turn: &str, parent: Option<&str>| {
        json!({"timestamp": "@now", "type": "event_msg", "payload": {"type": "task_started",
            "turn_id": turn, "turn_attribution": {"parent_turn_id": parent,
                "root_turn_id": "turn-1"}}})
    };
    let record = json!({"timestamp": "@now", "type": "token_usage_record", "payload": {
        "turn_id": "turn-2", "root_turn_id": "turn-1", "turn_token_usage": codex_usage(mate)}});
    let rows = json!([
        {"timestamp": "@now", "type": "session_meta", "payload": {"agent_path": "/root/alpha"}},
        started("turn-1", None),
        started("turn-2", Some("turn-1")),
        record,
        codex_count(&codex_usage(mate)),
    ]);
    steps.push(json!(["write", "rollout:mate0", rows]));
    if let Some(gate) = gate {
        steps.push(json!(["gate", gate]));
    }
    steps.extend(codex_closing(&usage));
    steps
}

fn agy_update(usage: &Value) -> Value {
    json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": AGY_LEAD,
        "update": {"sessionUpdate": "usage_update", "used": 1, "size": 1_048_576,
            "_meta": {"antigravity": {"turnUsage": usage}}}}})
}

const AGY_LEAD: &str = "8e1b068c-21b9-4fda-8000-000000000031";
const GROK_LEAD: &str = "77449184-303f-4781-8000-000000000014";
const AGY_MATES: [(&str, &str); 2] = [
    ("alpha", "c6659d15-69df-4b13-8000-000000000032"),
    ("beta", "7248f9c0-ba53-4454-8000-000000000033"),
];

fn agy_team(recording: &Value) -> Vec<Value> {
    let mut members = json!({"coordinator": {"conversation_id": AGY_LEAD, "role": "coordinator"}});
    for (name, id) in AGY_MATES {
        members[name] = json!({"conversation_id": id, "role": "worker",
            "model": "gemini-4-neon-high", "phase": "RUNNING", "killed": false});
    }
    let mut steps = vec![json!([
        "write",
        format!("brain:{AGY_LEAD}/.system_generated/swarm/members.json"),
        [{"members": members}]
    ])];
    let transcript = |id: &str| format!("brain:{id}/.system_generated/logs/transcript.jsonl");
    for ((_, id), rows) in AGY_MATES.iter().zip(list(&recording["mates"])) {
        steps.push(json!(["write", transcript(id), rows]));
    }
    if let Some(rows) = recording["leader"].as_array() {
        steps.push(json!(["write", transcript(AGY_LEAD), rows]));
    }
    let updates: Vec<Value> = list(&recording["updates"]).iter().map(agy_update).collect();
    steps.extend(sends(&updates));
    steps.push(json!(["gate", "release"]));
    steps
}

fn agy_answer(usage: &Value) -> Value {
    json!(["answer", {"stopReason": "end_turn", "usage": usage}])
}

fn grok_event(session: &str, update: Value) -> Value {
    json!({"jsonrpc": "2.0", "method": "_x.ai/session_notification",
        "params": {"sessionId": session, "update": update}})
}

fn grok_team(recording: &Value, whole: &Value) -> Vec<Value> {
    let member = |kind: &str, id: &str| {
        grok_event(
            GROK_LEAD,
            json!({"sessionUpdate": kind, "subagent_id": id, "child_session_id": id,
                "parent_session_id": GROK_LEAD, "subagent_type": "general-purpose",
                "description": id, "model": "grok-4.7-high", "status": "completed",
                "tokens_used": 0, "output": "answer"}),
        )
    };
    let mut rows = vec![
        member("subagent_spawned", "mate2"),
        member("subagent_spawned", "mate3"),
    ];
    for heard in list(&recording["heard"]) {
        rows.push(match heard["answered"].as_str() {
            Some(who) => grok_event(
                if who == "lead" { GROK_LEAD } else { who },
                json!({"sessionUpdate": "response_completed",
                    "usage": {"input_tokens": 0, "output_tokens": 0}}),
            ),
            None => json!({"jsonrpc": "2.0", "method": "session/update", "params": {
                "sessionId": GROK_LEAD, "_meta": {"totalTokens": heard["context"]},
                "update": {"sessionUpdate": "agent_thought_chunk",
                    "content": {"type": "text", "text": "work"}}}}),
        });
    }
    let mut steps = sends(&rows);
    steps.push(json!(["gate", "release"]));
    steps.extend(sends(&[
        member("subagent_finished", "mate2"),
        member("subagent_finished", "mate3"),
    ]));
    steps.push(json!(["whole", whole]));
    steps.push(json!(["answer", {"stopReason": "end_turn",
        "_meta": {"promptId": "first", "usage": whole}}]));
    steps
}

async fn serve(root: &Path, env: &[(&str, &str)]) -> (tokio::process::Child, u16) {
    let [home, tmp] = ["home", "tmp"].map(|dir| root.join(dir).display().to_string());
    let places = [
        ("HOME", home.as_str()),
        ("AFDESK_HOME", home.as_str()),
        ("TMPDIR", tmp.as_str()),
    ];
    let env = [&places, env].concat();
    spawn_subagent_server_with_env(root, &root.join("bin/scripted-cli"), &env).await
}

fn note(root: &Path, name: &str) -> Option<String> {
    let mut dirs = vec![root.join("bin"), root.join("tmp")];
    while let Some(dir) = dirs.pop() {
        if let Ok(text) = fs::read_to_string(dir.join(name)) {
            return Some(text);
        }
        let entries = fs::read_dir(&dir).into_iter().flatten().flatten();
        dirs.extend(
            entries
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .map(|entry| entry.path()),
        );
    }
    None
}

struct Room {
    root: PathBuf,
    server: tokio::process::Child,
    port: u16,
    sid: String,
    turns: usize,
}

impl Room {
    async fn open(provider: &str, turns: &[Vec<Value>], env: &[(&str, &str)]) -> Self {
        let mut room = Self::idle(provider, turns, env).await;
        let cwd = room.root.join("work");
        let text = if provider == "agy" {
            "/swarm Delegate work"
        } else {
            "Delegate work"
        };
        let ask = json!({"text": text, "provider": provider, "cwd": cwd});
        let created = room.ask(Method::POST, "/api/sessions", ask).await;
        room.sid = created["sessionId"].as_str().expect("session").to_string();
        room.turns = 1;
        room
    }

    async fn idle(provider: &str, turns: &[Vec<Value>], env: &[(&str, &str)]) -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let instance = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = unique_temp_dir(&format!("usage-{provider}-{instance}"));
        for dir in ["lock", "data", "work", "bin", "home", "tmp"] {
            fs::create_dir_all(root.join(dir)).expect("server dir");
        }
        write_executable(&root.join("bin/scripted-cli"), SCRIPTED_CLI);
        fs::write(root.join("bin/turns.json"), json!(turns).to_string()).expect("turns");
        fs::write(root.join("bin/provider"), provider).expect("provider");
        let lead = if provider == "grok" {
            GROK_LEAD
        } else {
            AGY_LEAD
        };
        fs::write(root.join("bin/lead"), lead).expect("lead");
        let (server, port) = serve(&root, env).await;
        let room = Self {
            root,
            server,
            port,
            sid: String::new(),
            turns: 0,
        };
        let wait = json!({"sessions": {"continueAfterRestart": false}});
        room.ask(Method::PATCH, "/api/settings", wait).await;
        room
    }

    async fn ask(&self, method: Method, path: &str, body: Value) -> Value {
        let (status, answer) = http_req(self.port, method, path, Some(body))
            .await
            .expect("request");
        assert!(status.is_success(), "{path}: {answer}");
        answer
    }

    async fn get(&self, path: &str) -> Value {
        let (status, body) = http_req(self.port, Method::GET, path, None)
            .await
            .expect("read");
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body
    }

    async fn usage(&self) -> (i64, bool) {
        let usage = self.get(&format!("/api/usage/sessions/{}", self.sid)).await;
        (
            usage["totals"]["totalTokens"].as_i64().expect("total"),
            usage["usageComplete"] != false,
        )
    }

    async fn usage_when(&self, settled: impl Fn((i64, bool)) -> bool) -> (i64, bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(25);
        loop {
            let usage = self.usage().await;
            if settled(usage) {
                return usage;
            }
            let last = format!("{usage:?}");
            assert!(
                tokio::time::Instant::now() < deadline,
                "{}: usage stayed {last}",
                self.root.display()
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn turn_end(&self) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(25);
        loop {
            let snap = self
                .get(&format!("/api/sessions/{}/snapshot", self.sid))
                .await;
            let turns = snap["turns"].as_array().expect("turns");
            let last = turns.last().map_or(&Value::Null, |turn| &turn["status"]);
            if snap["session"]["status"] != "running"
                && turns.len() == self.turns
                && last != "queued"
            {
                return last.clone();
            }
            assert!(tokio::time::Instant::now() < deadline, "{snap}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn post(&self, action: &str, body: Value) {
        let path = format!("/api/sessions/{}/{action}", self.sid);
        self.ask(Method::POST, &path, body).await;
    }

    async fn say(&mut self) {
        self.post("messages", json!({"text": "go on"})).await;
        self.turns += 1;
    }

    fn release(&self, gate: &str) {
        fs::write(self.root.join("bin").join(gate), "").expect("release");
    }

    async fn reached(&self, gate: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while note(&self.root, "reached").as_deref() != Some(gate) {
            assert!(tokio::time::Instant::now() < deadline, "{gate} not reached");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn start_again(&mut self) {
        (self.server, self.port) = serve(&self.root, &[]).await;
    }

    async fn killed_and_started_again(&mut self) {
        self.server.kill().await.expect("kill server");
        self.start_again().await;
    }

    async fn budget_notices(&self) -> Vec<Value> {
        let path = format!("/api/sessions/{}/snapshot", self.sid);
        let snap = self.get(&path).await;
        let items = snap["items"].as_array().expect("items");
        let is_ours = |item: &&Value| {
            let code = item["code"].as_str().unwrap_or_default();
            item["kind"] == "notice" && code.starts_with("team_budget_")
        };
        items
            .iter()
            .map(|entry| &entry["item"])
            .filter(is_ours)
            .cloned()
            .collect()
    }

    fn with_db<T>(&self, read: impl FnOnce(&DeskDb) -> T) -> T {
        let path = self.root.join("data/agentflow.db");
        let db = DeskDb::open(&path, Some(&migrations_dir())).expect("reopen");
        let found = read(&db);
        db.close().expect("close");
        found
    }

    async fn stop(mut self) {
        shutdown_subagent_server(&mut self.server).await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn first_result(stream: &[Value]) -> usize {
    stream
        .iter()
        .position(|row| row["type"] == "result")
        .expect("recorded result")
}

#[tokio::test]
async fn a_finished_team_replaces_its_running_usage_with_the_recorded_sum() {
    let recorded = recorded();
    let big = list(&recorded["claude_big"]["stream"]);
    let (so_far, last) = big.split_at(big.len() - 1);
    let mut claude = sends(so_far);
    claude.push(json!(["gate", "release"]));
    claude.extend(sends(last));
    let mut agy = agy_team(&recorded["agy_team"]);
    agy.push(agy_answer(&recorded["agy_team"]["result"]));
    let whole = &recorded["grok_team"]["whole"];
    let cases = [
        ("claude", claude, 647_929),
        ("agy", agy, 264_649),
        ("codex", codex_team(&recorded["codex_team"], true), 154_724),
        ("grok", grok_team(&recorded["grok_killed"], whole), 194_916),
    ];
    futures_util::future::join_all(cases.into_iter().map(|(provider, turn, sum)| async move {
        let mut room = Room::open(provider, &[turn], &[]).await;
        let (running, _) = room.usage_when(|(total, _)| total > 0).await;
        assert!(running <= sum, "{provider}: {running}");
        assert!(!room.usage().await.1, "{provider}");
        room.release("release");
        assert_eq!(room.turn_end().await, "completed", "{provider}");
        assert_eq!(room.usage().await, (sum, true), "{provider}");
        room.killed_and_started_again().await;
        assert_eq!(room.usage().await, (sum, true), "{provider}");
        room.stop().await;
    }))
    .await;
}

#[tokio::test]
async fn a_turn_cut_by_a_killed_server_is_counted_once_and_stays_incomplete() {
    let recorded = recorded();
    let hang = || json!(["gate", "never"]);
    let cut_claude = |case: &str, rows: usize, leader: usize, mates: &[usize]| {
        let recording = &recorded[case];
        let mut steps = sends(&list(&recording["stream"])[..rows]);
        steps.extend(claude_records(recording, leader, mates));
        steps.push(hang());
        steps
    };
    let agents = list(&recorded["claude_agents_cut"]["stream"]);
    let killed = &recorded["claude_killed"];
    let mut cut_agy = agy_team(&recorded["agy_killed"]);
    cut_agy.push(hang());
    cut_agy.retain(|step| step[1] != "release");
    let resumed_agy = vec![
        json!(["send", agy_update(&recorded["agy_killed"]["resumed"])]),
        agy_answer(&recorded["agy_killed"]["resumed"]),
    ];
    let mut cut_grok = grok_team(&recorded["grok_killed"], &json!({}));
    cut_grok.retain(|step| step[1] != "release");
    cut_grok.insert(cut_grok.len() - 4, hang());
    let mut cases = vec![
        (
            "claude",
            vec![cut_claude(
                "claude_agents_cut",
                first_result(agents) + 1,
                2,
                &[1],
            )],
            vec![93_932],
        ),
        (
            "claude",
            vec![cut_claude(
                "claude_agents_cut",
                agents.len() - 1,
                4,
                &[4, 5],
            )],
            vec![380_234],
        ),
        (
            "claude",
            vec![
                cut_claude("claude_killed", list(&killed["stream"]).len(), 2, &[1, 1]),
                sends(list(&killed["resumed"])),
            ],
            vec![69_129, 96_877],
        ),
        ("agy", vec![cut_agy, resumed_agy], vec![89_077, 116_580]),
        ("grok", vec![cut_grok], vec![187_131]),
    ];
    for (case, cut, whole) in [
        ("codex_killed_app", 102_433, 139_275),
        ("codex_killed_exec", 100_036, 134_016),
    ] {
        let record = list(&recorded[case]["record"]);
        let starts: Vec<usize> = (0..record.len())
            .filter(|index| record[*index]["payload"]["type"] == "task_started")
            .collect();
        let turns = [
            &record[..starts[1]],
            &record[starts[1]..starts[2]],
            &record[starts[2]..],
        ]
        .map(|rows| {
            let mut steps = codex_opening("lead");
            steps.push(json!(["write", "rollout:lead", rows]));
            if rows.last().expect("record")["payload"]["type"] == "task_complete" {
                let total = rows
                    .iter()
                    .rev()
                    .find_map(|row| row.pointer("/payload/info/total_token_usage"));
                steps.extend(codex_closing(total.expect("thread total")));
            } else {
                steps.push(hang());
            }
            steps
        });
        cases.push(("codex", turns.to_vec(), vec![cut, whole]));
    }
    futures_util::future::join_all(cases.into_iter().map(|(provider, turns, sums)| async move {
        let before_cut = turns.len() - sums.len();
        let mut room = Room::open(provider, &turns, &[]).await;
        let mut settled = 0;
        for _ in 0..before_cut {
            assert_eq!(room.turn_end().await, "completed", "{provider}");
            settled = room.usage().await.0;
            room.say().await;
        }
        room.reached("never").await;
        room.usage_when(|(total, _)| total > settled).await;
        room.killed_and_started_again().await;
        assert_eq!(
            room.usage_when(|usage| usage.0 >= sums[0]).await,
            (sums[0], false),
            "{provider}"
        );
        room.killed_and_started_again().await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(room.usage().await, (sums[0], false), "{provider}");
        for sum in &sums[1..] {
            room.turn_end().await;
            room.say().await;
            assert_eq!(room.turn_end().await, "completed", "{provider}");
            assert_eq!(room.usage().await, (*sum, false), "{provider}");
        }
        room.stop().await;
    }))
    .await;
}

fn codex_threads(db: &DeskDb) -> Vec<Value> {
    db.with_conn(|conn| {
        Ok(conn
            .prepare("SELECT value FROM desk_flags WHERE key LIKE 'codex_cum:%'")?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?)
    })
    .expect("thread totals")
    .iter()
    .map(|value| serde_json::from_str(value).expect("thread total"))
    .collect()
}

#[tokio::test]
async fn a_cut_codex_turn_without_response_records_gets_its_last_thread_total() {
    let count = |tokens: i64| json!(["write", "rollout:lead", [codex_count(&codex_usage(tokens))]]);
    let mut turn = codex_opening("lead");
    turn.extend([
        count(50_000),
        json!(["gate", "release"]),
        count(55_000),
        json!(["gate", "never"]),
    ]);
    let mut room = Room::open("codex", &[turn], &[]).await;
    room.usage_when(|(total, _)| total == 50_000).await;
    room.release("release");
    room.reached("never").await;
    room.killed_and_started_again().await;
    assert_eq!(
        room.usage_when(|(total, _)| total > 50_000).await,
        (55_000, false)
    );
    room.stop().await;
}

#[tokio::test]
async fn a_new_codex_thread_after_a_lost_one_is_complete() {
    let lost = vec![json!(["exit", "Error: no rollout found for thread id"])];
    let usage = codex_usage(50_000);
    let mut fresh = codex_opening("fresh");
    fresh.push(json!(["write", "rollout:fresh", [codex_count(&usage)]]));
    fresh.push(json!(["gate", "release"]));
    fresh.extend(codex_closing(&usage));
    let turns = [codex_finished(600_000), lost, fresh];
    let mut room = Room::open("codex", &turns, &[]).await;
    assert_eq!(room.turn_end().await, "completed");
    room.say().await;
    assert_eq!(
        room.usage_when(|(total, _)| total > 600_000).await,
        (650_000, false)
    );
    room.release("release");
    assert_eq!(room.turn_end().await, "completed");
    assert_eq!(room.usage().await, (650_000, true));
    room.stop().await;
}

#[test]
fn a_moved_attempt_takes_its_codex_threads_along() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
    let (session, _) = db
        .create_session(
            &json!({"provider": "codex", "startedBy": {"kind": "user"}}),
            af_desk_db::UsageInitiatorKind::Owner,
        )
        .expect("session");
    let share = |tokens: i64| TokenCells {
        input_tokens: tokens,
        ..TokenCells::default()
    };
    let write = |turn: &str, lead: &str, is_cumulative: bool, tokens: i64, mate: i64, stage| {
        let input = RecordTurnUsageInput {
            session_id: session.id.clone(),
            turn_id: turn.to_string(),
            thread_id: "ours".to_string(),
            provider: "codex".to_string(),
            model: "some-model".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            input_tokens: tokens,
            usage_observed: true,
            stage,
            team_threads: vec![ThreadTotal {
                thread_id: format!("{lead}-mate"),
                origin: ThreadOrigin::Started,
                total: share(mate),
            }],
            ..RecordTurnUsageInput::default()
        };
        let thread = CodexCumulativeContext {
            codex_thread_id: lead.to_string(),
            is_resumed: true,
            is_cumulative,
        };
        db.with_write_tx(|tx| {
            record_turn_usage_and_limits_on_conn(tx, Some(input), Some(thread), &[])
        })
        .expect("record");
    };
    let moved = |from: &str, to: &str| {
        db.with_write_tx(|tx| move_running_usage_on_conn(tx, &session.id, from, to))
            .expect("move");
    };
    let row = |turn: &str| {
        db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT input_tokens, provisional FROM usage_ledger WHERE turn_id = ?1",
                [turn],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)),
            )?)
        })
        .expect("row")
    };

    write(
        "first",
        "shared",
        false,
        10_000,
        30_000,
        UsageStage::Running,
    );
    moved("first", "first:retry");
    write(
        "first",
        "shared",
        false,
        10_000,
        50_000,
        UsageStage::Confirmed,
    );
    assert_eq!(row("first:retry"), (40_000, true));
    assert_eq!(row("first"), (30_000, true));

    write(
        "second:retry",
        "old",
        true,
        90_000,
        20_000,
        UsageStage::Running,
    );
    moved("second:retry", "second");
    write("second", "old", true, 90_000, 20_000, UsageStage::Confirmed);
    assert_eq!(row("second"), (110_000, true));
}

fn confirm_last_codex_turn_again(db: &DeskDb, sid: &str, total: i64) {
    let (turn_id, thread_id, model, flag): (String, String, String, String) = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT l.turn_id, l.thread_id, l.model, f.key
                 FROM usage_ledger l, desk_flags f
                 WHERE l.session_id = ?1 AND f.key LIKE 'codex_cum:%'
                 ORDER BY l.rowid DESC LIMIT 1",
                [sid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?)
        })
        .expect("last turn");
    let codex_thread_id = flag.rsplit(':').next().expect("codex thread").to_string();
    let turn = RecordTurnUsageInput {
        session_id: sid.to_string(),
        turn_id,
        thread_id,
        provider: "codex".to_string(),
        model,
        role: "agent".to_string(),
        source: "user".to_string(),
        input_tokens: total,
        usage_observed: true,
        ..RecordTurnUsageInput::default()
    };
    let thread = CodexCumulativeContext {
        codex_thread_id,
        is_resumed: true,
        is_cumulative: true,
    };
    db.with_write_tx(|tx| record_turn_usage_and_limits_on_conn(tx, Some(turn), Some(thread), &[]))
        .expect("confirm again");
}

#[tokio::test]
async fn codex_adds_only_what_a_thread_grew_across_cuts_and_resumes() {
    let held = |seen: &[i64], last: i64| {
        let count =
            |tokens: i64| json!(["write", "rollout:lead", [codex_count(&codex_usage(tokens))]]);
        let mut steps = codex_opening("lead");
        steps.push(count(seen[0]));
        steps.push(json!(["gate", "release"]));
        steps.extend(seen[1..].iter().map(|tokens| count(*tokens)));
        steps.extend(codex_closing(&codex_usage(last)));
        steps
    };
    let cases = [
        (vec![codex_cut(800_000), codex_finished(850_000)], 850_000),
        (
            vec![
                codex_cut(800_000),
                codex_cut(850_000),
                codex_finished(900_000),
            ],
            900_000,
        ),
        (vec![codex_finished(80_000)], 680_000),
        (vec![codex_cut(50_000), codex_finished(80_000)], 680_000),
        (
            vec![
                codex_cut(800_000),
                codex_cut(50_000),
                codex_finished(80_000),
            ],
            880_000,
        ),
        (
            vec![codex_cut(800_000), held(&[650_000, 850_000], 850_000)],
            1_050_000,
        ),
        (vec![held(&[850_000], 840_000)], 850_000),
        (vec![cut_by_share(40_000), codex_finished(680_000)], 680_000),
    ];
    futures_util::future::join_all(cases.into_iter().enumerate().map(
        |(case, (after, sum))| async move {
            let mut turns = vec![codex_finished(600_000)];
            turns.extend(after);
            let mut room = Room::open("codex", &turns, &[]).await;
            assert_eq!(room.turn_end().await, "completed", "{case}");
            assert_eq!(room.usage().await, (600_000, true), "{case}");
            for turn in &turns[1..] {
                room.say().await;
                if turn.iter().any(|step| step[0] == "gate") {
                    room.usage_when(|(total, _)| total == 850_000).await;
                    room.release("release");
                }
                room.turn_end().await;
            }
            assert_eq!(room.usage().await.0, sum, "{case}");
            shutdown_subagent_server(&mut room.server).await;
            let total = turns
                .last()
                .and_then(|steps| steps.last())
                .and_then(|step| step[1]["usage"]["total_tokens"].as_i64())
                .expect("last thread total");
            room.with_db(|db| confirm_last_codex_turn_again(db, &room.sid, total));
            room.start_again().await;
            assert_eq!(room.usage().await.0, sum, "{case}: confirmed again");
            room.stop().await;
        },
    ))
    .await;
}

#[tokio::test]
async fn a_codex_total_without_a_known_start_never_claims_to_be_complete() {
    let turns = [
        codex_finished(600_000),
        codex_with_mate(900_000, 50_000, None),
        codex_finished(950_000),
    ];
    let mut room = Room::open("codex", &turns, &[]).await;
    assert_eq!(room.turn_end().await, "completed");
    assert_eq!(room.usage().await, (600_000, true));
    shutdown_subagent_server(&mut room.server).await;
    room.with_db(|db| {
        db.with_write_tx(|tx| {
            tx.execute("DELETE FROM desk_flags WHERE key LIKE 'codex_cum:%'", [])?;
            Ok(())
        })
        .expect("forget the thread totals");
    });
    room.start_again().await;
    for (total, sum) in [(900_000, 1_550_000), (950_000, 1_600_000)] {
        room.say().await;
        assert_eq!(room.turn_end().await, "completed");
        assert_eq!(room.usage().await, (sum, false));
        shutdown_subagent_server(&mut room.server).await;
        room.with_db(|db| confirm_last_codex_turn_again(db, &room.sid, total));
        room.start_again().await;
        assert_eq!(room.usage().await, (sum, false), "confirmed again");
        let told = room.budget_notices().await;
        assert_eq!(told.len(), 1, "{told:?}");
        assert_eq!(told[0]["data"]["baseline"], "missing", "{told:?}");
        assert_eq!(told[0]["data"]["usedTokens"], 950_000, "{told:?}");
        let message = told[0]["message"].as_str().expect("message");
        assert!(message.contains("옛 대화라 실제보다 많게 셌을 수 있어요"));
    }
    shutdown_subagent_server(&mut room.server).await;
    let (threads, unsure) = room.with_db(|db| {
        let unsure: i64 = db
            .with_conn(|conn| {
                let count = "SELECT COUNT(*) FROM usage_ledger WHERE provisional = 1";
                Ok(conn.query_row(count, [], |r| r.get(0))?)
            })
            .expect("unsure turns");
        (codex_threads(db), unsure)
    });
    assert_eq!(threads[0]["baseline"], "missing");
    assert_eq!(unsure, 1);
    let _ = fs::remove_dir_all(&room.root);

    let nameless = codex_closing(&codex_usage(500_000));
    let mut room = Room::open("codex", &[nameless], &[]).await;
    assert_eq!(room.turn_end().await, "completed");
    assert_eq!(room.usage().await, (500_000, false));
    shutdown_subagent_server(&mut room.server).await;
    assert!(room.with_db(codex_threads).is_empty());
    let _ = fs::remove_dir_all(&room.root);
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_stopped_agy_room_keeps_what_its_bot_had_spent() {
    let recorded = recorded();
    let mut turn = agy_team(&recorded["agy_killed"]);
    turn.retain(|step| step[0] != "write");
    let mut room = Room::idle("agy", &[turn], &[("AFDESK_AGY_PM_SANDBOX", "1")]).await;
    let bot = json!({"botId": "bot-agy", "slug": "bot-agy", "displayName": "Reviewer",
        "role": "reviewer", "agentHarness": "agy", "instructionsMd": "Review."});
    room.ask(Method::POST, "/api/bots", bot).await;
    let place = json!({"roomId": "room-agy", "name": "Room", "mode": "pipeline",
        "memberBotIds": ["bot-agy"]});
    room.ask(Method::POST, "/api/rooms", place).await;
    let message = json!({"content": "Review the plan"});
    room.ask(Method::POST, "/api/rooms/room-agy/messages", message)
        .await;
    room.reached("release").await;
    let stop = json!({"reason": "owner_clicked_stop"});
    room.ask(Method::POST, "/api/rooms/room-agy/stop", stop)
        .await;
    room.sid = "room:room-agy".to_string();
    assert_eq!(
        room.usage_when(|(total, _)| total > 0).await,
        (61_530, false)
    );
    room.stop().await;
}

#[tokio::test]
async fn a_stopped_team_keeps_its_share_and_the_switch_leaves_only_the_leader() {
    let recorded = recorded();
    let team = codex_team(&recorded["codex_team"], true);
    let room = Room::open("codex", &[team], &[]).await;
    room.usage_when(|(total, _)| total == 154_724).await;
    room.post("interrupt", json!({})).await;
    assert_eq!(room.turn_end().await, "interrupted");
    assert_eq!(room.usage().await, (154_724, false));
    room.stop().await;

    let turns = [
        codex_with_mate(500_000, 350_000, Some("killed")),
        codex_cut_at_limit(700_000),
        codex_finished(750_000),
    ];
    let mut room = Room::open("codex", &turns, &[]).await;
    room.reached("killed").await;
    room.usage_when(|(total, _)| total == 850_000).await;
    let goes_on = json!({"sessions": {"continueAfterRestart": true}});
    room.ask(Method::PATCH, "/api/settings", goes_on).await;
    room.killed_and_started_again().await;
    room.turns += 1;
    assert_eq!(room.turn_end().await, "interrupted");
    assert_eq!(room.usage().await, (1_050_000, false));
    let told = room.budget_notices().await;
    let codes: Vec<&Value> = told.iter().map(|notice| &notice["code"]).collect();
    assert_eq!(codes, ["team_budget_warning", "team_budget_spent"]);
    room.killed_and_started_again().await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(room.turn_end().await, "interrupted");
    room.say().await;
    assert_eq!(room.turn_end().await, "completed");
    assert_eq!(room.budget_notices().await, told);
    room.stop().await;

    let mut agy = agy_team(&recorded["agy_team"]);
    agy.push(agy_answer(&recorded["agy_team"]["result"]));
    for (provider, switch, turn, sum) in [
        ("agy", "AFDESK_B_OFF", agy, (160_534, false)),
        (
            "codex",
            "AF_B_OFF",
            codex_team(&recorded["codex_team"], true),
            (83_395, false),
        ),
    ] {
        let room = Room::open(provider, &[turn], &[(switch, "1")]).await;
        room.reached("release").await;
        room.release("release");
        assert_eq!(room.turn_end().await, "completed", "{provider}");
        assert_eq!(room.usage().await, sum, "{provider}");
        room.stop().await;
    }
}

impl Room {
    async fn delivery_room(provider: &str, mode: &str, steps: Vec<Value>) -> Self {
        let mut room = Self::idle(provider, &[steps], &[]).await;
        let ask = json!({"provider":provider,"autonomy":mode,"text":"Delegate work","cwd":room.root.join("work")});
        let created = room.ask(Method::POST, "/api/sessions", ask).await;
        room.sid = created["sessionId"].as_str().unwrap().to_owned();
        room.turns = 1;
        room.reached("ready").await;
        room
    }

    async fn queue(&self, text: &str) -> String {
        let created = self
            .ask(
                Method::POST,
                &format!("/api/sessions/{}/queue", self.sid),
                json!({"input":{"text":text}}),
            )
            .await;
        created["message"]["id"].as_str().unwrap().to_owned()
    }

    async fn waiting_turn(&self, text: &str) -> String {
        self.post("messages", json!({"text":text,"whenBusy":"queue"}))
            .await;
        let queue = self.get(&format!("/api/sessions/{}/queue", self.sid)).await;
        queue["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["input"]["text"] == text)
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn path(&self, mid: &str) -> String {
        format!("/api/sessions/{}/queue/{mid}/deliver", self.sid)
    }

    async fn deliver(&self, mid: &str, status: StatusCode) -> Value {
        let (actual, body) = http_req(self.port, Method::POST, &self.path(mid), Some(json!({})))
            .await
            .unwrap();
        assert_eq!(actual, status, "{body}");
        body
    }

    fn delivery_state(&self) -> Value {
        let conn = self.read_only();
        let sql="SELECT json_object('turns',(SELECT count(*) FROM turns WHERE session_id=?1),
                'summary',(SELECT delivery_state FROM turns WHERE session_id=?1 ORDER BY started_at LIMIT 1),
                'unsure',(SELECT count(*) FROM mid_turn_deliveries WHERE session_id=?1),
                'saved',(SELECT count(*) FROM items WHERE session_id=?1 AND kind='user_message'
                 AND json_extract(data,'$.deliveryId') IS NOT NULL AND json_extract(data,'$.deliveryState')='delivered'),
                'raw',(SELECT count(*) FROM queued_messages WHERE session_id=?1),
                'sent',(SELECT count(*) FROM events WHERE session_id=?1 AND type='message.dequeued' AND json_extract(payload,'$.reason')='sent'),
                'dropped',(SELECT count(*) FROM events WHERE session_id=?1 AND type='message.dequeued' AND json_extract(payload,'$.reason')='dropped'))";
        let raw: String = conn.query_row(sql, [&self.sid], |r| r.get(0)).unwrap();
        serde_json::from_str(&raw).unwrap()
    }

    fn read_only(&self) -> af_desk_db::rusqlite::Connection {
        use af_desk_db::rusqlite::{Connection, OpenFlags};
        Connection::open_with_flags(
            self.root.join("data/agentflow.db"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap()
    }

    async fn phone(&self, scope: &str, project: Option<&str>) -> Value {
        let mut request = json!({"allowLoopback":true,"scope":scope});
        if let Some(id) = project {
            request["projectIds"] = json!([id]);
        }
        let pair = self
            .ask(Method::POST, "/api/network/mobile-pair", request)
            .await;
        self.ask(
            Method::POST,
            "/api/auth/pair/exchange",
            json!({"code":pair["code"],"env":pair["environmentId"],
            "deviceId":format!("phone-{scope}-{project:?}"),"deviceName":"Phone","platform":"ios"}),
        )
        .await
    }
}

fn conflict_code(body: &Value) -> &str {
    body["error"]["code"]
        .as_str()
        .or_else(|| body["code"].as_str())
        .unwrap_or_else(|| panic!("{body}"))
}

fn waiting_cli() -> Vec<Value> {
    vec![json!(["gate", "ready"]), json!(["gate", "finish"])]
}

#[tokio::test]
async fn delivery_claude_error_closes_stdin_and_preserves_the_limit() {
    for (follow_up, replay, expected) in [
        (false, "ack", StatusCode::OK),
        (true, "silent", StatusCode::ACCEPTED),
    ] {
        let mut steps = vec![
            json!(["stdin"]),
            json!(["send",{"type":"system","subtype":"init"}]),
        ];
        if follow_up {
            steps.extend([
            json!(["send",{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"member","run_id":"run","task_type":"local_agent"}]}]),
            json!(["send",{"type":"result","subtype":"success","is_error":false,"result":"waiting"}]),
            json!(["send",{"type":"system","subtype":"init"}]),
        ]);
        }
        steps.extend([
            json!(["gate", "ready"]),
            json!(["delivery", replay]),
            json!(["send",{"type":"result","subtype":"success","is_error":true,
            "api_error_status":429,"api_error_type":"rate_limit_error",
            "api_error":"usage_limit_reached","result":"You've hit your weekly limit"}]),
            json!(["eof"]),
        ]);
        let room = Room::delivery_room("claude", "supervised", steps).await;
        let mid = room.queue("keep working").await;
        room.release("ready");
        let status = tokio::time::timeout(Duration::from_secs(6), async {
            let reply = room.deliver(&mid, expected).await;
            assert_eq!(
                reply["deliveryState"],
                if follow_up { "unsure" } else { "delivered" }
            );
            room.turn_end().await
        })
        .await
        .expect("error must end the turn within six seconds");
        let elapsed = note(&room.root, "elapsed")
            .expect("stdin closed after error")
            .parse::<f64>()
            .unwrap();
        assert!(elapsed < 2.5, "{elapsed}");
        assert_eq!(status, "failed");
        let snapshot = room
            .get(&format!("/api/sessions/{}/snapshot", room.sid))
            .await;
        assert_eq!(snapshot["turns"][0]["error"]["code"], "usage_limit_reached");
        room.stop().await;
    }
}

#[tokio::test]
async fn delivery_claude_expires_after_a_team_origin_reply_without_a_second_leader_reply() {
    let room=Room::delivery_room("claude","supervised",vec![
        json!(["stdin"]),
        json!(["send",{"type":"system","subtype":"init"}]),
        json!(["send",{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"member","run_id":"run","task_type":"local_agent"}]}]),
        json!(["send",{"type":"result","subtype":"success","is_error":false,"result":"waiting"}]),
        json!(["gate","ready"]),json!(["delivery","ack"]),json!(["working"]),
        json!(["send",{"type":"system","subtype":"background_tasks_changed","tasks":[]}]),
        json!(["send",{"type":"system","subtype":"init"}]),
        json!(["working"]),
        json!(["send",{"type":"result","subtype":"success","is_error":false,"result":"team done","origin":{"kind":"task-notification","runId":"run"}}]),
        json!(["eof"]),
    ]).await;
    let mid = room.waiting_turn("keep working").await;
    room.release("ready");
    let body = room.deliver(&mid, StatusCode::OK).await;
    assert_eq!(body["deliveryState"], "delivered");
    assert_eq!(
        conflict_code(&room.deliver(&mid, StatusCode::CONFLICT).await),
        "already_sent"
    );
    assert_eq!(room.turn_end().await, "completed");
    let elapsed = note(&room.root, "elapsed")
        .expect("stdin closed after delivery deadline")
        .parse::<f64>()
        .unwrap();
    assert!((2.6..6.9).contains(&elapsed), "{elapsed}");
    assert_eq!(
        room.delivery_state(),
        json!({"turns":1,"summary":"delivered","unsure":0,"saved":1,"raw":0,"sent":1,"dropped":0})
    );
    room.stop().await;
}

#[tokio::test]
async fn delivery_agy_keeps_primary_result_when_the_unanswered_prompt_times_out() {
    let room = Room::delivery_room(
        "agy",
        "supervised",
        vec![
            json!(["gate", "ready"]),
            json!(["delivery", "silent"]),
            json!(["gate", "finish"]),
            agy_answer(&json!({"inputTokens":81,"outputTokens":19})),
        ],
    )
    .await;
    let mid = room.queue("uncertain").await;
    room.release("ready");
    let path = room.path(&mid);
    let port = room.port;
    let request = tokio::spawn(async move {
        http_req(port, Method::POST, &path, Some(json!({})))
            .await
            .unwrap()
    });
    room.reached("finish").await;
    assert_eq!(room.delivery_state()["raw"], 1);
    for (method, action) in [
        (Method::POST, "/deliver"),
        (Method::POST, "/send-now"),
        (Method::DELETE, ""),
    ] {
        let (status, body) = http_req(
            port,
            method,
            &format!("/api/sessions/{}/queue/{mid}{action}", room.sid),
            None,
        )
        .await
        .unwrap();
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(conflict_code(&body), "delivery_unsure");
    }
    assert_eq!(request.await.unwrap().0, StatusCode::ACCEPTED);
    room.release("finish");
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(8), room.turn_end())
            .await
            .expect("primary completion"),
        "completed"
    );
    assert_eq!(room.usage().await.0, 100);
    assert_eq!(
        room.delivery_state(),
        json!({"turns":1,"summary":"unsure","unsure":1,"saved":0,"raw":1,"sent":0,"dropped":0})
    );
    assert_eq!(
        conflict_code(&room.deliver(&mid, StatusCode::CONFLICT).await),
        "delivery_unsure"
    );
    room.stop().await;
}

#[tokio::test]
async fn delivery_agy_adds_late_usage_to_subsequent_updates_and_final_totals() {
    let room = Room::delivery_room(
        "agy",
        "supervised",
        vec![
            json!([
                "send",
                agy_update(&json!({"inputTokens":180000,"outputTokens":20000}))
            ]),
            json!(["gate", "ready"]),
            json!(["delivery","late",{"inputTokens":44000,"outputTokens":16000}]),
            json!([
                "send",
                agy_update(&json!({"inputTokens":200000,"outputTokens":40000}))
            ]),
            json!(["gate", "second"]),
            json!(["delivery","ack",{"inputTokens":10000,"outputTokens":10000}]),
            json!([
                "send",
                agy_update(&json!({"inputTokens":190000,"outputTokens":28000}))
            ]),
            json!(["gate", "finish"]),
            agy_answer(&json!({"inputTokens":210000,"outputTokens":50000})),
        ],
    )
    .await;
    let first = room.queue("one").await;
    room.release("ready");
    assert_eq!(
        room.deliver(&first, StatusCode::ACCEPTED).await["deliveryState"],
        "unsure"
    );
    room.reached("second").await;
    assert_eq!(room.usage_when(|(n, _)| n >= 300_000).await.0, 300_000);
    assert_eq!(room.delivery_state()["saved"], 1);
    let second = room.waiting_turn("two").await;
    room.release("second");
    room.deliver(&second, StatusCode::OK).await;
    room.reached("finish").await;
    assert_eq!(room.usage_when(|(n, _)| n > 300_000).await.0, 320_000);
    room.release("finish");
    assert_eq!(room.turn_end().await, "completed");
    assert_eq!(room.usage().await.0, 340_000);
    assert_eq!(
        room.delivery_state(),
        json!({"turns":1,"summary":"delivered","unsure":0,"saved":2,"raw":0,"sent":2,"dropped":0})
    );
    room.stop().await;
}

#[tokio::test]
async fn delivery_unsure_survives_stop_restart_and_a_new_turn_without_replay() {
    let mut room = Room::delivery_room(
        "claude",
        "supervised",
        vec![
            json!(["stdin"]),
            json!(["send",{"type":"system","subtype":"init"}]),
            json!(["gate", "ready"]),
            json!(["delivery", "silent"]),
            json!(["gate", "never"]),
        ],
    )
    .await;
    let mid = room.waiting_turn("only once").await;
    let key = format!(
        "queued_turn_prov:{}:{}",
        room.sid,
        mid.strip_prefix("turn-").unwrap()
    );
    let rights = |room: &Room| {
        room.read_only()
            .query_row("SELECT value FROM desk_flags WHERE key=?1", [&key], |r| {
                r.get::<_, String>(0)
            })
            .unwrap()
    };
    let original = rights(&room);
    room.release("ready");
    room.deliver(&mid, StatusCode::ACCEPTED).await;
    room.post("stop", json!({})).await;
    assert_eq!(
        room.get(&format!("/api/sessions/{}/snapshot", room.sid))
            .await["session"]["status"],
        "stopped"
    );
    room.killed_and_started_again().await;
    assert_eq!(
        conflict_code(&room.deliver(&mid, StatusCode::CONFLICT).await),
        "delivery_unsure"
    );
    let state = room.delivery_state();
    assert_eq!(state["turns"], 2);
    assert_eq!(state["unsure"], 1);
    assert_eq!(rights(&room), original);
    let (status, body) = http_req(
        room.port,
        Method::DELETE,
        &format!("/api/sessions/{}", room.sid),
        None,
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(conflict_code(&body), "session_has_queued_messages");
    let next = json!([[["stdin"],["send",{"type":"result","subtype":"success","result":"next","is_error":false}]]]);
    fs::write(room.root.join("bin/turns.json"), next.to_string()).unwrap();
    let id = room.queue("manual next").await;
    room.turns += 2;
    room.deliver(&id, StatusCode::OK).await;
    assert_eq!(room.turn_end().await, "completed");
    assert_eq!(room.delivery_state()["turns"], 3);
    assert_eq!(note(&room.root, "delivered").unwrap().lines().count(), 1);
    assert_eq!(
        room.get(&format!("/api/sessions/{}/queue", room.sid)).await["messages"][0]["id"],
        mid
    );
    room.post("archive", json!({"force":true})).await;
    let (status, body) = http_req(
        room.port,
        Method::DELETE,
        &format!("/api/sessions/{}/queue/{mid}", room.sid),
        None,
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(conflict_code(&body), "session_archived");
    assert_eq!(room.delivery_state()["unsure"], 1);
    room.stop().await;
}

#[tokio::test]
async fn delivery_checks_the_caller_the_original_phone_and_held_or_attached_input() {
    let mut room = Room::idle("claude", &[waiting_cli()], &[]).await;
    let project = room
        .ask(
            Method::POST,
            "/api/projects",
            json!({"name":"here","path":room.root.join("work")}),
        )
        .await;
    let created=room.ask(Method::POST,"/api/sessions",json!({"provider":"claude","autonomy":"supervised","text":"start","cwd":room.root.join("work"),"projectId":project["project"]["id"]})).await;
    room.sid = created["sessionId"].as_str().unwrap().to_owned();
    room.reached("ready").await;
    fs::create_dir(room.root.join("other")).unwrap();
    let mid = room.queue("owner").await;
    let path = room.path(&mid);
    let other = room
        .ask(
            Method::POST,
            "/api/projects",
            json!({"name":"another","path":room.root.join("other")}),
        )
        .await;
    let reader = room.phone("mobile:readonly", None).await;
    let stranger = room
        .phone(
            "mobile:standard",
            Some(other["project"]["id"].as_str().unwrap()),
        )
        .await;
    let phone = room.phone("mobile:standard", None).await;
    let token = phone["sessionToken"].as_str().unwrap();
    for (actor, expected) in [
        ("invalid", StatusCode::UNAUTHORIZED),
        (
            reader["sessionToken"].as_str().unwrap(),
            StatusCode::FORBIDDEN,
        ),
        (
            stranger["sessionToken"].as_str().unwrap(),
            StatusCode::NOT_FOUND,
        ),
        (token, StatusCode::CONFLICT),
    ] {
        let (status, body) =
            http_req_with_token(room.port, actor, Method::POST, &path, Some(json!({})))
                .await
                .unwrap();
        assert_eq!(status, expected, "{body}");
        if expected == StatusCode::CONFLICT {
            assert_eq!(conflict_code(&body), "steer_not_allowed");
        }
    }
    let queue = format!("/api/sessions/{}/queue", room.sid);
    let (status, body) = http_req_with_token(
        room.port,
        token,
        Method::POST,
        &queue,
        Some(json!({"input":{"text":"from phone"}})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let from_phone = body["message"]["id"].as_str().unwrap();
    assert_eq!(
        conflict_code(&room.deliver(from_phone, StatusCode::CONFLICT).await),
        "steer_not_allowed"
    );
    room.ask(
        Method::DELETE,
        &format!(
            "/api/network/devices/{}",
            phone["sessionId"].as_str().unwrap()
        ),
        json!({}),
    )
    .await;
    assert_eq!(
        conflict_code(&room.deliver(from_phone, StatusCode::CONFLICT).await),
        "message_held"
    );
    let file=room.ask(Method::POST,&queue,json!({"input":{"text":"with file","attachments":[{"name":"a.png","mimeType":"image/png","dataBase64":"iVBORw0KGgoAAAAB"}]}})).await;
    assert_eq!(
        conflict_code(
            &room
                .deliver(
                    file["message"]["id"].as_str().unwrap(),
                    StatusCode::CONFLICT
                )
                .await
        ),
        "deliver_attachments_unsupported"
    );
    assert_eq!(room.delivery_state()["raw"], 3);
    assert_eq!(room.delivery_state()["summary"], Value::Null);
    room.stop().await;
}

#[tokio::test]
async fn delivery_unsupported_modes_keep_the_queue_and_plain_turns_keep_their_counts() {
    for (provider, mode) in [
        ("claude", "auto"),
        ("claude", "full"),
        ("codex", "supervised"),
    ] {
        let room = Room::delivery_room(provider, mode, waiting_cli()).await;
        let mid = room.queue("stay").await;
        assert_eq!(
            conflict_code(&room.deliver(&mid, StatusCode::CONFLICT).await),
            "steer_unsupported"
        );
        assert_eq!(room.delivery_state()["raw"], 1);
        assert_eq!(room.delivery_state()["summary"], Value::Null);
        room.stop().await;
    }
    let room = Room::delivery_room(
        "agy",
        "supervised",
        vec![
            json!(["gate", "ready"]),
            agy_answer(&json!({"inputTokens":51,"outputTokens":9})),
        ],
    )
    .await;
    room.release("ready");
    assert_eq!(room.turn_end().await, "completed");
    assert_eq!(room.usage().await.0, 60);
    assert_eq!(
        room.delivery_state(),
        json!({"turns":1,"summary":null,"unsure":0,"saved":0,"raw":0,"sent":0,"dropped":0})
    );
    room.stop().await;
}

#[tokio::test]
async fn delivery_rejected_restores_the_queued_turn_and_original_rights() {
    let mut room = Room::delivery_room(
        "agy",
        "supervised",
        vec![
            json!(["gate", "ready"]),
            json!(["delivery", "reject"]),
            json!(["delivery", "late-reject"]),
            json!(["gate", "finish"]),
            agy_answer(&json!({"inputTokens":51})),
        ],
    )
    .await;
    let mid = room.waiting_turn("retry normally").await;
    let key = format!(
        "queued_turn_prov:{}:{}",
        room.sid,
        mid.strip_prefix("turn-").unwrap()
    );
    let read_rights = || {
        room.read_only()
            .query_row("SELECT value FROM desk_flags WHERE key=?1", [&key], |r| {
                r.get::<_, String>(0)
            })
            .unwrap()
    };
    let rights = read_rights();
    room.release("ready");
    room.deliver(&mid, StatusCode::CONFLICT).await;
    assert_eq!(read_rights(), rights);
    room.deliver(&mid, StatusCode::ACCEPTED).await;
    room.reached("finish").await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while room.delivery_state()["unsure"] != 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("late rejection restores queue");
    assert_eq!(read_rights(), rights);
    assert_eq!(
        room.get(&format!("/api/sessions/{}/queue", room.sid)).await["messages"][0]["id"],
        mid
    );
    assert_eq!(room.delivery_state()["summary"], Value::Null);
    assert_eq!(room.delivery_state()["dropped"], 0);
    fs::write(
        room.root.join("bin/turns.json"),
        json!([[agy_answer(&json!({"inputTokens":10}))]]).to_string(),
    )
    .unwrap();
    room.turns += 1;
    room.release("finish");
    assert_eq!(room.turn_end().await, "completed");
    assert_eq!(room.delivery_state()["turns"], 2);
    room.stop().await;
}

#[tokio::test]
async fn delivery_unsure_bot_and_disconnected_phone_keep_their_restrictions() {
    use af_desk_server::policy_shadow::{TurnProvenance, park_queued_turn_provenance_db};
    let mut room = Room::idle("claude", &[waiting_cli()], &[]).await;
    let db = DeskDb::open(
        &room.root.join("data/agentflow.db"),
        Some(&migrations_dir()),
    )
    .unwrap();
    let project = room
        .ask(
            Method::POST,
            "/api/projects",
            json!({"name":"here","path":room.root.join("work")}),
        )
        .await;
    let created = room.ask(Method::POST,"/api/sessions",json!({"role":"worker","provider":"claude","autonomy":"supervised","text":"start","cwd":room.root.join("work"),"projectId":project["project"]["id"]})).await;
    room.sid = created["sessionId"].as_str().unwrap().to_owned();
    room.reached("ready").await;
    let sid = &room.sid;
    assert_eq!(db.get_session(sid).unwrap().role, "worker");
    let target: String = room
        .read_only()
        .query_row(
            "SELECT id FROM turns WHERE session_id=?1 AND status='running'",
            [sid],
            |r| r.get(0),
        )
        .unwrap();
    let phone = room.phone("mobile:standard", None).await;
    let token = phone["sessionToken"].as_str().unwrap();
    let device = phone["sessionId"].as_str().unwrap();
    let mid = room.waiting_turn("bot request").await;
    let tid = mid.strip_prefix("turn-").unwrap();
    park_queued_turn_provenance_db(&db, sid, tid, TurnProvenance::for_actor("bot:helper")).unwrap();
    let reserve = |mid: &str| {
        let message = db.delivery_candidate(sid, mid).unwrap();
        db.reserve_delivery(sid, &target, &message, true, &[device.to_owned()].into())
            .unwrap()
            .unwrap()
    };
    reserve(&mid);
    for (method, suffix) in [(Method::DELETE, ""), (Method::POST, "/send-now")] {
        let path = format!("/api/sessions/{sid}/queue/{mid}{suffix}");
        let (status, body) = http_req_with_token(room.port, token, method, &path, Some(json!({})))
            .await
            .unwrap();
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(conflict_code(&body), "owner_required");
    }
    assert_eq!(
        db.queued_turn_position(sid, tid).unwrap(),
        af_desk_db::held_queue::QueuedTurnPosition::Runnable
    );
    let (status, body) = http_req_with_token(
        room.port,
        token,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({"text":"phone request","whenBusy":"queue"})),
    )
    .await
    .unwrap();
    assert!(status.is_success(), "{body}");
    let phone_tid = body["turnId"].as_str().unwrap();
    let from_phone = reserve(&format!("turn-{phone_tid}"));
    let second = room
        .phone(
            "mobile:standard",
            Some(project["project"]["id"].as_str().unwrap()),
        )
        .await;
    let (status, body) = http_req_with_token(
        room.port,
        token,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({"text":"other phone request","whenBusy":"queue"})),
    )
    .await
    .unwrap();
    assert!(status.is_success(), "{body}");
    let removed_tid = body["turnId"].as_str().unwrap();
    reserve(&format!("turn-{removed_tid}"));
    let path = format!("/api/sessions/{sid}/queue/turn-{removed_tid}");
    room.ask(
        Method::DELETE,
        &format!("/api/network/devices/{device}"),
        json!({}),
    )
    .await;
    let other_token = second["sessionToken"].as_str().unwrap();
    let queue = format!("/api/sessions/{sid}/queue");
    let (status, behind) = http_req_with_token(
        room.port,
        other_token,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({"text":"behind revoked phone","whenBusy":"interrupt"})),
    )
    .await
    .unwrap();
    assert!(status.is_success(), "{behind}");
    assert_eq!(behind["status"], "queued", "{behind}");
    let behind = format!("turn-{}", behind["turnId"].as_str().unwrap());
    let (status, raw) = http_req_with_token(
        room.port,
        other_token,
        Method::POST,
        &queue,
        Some(json!({"input":{"text":"another behind"}})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::CREATED, "{raw}");
    for id in [behind.as_str(), raw["message"]["id"].as_str().unwrap()] {
        for action in ["send-now", "deliver"] {
            let (status, body) = http_req_with_token(
                room.port,
                other_token,
                Method::POST,
                &format!("{queue}/{id}/{action}"),
                Some(json!({})),
            )
            .await
            .unwrap();
            assert_eq!(status, StatusCode::FORBIDDEN, "{action} {body}");
            assert_eq!(conflict_code(&body), "owner_required");
        }
    }
    let messages = room.get(&queue).await;
    let held = messages["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == format!("turn-{removed_tid}"))
        .unwrap();
    assert_eq!(held["state"], "held");
    assert_eq!(held["heldReason"], "phone_access_changed");
    assert_eq!(held["deviceName"], "Phone");
    let (status, body) = http_req_with_token(
        room.port,
        second["sessionToken"].as_str().unwrap(),
        Method::DELETE,
        &path,
        Some(json!({})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(conflict_code(&body), "owner_required");
    assert_eq!(
        db.queued_turn_position(sid, removed_tid).unwrap(),
        af_desk_db::held_queue::QueuedTurnPosition::Held
    );
    assert!(matches!(
        db.change_queued_owner_turn_checked(sid, removed_tid, None, false),
        Err(af_desk_db::DbError::Forbidden {
            code: "owner_required",
            ..
        })
    ));
    let (status, body) = http_req(
        room.port,
        Method::POST,
        &format!("/api/sessions/{sid}/archive"),
        Some(json!({"force":true})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(conflict_code(&body), "held_messages_pending");
    room.ask(Method::DELETE, &path, json!({})).await;
    assert!(!db.is_session_turn_queued(sid, removed_tid).unwrap());
    db.finish_delivery(sid, &from_phone.id, false).unwrap();
    assert_eq!(
        db.queued_turn_position(sid, phone_tid).unwrap(),
        af_desk_db::held_queue::QueuedTurnPosition::Held
    );
    let inbox = af_desk_db::held_queue::held_inbox_id(sid);
    assert!(
        room.read_only()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM inbox_items WHERE id=?1 AND status='open')",
                [inbox],
                |r| r.get::<_, bool>(0)
            )
            .unwrap()
    );
    room.ask(
        Method::DELETE,
        &format!("{queue}/turn-{phone_tid}"),
        json!({}),
    )
    .await;
    let message = db.delivery_candidate(sid, &behind).unwrap();
    let second_device = second["sessionId"].as_str().unwrap();
    db.reserve_delivery(
        sid,
        &target,
        &message,
        true,
        &[second_device.to_owned()].into(),
    )
    .unwrap()
    .unwrap();
    room.post("archive", json!({"force":true})).await;
    let archived_path = format!("{queue}/{behind}");
    let (status, body) = http_req(room.port, Method::DELETE, &archived_path, None)
        .await
        .unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(conflict_code(&body), "session_archived");
    room.ask(
        Method::DELETE,
        &format!("/api/network/devices/{second_device}"),
        json!({}),
    )
    .await;
    let third = room.phone("mobile:standard", None).await;
    let (status, body) = http_req_with_token(
        room.port,
        third["sessionToken"].as_str().unwrap(),
        Method::DELETE,
        &archived_path,
        None,
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(conflict_code(&body), "owner_required");
    room.ask(Method::DELETE, &archived_path, json!({})).await;
    assert!(db.get_session(sid).unwrap().archived_at.is_some());
    assert!(
        !db.is_session_turn_queued(sid, behind.strip_prefix("turn-").unwrap())
            .unwrap()
    );
    assert!(
        db.list_queued_messages(sid)
            .unwrap()
            .iter()
            .any(|m| m.id == mid)
    );
    db.close().unwrap();
    room.stop().await;
}

#[tokio::test]
async fn delivery_agy_without_usage_has_no_token_snapshot_or_ledger_entry() {
    use af_desk_server::providers::drivers::{
        ProviderCli, TestProviderExecEnv, TurnHandles, run_turn,
    };
    use af_desk_server::providers::{
        AccountRuntimeEnv, IsolationScope, ResolvedPermission, SupportedProvider, TurnInstructions,
        TurnRequest,
    };
    use af_desk_server::session_runner::{ToolProfile, TurnPermissionPolicy};
    let room = Room::delivery_room(
        "agy",
        "supervised",
        vec![
            json!(["gate", "ready"]),
            json!(["answer",{"stopReason":"end_turn"}]),
        ],
    )
    .await;
    room.release("ready");
    assert_eq!(room.turn_end().await, "completed");
    let count: i64 = room
        .read_only()
        .query_row(
            "SELECT (SELECT COUNT(*) FROM usage_ledger WHERE session_id=?1) +
        (SELECT COUNT(*) FROM events WHERE session_id=?1 AND type='usage.updated')",
            [&room.sid],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
    let home = room.root.join("home");
    let bin = room.root.join("bin");
    let mut cli = ProviderCli {
        binary: bin.join("scripted-cli"),
        path: std::env::var("PATH").unwrap(),
        cwd: room.root.join("work"),
        sandbox_host: Default::default(),
        clear_inherited_env: true,
        project_ci_env: false,
        strip_ci_env: true,
        test_exec_env: Some(TestProviderExecEnv {
            bin_dir: bin.clone(),
            home_dir: home.clone(),
            child_env: [
                ("HOME".to_string(), home.display().to_string()),
                (
                    "TMPDIR".to_string(),
                    room.root.join("tmp").display().to_string(),
                ),
            ]
            .into(),
            stripped_env_prefixes: vec![],
        }),
    };
    cli.sandbox_host.data_dir = Some(room.root.join("data"));
    let transport = SupportedProvider::Agy.launch(&TurnRequest {
        prompt: "hello",
        model: None,
        effort: None,
        service_tier: None,
        resume_token: None,
        instructions: &TurnInstructions::empty(),
        handoff_context: None,
        permission: ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::Supervised,
            false,
        ),
        isolation: IsolationScope::Session,
        account_env: &AccountRuntimeEnv::default(),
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
        cwd: Some(&cli.cwd),
    });
    let run = || {
        run_turn(
            &cli,
            &transport,
            TurnHandles {
                provider_label: "agy",
                disabled_providers: &[],
                heartbeat_interval: Duration::from_secs(2),
                usage_sink: None,
                file_sink: None,
                activity_sink: None,
                launch_gate: None,
                cancel_rx: None,
            },
            |_| {},
        )
    };
    let reply = run().await.unwrap();
    assert!(
        reply.usage.is_none(),
        "no token report expected: {:?}",
        reply.usage
    );
    let mut cost = agy_update(&Value::Null);
    cost["params"]["update"]["cost"] = json!({"amount":0.25,"currency":"USD"});
    fs::write(
        bin.join("turns.json"),
        json!([[["send",cost],["answer",{"stopReason":"end_turn"}]]]).to_string(),
    )
    .unwrap();
    let usage = run().await.unwrap().usage.expect("reported cost");
    assert_eq!(usage.reported_cost_usd, Some(0.25));
    assert!(!usage.usage_observed);
    room.stop().await;
}

#[tokio::test]
async fn delivery_unsure_pauses_both_queues_until_the_person_removes_it() {
    use af_desk_db::write_sessions::PeekQueuedMessageOutcome;
    let mut room = Room::idle(
        "agy",
        &[
            vec![
                json!(["gate", "ready"]),
                json!(["delivery", "silent"]),
                json!(["gate", "finish"]),
                agy_answer(&json!({"inputTokens":10})),
            ],
            vec![agy_answer(&json!({"inputTokens":20}))],
        ],
        &[],
    )
    .await;
    let db = DeskDb::open(
        &room.root.join("data/agentflow.db"),
        Some(&migrations_dir()),
    )
    .unwrap();
    let created = room
        .ask(
            Method::POST,
            "/api/sessions",
            json!({"provider":"agy","text":"first","cwd":room.root.join("work")}),
        )
        .await;
    room.sid = created["sessionId"].as_str().unwrap().to_owned();
    room.reached("ready").await;
    let request = json!({"text":"unconfirmed","whenBusy":"queue","clientMessageId":"confirm-once"});
    let path = format!("/api/sessions/{}/messages", room.sid);
    let original = room.ask(Method::POST, &path, request.clone()).await;
    let first = format!("turn-{}", original["turnId"].as_str().unwrap());
    room.queue("later message").await;
    room.waiting_turn("later turn").await;
    room.release("ready");
    room.deliver(&first, StatusCode::ACCEPTED).await;
    let retry = room.ask(Method::POST, &path, request).await;
    assert_eq!(retry["duplicate"], true, "{retry}");
    assert_eq!(retry["turnId"], original["turnId"]);
    room.release("finish");
    tokio::time::timeout(Duration::from_secs(12), async {
        while !room
            .read_only()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id=?1 AND status='completed')",
                [&room.sid],
                |r| r.get::<_, bool>(0),
            )
            .unwrap()
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("primary completed");
    assert!(matches!(
        db.peek_next_queued_message_for_drain(&room.sid).unwrap(),
        PeekQueuedMessageOutcome::Blocked
    ));
    assert!(
        db.next_queued_session_turn_with_attachments(&room.sid)
            .unwrap()
            .is_none()
    );
    assert_eq!(db.list_queued_messages(&room.sid).unwrap().len(), 3);
    assert_eq!(db.get_session(&room.sid).unwrap().status, "idle");
    room.ask(
        Method::DELETE,
        &format!("/api/sessions/{}/queue/{first}", room.sid),
        json!({}),
    )
    .await;
    room.turns = 4;
    assert_eq!(room.turn_end().await, "completed");
    assert_eq!(note(&room.root, "played").as_deref(), Some("xxx"));
    assert!(db.list_queued_messages(&room.sid).unwrap().is_empty());
    db.close().unwrap();
    room.stop().await;
}

#[tokio::test]
async fn delivery_restart_and_removal_follow_the_runnable_queue() {
    let mut room = Room::delivery_room(
        "claude",
        "supervised",
        vec![
            json!(["stdin"]),
            json!(["send",{"type":"system","subtype":"init"}]),
            json!(["gate", "ready"]),
            json!(["delivery", "silent"]),
            json!(["gate", "finish"]),
        ],
    )
    .await;
    let later = room.waiting_turn("queued before reservation").await;
    let unsure = room.waiting_turn("unconfirmed").await;
    room.release("ready");
    room.deliver(&unsure, StatusCode::ACCEPTED).await;
    room.killed_and_started_again().await;
    let snap = room
        .get(&format!("/api/sessions/{}/snapshot", room.sid))
        .await;
    assert_eq!(snap["session"]["status"], "idle", "{snap}");
    assert_eq!(
        room.get(&format!("/api/sessions/{}/queue", room.sid)).await["messages"][1]["state"],
        "unsure"
    );
    room.server.kill().await.unwrap();
    room.with_db(|db| {
        let sid = &room.sid;
        assert!(
            db.next_queued_session_turn_with_attachments(sid)
                .unwrap()
                .is_none()
        );
        let thread = db.get_session(sid).unwrap().root_thread_id.unwrap();
        assert!(
            !db.start_queued_session_turn(sid, &thread, later.strip_prefix("turn-").unwrap())
                .unwrap()
        );
        for (mid, expected) in [(&unsure, "queued"), (&later, "idle")] {
            db.change_queued_owner_turn_checked(
                sid,
                mid.strip_prefix("turn-").unwrap(),
                None,
                true,
            )
            .unwrap();
            assert_eq!(db.get_session(sid).unwrap().status, expected);
        }
    });
    room.release("finish");
    room.start_again().await;
    assert_eq!(room.delivery_state()["unsure"], 0);
    assert_eq!(note(&room.root, "played").as_deref(), Some("x"));
    room.stop().await;
}

#[tokio::test]
async fn delivery_alone_prevents_restart_recovery_and_replay_after_removal() {
    for (queued_turn, remove_before_resume) in [(true, false), (false, false), (true, true)] {
        let mut room = Room::delivery_room(
            "claude",
            "supervised",
            vec![
                json!(["stdin"]),
                json!(["send",{"type":"system","subtype":"init"}]),
                json!(["gate", "ready"]),
                json!(["delivery", "silent"]),
                json!(["gate", "finish"]),
            ],
        )
        .await;
        room.ask(
            Method::PATCH,
            "/api/settings",
            json!({"sessions":{"continueAfterRestart":true}}),
        )
        .await;
        let mid = if queued_turn {
            room.waiting_turn("never replay this").await
        } else {
            room.queue("never replay this").await
        };
        room.release("ready");
        room.deliver(&mid, StatusCode::ACCEPTED).await;
        room.server.kill().await.unwrap();
        room.release("finish");
        if remove_before_resume {
            room.with_db(|db| {
                db.change_queued_owner_turn_checked(
                    &room.sid,
                    mid.strip_prefix("turn-").unwrap(),
                    None,
                    true,
                )
                .unwrap();
                assert!(db.next_restart_continue_except(&[]).unwrap().is_none());
            });
        }
        room.start_again().await;
        let path = format!("/api/sessions/{}", room.sid);
        let mut removed = remove_before_resume;
        loop {
            let state: String = room
                .read_only()
                .query_row(
                    "SELECT state FROM session_restart_continues WHERE session_id=?1",
                    [&room.sid],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(state, "closed");
            let snap = room.get(&format!("{path}/snapshot")).await;
            let recovery: i64 = room
                .read_only()
                .query_row(
                    "SELECT count(*) FROM turns WHERE session_id=?1 AND kind='resume_recovery'",
                    [&room.sid],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(recovery, 0, "unexpected recovery turn after restart");
            assert_eq!(snap["session"]["status"], "idle");
            assert!(
                snap["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|rec| !matches!(
                        rec["item"]["code"].as_str(),
                        Some("continued_after_restart" | "not_continued_after_restart")
                    ))
            );
            assert_eq!(note(&room.root, "played").as_deref(), Some("x"));
            assert_eq!(room.delivery_state()["sent"], 0);
            if removed {
                assert_eq!(room.delivery_state()["unsure"], 0);
                break;
            }
            assert_eq!(room.delivery_state()["unsure"], 1);
            let (status, body) = http_req(
                room.port,
                Method::POST,
                &format!("{path}/resume-recovery"),
                Some(json!({})),
            )
            .await
            .unwrap();
            assert_eq!(status, StatusCode::CONFLICT, "{body}");
            assert_eq!(conflict_code(&body), "delivery_unsure");
            room.ask(Method::DELETE, &format!("{path}/queue/{mid}"), json!({}))
                .await;
            removed = true;
            room.killed_and_started_again().await;
        }
        room.stop().await;
    }
}

#[tokio::test]
async fn delivery_during_the_next_reply_keeps_stdin_open_for_another_reply() {
    let room = Room::delivery_room(
        "claude",
        "supervised",
        vec![
            json!(["stdin"]),
            json!(["send",{"type":"system","subtype":"init"}]),
            json!(["gate", "ready"]),
            json!(["delivery", "ack"]),
            json!(["send",{"type":"result","subtype":"success","result":"one"}]),
            json!(["send",{"type":"system","subtype":"init"}]),
            json!(["gate", "second"]),
            json!(["delivery", "ack"]),
            json!(["working"]),
            json!(["send",{"type":"result","subtype":"success","result":"two"}]),
            json!(["eof"]),
        ],
    )
    .await;
    for gate in ["ready", "second"] {
        room.reached(gate).await;
        let mid = room.queue(gate).await;
        room.release(gate);
        room.deliver(&mid, StatusCode::OK).await;
    }
    assert_eq!(room.turn_end().await, "completed");
    let elapsed: f64 = note(&room.root, "elapsed").unwrap().parse().unwrap();
    assert!((2.6..6.9).contains(&elapsed), "{elapsed}");
    assert_eq!(room.delivery_state()["saved"], 2);
    room.stop().await;
}

#[tokio::test]
async fn delivery_after_the_primary_result_counts_once_and_preserves_success_on_write_failure() {
    for acknowledged in [true, false] {
        let usage = json!({"inputTokens":40000,"outputTokens":20000});
        let mut step =
            json!(["after-primary",{"inputTokens":10000,"outputTokens":5000}, agy_update(&usage)]);
        if acknowledged {
            step.as_array_mut().unwrap().push(usage);
        }
        let room = Room::delivery_room(
            "agy",
            "supervised",
            vec![
                json!(["gate", "ready"]),
                json!(["delivery", "silent"]),
                step,
            ],
        )
        .await;
        let mid = room.queue("late usage").await;
        room.release("ready");
        room.deliver(
            &mid,
            if acknowledged {
                StatusCode::OK
            } else {
                StatusCode::ACCEPTED
            },
        )
        .await;
        assert_eq!(room.turn_end().await, "completed");
        assert_eq!(room.usage().await.0, 75000);
        assert_eq!(room.delivery_state()["unsure"], u64::from(!acknowledged));
        room.stop().await;
    }
}
