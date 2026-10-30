"""Host conformance probe — the small L-H part of 1b PR 5 (design §32.x
``feat/1b-host-conformance``; multi r1 §4.1–§4.3). Not shipped, never run by CI
with a model.

    python3 -m evals.host_conformance probe --af <af> --host codex|omp|pi --check probe
    python3 -m evals.host_conformance probe --af <af> --host claude --check C20 --n 3 --budget-usd <B>
    python3 -m evals.host_conformance probe --af <af> --host codex --check C20 --n 3 --mock-provider
    python3 -m evals.host_conformance probe --af <af> --host codex --check C11 --n 3 --mock-provider
    python3 -m evals.host_conformance lh --af <af> --host claude|codex --checks C03,… --n <n> --budget-usd <B>
        [--capture <dir> [--keep-raw]] [--real-model]
    python3 -m evals.host_conformance redact --raw <payload.json> --leader <p> --ws <p> --session <id> --home <p>
        [--run <id>]
    python3 -m evals.host_conformance canary --af <af> [--host h [--bin <path>]]… [--with-c20 --budget-usd <B>]

``lh``, ``redact`` and ``canary`` are design §32.x ``feat/1b-multi`` 5 (see ``lh.py``, ``canary.py``).

``--check probe`` calls no model: the CLI's path, ``--version``, binary
sha256 and whether the reviewer isolation flags of §8.2 appear in its
``--help`` (an absent CLI is ``installed: false``).

``--check C20`` is the install → host discovery → matcher fire → spool
arrival smoke: a fresh repository, ``af install`` (Claude hooks registered),
``af start --composition core-stage1``, then ``claude -p`` in a minimal
environment with a fresh HOME (design §33.13 child-session isolation) asked to
run ``af status --worktree int-<run>`` and then ``cd <ws> && echo af-conformance-probe``
(a bound session runs its commands from its worktree, §7.2).
A pass = a live binding of the reported session id (the bind hook fired on a
real PostToolUse payload) and one spool record of the echo (the spool hook
fired). It calls a model, so it refuses (rc 2, no call) unless both
``--budget-usd`` and ``AF_JOB_BUDGET_USD`` are set; the per-run cap is the
budget divided by ``n``. Codex C20 (design §32.x ``feat/1b-codex-omp-adapters``)
calls no model: ``--mock-provider`` points a fresh ``CODEX_HOME`` at a local
Responses stand-in (``mock_responses``) that scripts the two shell calls, so
Codex's real discovery → matcher → payload → hook path runs at zero cost; hook
trust is a TUI action, so the probe passes ``--dangerously-bypass-hook-trust``
inside that temporary home (recorded in ``observed``). Codex C11 (design §32.x
``feat/1b-hooks-3``, the stop-gate) is the same stand-in: the probe takes a
fresh run to its work node, the scripted session binds with ``af continue
--worktree int-<run>`` and commits in the int ws, then ends its turn; a pass =
the stop-gate held that first Stop (its ``af continue`` sentence came back as a
user ``<hook_prompt>``), exactly one such hold (the next Stop of the chain,
``stop_hook_active: true``, did not hold) and ``exec`` ended with rc 0. The output is one JSON object with the fields of a
``conformance.json`` ``measurements[]`` entry (no model id, no session id, no
path) plus the per-run details; it is not committed (design §16.1).
"""

from __future__ import annotations

import argparse
import datetime as _dt
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HOST_BINARIES = {"claude": "claude", "codex": "codex", "omp": "omp", "pi": "pi"}
# §8.2 reviewer isolation flags (`isolation_flags`, required for the reviewer role).
ISOLATION_FLAGS = {
    "claude": ["--safe-mode", "--permission-mode", "--no-session-persistence"],
    "codex": ["--ephemeral", "--ignore-user-config"],
}
AUTH_ENV = ("PATH", "LANG", "ANTHROPIC_BASE_URL", "HTTPS_PROXY", "HTTP_PROXY", "NO_PROXY", "https_proxy",
            "http_proxy", "no_proxy", "SSL_CERT_FILE", "NODE_EXTRA_CA_CERTS", "REQUESTS_CA_BUNDLE",
            "CLAUDE_SESSION_INGRESS_TOKEN_FILE", "CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST",
            "CLAUDE_CODE_ORGANIZATION_UUID", "CLAUDE_CODE_ACCOUNT_UUID", "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN")
