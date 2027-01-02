pub const SCRIPT: &str = r#"#!/usr/bin/python3
import json, os, sys, time
from pathlib import Path

if "whoami" in sys.argv:
    print(json.dumps(dict(isAuthenticated=True)))
    sys.exit(0)
if "stdio" not in sys.argv:
    sys.exit(0)

root = Path(__file__).parent
kind = (root / "outcome").read_text()

def send(**fields):
    print(json.dumps(dict(jsonrpc="2.0", **fields)), flush=True)

def update(event, **data):
    send(method="_x.ai/session_notification", params=dict(sessionId="lead", update=dict(sessionUpdate=event, **data)))

def finish(status):
    if status == "cancelled":
        update("subagent_finished", subagent_id="child1", status=status)
    for _ in range(1000):
        if (root / "release").exists():
            break
        time.sleep(.02)
    if status != "cancelled":
        update("subagent_finished", subagent_id="child1", status=status)
    update("subagent_finished", subagent_id="child2", status="completed")
    send(method="session/update", params=dict(sessionId="lead", update=dict(
        sessionUpdate="agent_message_chunk", content=dict(type="text", text="leader finished"))))
    send(id=prompt, result=dict(stopReason="end_turn"))

for line in sys.stdin:
    msg = json.loads(line)
    method, rid, params = msg.get("method"), msg.get("id"), msg.get("params", {})
    if method == "initialize":
        send(id=rid, result=dict(protocolVersion=1))
    elif method == "session/new":
        send(id=rid, result=dict(sessionId="lead"))
    elif method == "_x.ai/hooks/list":
        hooks = [dict(name="plugin/desk-ask-first/", matcher=m, disabled=False)
            for m in ("^Bash$", "^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$")]
        send(id=rid, result=dict(result=dict(hooks=hooks)))
    elif method == "_x.ai/subagent/cancel" and params == dict(sessionId="lead"):
        (root / "probe").touch()
        field = "subagentIds" if kind == "unsupported" else "`subagentId`"
        send(id=rid, error=dict(code=-32602, message="Invalid params", data="invalid params: missing field " + field))
    elif method == "session/prompt":
        prompt = rid
        if kind == "disconnected":
            os.close(0)
        if kind == "already_finished":
            update("subagent_spawned", subagent_id="orphan")
        for child in ("child1", "child1", "child2"):
            update("subagent_spawned", subagent_id=child, parent_session_id="lead", child_session_id=child)
        if kind in ("unsupported", "disconnected", "disabled"):
            finish("completed")
            if kind == "disconnected":
                break
    elif method in ("_x.ai/subagent/cancel", "_x.ai/task/kill", "session/cancel"):
        with (root / "stops").open("a") as log:
            print(json.dumps([method, params]), file=log)
        assert method == "_x.ai/subagent/cancel" and params == dict(sessionId="lead", subagentId="child1")
        send(id=rid, result=dict(result=dict(subagentId="child1", cancelled=kind=="cancelled", outcome=dict(kind=kind))))
        finish("cancelled" if kind == "cancelled" else "completed")
    elif rid is not None:
        send(id=rid, result={})
"#;
