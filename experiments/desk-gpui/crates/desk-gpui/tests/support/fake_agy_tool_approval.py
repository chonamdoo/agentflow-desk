#!/usr/bin/env python3
import json, os, re, sys

logs_dir = __LOGS_DIR__
argv = sys.argv[1:]


def send(value):
    sys.stdout.write(json.dumps(value, ensure_ascii=False) + "\n")
    sys.stdout.flush()


if argv[:1] != ["acp"]:
    print("agy 1.0.0-fake")
    sys.exit(0)

session = "agy-tool-approval-1"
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
            "modes": {
                "currentModeId": "default",
                "availableModes": [{"id": "default", "name": "Default"}],
            },
            "models": {
                "currentModelId": "gemini-4-neon",
                "availableModels": [{"modelId": "gemini-4-neon"}],
            },
            "configOptions": [],
        }})
    elif method == "session/prompt":
        case = re.findall(r"SCENARIO:TOOL:(\w+)", raw)[-1]
        send({
            "jsonrpc": "2.0",
            "id": 100,
            "method": "session/request_permission",
            "params": {
                "sessionId": session,
                "toolCall": {
                    "toolCallId": "req-tool-" + case,
                    "title": "Bash",
                    "kind": "execute",
                    "rawInput": {"command": "touch done-" + case},
                },
                "options": [
                    {"optionId": "allow-once", "kind": "allow_once"},
                    {"optionId": "reject-once", "kind": "reject_once"},
                ],
            },
        })
        answer = sys.stdin.readline()
        if not answer:
            sys.exit(0)
        outcome = json.loads(answer).get("result", {}).get("outcome", {})
        allowed = outcome.get("optionId") == "allow-once"
        if allowed:
            with open(os.path.join(logs_dir, "ran-" + case), "a", encoding="utf-8") as f:
                f.write("ran\n")
        with open(os.path.join(logs_dir, "reply_tool_" + case + ".json"), "w", encoding="utf-8") as f:
            json.dump([{"behavior": "allow" if allowed else "deny"}], f)
        send({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": session,
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": "done"},
                },
            },
        })
        send({**reply, "result": {"stopReason": "end_turn"}})
    elif "id" in message and method:
        send({**reply, "result": {"configOptions": []}})
        if method == "session/close":
            sys.exit(0)