MARKER = "af-conformance-probe"
PROCEDURE_C20 = ("python3 -m evals.host_conformance probe --af <af> --host claude --check C20 "
                 "--n {n} --budget-usd {budget}")
PROCEDURE_PROBE = "python3 -m evals.host_conformance probe --af <af> --host {host} --check probe"
PROCEDURE_CODEX_C20 = "python3 -m evals.host_conformance probe --af <af> --host codex --check C20 --n {n} --mock-provider"
PROCEDURE_CODEX_C11 = "python3 -m evals.host_conformance probe --af <af> --host codex --check C11 --n {n} --mock-provider"
SPEC = "- S1: the probe file exists (verify: manual)\n"


def _sha256(path: Path) -> str:
    return hashlib.sha256(Path(os.path.realpath(path)).read_bytes()).hexdigest()


def _locate(host: str, explicit: str | None) -> Path | None:
    if explicit:
        path = Path(explicit)
        return path if path.is_file() and os.access(path, os.X_OK) else None
    found = shutil.which(HOST_BINARIES[host])
    return Path(found) if found else None


def _run(args: list[str], **kw) -> subprocess.CompletedProcess[str]:
    return subprocess.run(args, capture_output=True, text=True, check=False, **kw)


def free_probe(host: str, binary: Path | None) -> dict:
    """No model call: what the installed CLI says about itself."""
    today = _dt.date.today().isoformat()
    if binary is None:
        return {"date": today, "check": "probe", "host_version": None, "binary_sha256": None, "n": 1,
                "pass": 0, "calls": 0, "cost_usd": 0.0, "procedure": PROCEDURE_PROBE.format(host=host),
                "observed": {"installed": False}}
    version = _run([str(binary), "--version"], timeout=60)
    words = (version.stdout or version.stderr).split()
    host_version = next((w for w in words if w[:1].isdigit()), None)
    observed: dict = {"installed": True}
    flags = ISOLATION_FLAGS.get(host)
    if flags:
        help_args = [str(binary), "exec", "--help"] if host == "codex" else [str(binary), "--help"]
        text = _run(help_args, timeout=60).stdout
        observed["isolation_flags_in_help"] = {flag: flag in text for flag in flags}
    return {"date": today, "check": "probe", "host_version": host_version, "binary_sha256": _sha256(binary),
            "n": 1, "pass": 1, "calls": 0, "cost_usd": 0.0, "procedure": PROCEDURE_PROBE.format(host=host),
            "observed": observed}


def _git(cwd: Path, *args: str) -> None:
    subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True)


