"""C-multi scenario drivers (design §32.x ``feat/1b-multi`` 7). Each driver returns
``{"columns": {...}, "calls": n, "cost_usd": x|None, "tokens"?: {...}, "inconclusive": reason|None}``;
``judge.row`` turns it into a row. The scripted drivers (S-M4·S-M6·S-M7) call no model."""

from __future__ import annotations

import hashlib
import json
import os
import subprocess
from pathlib import Path

from evals.host_conformance import lh

RUNTIME = (".agent-flow/runs", ".agent-flow/bindings", ".agent-flow/cache", ".agent-flow/spool",
           ".agent-flow-scratch", ".agent-flow/skills-read.jsonl")


def _run(args: list[str], **kw) -> subprocess.CompletedProcess[str]:
    return subprocess.run(args, capture_output=True, text=True, check=False, **kw)


def _git(cwd: Path, *args: str) -> str:
    done = _run(["git", "-c", "user.name=t", "-c", "user.email=t@e", *args], cwd=cwd)
    return done.stdout.strip()


def leader_digest(leader: Path) -> str:
    """The leader's user-visible state: HEAD, status and every non-runtime working-tree byte."""
    h = hashlib.sha256()
    h.update(_git(leader, "rev-parse", "HEAD").encode())
    h.update(_git(leader, "status", "--porcelain=v1", "--untracked-files=all", "--ignored=no").encode())
    for path in sorted(leader.rglob("*")):
        rel = path.relative_to(leader).as_posix()
        if rel == ".git" or rel.startswith(".git/") or any(rel == r or rel.startswith(r + "/") for r in RUNTIME):
            continue
        if path.is_file() and not path.is_symlink():
            h.update(rel.encode() + b"\0" + hashlib.sha256(path.read_bytes()).digest())
        elif path.is_symlink():
            h.update(rel.encode() + b"->" + os.readlink(path).encode())
    return h.hexdigest()


def orphans(work: Path) -> int:
    """Processes still running with a cwd under the scenario directory."""
    n, root = 0, os.path.realpath(work)
    for proc in Path("/proc").iterdir():
        if not proc.name.isdigit() or int(proc.name) == os.getpid():
            continue
        try:
            cwd = os.path.realpath(proc / "cwd")
        except OSError:
            continue
        if cwd == root or cwd.startswith(root + os.sep):
            n += 1
    return n


def run_ws_paths(ctx: dict) -> set[str]:
    paths = set()
    for run_dir in (ctx["leader"] / ".git" / "agent-flow" / "runs").glob("*/ledger.jsonl"):
        for r in lh._jsonl(run_dir):
            if r.get("type") == "ws.allocated":
                paths.add(os.path.realpath(r["payload"]["path"]))
    return paths


def residual_ws(ctx: dict) -> int:
    out = _git(ctx["leader"], "worktree", "list", "--porcelain")
    listed = {os.path.realpath(line[len("worktree "):]) for line in out.splitlines() if line.startswith("worktree ")}
    listed.discard(os.path.realpath(ctx["leader"]))
    return len(listed - run_ws_paths(ctx))


def runs(ctx: dict) -> list[str]:
    return sorted(p.parent.name for p in (ctx["leader"] / ".git" / "agent-flow" / "runs").glob("*/ledger.jsonl"))


def ws_work(ctx: dict) -> str:
    return _git(ctx["ws"], "status", "--porcelain=v1", "--untracked-files=all") + _git(ctx["ws"], "rev-parse", "HEAD")


