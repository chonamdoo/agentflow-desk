"""C-mid host turn driver (design §17 C-mid 구동, §32.x `feat/1b-prompt-context`).

One scenario run is one host session cut into segments at turn boundaries:
the first segment is ``claude -p <prompt> --session-id <uuid>``, every later
one ``claude -p <prompt> --resume <uuid>``, each with ``--max-turns N`` — a
``-p`` call is one user turn, and so is the scripted user's insertion.

Isolation is the C-skill rule (§33.13): a minimal environment that carries
only the variables the hosted provider needs to authenticate, a fresh HOME
per run, the leader launcher first on PATH. The model is a required
argument — there is no default and no model id in this source — and no
fallback flag is ever passed.

``ScriptedHost`` is the scripted agent of the driver self-check: no model,
each segment runs a list of real shell steps (``af`` included) in the int
ws and answers with a fixed message.
"""

from __future__ import annotations

import json
import subprocess
import uuid
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable

from evals.skills.harness.claude_host import child_env

ALLOWED_TOOLS = "Bash Read Edit Write Glob Grep"


@dataclass
class Segment:
    """What one host call left: the agent's last message, how the call
    ended and the cost the host reported (the session's running total)."""

    text: str
    subtype: str | None
    usd: float | None
    num_turns: int | None = None
    raw: dict = field(default_factory=dict)


class ClaudeTurnHost:
    name = "claude-code"

    def __init__(self, binary: str, model: str, *, max_turns: int = 8, permission_mode: str = "acceptEdits",
                 wall_s: float = 900, log_dir: Path | None = None):
        if not model:
            raise ValueError("a C-mid host run needs --model (no default model)")
        self.binary, self.model, self.max_turns = binary, model, max_turns
        self.permission_mode, self.wall_s, self.log_dir = permission_mode, wall_s, log_dir
        self.session: str | None = None
        self.calls = 0
        done = subprocess.run([binary, "--version"], capture_output=True, text=True, check=False)
        self.version = (done.stdout.split() or ["unknown"])[0]

    def turn(self, prompt: str, *, home: Path, cwd: Path, path_prefix: str, budget_usd: float,
             max_turns: int | None = None, log: str | None = None) -> Segment:
        args = [self.binary, "-p", prompt, "--output-format", "json", "--model", self.model,
                "--max-turns", str(max_turns or self.max_turns), "--max-budget-usd", f"{budget_usd:.4f}",
                "--permission-mode", self.permission_mode, "--allowedTools", ALLOWED_TOOLS]
        if self.session is None:
            self.session = str(uuid.uuid4())
            args += ["--session-id", self.session]
        else:
            args += ["--resume", self.session]
        env = child_env(home)
        env["PATH"] = f"{path_prefix}:{env.get('PATH', '/usr/bin:/bin')}"
        self.calls += 1
        try:
            done = subprocess.run(args, cwd=cwd, env=env, capture_output=True, text=True, timeout=self.wall_s)
            out = json.loads(done.stdout) if done.stdout.strip() else {}
        except subprocess.TimeoutExpired:
            out = {"subtype": "wall_timeout"}
        except json.JSONDecodeError:
            out = {"subtype": "unparsed"}
        if self.log_dir is not None:
            self.log_dir.mkdir(parents=True, exist_ok=True)
            (self.log_dir / f"{log or 'call'}-{self.calls:02d}.json").write_text(
                json.dumps(out, indent=1, ensure_ascii=False), encoding="utf-8")
        return Segment(text=str(out.get("result") or ""), subtype=out.get("subtype"),
                       usd=out.get("total_cost_usd"), num_turns=out.get("num_turns"), raw=out)


Step = Callable[[dict], None]


class ScriptedHost:
    """The scripted agent (no model): segment ``i`` runs ``script[i]`` — a
    list of callables over the run facts — and answers ``replies[i]``."""

    name, version = "scripted", "0"

    def __init__(self, script: list[list[Step]], replies: list[str]):
        self.script, self.replies = script, replies
        self.session: str | None = None
        self.calls = 0
        self.facts: dict = {}

    def turn(self, prompt: str, **_: object) -> Segment:
        index = self.calls
        self.calls += 1
        self.session = self.session or "scripted-session"
        for step in (self.script[index] if index < len(self.script) else []):
            step(self.facts)
        text = self.replies[index] if index < len(self.replies) else "done"
        return Segment(text=text, subtype="success", usd=0.0, num_turns=1)