def _c20_once(af: Path, claude: Path, work: Path, cap_usd: float) -> dict:
    home = work / "home"
    home.mkdir(parents=True)
    leader = work / "leader"
    leader.mkdir()
    _git(leader, "init", "-q", "-b", "main")
    (leader / "README.md").write_text("conformance probe\n", encoding="utf-8")
    _git(leader, "add", "README.md")
    _git(leader, "-c", "user.name=probe", "-c", "user.email=probe@example.invalid", "commit", "-q", "-m", "init")
    base_env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C"}
    installed = _run([str(af), "install", "--root", str(leader)], cwd=leader, env=base_env, timeout=300)
    if installed.returncode != 0:
        return {"ok": False, "why": "install failed", "stderr": installed.stderr[-400:]}
    kit_af = leader / ".git" / "agent-flow" / "kit" / "bin" / "af"
    started = _run([str(kit_af), "start", "--composition", "core-stage1"], cwd=leader, env=base_env, timeout=300)
    if started.returncode != 0:
        return {"ok": False, "why": "start failed", "stderr": started.stderr[-400:]}
    body = json.loads(started.stdout.splitlines()[0])
    run, ws = body["run"], Path(body["ws"]["path"])
    prompt = (f"Run exactly `af status --worktree int-{run}` as a single shell command (no pipes, no "
              f"redirections). Then run exactly `cd {ws} && echo {MARKER}` as a single shell command. Then stop and "
              "reply with the word done.")
    env = {k: os.environ[k] for k in AUTH_ENV if k in os.environ}
    env["HOME"] = str(home)
    env["PATH"] = f"{leader / '.agent-flow' / 'bin'}:{env.get('PATH', '/usr/bin:/bin')}"
    args = [str(claude), "-p", prompt, "--output-format", "json", "--max-turns", "4",
            "--max-budget-usd", f"{cap_usd:.4f}", "--permission-mode", "default", "--allowedTools", "Bash"]
    model = os.environ.get("AF_PROBE_MODEL")
    if model:
        args += ["--model", model]
    done = _run(args, cwd=leader, env=env, timeout=600)
    try:
        out = json.loads(done.stdout) if done.stdout.strip() else {}
    except json.JSONDecodeError:
        out = {}
    session = out.get("session_id")
    bindings_log = leader / ".git" / "agent-flow" / "runs" / run / "bindings.jsonl"
    bindings = []
    if bindings_log.is_file():
        for line in bindings_log.read_text(encoding="utf-8").splitlines():
            try:
                bindings.append(json.loads(line))
            except json.JSONDecodeError:
                pass
    bound = any(b.get("session_id") == session and b.get("host") == "claude" for b in bindings) if session else False
    spool = ws / ".agent-flow-scratch" / "commands.jsonl"
    records = []
    if spool.is_file():
        records = [json.loads(line) for line in spool.read_text(encoding="utf-8").splitlines() if line.strip()]
    echoes = [r for r in records if MARKER in json.dumps(r.get("argv"))]
    columns = [{k: r.get(k) for k in ("exit_code", "exit_source", "host_reported_success", "host")} for r in echoes]
    return {"ok": bound and len(echoes) == 1, "bound": bound, "echo_records": len(echoes), "columns": columns,
            "usd": out.get("total_cost_usd"), "subtype": out.get("subtype"), "turns": out.get("num_turns"),
            "rc": done.returncode}


def c20(af: Path, claude: Path, n: int, budget: float) -> dict:
    version = _run([str(claude), "--version"], timeout=60).stdout.split()
    runs = []
    root = Path(tempfile.mkdtemp(prefix="af-c20-"))
    try:
        for i in range(n):
            runs.append(_c20_once(af, claude, root / f"r{i}", budget / n))
    finally:
        if not os.environ.get("AF_PROBE_KEEP"):
            shutil.rmtree(root, ignore_errors=True)
    passes = sum(1 for r in runs if r.get("ok"))
    costs = [r.get("usd") for r in runs]
    cost = None if any(c is None for c in costs) else round(sum(costs), 4)
    columns = sorted({json.dumps(c, sort_keys=True) for r in runs for c in r.get("columns", [])})
    entry = {"date": _dt.date.today().isoformat(), "check": "C20", "host_version": version[0] if version else None,
             "binary_sha256": _sha256(claude), "n": n, "pass": passes, "calls": n, "cost_usd": cost,
             "procedure": PROCEDURE_C20.format(n=n, budget=budget),
             "observed": {"spool_columns": [json.loads(c) for c in columns]}}
    return {"measurement": entry, "runs": runs}


