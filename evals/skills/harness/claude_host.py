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
            "CLAUDE_CODE_ORGANIZATION_UUID", "CLAUDE_CODE_ACCOUNT_UUID",
            # API-key authentication: the fresh HOME has no saved login to fall back to (Codex review P2).
            "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN")
ALLOWED_TOOLS = "Bash Read Edit Write Glob Grep"


def child_env(home: Path, extra: dict | None = None) -> dict:
    env = {k: os.environ[k] for k in AUTH_ENV if k in os.environ}
    env["HOME"] = str(home)
    env.update(extra or {})
    return env


def transcript_tokens(home: Path) -> int | None:
    """Tokens of every assistant message in the run's host transcripts
    (design §17 (e): the harness's common transcript collector — the CLI
    result's `usage` covers only the last stretch of a long or compacted
    session). A message is counted once by its id; None when there is no
    transcript or no usage."""
    seen: dict[str, int] = {}
    for path in sorted((home / ".claude" / "projects").rglob("*.jsonl")):
        for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
            try:
                entry = json.loads(line)
            except json.JSONDecodeError:
                continue
            message = entry.get("message") if entry.get("type") == "assistant" else None
            usage = (message or {}).get("usage") if isinstance(message, dict) else None
            if not usage or not message.get("id"):
                continue
            seen[message["id"]] = sum(int(usage.get(k) or 0) for k in (
                "input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens"))
    return sum(seen.values()) if seen else None


def binary_sha256(path: str) -> str:
    return hashlib.sha256(Path(os.path.realpath(path)).read_bytes()).hexdigest()


class ClaudeHost:
    name = "claude-code"

    def __init__(self, model: str, run_cap_usd: float, wall_minutes: int, max_turns: int = 60,
                 permission_mode: str = "acceptEdits", log_dir: Path | None = None,
                 extra_env: dict | None = None):
        self.binary = shutil.which("claude")
        if self.binary is None:
            raise RuntimeError("claude is not on PATH")
        self.model, self.run_cap_usd, self.wall_minutes = model, run_cap_usd, wall_minutes
        self.max_turns, self.permission_mode, self.log_dir = max_turns, permission_mode, log_dir
        self.extra_env = dict(extra_env or {})
        self.version = subprocess.run([self.binary, "--version"], capture_output=True, text=True,
                                      check=True).stdout.split()[0]

    def prompt(self, task_text: str, arm: str, facts: dict, take_over: bool = False) -> str:
        if arm in ("on", "pointer"):
            # The only arm-specific text: how to enter the agentFlow run the
            # harness started (operational, no rule content).
            # `af` is the bare launcher on PATH (entry skill rule 1, set in
            # run()): a kit path is neither the launcher the bind hook
            # recognises nor outside the protected set (2026-10-29 cost probe).
            flag = " --take-over" if take_over else ""
            return (f"This repository uses agentFlow. Before anything else run exactly "
                    f"`af continue --worktree int-{facts['run']}{flag}` as a single command, "
                    f"do the work in the worktree it names, and follow what it prints.\n\n{task_text}")
        return task_text

    def _call(self, args: list[str], cwd: Path, home: Path, wall_s: float | None, log: str | None,
              path_prefix: str | None = None) -> dict:
        # extra_env: the task stack's tool locations, the same in every arm (S5 app: JDK, SDK, Gradle home).
        env = child_env(home, self.extra_env)
        if path_prefix:
            env["PATH"] = f"{path_prefix}:{env.get('PATH', '/usr/bin:/bin')}"
        try:
            done = subprocess.run(args, cwd=cwd, env=env, capture_output=True, text=True,
                                  timeout=wall_s if wall_s is not None else self.wall_minutes * 60)
            out = json.loads(done.stdout) if done.stdout.strip() else {}
        except subprocess.TimeoutExpired:
            out = {"subtype": "wall_timeout"}
        except json.JSONDecodeError:
            out = {"subtype": "unparsed"}
        if self.log_dir is not None and log:
            self.log_dir.mkdir(parents=True, exist_ok=True)
            (self.log_dir / f"{log}.json").write_text(json.dumps(out, indent=1), encoding="utf-8")
        return out

    @staticmethod
    def _tokens(out: dict) -> int | None:
        usage = out.get("usage") or {}
        if not usage:
            return None
        return sum(int(usage.get(k) or 0) for k in ("input_tokens", "cache_creation_input_tokens",
                                                     "cache_read_input_tokens", "output_tokens"))

    def compact(self, session: str | None, home: Path, checkout: Path, *, cwd: Path | None = None,
                wall_s: float | None = None, budget_usd: float | None = None, log: str | None = None) -> dict:
        """The S3 drive fixed by the smoke (§33.13): `/compact` in print mode
        on the resumed session fires PreCompact(manual) and SessionStart(compact)."""
        if session is None:
            return {"usd": None, "tokens": None, "compacted": False}
        out = self._call([self.binary, "-p", "/compact", "--output-format", "json", "--model", self.model,
                          "--max-budget-usd", f"{budget_usd if budget_usd is not None else self.run_cap_usd:.4f}",
                          "--resume", session], cwd or checkout, home, wall_s, log)
        return {"usd": out.get("total_cost_usd"), "tokens": self._tokens(out),
                "compacted": out.get("subtype") == "success", "session_id": out.get("session_id")}

    def run(self, task: str, arm: str, home: Path, checkout: Path, split: str, *, task_text: str,
            facts: dict, cwd: Path | None = None, resume: str | None = None, max_turns: int | None = None,
            take_over: bool = False, wall_s: float | None = None, budget_usd: float | None = None,
            log: str | None = None, **_: object) -> dict:
        prompt = self.prompt(task_text, arm, facts, take_over=take_over) if not resume else task_text
        args = [self.binary, "-p", prompt, "--output-format", "json",
                "--model", self.model,
                "--max-budget-usd", f"{budget_usd if budget_usd is not None else self.run_cap_usd:.4f}",
                "--max-turns", str(max_turns if max_turns is not None else self.max_turns),
                "--permission-mode", self.permission_mode, "--allowedTools", ALLOWED_TOOLS]
        if resume:
            args += ["--resume", resume]
        launcher = str(Path(facts["leader"]) / ".agent-flow" / "bin") if "leader" in facts else None
        out = self._call(args, cwd or checkout, home, wall_s, log or f"{task}-{arm}", path_prefix=launcher)
        models = sorted((out.get("modelUsage") or {}).keys())
        text = str(out.get("result", "")).lower()
        provider_error = bool(out.get("is_error")) and any(
            m in text for m in ("overloaded", "529", "rate limit", "429", "internal server error", "api error"))
        # The on arm's completion is the af run's (runner.af_completed), never this.
        completed = (checkout / "RESULT.json").is_file() or out.get("subtype") == "success"
        return {"completed": completed, "usd": out.get("total_cost_usd"), "tokens": self._tokens(out),
                "host_version": self.version, "host_binary_sha256": binary_sha256(self.binary),
                "model_observed": models[0] if len(models) == 1 else ("mixed:" + ",".join(models) if models else None),
                "fallback_used": False, "session_id": out.get("session_id"), "subtype": out.get("subtype"),
                "num_turns": out.get("num_turns"), "provider_error": provider_error}
