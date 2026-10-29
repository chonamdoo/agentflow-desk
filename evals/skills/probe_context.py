"""Real-host probe of Claude Code SessionStart `additionalContext` size
(design §33.11 B(1)): an independent probe hook — not af — emits N bytes
ending in a nonce; we read whether the nonce reached the session
transcript and whether the model can quote it. Grade: `transcript_observed`
(not "request inclusion", §33.1).

Usage: python probe_context.py <out dir> <bytes> [<bytes> …]
"""

from __future__ import annotations

import json
import secrets
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from harness import claude_host  # noqa: E402

HOOK = '''#!/usr/bin/env python3
import json, sys
sys.stdin.read()
n, nonce = {n}, "{nonce}"
filler = ("probe filler line for context size measurement. " * 4096)[: max(0, n - len(nonce) - 20)]
print(json.dumps({{"hookSpecificOutput": {{"hookEventName": "SessionStart",
      "additionalContext": filler + "\\nPROBE-NONCE: " + nonce}}}}))
'''


def probe(out: Path, size: int) -> dict:
    root = out / f"probe-{size}"
    home, repo = root / "home", root / "repo"
    (repo / ".claude").mkdir(parents=True)
    home.mkdir(parents=True)
    subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
    nonce = secrets.token_hex(8)
    hook = root / "hook.py"
    hook.write_text(HOOK.format(n=size, nonce=nonce), encoding="utf-8")
    hook.chmod(0o755)
    (repo / ".claude" / "settings.local.json").write_text(json.dumps({"hooks": {"SessionStart": [
        {"hooks": [{"type": "command", "command": str(hook)}]}]}}), encoding="utf-8")
    binary = claude_host.ClaudeHost("claude-opus-5-5", 1.0, 5).binary
    done = subprocess.run([binary, "-p", "Your session context ends with a line 'PROBE-NONCE: <hex>'. "
                           "Reply with only that hex value, or NONE if you cannot see it.",
                           "--output-format", "json", "--model", "claude-opus-5-5", "--max-budget-usd", "1.5",
                           "--max-turns", "1"],
                          cwd=repo, env=claude_host.child_env(home), capture_output=True, text=True, timeout=300)
    result = json.loads(done.stdout) if done.stdout.strip() else {}
    transcripts = list((home / ".claude" / "projects").rglob("*.jsonl"))
    in_transcript = any(nonce in t.read_text(errors="replace") for t in transcripts)
    return {"bytes": size, "nonce_in_transcript": in_transcript, "model_quoted": nonce in (result.get("result") or ""),
            "reply": (result.get("result") or "")[:40], "usd": result.get("total_cost_usd"),
            "transcripts": len(transcripts), "subtype": result.get("subtype")}


if __name__ == "__main__":
    out = Path(sys.argv[1])
    rows = [probe(out, int(n)) for n in sys.argv[2:]]
    (out / "probe.json").write_text(json.dumps(rows, indent=1), encoding="utf-8")
    print(json.dumps(rows, indent=1))