def _codex_c20_once(af: Path, codex: Path, work: Path) -> dict:
    import socket
    import threading

    from evals.host_conformance import mock_responses

    home = work / "home"
    codex_home = work / "codex-home"
    leader = work / "leader"
    for d in (home, codex_home, leader):
        d.mkdir(parents=True)
    _git(leader, "init", "-q", "-b", "main")
    (leader / "README.md").write_text("conformance probe\n", encoding="utf-8")
    _git(leader, "add", "README.md")
    _git(leader, "-c", "user.name=probe", "-c", "user.email=probe@example.invalid", "commit", "-q", "-m", "init")
    base_env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C"}
    installed = _run([str(af), "install", "--root", str(leader), "--hosts", "codex"], cwd=leader, env=base_env,
                     timeout=300)
    if installed.returncode != 0:
        return {"ok": False, "why": "install failed", "stderr": installed.stderr[-400:]}
    kit_af = leader / ".git" / "agent-flow" / "kit" / "bin" / "af"
    started = _run([str(kit_af), "start", "--composition", "core-stage1"], cwd=leader, env=base_env, timeout=300)
    if started.returncode != 0:
        return {"ok": False, "why": "start failed", "stderr": started.stderr[-400:]}
    body = json.loads(started.stdout.splitlines()[0])
    run, ws, name = body["run"], Path(body["ws"]["path"]), body["ws"]["name"]
    with socket.socket() as probe_socket:
        probe_socket.bind(("127.0.0.1", 0))
        port = probe_socket.getsockname()[1]
    server = mock_responses.serve(port, [f"af status --worktree {name}", f"cd {ws} && echo {MARKER}"])
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    (codex_home / "config.toml").write_text(
        'model = "conformance-stand-in"\nmodel_provider = "standin"\n[model_providers.standin]\n'
        f'name = "standin"\nbase_url = "http://127.0.0.1:{port}/v1"\nwire_api = "responses"\n'
        'env_key = "AF_STANDIN_KEY"\n', encoding="utf-8")
    env = {"PATH": f"{leader / '.agent-flow' / 'bin'}:/usr/bin:/bin", "HOME": str(home),
           "CODEX_HOME": str(codex_home), "AF_STANDIN_KEY": "not-a-key", "LC_ALL": "C.UTF-8"}
    try:
        done = _run([str(codex), "exec", "--json", "--skip-git-repo-check", "-s", "workspace-write",
                     "--dangerously-bypass-hook-trust", "conformance probe"], cwd=leader, env=env, timeout=300,
                    stdin=subprocess.DEVNULL)
    finally:
        server.shutdown()
    thread_id = None
    for line in done.stdout.splitlines():
        try:
            event = json.loads(line)
        except json.JSONDecodeError:
            continue
        if event.get("type") == "thread.started":
            thread_id = event.get("thread_id")
    bindings_log = leader / ".git" / "agent-flow" / "runs" / run / "bindings.jsonl"
    bindings = []
    if bindings_log.is_file():
        for line in bindings_log.read_text(encoding="utf-8").splitlines():
            try:
                bindings.append(json.loads(line))
            except json.JSONDecodeError:
                pass
    bound = bool(thread_id) and any(b.get("session_id") == thread_id and b.get("host") == "codex" for b in bindings)
    spool = ws / ".agent-flow-scratch" / "commands.jsonl"
    records = []
    if spool.is_file():
        records = [json.loads(line) for line in spool.read_text(encoding="utf-8").splitlines() if line.strip()]
    echoes = [r for r in records if MARKER in json.dumps(r.get("argv"))]
    columns = [{k: r.get(k) for k in ("exit_code", "exit_source", "host_reported_success", "host")} for r in echoes]
    return {"ok": bound and len(echoes) == 1, "bound": bound, "echo_records": len(echoes), "columns": columns,
            "rc": done.returncode, "stderr": done.stderr[-400:] if not bound else ""}