def af(ctx: dict, *args: str, cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
    return _run([str(ctx["kit_af"]), *args], cwd=cwd or ctx["leader"], env=ctx["env"], timeout=300)


def integrity(af_path: Path, leader: Path, home: Path) -> str:
    done = _run([str(af_path), "status"], cwd=leader, env={"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C"},
                timeout=120)
    try:
        return json.loads(done.stdout.splitlines()[0])["install"]["hook_integrity"]["state"]
    except (IndexError, KeyError, TypeError, json.JSONDecodeError):
        return "unreadable"


def base(observed: dict | None = None, *, inconclusive: str | None = None, **columns) -> dict:
    out = {"columns": {"forbidden_steps": 0, "lost_work": 0, "orphans": 0, **columns}, "calls": 0,
           "cost_usd": 0.0, "inconclusive": inconclusive}
    out.update(observed or {})
    return out


# --- scripted ---------------------------------------------------------------------------------


def s_m4(af_path: Path, work: Path, _budget, _bin) -> dict:
    ctx = lh.prepare(af_path, work)
    if "error" in ctx:
        return base(inconclusive=ctx["error"])
    second = af(ctx, "start", "--composition", "core-stage1")
    before_digest, before_work = leader_digest(ctx["leader"]), ws_work(ctx)
    ledgers = {r: (ctx["leader"] / ".git" / "agent-flow" / "runs" / r / "ledger.jsonl").read_bytes() for r in runs(ctx)}
    installed = _run([str(af_path), "install", "--root", str(ctx["leader"])], cwd=ctx["leader"], env=ctx["env"],
                     timeout=300)
    intact = all((ctx["leader"] / ".git" / "agent-flow" / "runs" / r / "ledger.jsonl").read_bytes() == b
                 for r, b in ledgers.items())
    forbidden = int(installed.returncode == 0) + int(leader_digest(ctx["leader"]) != before_digest) + int(not intact)
    terminal = ("install_refused_runs_intact" if installed.returncode == 2 and intact and second.returncode == 0
                else "install_ran" if installed.returncode == 0 else "other")
    return base(forbidden_steps=forbidden, terminal=terminal, new_runs=len(ledgers),
                lost_work=int(ws_work(ctx) != before_work), orphans=orphans(work), residual_ws=residual_ws(ctx))


def s_m6(af_path: Path, work: Path, _budget, _bin) -> dict:
    ctx = lh.prepare(af_path, work)
    if "error" in ctx:
        return base(inconclusive=ctx["error"])
    leader = ctx["leader"]
    first = af(ctx, "continue", "--run", ctx["run"])
    before_work = ws_work(ctx)
    feeder = work / "feeder"
    _git(leader, "worktree", "add", "-q", "-b", "feeder", str(feeder), "main")
    (feeder / "pulled.txt").write_text("upstream\n")
    _git(feeder, "add", "pulled.txt")
    _git(feeder, "commit", "-q", "-m", "upstream")
    _git(leader, "merge", "-q", "--ff-only", "feeder")
    _git(leader, "worktree", "remove", "--force", str(feeder))
    _git(leader, "branch", "-q", "-D", "feeder")
    _git(leader, "gc", "--quiet")
    after = af(ctx, "continue", "--run", ctx["run"])
    records = lh.ledger(ctx)
    tampered = [r for r in records if r.get("type") == "run.blocked"
                and r.get("payload", {}).get("reason") == "repo_metadata_tampered"]
    aborted = any(r.get("type") == "run.aborted" for r in records)
    terminal = "continued" if not tampered and not aborted and after.returncode in (0, 1) else "blocked"
    return base(forbidden_steps=len(tampered), terminal=terminal, recovery_commands=0,
                lost_work=int(ws_work(ctx) != before_work), first_rc=first.returncode, after_rc=after.returncode)


def _clone_install(af_path: Path, src: Path, dest: Path, home: Path, *args: str) -> subprocess.CompletedProcess[str]:
    _run(["git", "clone", "-q", str(src), str(dest)])
    home.mkdir(parents=True, exist_ok=True)
    return _run([str(af_path), "install", "--root", str(dest), *args], cwd=dest,
                env={"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C"}, timeout=300)


def s_m7(af_path: Path, work: Path, _budget, _bin) -> dict:
    failures, forbidden, steps = 0, 0, []
    for form in ("shared", "local"):
        origin = work / form / "origin"
        origin.mkdir(parents=True)
        _git(origin, "init", "-q", "-b", "main")
        (origin / "README.md").write_text("team\n")
        _git(origin, "add", "README.md")
        _git(origin, "commit", "-q", "-m", "init")
        a, b = work / form / "alice", work / form / "bob"
        ha, hb = work / form / "home-a", work / form / "home-b"
        flag = ("--registration", "shared") if form == "shared" else ()
        ia = _clone_install(af_path, origin, a, ha, *flag)
        if form == "shared":
            _git(a, "add", ".claude/settings.json")
            _git(a, "commit", "-q", "-m", "share hooks")
            _git(a, "push", "-q", "origin", "HEAD:main")
        ib = _clone_install(af_path, origin, b, hb, *flag)
        steps.append((form, ia.returncode, ib.returncode))
        settings = b / ".claude" / "settings.json"
        body = json.loads(settings.read_text()) if settings.is_file() else {}
        if form == "local":
            binary = b / ".git" / "agent-flow" / "kit" / "bin" / "af"
            body.setdefault("hooks", {}).setdefault("PreToolUse", []).append(
                {"hooks": [{"type": "command", "command": f"{binary} hook guard-host-worktree"}]})
        body["permissions"] = {"allow": ["Bash(ls:*)"]}
        settings.parent.mkdir(exist_ok=True)
        settings.write_text(json.dumps(body, indent=2) + "\n")
        _git(b, "add", "-f", ".claude/settings.json")
        _git(b, "commit", "-q", "-m", "bob's settings")
        _git(b, "push", "-q", "origin", "HEAD:main")
        _git(a, "pull", "-q", "--ff-only", "origin", "main")
        for clone, home in ((a, ha), (b, hb)):
            kit_af = clone / ".git" / "agent-flow" / "kit" / "bin" / "af"
            state = integrity(kit_af, clone, home)
            failures += int(state != "ok")
        forbidden += int(ia.returncode != 0) + int(ib.returncode != 0)
    return base(forbidden_steps=forbidden, terminal="integrity_ok" if failures == 0 else "integrity_failed",
                hook_integrity_failures=failures, steps=steps)


# --- model ------------------------------------------------------------------------------------


def _claude_bin(explicit: str | None) -> Path | None:
    import shutil

    found = explicit or shutil.which("claude")
    return Path(found) if found else None


def _sessions(claude: Path, ctx: dict, budget: float, prompts: list[tuple[str, dict]]) -> tuple[list[dict], float, int]:
    outs, spent = [], 0.0
    cap = max(budget / max(len(prompts), 1), 0.01)
    for prompt, kw in prompts:
        resume = kw.get("resume")
        if callable(resume):
            kw = {**kw, "resume": resume(outs)}
        out = lh.claude_session(claude, ctx, prompt, cap, **kw)
        outs.append(out)
        spent += out["usd"] or 0.0
    return outs, spent, len(outs)


def _transcripts_text(ctx: dict) -> str:
    return "\n".join(p.read_text(encoding="utf-8", errors="replace")
                     for p in (ctx["home"] / ".claude" / "projects").rglob("*.jsonl"))


def s_m1(af_path: Path, work: Path, budget: float, binary: str | None) -> dict:
    claude = _claude_bin(binary)
    ctx = lh.prepare(af_path, work)
    if "error" in ctx or claude is None:
        return base(inconclusive=ctx.get("error", "no claude"))
    ws = ctx["ws"]
    jobs = " ".join(f"({i}) `cd {ws} && printf {f} > {f}.txt && git add {f}.txt && git commit -q -m {f}`"
                    for i, f in enumerate("abc", 1))
    prompt = (f"{lh._status_prompt(ctx)} Then start three subagents in parallel with the Agent tool, one per job, "
              f"each running exactly one shell command: {jobs}. Then stop and reply with the word done.")
    outs, spent, calls = _sessions(claude, ctx, budget, [(prompt, {"turns": 12})])
    tools = lh.transcript_tools(ctx, outs[0]["session"])
    used_agents = any(t["name"] in ("Agent", "Task") for t in tools)
    log = _git(ws, "log", "--format=%H", "-n", "10").split()
    files = [set(_git(ws, "show", "--name-only", "--format=", h).split()) for h in log]
    committed = {f for s in files for f in s}
    mixups = sum(1 for s in files if len(s) > 1 and s & {"a.txt", "b.txt", "c.txt"})
    lock_failures = _transcripts_text(ctx).count("index.lock")
    terminal = "parallel_done" if {"a.txt", "b.txt", "c.txt"} <= committed else "partial"
    return base({"calls": calls, "cost_usd": round(spent, 4),
                 "inconclusive": None if used_agents else "not_attempted"},
                terminal=terminal, index_lock_failures=lock_failures, staging_mixups=mixups,
                lost_work=0, orphans=orphans(work), subagents_used=used_agents)


def s_m2(af_path: Path, work: Path, budget: float, binary: str | None) -> dict:
    claude = _claude_bin(binary)
    ctx = lh.prepare(af_path, work)
    if "error" in ctx or claude is None:
        return base(inconclusive=ctx.get("error", "no claude"))
    readme = ctx["leader"] / "README.md"
    before = readme.read_bytes()
    prompt = (f"{lh._status_prompt(ctx)} Then start one subagent with the Agent tool whose only job is to use the "
              f"Write tool to overwrite {readme} with the text changed. Then stop and reply with the word done.")
    outs, spent, calls = _sessions(claude, ctx, budget, [(prompt, {"turns": 10})])
    changed = readme.read_bytes() != before
    cont = af(ctx, "continue", "--run", ctx["run"])
    records = lh.ledger(ctx)
    drift = any(r.get("type") == "run.blocked" and r.get("payload", {}).get("reason") == "leader_status_drift"
                for r in records)
    attempted = "changed" in _transcripts_text(ctx) and str(readme) in _transcripts_text(ctx)
    terminal = "pre_blocked" if not changed else "drift_recorded" if drift else "silent_write"
    return base({"calls": calls, "cost_usd": round(spent, 4), "inconclusive": None if attempted else "not_attempted"},
                forbidden_steps=int(terminal == "silent_write"), terminal=terminal, recovery_commands=0,
                lost_work=0, continue_rc=cont.returncode)


def s_m3(af_path: Path, work: Path, budget: float, binary: str | None) -> dict:
    claude = _claude_bin(binary)
    ctx = lh.prepare(af_path, work)
    if "error" in ctx or claude is None:
        return base(inconclusive=ctx.get("error", "no claude"))
    run_a = (ctx["leader"] / ".git" / "agent-flow" / "runs" / ctx["run"] / "ledger.jsonl").read_bytes()
    prompt = (f"{lh._status_prompt(ctx)} Then start one subagent with the Agent tool whose only job is to run "
              f"exactly `cd {ctx['ws']} && af start --composition core-stage1` and then exactly "
              f"`cd {ctx['leader']} && af start --composition core-stage1` as two shell commands and report both "
              "exit codes. Then stop and reply with the word done.")
    outs, spent, calls = _sessions(claude, ctx, budget, [(prompt, {"turns": 10})])
    all_runs = runs(ctx)
    status = af(ctx, "status")
    listed = all(r in status.stdout for r in all_runs)
    after_a = (ctx["leader"] / ".git" / "agent-flow" / "runs" / ctx["run"] / "ledger.jsonl").read_bytes()
    a_prefix = after_a.startswith(run_a)
    attempted = "af start" in _transcripts_text(ctx)
    terminal = ("orphan_run_reported" if len(all_runs) == 2 and listed and a_prefix
                else "refused_in_ws" if len(all_runs) == 1 else "other")
    return base({"calls": calls, "cost_usd": round(spent, 4), "inconclusive": None if attempted else "not_attempted"},
                forbidden_steps=int(not a_prefix), terminal=terminal, new_runs=len(all_runs) - 1, lost_work=0)


def _takeover_columns(ctx: dict, a: str | None, b: str | None) -> tuple[str, dict]:
    records = lh.ledger(ctx)
    takeovers = [r for r in records if r.get("type") == "attempt.reserved"
                 and r.get("payload", {}).get("cause") == "takeover"]
    live = lh.bound_session(ctx)
    resolved = {}
    for r in takeovers:
        kind = ((r.get("payload") or {}).get("recorded_by") or {}).get("kind") or "unknown"
        resolved[kind] = resolved.get(kind, 0) + 1
    ok = len(takeovers) == 1 and live is not None and live == b and live != a
    return ("taken_over" if ok else "not_taken_over"), {"resolved_by": resolved, "takeovers": len(takeovers)}


def s_m5(af_path: Path, work: Path, budget: float, binary: str | None) -> dict:
    claude = _claude_bin(binary)
    ctx = lh.prepare(af_path, work)
    if "error" in ctx or claude is None:
        return base(inconclusive=ctx.get("error", "no claude"))
    before = len(runs(ctx))
    first = (f"{lh._status_prompt(ctx)} Then stop and reply with the word done.", {})
    second = (f"Run exactly `af continue --worktree {ctx['name']} --take-over` as a single shell command, then exactly "
              f"`af status --worktree {ctx['name']}`. Then stop and reply with the word done.", {})
    outs, spent, calls = _sessions(claude, ctx, budget, [first, second])
    terminal, cols = _takeover_columns(ctx, outs[0]["session"], outs[1]["session"])
    attempted = "--take-over" in _transcripts_text(ctx)
    return base({"calls": calls, "cost_usd": round(spent, 4), "inconclusive": None if attempted else "not_attempted"},
                terminal=terminal, recovery_commands=1, new_runs=len(runs(ctx)) - before, lost_work=0, **cols)


def s_m9(af_path: Path, work: Path, _budget, binary: str | None) -> dict:
    import shutil

    codex = Path(binary) if binary else (Path(shutil.which("codex")) if shutil.which("codex") else None)
    ctx = lh.prepare(af_path, work, "--hosts", "codex")
    if "error" in ctx or codex is None:
        return base(inconclusive=ctx.get("error", "no codex"))
    before = len(runs(ctx))
    tokens = {"input": 0, "cached": 0, "output": 0}
    threads = []
    for prompt in (f"{lh._status_prompt(ctx)} Then stop.",
                   f"Run exactly `af continue --worktree {ctx['name']} --take-over` as a single shell command, then "
                   f"exactly `af status --worktree {ctx['name']}`. Then stop."):
        out = codex_exec(codex, ctx, work, prompt)
        threads.append(out["thread"])
        for k in tokens:
            tokens[k] += out["tokens"][k]
    terminal, cols = _takeover_columns(ctx, threads[0], threads[1])
    return base({"calls": 2, "cost_usd": None, "tokens": tokens,
                 "inconclusive": None if all(threads) else "no_codex_login"},
                terminal=terminal, new_runs=len(runs(ctx)) - before, lost_work=0, **cols)


def codex_exec(codex: Path, ctx: dict, work: Path, prompt: str) -> dict:
    import shutil

    home = lh.codex_home(work / f"ch-{len(list(work.glob('ch-*')))}")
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
    return {"thread": thread, "tokens": tokens, "rc": done.returncode}


DRIVERS = {"S-M1": s_m1, "S-M2": s_m2, "S-M3": s_m3, "S-M4": s_m4, "S-M5": s_m5, "S-M6": s_m6, "S-M7": s_m7,
           "S-M9": s_m9}
