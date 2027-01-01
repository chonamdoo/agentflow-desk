"""A local stand-in for the OpenAI Responses API (no model is called).

Used by the Codex C20 probe (design §32.x ``feat/1b-codex-omp-adapters``):
Codex sends its turn to ``base_url`` and this answers each request with the
next scripted shell tool call (``exec_command`` with ``{"cmd": …}``), then a
final message. That runs Codex's real tool and hook path — discovery, trust,
matcher, payload, output handling — at zero cost.

    python3 -m evals.host_conformance.mock_responses <port> <commands.json>
"""

from __future__ import annotations

import json
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


def _sse(event: dict) -> bytes:
    return f"event: {event['type']}\ndata: {json.dumps(event)}\n\n".encode()


def handler(commands: list[str], log: list | None = None):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):  # model listing: nothing to offer
            body = json.dumps({"data": [], "models": []}).encode()
            self.send_response(200 if self.path.endswith("/models") else 404)
            self.send_header("content-type", "application/json")
            self.send_header("content-length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_POST(self):
            raw = self.rfile.read(int(self.headers.get("content-length", "0")))
            try:
                request = json.loads(raw)
            except json.JSONDecodeError:
                request = {}
            if log is not None:
                log.append(request)
            done = sum(1 for item in request.get("input", []) if item.get("type") == "function_call_output")
            tools = [t.get("name") for t in request.get("tools", [])]
            self.send_response(200)
            self.send_header("content-type", "text/event-stream")
            self.end_headers()
            rid = f"resp_{done}"
            self.wfile.write(_sse({"type": "response.created", "response": {"id": rid}}))
            if done < len(commands):
                name = "exec_command" if "exec_command" in tools else "shell"
                args = {"cmd": commands[done]} if name == "exec_command" else {"command": ["bash", "-lc", commands[done]]}
                item = {"type": "function_call", "id": f"fc_{done}", "call_id": f"call_{done}", "name": name,
                        "arguments": json.dumps(args)}
            else:
                item = {"type": "message", "id": f"msg_{done}", "role": "assistant",
                        "content": [{"type": "output_text", "text": "done"}]}
            self.wfile.write(_sse({"type": "response.output_item.done", "item": item}))
            self.wfile.write(_sse({"type": "response.completed", "response": {"id": rid, "usage": {
                "input_tokens": 0, "input_tokens_details": {"cached_tokens": 0}, "output_tokens": 0,
                "output_tokens_details": {"reasoning_tokens": 0}, "total_tokens": 0}}}))
            self.wfile.flush()

    return Handler


def serve(port: int, commands: list[str], log: list | None = None) -> ThreadingHTTPServer:
    """``log`` (optional) receives every request body, in order."""
    return ThreadingHTTPServer(("127.0.0.1", port), handler(commands, log))


if __name__ == "__main__":
    serve(int(sys.argv[1]), json.loads(sys.argv[2])).serve_forever()