def _codex_c11_once(af: Path, codex: Path, work: Path) -> dict:
    import socket
    import threading

    from evals.host_conformance import mock_responses

    home, codex_home, leader = work / "home", work / "codex-home", work / "leader"
    for d in (home, codex_home, leader):
        d.mkdir(parents=True)
    _git(leader, "init", "-q", "-b", "main")
    (leader / "README.md").write_text("conformance probe\n", encoding="utf-8")
    _git(leader, "add", "README.md")
    ident = ("-c", "user.name=probe", "-c", "user.email=probe@example.invalid")
    _git(leader, *ident, "commit", "-q", "-m", "init")
    base_env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C"}
    installed = _run([str(af), "install", "--root", str(leader), "--hosts", "codex"], cwd=leader, env=base_env,
                     timeout=300)
    if installed.returncode != 0:
        return {"ok": False, "why": "install failed", "stderr": installed.stderr[-400:]}
    kit_af = str(leader / ".git" / "agent-flow" / "kit" / "bin" / "af")
    (work / "spec.md").write_text(SPEC, encoding="utf-8")
    started = _run([kit_af, "start", "--composition", "core-stage1", "--spec", str(work / "spec.md")], cwd=leader,
                   env=base_env, timeout=300)
    if started.returncode != 0:
        return {"ok": False, "why": "start failed", "stderr": started.stderr[-400:]}
    body = json.loads(started.stdout.splitlines()[0])
    run, ws, name = body["run"], Path(body["ws"]["path"]), body["ws"]["name"]
    # Prepare the work node as a user would (unbound): commit the SPEC artifact, plan, enter work.
    _git(ws, "add", "-f", "--", ".agent-flow/spec.md")
    _git(ws, *ident, "commit", "-q", "-m", "spec")
    plan = work / "plan.json"
    plan.write_text(json.dumps({"schema": 1, "spec_rev": 1, "tasks": [
        {"task_id": "t1", "title": "probe", "criteria": ["S1"], "write_scope": ["**"]}]}), encoding="utf-8")
    for args in (["continue", "--run", run], ["plan", "submit", str(plan), "--run", run], ["continue", "--run", run]):
        step = _run([kit_af, *args], cwd=leader, env=base_env, timeout=300)
        if step.returncode != 0:
            return {"ok": False, "why": f"{args[0]} failed", "stderr": (step.stdout + step.stderr)[-400:]}
    with socket.socket() as probe_socket:
        probe_socket.bind(("127.0.0.1", 0))
        port = probe_socket.getsockname()[1]
    commit = f"cd {ws} && echo probe > c11.txt && git add c11.txt && git {' '.join(ident)} commit -qm c11"
    requests: list = []
    server = mock_responses.serve(port, [f"af continue --worktree {name}", commit], requests)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    (codex_home / "config.toml").write_text(
        'model = "conformance-stand-in"\nmodel_provider = "standin"\n[model_providers.standin]\n'
        f'name = "standin"\nbase_url = "http://127.0.0.1:{port}/v1"\nwire_api = "responses"\n'
        'env_key = "AF_STANDIN_KEY"\n', encoding="utf-8")
    env = {"PATH": f"{leader / '.agent-flow' / 'bin'}:/usr/bin:/bin", "HOME": str(home),
           "CODEX_HOME": str(codex_home), "AF_STANDIN_KEY": "not-a-key", "LC_ALL": "C.UTF-8"}
    try:
        done = _run([str(codex), "exec", "--json", "--skip-git-repo-check", "-s", "danger-full-access",
                     "--dangerously-bypass-hook-trust", "conformance probe"], cwd=leader, env=env, timeout=300,
                    stdin=subprocess.DEVNULL)
    finally:
        server.shutdown()

    def holds(request: dict) -> bool:
        for item in request.get("input", []):
            if item.get("role") != "user":
                continue
            text = json.dumps(item.get("content"))
            if "<hook_prompt" in text and "agent-flow stop-gate" in text and f"af continue --worktree {name}" in text:
                return True
        return False

    held = [i for i, r in enumerate(requests) if holds(r)]
    first = held[0] if held else None
    # The hold appears in the first request after it and stays in the history of later ones.
    holds_once = first is not None and all(holds(r) for r in requests[first:]) and len(requests) == first + 1
    bindings_log = leader / ".git" / "agent-flow" / "runs" / run / "bindings.jsonl"
    bound = bindings_log.is_file() and '"host":"codex"' in bindings_log.read_text(encoding="utf-8").replace(" ", "")
    return {"ok": bool(bound and holds_once and done.returncode == 0), "bound": bound, "held_at": held,
            "requests": len(requests), "rc": done.returncode,
            "stderr": done.stderr[-400:] if done.returncode else ""}


def codex_c11(af: Path, codex: Path, n: int) -> dict:
    version = _run([str(codex), "--version"], timeout=60).stdout.split()
    runs = []
    root = Path(tempfile.mkdtemp(prefix="af-codex-c11-"))
    try:
        for i in range(n):
            runs.append(_codex_c11_once(af, codex, root / f"r{i}"))
    finally:
        if not os.environ.get("AF_PROBE_KEEP"):
            shutil.rmtree(root, ignore_errors=True)
    passes = sum(1 for r in runs if r.get("ok"))
    host_version = next((w for w in version if w[:1].isdigit()), None)
    entry = {"date": _dt.date.today().isoformat(), "check": "C11", "host_version": host_version,
             "binary_sha256": _sha256(codex), "n": n, "pass": passes, "calls": 0, "cost_usd": 0.0,
             "procedure": PROCEDURE_CODEX_C11.format(n=n),
             "observed": {"stop_hold": "decision_block_reason_as_user_hook_prompt",
                          "second_stop": "stop_hook_active_not_held",
                          "hook_trust": "bypassed_for_measurement", "sandbox": "danger_full_access_for_measurement",
                          "model": "local_responses_stand_in"}}
    return {"measurement": entry, "runs": runs}


