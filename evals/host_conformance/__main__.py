"""Host conformance probe — the small L-H part of 1b PR 5 (design §32.x
``feat/1b-host-conformance``; multi r1 §4.1–§4.3). Not shipped, never run by CI
with a model.

    python3 -m evals.host_conformance probe --af <af> --host codex|omp|pi --check probe
    python3 -m evals.host_conformance probe --af <af> --host claude --check C20 --n 3 --budget-usd <B>
    python3 -m evals.host_conformance probe --af <af> --host codex --check C20 --n 3 --mock-provider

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
inside that temporary home (recorded in ``observed``). The output is one JSON object with the fields of a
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


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="python -m evals.host_conformance")
    sub = parser.add_subparsers(dest="cmd", required=True)
    probe = sub.add_parser("probe")
    probe.add_argument("--af", required=True)
    probe.add_argument("--host", required=True, choices=sorted(HOST_BINARIES))
    probe.add_argument("--check", required=True, choices=["probe", "C20"])
    probe.add_argument("--bin")
    probe.add_argument("--n", type=int, default=3)
    probe.add_argument("--budget-usd", type=float)
    probe.add_argument("--mock-provider", action="store_true",
                       help="Codex C20 only: a local Responses stand-in instead of a model (no model call)")
    args = parser.parse_args(argv)
    binary = _locate(args.host, args.bin)
    if args.check == "probe":
        print(json.dumps({"measurement": free_probe(args.host, binary)}, sort_keys=True))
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
