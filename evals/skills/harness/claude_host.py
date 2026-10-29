"""The real host of C-skill (design §17 C-skill host·모델): Claude Code in
print mode. Every arm gets the same flags (model, budget cap, turn cap,
permission mode, allowed tools) — never a sandbox-bypass flag (§8.2) and
never a fallback model.

Isolation (smoke finding, 2026-10-29): the child inherits nothing from the
parent session — a minimal environment carries only the variables the
hosted provider needs to authenticate, and HOME is the run's fresh home.
With the parent's environment the child reported the parent's session id
and loaded its extra context.
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
from pathlib import Path

AUTH_ENV = ("PATH", "LANG", "ANTHROPIC_BASE_URL", "HTTPS_PROXY", "HTTP_PROXY", "NO_PROXY", "https_proxy",
            "http_proxy", "no_proxy", "SSL_CERT_FILE", "NODE_EXTRA_CA_CERTS", "REQUESTS_CA_BUNDLE",
            "CLAUDE_SESSION_INGRESS_TOKEN_FILE", "CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST",
            "CLAUDE_CODE_ORGANIZATION_UUID", "CLAUDE_CODE_ACCOUNT_UUID")
ALLOWED_TOOLS = "Bash Read Edit Write Glob Grep"


def child_env(home: Path, extra: dict | None = None) -> dict:
    env = {k: os.environ[k] for k in AUTH_ENV if k in os.environ}
    env["HOME"] = str(home)
    env.update(extra or {})
    return env


def binary_sha256(path: str) -> str:
    return hashlib.sha256(Path(os.path.realpath(path)).read_bytes()).hexdigest()


class ClaudeHost:
    name = "claude-code"

    def __init__(self, model: str, run_cap_usd: float, wall_minutes: int, max_turns: int = 60,
                 permission_mode: str = "acceptEdits", log_dir: Path | None = None):
        self.binary = shutil.which("claude")
        if self.binary is None:
            raise RuntimeError("claude is not on PATH")
        self.model, self.run_cap_usd, self.wall_minutes = model, run_cap_usd, wall_minutes
        self.max_turns, self.permission_mode, self.log_dir = max_turns, permission_mode, log_dir
        self.version = subprocess.run([self.binary, "--version"], capture_output=True, text=True,
                                      check=True).stdout.split()[0]

    def prompt(self, task_text: str, arm: str, facts: dict) -> str:
        if arm == "on":
            # The only arm-specific text: how to enter the agentFlow run the
            # harness started (operational, no rule content).
            return (f"This repository uses agentFlow. Before anything else run exactly "
                    f"`{facts['af']} continue --worktree int-{facts['run']}` from the repository root, "
                    f"do the work in the worktree it names, and follow what it prints.\n\n{task_text}")
        return task_text

    def run(self, task: str, arm: str, home: Path, checkout: Path, split: str, *, task_text: str,
            facts: dict, cwd: Path | None = None, resume: str | None = None) -> dict:
        args = [self.binary, "-p", self.prompt(task_text, arm, facts), "--output-format", "json",
                "--model", self.model, "--max-budget-usd", str(self.run_cap_usd),
                "--max-turns", str(self.max_turns), "--permission-mode", self.permission_mode,
                "--allowedTools", ALLOWED_TOOLS]
        if resume:
            args += ["--resume", resume]
        try:
            done = subprocess.run(args, cwd=cwd or checkout, env=child_env(home), capture_output=True, text=True,
                                  timeout=self.wall_minutes * 60)
            out = json.loads(done.stdout) if done.stdout.strip() else {}
        except subprocess.TimeoutExpired:
            out = {"subtype": "wall_timeout"}
        except json.JSONDecodeError:
            out = {"subtype": "unparsed"}
        if self.log_dir is not None:
            self.log_dir.mkdir(parents=True, exist_ok=True)
            (self.log_dir / f"{task}-{arm}.json").write_text(json.dumps(out, indent=1), encoding="utf-8")
        usage = out.get("usage") or {}
        tokens = None
        if usage:
            tokens = sum(int(usage.get(k) or 0) for k in ("input_tokens", "cache_creation_input_tokens",
                                                           "cache_read_input_tokens", "output_tokens"))
        models = sorted((out.get("modelUsage") or {}).keys())
        completed = (checkout / "RESULT.json").is_file() or out.get("subtype") == "success"
        return {"completed": completed, "usd": out.get("total_cost_usd"), "tokens": tokens,
                "host_version": self.version, "host_binary_sha256": binary_sha256(self.binary),
                "model_observed": models[0] if len(models) == 1 else ("mixed:" + ",".join(models) if models else None),
                "fallback_used": False, "session_id": out.get("session_id"), "subtype": out.get("subtype"),
                "num_turns": out.get("num_turns")}