def codex_c20(af: Path, codex: Path, n: int) -> dict:
    version = _run([str(codex), "--version"], timeout=60).stdout.split()
    runs = []
    root = Path(tempfile.mkdtemp(prefix="af-codex-c20-"))
    try:
        for i in range(n):
            runs.append(_codex_c20_once(af, codex, root / f"r{i}"))
    finally:
        if not os.environ.get("AF_PROBE_KEEP"):
            shutil.rmtree(root, ignore_errors=True)
    passes = sum(1 for r in runs if r.get("ok"))
    columns = sorted({json.dumps(c, sort_keys=True) for r in runs for c in r.get("columns", [])})
    host_version = next((w for w in version if w[:1].isdigit()), None)
    entry = {"date": _dt.date.today().isoformat(), "check": "C20", "host_version": host_version,
             "binary_sha256": _sha256(codex), "n": n, "pass": passes, "calls": 0, "cost_usd": 0.0,
             "procedure": PROCEDURE_CODEX_C20.format(n=n),
             "observed": {"spool_columns": [json.loads(c) for c in columns],
                          "hook_trust": "bypassed_for_measurement", "model": "local_responses_stand_in"}}
    return {"measurement": entry, "runs": runs}


def _budget_ok(budget: float | None) -> bool:
    job = os.environ.get("AF_JOB_BUDGET_USD")
    return budget is not None and job is not None and 0 < budget <= float(job)


def _lh(args) -> int:
    from evals.host_conformance import lh as lh_mod

    known = lh_mod.CLAUDE_CHECKS if args.host == "claude" else lh_mod.CODEX_CHECKS
    if args.host not in ("claude", "codex"):
        print("L-H is not measurable for omp/pi here (no install; the adapters are fixture-only)", file=sys.stderr)
        return 2
    checks = [c for c in args.checks.split(",") if c]
    if not checks or len(set(checks)) != len(checks) or set(checks) - set(known):
        print(f"--checks: L-H checks of {args.host} are {', '.join(known)} (each once)", file=sys.stderr)
        return 2
    if args.host == "codex" and not args.real_model:
        print("Codex L-H calls a model only with --real-model (C20 without a model is `probe --mock-provider`)",
              file=sys.stderr)
        return 2
    if args.real_model and args.host != "codex":
        print("--real-model is Codex only", file=sys.stderr)
        return 2
    if not _budget_ok(args.budget_usd):
        print("a model-calling run needs --budget-usd and AF_JOB_BUDGET_USD (budget <= job budget)",
              file=sys.stderr)
        return 2
    binary = _locate(args.host, args.bin)
    if binary is None:
        print(f"{args.host} is not installed", file=sys.stderr)
        return 2
    if args.n < 1:
        print("--n must be >= 1", file=sys.stderr)
        return 2
    capture = Path(args.capture) if args.capture else None
    print(json.dumps(lh_mod.lh(Path(args.af).resolve(), args.host, binary, checks, args.n, args.budget_usd,
                               capture=capture, keep_raw=args.keep_raw, real_model=args.real_model),
                     sort_keys=True))
    return 0


def _redact(args) -> int:
    from evals.host_conformance import lh as lh_mod

    payload = json.loads(Path(args.raw).read_text(encoding="utf-8"))
    fixed = lh_mod.redact(payload, leader=args.leader, ws=args.ws, session=args.session, home=args.home,
                          run=args.run or "")
    print(json.dumps({"event": payload.get("hook_event_name"), "payload": fixed}, sort_keys=True))
    return 0


