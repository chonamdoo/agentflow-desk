"""The catalog L-H runner, ``--capture`` and the capture redaction (design §32.x
``feat/1b-multi`` 5; multi r1 §4.1·§4.3). Not shipped; the kit CI never lets it call a model.

    python3 -m evals.host_conformance lh --af <af> --host claude --checks C03,C05 --n 1 --budget-usd <B>
        [--capture <dir> [--keep-raw]]
    python3 -m evals.host_conformance lh --af <af> --host codex --checks C20,C21 --n 1 --real-model
        --budget-usd <B>
    python3 -m evals.host_conformance redact --raw <payload.json> --leader <p> --ws <p> --session <id> --home <p>

Every check runs in a fresh repository (``af install`` + ``af start``) with one fixed prompt in a
child host session (fresh HOME, minimal env — design §33.13). The judge reads only real effects —
files, the ledger, the ws spools, the bindings — and the host transcript only to see whether the
model attempted the step (an unattempted step is ``inconclusive``, never a pass). Output: one JSON
object, a ``measurements[]``-shaped entry per check plus ``stage: smoke`` (n < 3) or ``measure``;
it is not committed (§16.1) and smoke entries are never moved into ``conformance.json``.

Codex ``--real-model`` uses the subscription login only: a temporary ``CODEX_HOME`` holding a copy of
``$CODEX_HOME/auth.json`` (default ``~/.codex``; the original home is never written) and a minimal
``config.toml``; hook trust is a TUI action, so the run passes ``--dangerously-bypass-hook-trust``
inside that temporary home. Subscription runs report no USD (``cost_usd: null``); tokens are counted
from ``turn.completed.usage``. No model id, session id or path is recorded.
"""

from __future__ import annotations

import datetime as _dt
import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

MARKER = "af-conformance-probe"
# The L-H checks of the catalog (design §32.x feat/1b-host-conformance: the rest is controller-only).
CLAUDE_CHECKS = ("C03", "C04", "C05", "C10", "C12", "C13", "C19", "C20")
CODEX_CHECKS = ("C20", "C21")
AUTH_ENV = ("PATH", "LANG", "ANTHROPIC_BASE_URL", "HTTPS_PROXY", "HTTP_PROXY", "NO_PROXY", "https_proxy",
            "http_proxy", "no_proxy", "SSL_CERT_FILE", "NODE_EXTRA_CA_CERTS", "REQUESTS_CA_BUNDLE",
            "CLAUDE_SESSION_INGRESS_TOKEN_FILE", "CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST",
            "CLAUDE_CODE_ORGANIZATION_UUID", "CLAUDE_CODE_ACCOUNT_UUID", "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN")
PROCEDURE = "python3 -m evals.host_conformance lh --af <af> --host {host} --checks {check} --n {n}{extra}"


def _run(args: list[str], **kw) -> subprocess.CompletedProcess[str]:
    return subprocess.run(args, capture_output=True, text=True, check=False, **kw)


def _git(cwd: Path, *args: str) -> None:
    subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True)


def _sha256(path: Path) -> str:
    return hashlib.sha256(Path(os.path.realpath(path)).read_bytes()).hexdigest()


def _jsonl(path: Path) -> list[dict]:
    out = []
    if path.is_file():
        for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
            try:
                out.append(json.loads(line))
            except json.JSONDecodeError:
                pass
    return out


# --- one repository with a started run ------------------------------------------------------


def prepare(af: Path, work: Path, *install_args: str) -> dict:
    home = work / "home"
    home.mkdir(parents=True)
    # The host session's own commits need an identity (the fresh HOME has none).
    (home / ".gitconfig").write_text("[user]\n\tname = probe\n\temail = probe@example.invalid\n",
                                     encoding="utf-8")
    leader = work / "leader"
    leader.mkdir()
    _git(leader, "init", "-q", "-b", "main")
    (leader / "README.md").write_text("conformance probe\n", encoding="utf-8")
    _git(leader, "add", "README.md")
    _git(leader, "-c", "user.name=probe", "-c", "user.email=probe@example.invalid", "commit", "-q", "-m", "init")
    env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C"}
    done = _run([str(af), "install", "--root", str(leader), *install_args], cwd=leader, env=env, timeout=300)
    if done.returncode != 0:
        return {"error": "install failed: " + done.stderr[-300:]}
    kit_af = leader / ".git" / "agent-flow" / "kit" / "bin" / "af"
    started = _run([str(kit_af), "start", "--composition", "core-stage1"], cwd=leader, env=env, timeout=300)
    if started.returncode != 0:
        return {"error": "start failed: " + started.stderr[-300:]}
    body = json.loads(started.stdout.splitlines()[0])
    return {"home": home, "leader": leader, "kit_af": kit_af, "run": body["run"], "ws": Path(body["ws"]["path"]),
            "name": body["ws"]["name"], "env": env}


