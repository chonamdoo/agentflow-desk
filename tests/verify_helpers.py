"""Helpers for the controller verify guards (design §9 evidence plane, §20.2 PR 10).

A run is started for real (``start --profile fixture``) on a leader whose
project profile ``.agent-flow/profiles/fixture.yaml`` (ignored by the managed
exclude block, so the leader stays clean) declares the gates under test. The
"worker" commits into the run's int ws with plain git, and ``continue`` is the
only command that observes the int ws, records ``evidence.tree`` and runs the
controller verify.

What the guards read (output contract, design §5·§9):

* the ledger records ``evidence.tree`` / ``evidence.verify`` /
  ``evidence.spec`` / ``toolchain.observed``;
* the verify receipt the controller keeps next to the ledger,
  ``<common>/agent-flow/runs/<run>/verify/<seq>.json`` (``seq`` = the
  ``evidence.verify`` result record it backs): ``{sha, stack_id, root,
  provisioning, env_keys, result, reason, gates[{id, argv, required, phase,
  execution, cwd, outcome, reason, exit_code, signal, timed_out, tests,
  cases[{name, classname, outcome}], stdout, stderr}]}``. Gate output is kept
  with checkout paths made checkout-relative (#14·#131).
* ``AF_VERIFY_JUNIT``: the path a gate may write a JUnit XML report to (the
  controller also hands pytest ``PYTEST_ADDOPTS=--junitxml=<same path>``).

Nothing here imports the implementation.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
from pathlib import Path

import boundary_helpers as bh
import install_helpers as ih
import ledger_fixture as lf
import start_helpers as sh

PROFILE = "fixture"


def uv_path() -> str:
    """The uv the dev container and CI carry (pinned at install with ``--toolchain``)."""
    search = os.pathsep.join([os.environ.get("PATH", ""), str(Path.home() / ".local" / "bin")])
    found = shutil.which("uv", path=search)
    assert found, "uv is required by the provisioning guards (CI and the dev container carry it)"
    return str(Path(found).resolve())


def gate(gid: str, command: list[str], *, required: bool = True, phase: str | None = None,
         timeout_s: int | None = 30, execution: str | None = None, ci_check: str | None = None,
         network: str | None = None) -> dict:
    out = {"id": gid, "command": command, "required": required}
    if network is not None:
        # ``gates[].network: none|required`` (design §9 G-P8, §32.x feat/1b-network-gates).
        out["network"] = network
    if phase is not None:
        out["phase"] = phase
    if timeout_s is not None:
        out["timeout_s"] = timeout_s
    if execution is not None:
        out["execution"] = execution
    if ci_check is not None:
        out["ci_check"] = ci_check
    return out


def profile_yaml(gates: list[dict], *, provision: list[str] | None = None, pid: str = PROFILE,
                 gradle: dict | None = None, judge_inputs: list[str] | None = None, extra: str = "") -> str:
    lines = [f"id: {pid}", "branching:", "  base: main", "  integration: main", "pr:",
             "  target_branch: main"]
    if gates:
        lines.append("gates:")
        for g in gates:
            lines.append(f"  - id: {g['id']}")
            for key in ("command", "required", "phase", "timeout_s", "execution", "ci_check", "network"):
                if key in g:
                    lines.append(f"    {key}: {json.dumps(g[key])}")
    else:
        lines.append("gates: []")
    if judge_inputs is not None:
        lines.append(f"judge_inputs: {json.dumps(judge_inputs)}")
    if provision is not None or gradle is not None:
        lines.append("provision:")
    if provision is not None:
        lines.append(f"  packages: {json.dumps(provision)}")
    if gradle is not None:
        # ``provision.gradle`` (design §32.x feat/1a-jvm-android-verify): the JVM stack declaration.
        lines.append(f"  gradle: {json.dumps(gradle)}")
    return "\n".join(lines) + "\n" + extra


def setup(af_bin: Path, tmp_path: Path, gates: list[dict], *, files: dict[str, str] | None = None,
          provision: list[str] | None = None, uv: bool = False, start_args: tuple[str, ...] = (),
          extra_env: dict | None = None, gradle: dict | None = None,
          install_args: tuple[str, ...] = (), start_binary: Path | None = None,
          judge_inputs: list[str] | None = None, profile_extra: str = "") -> tuple[bh.Repo, dict]:
    """An installed leader with ``files`` committed, the fixture profile, and a started run.

    ``start_binary`` runs ``start`` through another launcher of the installed
    binary (the network guards' seccomp wrapper)."""
    install_args = (*(("--toolchain", f"uv={uv_path()}") if uv else ()), *install_args)
    rp = sh.setup(af_bin, tmp_path, files=files, install_args=install_args)
    sh.write(rp.leader / ".agent-flow" / "profiles" / f"{PROFILE}.yaml",
             profile_yaml(gates, provision=provision, gradle=gradle, judge_inputs=judge_inputs,
                          extra=profile_extra))
    if "--spec" not in start_args:
        start_args = (*start_args, "--spec", str(sh.spec_file(rp)))
    body, _ = sh.ok_start(rp, "--profile", PROFILE, *start_args, extra_env=extra_env, binary=start_binary)
    # The interpreter (§10.3): spec → plan → work before the worker commits.
    sh.to_work(rp, body["run"], ws=sh.ws_of(body), extra_env=extra_env)
    return rp, body


def ws(body: dict) -> Path:
    return sh.ws_of(body)


def work(rp: bh.Repo, body: dict, files: dict[str, str | bytes], message: str = "work", *,
         attest: bool = True) -> str:
    """The worker's commit in the int ws; returns the new HEAD.

    With ``attest`` the worker then writes the handoff bound to the new
    commit stating ``open_decisions: []`` (design §35 4: a work node leaves
    only with that explicit statement)."""
    root = ws(body)
    for rel, text in files.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(text, bytes):
            path.write_bytes(text)
        else:
            path.write_text(text, encoding="utf-8")
    rp.git("add", "-A", "-f", "--", *files.keys(), cwd=root)
    rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", message, cwd=root)
    if attest:
        attest_handoff(rp, body)
    return rp.git("rev-parse", "HEAD", cwd=root)


def attest_handoff(rp: bh.Repo, body: dict, **fields) -> dict:
    """The handoff bound to the int ws HEAD with ``open_decisions`` stated (design §35 4)."""
    root = ws(body)
    doc = sh.handoff_doc(rp, body["run"], root, "the work", **{"open_decisions": [], **fields})
    scratch = root / ".agent-flow-scratch"
    scratch.mkdir(exist_ok=True)
    (scratch / "handoff.json").write_text(json.dumps(doc), encoding="utf-8")
    return doc


def cont(rp: bh.Repo, body: dict, *args: str, extra_env: dict | None = None, path: str = "/usr/bin:/bin",
         timeout: int = 180, binary: Path | None = None) -> subprocess.CompletedProcess[str]:
    return ih.run(binary or rp.binary, "continue", "--run", body["run"], *args, cwd=rp.leader, home=rp.home,
                  extra_env=extra_env, path=path, timeout=timeout)


def decision(result: subprocess.CompletedProcess[str]) -> dict:
    return sh.report(result)["decision"]


def records(rp: bh.Repo, body: dict) -> list[dict]:
    return sh.records(rp, body["run"])


def of_type(rp: bh.Repo, body: dict, kind: str) -> list[dict]:
    return [r for r in records(rp, body) if r["type"] == kind]


def results(rp: bh.Repo, body: dict) -> list[dict]:
    """The completed ``evidence.verify`` records (everything but the ``incomplete`` pre-records)."""
    return [r for r in of_type(rp, body, "evidence.verify") if r["payload"]["result"] != "incomplete"]


def run_dir(rp: bh.Repo, body: dict) -> Path:
    return lf.run_dir(rp.common, body["run"])


def receipt(rp: bh.Repo, body: dict, seq: int | None = None) -> dict:
    """The receipt behind result record ``seq`` (default: the latest result)."""
    if seq is None:
        done = results(rp, body)
        assert done, [r["type"] for r in records(rp, body)]
        seq = done[-1]["seq"]
    path = run_dir(rp, body) / "verify" / f"{seq}.json"
    assert path.is_file(), sorted(p.name for p in (run_dir(rp, body) / "verify").glob("*"))
    return json.loads(path.read_text("utf-8"))


def gate_of(rec: dict, gid: str) -> dict:
    [found] = [g for g in rec["gates"] if g["id"] == gid]
    return found


def consuming(rp: bh.Repo, body: dict) -> list[str]:
    """Records that consume an attempt, a round or a plan submission (design §6 비소비 표)."""
    out = []
    for r in records(rp, body):
        if r["type"] in {"task.failed", "plan.rejected"}:
            out.append(r["type"])
        elif r["type"] == "edge.taken" and r["payload"]["class"] != "forward":
            # A forward edge consumes nothing; rework/retry edges count rounds.
            out.append(r["type"])
        elif r["type"] == "attempt.reserved" and r["payload"]["cause"] != "initial":
            out.append(r["type"])
    return out


JUNIT = '''
import os, sys
from xml.sax.saxutils import quoteattr

def junit(cases):
    """cases: [(name, outcome)] with outcome passed|failed."""
    path = os.environ.get("AF_VERIFY_JUNIT")
    if not path:
        return
    body = []
    for name, outcome in cases:
        inner = "<failure message='x'/>" if outcome == "failed" else ""
        body.append("<testcase classname='fixture' name=%s>%s</testcase>" % (quoteattr(name), inner))
    fails = sum(1 for _, o in cases if o == "failed")
    with open(path, "w") as handle:
        handle.write("<?xml version='1.0'?><testsuites><testsuite name='fixture' tests='%d' failures='%d'>%s"
                     "</testsuite></testsuites>" % (len(cases), fails, "".join(body)))
'''


def gate_script(body: str) -> str:
    """A gate program (run as ``python3 <file>``) with the ``junit()`` helper."""
    return JUNIT + "\n" + body.strip() + "\n"


def host_isolates() -> bool:
    """Whether this host lets the test user make a network namespace — as root (``unshare -n``)
    or through a user namespace (``unshare -rn``); design §32.x feat/1b-network-gates."""
    for argv in (["unshare", "-n", "true"], ["unshare", "-rn", "true"]):
        try:
            if subprocess.run(argv, capture_output=True, timeout=10, check=False).returncode == 0:
                return True
        except (OSError, subprocess.TimeoutExpired):
            continue
    return False