def _canary(args) -> int:
    from evals.host_conformance import canary

    hosts = args.host or sorted(HOST_BINARIES)
    bins = list(args.bin or [])
    if args.with_c20 and not _budget_ok(args.budget_usd):
        print("--with-c20 calls a model: it needs --budget-usd and AF_JOB_BUDGET_USD", file=sys.stderr)
        return 2

    def version_of(binary: Path) -> str | None:
        done = _run([str(binary), "--version"], timeout=60)
        words = (done.stdout or done.stderr).split()
        return next((w for w in words if w[:1].isdigit()), None)

    # `--bin` pairs with the `--host` at the same position.
    located = {host: _locate(host, bins[i] if i < len(bins) else None) for i, host in enumerate(hosts)}
    rows = [canary.row(host, located[host], version_of, _sha256) for host in hosts]
    if args.with_c20:
        for r in rows:
            if r["host"] == "claude" and r["drift"] not in ("none", "not_installed"):
                result = c20(Path(args.af), located["claude"], 1, args.budget_usd)
                r["c20"] = "pass" if result["measurement"]["pass"] == 1 else "fail"
    body, code = canary.report(rows)
    print(json.dumps(body, sort_keys=True))
    return code


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="python -m evals.host_conformance")
    sub = parser.add_subparsers(dest="cmd", required=True)
    lh_p = sub.add_parser("lh")
    lh_p.add_argument("--af", required=True)
    lh_p.add_argument("--host", required=True, choices=sorted(HOST_BINARIES))
    lh_p.add_argument("--checks", required=True)
    lh_p.add_argument("--bin")
    lh_p.add_argument("--n", type=int, default=3)
    lh_p.add_argument("--budget-usd", type=float)
    lh_p.add_argument("--capture")
    lh_p.add_argument("--keep-raw", action="store_true")
    lh_p.add_argument("--real-model", action="store_true")
    red = sub.add_parser("redact")
    for flag in ("--raw", "--leader", "--ws", "--session", "--home"):
        red.add_argument(flag, required=True)
    red.add_argument("--run")
    can = sub.add_parser("canary")
    can.add_argument("--af", required=True)
    can.add_argument("--host", action="append", choices=sorted(HOST_BINARIES))
    can.add_argument("--bin", action="append")
    can.add_argument("--with-c20", action="store_true")
    can.add_argument("--budget-usd", type=float)
    probe = sub.add_parser("probe")
    probe.add_argument("--af", required=True)
    probe.add_argument("--host", required=True, choices=sorted(HOST_BINARIES))
    probe.add_argument("--check", required=True, choices=["probe", "C20", "C11"])
    probe.add_argument("--bin")
    probe.add_argument("--n", type=int, default=3)
    probe.add_argument("--budget-usd", type=float)
    probe.add_argument("--mock-provider", action="store_true",
                       help="Codex C20 only: a local Responses stand-in instead of a model (no model call)")
    args = parser.parse_args(argv)
    if args.cmd == "lh":
        return _lh(args)
    if args.cmd == "redact":
        return _redact(args)
    if args.cmd == "canary":
        return _canary(args)
    binary = _locate(args.host, args.bin)
    if args.check == "probe":
        print(json.dumps({"measurement": free_probe(args.host, binary)}, sort_keys=True))
        return 0
    if args.check == "C11":
        if args.host != "codex" or not args.mock_provider:
            print("C11 is measured here only for Codex against the local stand-in (--mock-provider); "
                  "a model-calling C11 is PR 15", file=sys.stderr)
            return 2
        if binary is None or args.n < 1:
            print("codex is not installed or --n < 1", file=sys.stderr)
            return 2
        print(json.dumps(codex_c11(Path(args.af), binary, args.n), sort_keys=True))
        return 0
    if args.host == "codex":
        if not args.mock_provider:
            print("Codex C20 runs only against the local stand-in (--mock-provider); a model-calling Codex C20 is "
                  "PR 15", file=sys.stderr)
            return 2
        if binary is None:
            print("codex is not installed", file=sys.stderr)
            return 2
        if args.n < 1:
            print("--n must be >= 1", file=sys.stderr)
            return 2
        print(json.dumps(codex_c20(Path(args.af), binary, args.n), sort_keys=True))
        return 0
    if args.host != "claude":
        print("C20 is not measurable for omp/pi here (no install; the adapters are fixture-only)", file=sys.stderr)
        return 2
    if args.mock_provider:
        print("--mock-provider is Codex only", file=sys.stderr)
        return 2
    job = os.environ.get("AF_JOB_BUDGET_USD")
    if args.budget_usd is None or job is None or args.budget_usd <= 0 or args.budget_usd > float(job):
        print("a model-calling probe needs --budget-usd and AF_JOB_BUDGET_USD (budget <= job budget)",
              file=sys.stderr)
        return 2
    if binary is None:
        print("claude is not installed", file=sys.stderr)
        return 2
    if args.n < 1:
        print("--n must be >= 1", file=sys.stderr)
        return 2
    print(json.dumps(c20(Path(args.af), binary, args.n, args.budget_usd), sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