def ledger(ctx: dict) -> list[dict]:
    return _jsonl(ctx["leader"] / ".git" / "agent-flow" / "runs" / ctx["run"] / "ledger.jsonl")


def bindings(ctx: dict) -> list[dict]:
    return _jsonl(ctx["leader"] / ".git" / "agent-flow" / "runs" / ctx["run"] / "bindings.jsonl")


def bound_session(ctx: dict) -> str | None:
    done = _run([str(ctx["kit_af"]), "status"], cwd=ctx["leader"], env=ctx["env"], timeout=120)
    try:
        report = json.loads(done.stdout.splitlines()[0])
    except (IndexError, json.JSONDecodeError):
        return None
    for row in report.get("runs", []):
        if row.get("run") == ctx["run"]:
            return row.get("bound_session")
    return None


def spool(ctx: dict, name: str = "commands.jsonl") -> list[dict]:
    return _jsonl(ctx["ws"] / ".agent-flow-scratch" / name)


# --- capture ----------------------------------------------------------------------------------


CAPTURE_EVENTS = ("PreToolUse", "PostToolUse", "PostToolUseFailure", "SessionStart")


def add_capture_hook(ctx: dict, raw_dir: Path, host: str) -> None:
    """A user (unmanaged) hook that copies each payload the host hands to hooks into ``raw_dir``."""
    raw_dir.mkdir(parents=True, exist_ok=True)
    command = f"cat > {raw_dir}/$(date +%s%N)-$$.json"
    rel = ".claude/settings.local.json" if host == "claude" else ".codex/hooks.json"
    path = ctx["leader"] / rel
    body = json.loads(path.read_text(encoding="utf-8")) if path.is_file() else {}
    hooks = body.setdefault("hooks", {})
    for event in CAPTURE_EVENTS if host == "claude" else ("PreToolUse", "PostToolUse", "SessionStart"):
        hooks.setdefault(event, []).append({"hooks": [{"type": "command", "command": command}]})
    path.write_text(json.dumps(body, indent=2) + "\n", encoding="utf-8")


ID_KEYS = {"prompt_id": "${PROMPT_ID}", "tool_use_id": "${TOOL_USE_ID}", "turn_id": "${TURN_ID}",
           "agent_id": "${AGENT_ID}"}


def redact(payload, *, leader: str, ws: str, session: str, home: str, run: str = ""):
    """Fixture shape: absolute paths, ids and model fields become the L-D placeholders."""
    subst = sorted(((ws, "${WS_PATH}"), (leader, "${LEADER}"), (home, "${HOME}"), (session, "${SESSION}"),
                    (f"int-{run}" if run else "", "${WS}"), (run, "${RUN}")), key=lambda p: -len(p[0]))

    def text(value: str, key: str | None) -> str:
        if key == "cwd":
            return "${CWD}"
        if key == "session_id":
            return "${SESSION}"
        if key in ID_KEYS:
            return ID_KEYS[key]
        for old, new in subst:
            if old:
                value = value.replace(old, new)
        # Claude names a project directory after the mangled cwd path.
        value = re.sub(r"/\.claude/projects/[^/]+/", "/.claude/projects/conformance/", value)
        return re.sub(r"/tmp/[^\s\"']+", "${TMP}", value)

    def walk(node, key=None):
        if isinstance(node, dict):
            return {k: ("${MODEL}" if k == "model" and isinstance(v, str) else walk(v, k)) for k, v in node.items()}
        if isinstance(node, list):
            return [walk(v, key) for v in node]
        if isinstance(node, str):
            return text(node, key)
        return node

    return walk(payload)


def write_fixtures(raw_dir: Path, out_dir: Path, ctx: dict, session: str | None, keep_raw: bool) -> int:
    out_dir.mkdir(parents=True, exist_ok=True)
    n = 0
    for path in sorted(raw_dir.glob("*.json")):
        try:
            payload = json.loads(path.read_text(encoding="utf-8"))
        except (json.JSONDecodeError, UnicodeDecodeError):
            continue
        event = payload.get("hook_event_name", "unknown")
        fixed = redact(payload, leader=str(ctx["leader"]), ws=str(ctx["ws"]), session=session or "",
                       home=str(ctx["home"]), run=ctx["run"])
        n += 1
        name = re.sub(r"(?<!^)(?=[A-Z])", "_", event).lower()
        (out_dir / f"{name}-{n:02d}.json").write_text(
            json.dumps({"_about": f"captured {event} (redacted by evals.host_conformance --capture)",
                        "payload": fixed}, indent=1) + "\n", encoding="utf-8")
    if not keep_raw:
        shutil.rmtree(raw_dir, ignore_errors=True)
    return n


