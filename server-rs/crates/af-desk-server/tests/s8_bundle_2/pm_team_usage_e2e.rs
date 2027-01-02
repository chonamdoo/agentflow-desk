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
    http_req, migrations_dir, shutdown_subagent_server, spawn_subagent_server_with_env,
    unique_temp_dir, write_executable,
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
        send({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": lead,
            "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "answer"}}}})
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
        let root = unique_temp_dir(&format!("usage-{provider}"));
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