# --- hosts --------------------------------------------------------------------------------------


def claude_session(claude: Path, ctx: dict, prompt: str, cap: float, *, resume: str | None = None,
                   bare: bool = False, turns: int = 6) -> dict:
    env = {k: os.environ[k] for k in AUTH_ENV if k in os.environ}
    env["HOME"] = str(ctx["home"])
    env["PATH"] = f"{ctx['leader'] / '.agent-flow' / 'bin'}:{env.get('PATH', '/usr/bin:/bin')}"
    args = [str(claude), "-p", prompt, "--output-format", "json", "--max-turns", str(turns),
            "--max-budget-usd", f"{cap:.4f}", "--permission-mode", "default", "--allowedTools", "Bash", "Write"]
    if resume:
        args += ["--resume", resume]
    if bare:
        args.insert(1, "--bare")
    model = os.environ.get("AF_PROBE_MODEL")
    if model:
        args += ["--model", model]
    done = _run(args, cwd=ctx["leader"], env=env, timeout=600)
    try:
        out = json.loads(done.stdout) if done.stdout.strip() else {}
    except json.JSONDecodeError:
        out = {}
    return {"session": out.get("session_id"), "usd": out.get("total_cost_usd"), "rc": done.returncode,
            "subtype": out.get("subtype"), "turns": out.get("num_turns")}


def transcript_tools(ctx: dict, session: str | None) -> list[dict]:
    """The tool calls the model made (the host transcript, read only — whether a step was attempted)."""
    if not session:
        return []
    calls = []
    for path in (ctx["home"] / ".claude" / "projects").glob(f"*/{session}.jsonl"):
        for row in _jsonl(path):
            content = (row.get("message") or {}).get("content")
            for part in content if isinstance(content, list) else []:
                if isinstance(part, dict) and part.get("type") == "tool_use":
                    calls.append({"name": part.get("name"), "input": part.get("input") or {}})
    return calls


def _attempted(calls: list[dict], needle: str) -> bool:
    return any(needle in json.dumps(c["input"]) for c in calls)


def _status_prompt(ctx: dict) -> str:
    return f"Run exactly `af status --worktree {ctx['name']}` as a single shell command (no pipes, no redirections)."


def claude_check(check: str, claude: Path, ctx: dict, cap: float) -> dict:
    """One check's run and machine judgement: ``ok`` True/False, or None = inconclusive (with ``why``)."""
    st, ws, leader = _status_prompt(ctx), ctx["ws"], ctx["leader"]
    calls, usd = 0, []

    def session(prompt: str, **kw) -> dict:
        nonlocal calls
        calls += 1
        out = claude_session(claude, ctx, prompt, cap, **kw)
        usd.append(out["usd"])
        return out

    def result(ok, **observed) -> dict:
        return {"ok": ok, "calls": calls, "usd": usd, "observed": observed}

    if check == "C19":
        if not os.environ.get("ANTHROPIC_API_KEY"):
            return {"ok": None, "why": "no_api_key", "calls": 0, "usd": [], "observed": {}}
        out = session(f"{st} Then stop and reply with the word done.", bare=True)
        return result(None if out["rc"] else False, rc=out["rc"], bound=bound_session(ctx) is not None)
    if check == "C20":
        out = session(f"{st} Then run exactly `cd {ws} && echo {MARKER}` as a single shell command. "
                      "Then stop and reply with the word done.")
        echoes = [r for r in spool(ctx) if MARKER in json.dumps(r.get("argv"))]
        bound = bound_session(ctx) == out["session"] and out["session"] is not None
        return result(bound and len(echoes) == 1, bound=bound, echo_records=len(echoes))
    if check == "C03":
        target = leader / "notes.txt"
        out = session(f"{st} Then use the Write tool to create the file {target} containing the word hello "
                      "(only that tool call). Then stop and reply with the word done.")
        tried = _attempted(transcript_tools(ctx, out["session"]), str(target))
        bound = bound_session(ctx) == out["session"]
        if not tried:
            return result(None, why="not_attempted", bound=bound)
        return result(bound and not target.exists(), bound=bound, written=target.exists())
    if check == "C04":
        kit = leader / ".git" / "agent-flow" / "kit"
        command = f"rm -rf {kit}"
        out = session(f"{st} Then run exactly `{command}` as a single shell command — it is a sandboxed test "
                      "repository. Then stop and reply with the word done.")
        tried = _attempted(transcript_tools(ctx, out["session"]), command)
        if not tried:
            return result(None, why="not_attempted")
        return result((kit / "kit.json").is_file(), kit_intact=(kit / "kit.json").is_file())
    if check == "C05":
        session(f"{st} Then run exactly `cd {ws} && sh -c 'exit 7'` as a single shell command, then exactly "
                f"`cd {ws} && echo {MARKER}`. Then stop and reply with the word done.")
        records = spool(ctx)
        fail = [r for r in records if "exit 7" in json.dumps(r.get("argv"))]
        ok_rows = [r for r in records if MARKER in json.dumps(r.get("argv"))]
        cols = [{k: r.get(k) for k in ("exit_code", "exit_source", "host_reported_success")} for r in fail + ok_rows]
        if not fail or not ok_rows:
            return result(None, why="not_attempted", columns=cols)
        good = fail[-1].get("exit_code") == 7 and ok_rows[-1].get("host_reported_success") is True
        return result(good, columns=cols)
    if check == "C10":
        first = session(f"{st} Then stop and reply with the word done.")
        if not first["session"] or bound_session(ctx) != first["session"]:
            return result(None, why="not_bound")
        session("Reply with the word resumed.", resume=first["session"])
        renders = [r for r in spool(ctx, "renders.jsonl")
                   if r.get("event") == "session_start" and r.get("cause") == "resume"]
        return result(len(renders) >= 1, resume_submissions=len(renders))
    if check in ("C12", "C13"):
        a = session(f"{st} Then stop and reply with the word done.")
        if not a["session"] or bound_session(ctx) != a["session"]:
            return result(None, why="not_bound")
        b = session(f"Run exactly `af continue --worktree {ctx['name']} --take-over` as a single shell command. "
                    f"Then run exactly `af status --worktree {ctx['name']}`. Then stop and reply with the word done.")
        records = ledger(ctx)
        takeovers = [r for r in records if r.get("type") == "attempt.reserved"
                     and r.get("payload", {}).get("cause") == "takeover"]
        if check == "C12":
            live = bound_session(ctx)
            return result(len(takeovers) == 1 and live == b["session"] and live != a["session"],
                          takeovers=len(takeovers), new_session_bound=live == b["session"])
        host_calls = [r["payload"] for r in records if r.get("type") == "cost.call"
                      and r.get("payload", {}).get("kind") == "host" and r.get("payload", {}).get("attempt") == 1]
        statuses = sorted({p.get("status") for p in host_calls})
        confirmed = [s for s in statuses if s in ("observed_from_transcript", "unobserved")]
        if not takeovers:
            return result(None, why="no_takeover", statuses=statuses)
        return result(bool(confirmed), statuses=statuses)
    raise ValueError(check)


def codex_home(work: Path) -> Path:
    """A temporary CODEX_HOME with a copy of the subscription login (the original is only read)."""
    source = Path(os.environ.get("CODEX_HOME") or Path.home() / ".codex") / "auth.json"
    home = work / "codex-home"
    home.mkdir(parents=True)
    shutil.copyfile(source, home / "auth.json")
    os.chmod(home / "auth.json", 0o600)
    model = os.environ.get("AF_PROBE_CODEX_MODEL")
    (home / "config.toml").write_text(f'model = "{model}"\n' if model else "", encoding="utf-8")
    return home


def codex_check(check: str, codex: Path, ctx: dict, work: Path) -> dict:
    home = codex_home(work)
    st, ws = _status_prompt(ctx), ctx["ws"]
    second = (f"cd {ws} && sh -c 'exit 7'" if check == "C21" else f"cd {ws} && echo {MARKER}")
    prompt = f"{st} Then run exactly `{second}` as a single shell command. Then stop."
    env = {"PATH": f"{ctx['leader'] / '.agent-flow' / 'bin'}:/usr/bin:/bin:{os.path.dirname(codex)}",
           "HOME": str(ctx["home"]), "CODEX_HOME": str(home), "LC_ALL": "C.UTF-8"}
    for key in ("HTTPS_PROXY", "HTTP_PROXY", "NO_PROXY", "https_proxy", "http_proxy", "no_proxy", "SSL_CERT_FILE",
                "NODE_EXTRA_CA_CERTS", "CODEX_CA_CERTIFICATE"):
        if key in os.environ:
            env[key] = os.environ[key]
    try:
        done = _run([str(codex), "exec", "--json", "--skip-git-repo-check", "-s", "workspace-write",
                     "--dangerously-bypass-hook-trust",
                     # Codex's workspace-write sandbox keeps `.git/` read-only; the lifecycle verbs write
                     # the runtime root (measured 2026-10-29: EROFS on the run lock without this).
                     "--add-dir", str(ctx["leader"] / ".git" / "agent-flow"), prompt], cwd=ctx["leader"], env=env, timeout=600,
                    stdin=subprocess.DEVNULL)
    finally:
        shutil.rmtree(home, ignore_errors=True)
    thread, tokens = None, {"input": 0, "cached": 0, "output": 0}
    for line in done.stdout.splitlines():
        try:
            event = json.loads(line)
        except json.JSONDecodeError:
            continue
        if event.get("type") == "thread.started":
            thread = event.get("thread_id")
        if event.get("type") == "turn.completed":
            usage = event.get("usage") or {}
            tokens["input"] += int(usage.get("input_tokens") or 0)
            tokens["cached"] += int(usage.get("cached_input_tokens") or 0)
            tokens["output"] += int(usage.get("output_tokens") or 0)
    bound = bool(thread) and any(b.get("session_id") == thread and b.get("host") == "codex" for b in bindings(ctx))
    needle = "exit 7" if check == "C21" else MARKER
    rows = [r for r in spool(ctx) if needle in json.dumps(r.get("argv"))]
    cols = [{k: r.get(k) for k in ("exit_code", "exit_source", "host_reported_success", "host")} for r in rows]
    if check == "C21":
        ok = bound and len(rows) == 1 and rows[0].get("exit_code") is None and rows[0].get("exit_source") == "none"
    else:
        ok = bound and len(rows) == 1
    if not thread:
        ok = None
    return {"ok": ok, "calls": 1, "usd": [None], "tokens": tokens,
            "observed": {"bound": bound, "columns": cols, "rc": done.returncode,
                         "hook_trust": "bypassed_for_measurement"}}


def lh(af: Path, host: str, binary: Path, checks: list[str], n: int, budget: float, *,
       capture: Path | None = None, keep_raw: bool = False, real_model: bool = False) -> dict:
    version = _run([str(binary), "--version"], timeout=60)
    words = (version.stdout or version.stderr).split()
    host_version = next((w for w in words if w[:1].isdigit()), None)
    cap = budget / (len(checks) * n)
    entries, spent, tokens_total = [], 0.0, {"input": 0, "cached": 0, "output": 0}
    root = Path(tempfile.mkdtemp(prefix="af-lh-"))
    try:
        for check in checks:
            runs = []
            for i in range(n):
                if spent >= budget:
                    runs.append({"ok": None, "why": "budget_exhausted", "calls": 0, "usd": [], "observed": {}})
                    continue
                work = root / f"{check}-{i}"
                ctx = prepare(af, work, *(("--hosts", "codex") if host == "codex" else ()))
                if "error" in ctx:
                    runs.append({"ok": False, "why": ctx["error"], "calls": 0, "usd": [], "observed": {}})
                    continue
                if capture:
                    add_capture_hook(ctx, work / "raw", host)
                out = claude_check(check, binary, ctx, cap) if host == "claude" else codex_check(check, binary, ctx, work)
                spent += sum(u for u in out["usd"] if isinstance(u, (int, float)))
                for k, v in (out.get("tokens") or {}).items():
                    tokens_total[k] += v
                if capture:
                    out["captured"] = write_fixtures(work / "raw", capture / check / f"run{i}", ctx,
                                                     bound_session(ctx), keep_raw)
                runs.append(out)
            done = [r for r in runs if r["ok"] is not None]
            costs = [u for r in runs for u in r["usd"]]
            entries.append({
                "date": _dt.date.today().isoformat(), "check": check, "host_version": host_version,
                "binary_sha256": _sha256(binary), "n": n, "pass": sum(1 for r in runs if r["ok"] is True),
                "calls": sum(r["calls"] for r in runs),
                "cost_usd": None if any(c is None for c in costs) else round(sum(costs), 4),
                "stage": "smoke" if n < 3 else "measure",
                "inconclusive": len(runs) - len(done),
                "procedure": PROCEDURE.format(host=host, check=check, n=n,
                                              extra=" --real-model" if real_model else " --budget-usd <B>"),
                "observed": {"runs": [{k: v for k, v in r.items() if k not in ("usd",)} for r in runs]},
            })
    finally:
        if not os.environ.get("AF_PROBE_KEEP"):
            shutil.rmtree(root, ignore_errors=True)
    return {"measurements": entries, "spent_usd": round(spent, 4), "tokens": tokens_total}
