"""Helpers for the `start`/`status`/`continue` guards (design §5·§6·§7.1, §20.2 PR 9).

They drive the installed `af` (the binary `install` copied into
`<common>/agent-flow/kit/bin/af`) the way a user or a host session does and
read only what it leaves on disk: the ledger, the claim
`<leader>/.agent-flow/runs/<run>/active`, the registered worktrees and the
central workspace root under the user state root
(`$HOME/.local/state/agent-flow/worktrees/<repo_id>/int-<run>`).

Output contract read here (design §5 `status_json` v1 byte compatibility):
the first stdout line of `start`/`status`/`continue` is the command's JSON
report; the following lines carry the v1 prefixes `status_json:`,
`next_command:`, `approval_command:` and `binding_takeover:` — the lines a
host session binds from. Nothing here imports the implementation.
"""

from __future__ import annotations

import contextlib
import json
import os
import stat
import subprocess
from pathlib import Path

import boundary_helpers as bh
import install_helpers as ih
import ledger_fixture as lf

COMPOSITION = "core-stage1"
# `continue_receipt` (#327, design §32.x feat/1b-codex-omp-adapters): the rc-0 lifecycle success line.
PREFIXES = ("status_json", "next_command", "approval_command", "binding_takeover", "continue_receipt")


def setup(af_bin: Path, tmp_path: Path, *, files: dict[str, str] | None = None,
          install_args: tuple[str, ...] = ()) -> bh.Repo:
    """An installed leader (Claude hooks registered) with one commit holding ``files``."""
    home = tmp_path / "home"
    home.mkdir(parents=True, exist_ok=True)
    leader = lf.make_repo(tmp_path / "leader")
    repo = bh.Repo(tmp=tmp_path, home=home, leader=leader, af_bin=af_bin)
    files = dict(files or {})
    # Fixture prep (design §9 v2.10.13): a Python project starts only with a
    # lock at its provision root (the catalog `python` profile's required
    # `pytest` gate is a project tool); these guards are not about provisioning.
    for rel in list(files):
        if rel.endswith("pyproject.toml"):
            files.setdefault(rel[: -len("pyproject.toml")] + "uv.lock", "version = 1\nrevision = 3\n")
    for rel, text in {"README.md": "base\n", **files}.items():
        path = leader / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        repo.git("add", rel)
    repo.git("-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", "files")
    ih.ok_install(af_bin, leader, home, *install_args)
    return repo


@contextlib.contextmanager
def host_install(host: str):
    """Within this block every ``setup`` of this module also gets the host selection of ``conformance_ld.INSTALL_ARGS``
    (``--hosts codex`` …; ``claude`` is the default install, ``generic`` is ``--hosts none``). The fixtures of the
    fan-out and managed suites install their leader through ``start_helpers.setup``, so wrapping it selects the host
    without changing those fixtures."""
    import conformance_ld as cl

    original = setup

    def patched(af_bin, tmp_path, *, files=None, install_args=()):
        return original(af_bin, tmp_path, files=files, install_args=(*install_args, *cl.INSTALL_ARGS[host]))

    globals()["setup"] = patched
    try:
        yield
    finally:
        globals()["setup"] = original


def af(repo: bh.Repo, *args: str, cwd: Path | None = None, extra_env: dict | None = None,
       binary: Path | None = None) -> subprocess.CompletedProcess[str]:
    return ih.run(binary or repo.binary, *args, cwd=cwd or repo.leader, home=repo.home,
                  extra_env=extra_env)


def report(result: subprocess.CompletedProcess[str]) -> dict:
    """The JSON report: the first stdout line."""
    first = result.stdout.splitlines()[0] if result.stdout else ""
    return json.loads(first)


def lines(result: subprocess.CompletedProcess[str]) -> dict[str, str]:
    """The v1 prefixed lines (`status_json:` …) of an output, by prefix (last wins)."""
    out: dict[str, str] = {}
    for line in result.stdout.splitlines()[1:]:
        prefix, sep, rest = line.partition(": ")
        assert sep and prefix in PREFIXES, line
        out[prefix] = rest
    return out


def status_json(result: subprocess.CompletedProcess[str]) -> dict | None:
    text = lines(result).get("status_json")
    return None if text is None else json.loads(text)


def start(repo: bh.Repo, *args: str, composition: str | None = COMPOSITION, **kw) -> subprocess.CompletedProcess[str]:
    words = ["start"]
    if composition is not None:
        words += ["--composition", composition]
    return af(repo, *words, *args, **kw)


def ok_start(repo: bh.Repo, *args: str, **kw) -> tuple[dict, subprocess.CompletedProcess[str]]:
    result = start(repo, *args, **kw)
    assert result.returncode == 0, result.stdout + result.stderr
    return report(result), result


def refused(result: subprocess.CompletedProcess[str], code: int = 2) -> dict:
    """A refused `start`: rc ``code``, a one-line JSON `{refused, message, …}`, a stderr line."""
    assert result.returncode == code, result.stdout + result.stderr
    body = report(result)
    assert body["refused"], body
    assert result.stderr.startswith("af: start: "), result.stderr
    return body


def ledger_path(repo: bh.Repo, run: str) -> Path:
    return lf.run_dir(repo.common, run) / "ledger.jsonl"


def records(repo: bh.Repo, run: str) -> list[dict]:
    return lf.read_records(ledger_path(repo, run))


def of_type(repo: bh.Repo, run: str, kind: str) -> list[dict]:
    return [r for r in records(repo, run) if r["type"] == kind]


def one(repo: bh.Repo, run: str, kind: str) -> dict:
    found = of_type(repo, run, kind)
    assert len(found) == 1, (kind, [r["type"] for r in records(repo, run)])
    return found[0]["payload"]


# --- reaching the work node (design §10.3 core-stage1: spec → plan → work) ---------

SPEC = "- S1: the change works (verify: manual)\n"


def spec_file(repo: bh.Repo, text: str = SPEC, name: str = "spec.md") -> Path:
    path = repo.tmp / name
    path.write_text(text, encoding="utf-8")
    return path


def plan_body(criteria=("S1",), *, spec_rev: int = 1, task: str = "t1", write_scope=("**",)) -> dict:
    """An `af plan submit` document (assets/schemas/plan-submit.schema.json)."""
    return {"schema": 1, "spec_rev": spec_rev,
            "tasks": [{"task_id": task, "title": "the work", "criteria": list(criteria),
                       "write_scope": list(write_scope)}]}


def submit_plan(repo: bh.Repo, run: str, plan: dict | None = None, *, cwd: Path | None = None,
                extra_env: dict | None = None, name: str | None = None) -> subprocess.CompletedProcess[str]:
    path = repo.tmp / (name or f"plan-{run}.json")
    path.write_text(json.dumps(plan if plan is not None else plan_body()), encoding="utf-8")
    return af(repo, "plan", "submit", str(path), "--run", run, cwd=cwd, extra_env=extra_env)


def cont(repo: bh.Repo, run: str, *args: str, extra_env: dict | None = None) -> subprocess.CompletedProcess[str]:
    return af(repo, "continue", "--run", run, *args, extra_env=extra_env)


# What `continue` itself carries out within the call, by Decision, and the ledger record types that are progress for it.
# `merge`: `lifecycle.rs` (``decision == Decision::Merge``) runs `integrate::run`/`integrate::spec_commit` before it
# returns, and those append `integration.merged` or `integration.conflict` when they get anywhere.
SYNCHRONOUS_WORK = {"merge": ("integration.merged", "integration.conflict")}
BLOCK_RECORD = "run.blocked"
DONE = {"decision": "done"}
# One `continue`: (exit code, Decision JSON — `{}` when it printed no report, ledger record types it appended).
Step = tuple[int, dict, tuple[str, ...]]


def repeats_work_without_progress(previous: Step | None, step: Step) -> bool:
    """Contract: a `continue` whose Decision is work that call itself must carry out synchronously (today: `merge`)
    must not return that same Decision with rc 0 again without progress evidence (for `merge`: a new
    `integration.merged` or `integration.conflict` record), an explicit wait (another Decision), a recorded block
    (`run.blocked`) or an error (rc != 0). Any other appended record (e.g. a diagnostic `evidence.tree`) is not
    progress. True: ``step`` breaks the contract after ``previous``.

    Precondition: the steps are plain `af continue` calls. The controller's internal observe-only pass
    (`ContinueOpts.observe_only`, used by command receipts and managed collection) skips the integration
    (`lifecycle.rs`), so a repeated `merge` there is no breach; this predicate does not know the mode.

    The contract is deliberately narrow. `continue` legitimately repeats the same response with no record while it
    waits for user work, an approval or a running worker/reviewer, at `done`, and a standing `blocked` is not
    re-recorded (`next.rs` `needs_blocked_record`). None of those is a Decision `continue` must work out itself, so
    none is checked here."""
    if previous is None:
        return False
    (prev_rc, prev_decision, _), (rc, decision, appended) = previous, step
    work = SYNCHRONOUS_WORK.get(decision.get("decision", ""))
    if work is None or rc != 0 or prev_rc != 0 or decision != prev_decision:
        return False
    return not any(kind in (*work, BLOCK_RECORD) for kind in appended)


def continue_without_silent_repeat(repo: bh.Repo, run: str, limit: int = 4, *, extra_env: dict | None = None) -> list[Step]:
    """Drive `continue` (at most ``limit`` times, stopping at `done`) and return the steps. Fails as soon as a step
    breaks `repeats_work_without_progress`: the run stands still and says nothing."""
    steps: list[Step] = []
    for _ in range(limit):
        before = len(records(repo, run))
        result = cont(repo, run, extra_env=extra_env)
        decision = report(result)["decision"] if result.returncode == 0 else {}
        step: Step = (result.returncode, decision, tuple(r["type"] for r in records(repo, run)[before:]))
        assert not repeats_work_without_progress(steps[-1] if steps else None, step), (
            f"`continue` returns {decision} again (rc 0) with no progress record: appended {list(step[2])}; "
            f"{result.stdout}{result.stderr}")
        steps.append(step)
        if decision == DONE:
            break
    return steps


SPEC_PATH = ".agent-flow/spec.md"


def commit_spec(repo: bh.Repo, ws: Path) -> None:
    """The worker commits the run's spec artifact (design §9: `.agent-flow/spec.md` is a tracked artifact)."""
    if (ws / SPEC_PATH).is_file():
        repo.git("add", "-f", "--", SPEC_PATH, cwd=ws)
        repo.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "spec", cwd=ws)


def to_work(repo: bh.Repo, run: str, plan: dict | None = None, *, ws: Path | None = None,
            extra_env: dict | None = None) -> subprocess.CompletedProcess[str]:
    """`continue` (spec → plan), `plan submit`, `continue` (plan → work): the run renders its work node.

    With ``ws``, the spec artifact is committed first (so the work node starts
    from a clean tree that holds it)."""
    if ws is not None:
        commit_spec(repo, ws)
    first = cont(repo, run, extra_env=extra_env)
    assert first.returncode == 0, first.stdout + first.stderr
    submitted = submit_plan(repo, run, plan, extra_env=extra_env)
    assert submitted.returncode == 0, submitted.stdout + submitted.stderr
    last = cont(repo, run, extra_env=extra_env)
    assert last.returncode == 0, last.stdout + last.stderr
    assert report(last)["decision"] == {"decision": "render"}, last.stdout
    return last


def claim(repo: bh.Repo, run: str) -> Path:
    return repo.leader / ".agent-flow" / "runs" / run / "active"


def state_root(repo: bh.Repo) -> Path:
    return repo.home / ".local" / "state" / "agent-flow"


def worktree_list(repo: bh.Repo) -> list[str]:
    out = repo.git("worktree", "list", "--porcelain")
    return [line.split(" ", 1)[1] for line in out.splitlines() if line.startswith("worktree ")]


def branches(repo: bh.Repo) -> list[str]:
    return repo.git("for-each-ref", "--format=%(refname)", "refs/heads").splitlines()


def residue(repo: bh.Repo) -> dict:
    """What a run leaves behind: run directories, claims, worktrees, branches, central ws dirs."""
    runs = lf.run_dir(repo.common, "x").parent
    claims = repo.leader / ".agent-flow" / "runs"
    central = state_root(repo) / "worktrees"
    return {
        "runs": sorted(p.name for p in runs.iterdir()) if runs.exists() else [],
        "claims": sorted(p.name for p in claims.iterdir()) if claims.exists() else [],
        "worktrees": worktree_list(repo),
        "branches": branches(repo),
        "central": sorted(str(p.relative_to(central)) for p in central.rglob("*")) if central.exists() else [],
        "bindings": [b["run"] for b in bh.bindings(repo)],
    }


def ws_of(body: dict) -> Path:
    return Path(body["ws"]["path"])


def bind_output(repo: bh.Repo, result: subprocess.CompletedProcess[str], command: str, cwd: Path,
                session: str = bh.SESSION) -> subprocess.CompletedProcess[str]:
    """Run the bind hook on a real lifecycle command's output (PostToolUse)."""
    payload = bh.post_bash(command, cwd, session, stdout=result.stdout)
    return bh.hook(repo, "bind-host-worktree", payload, cwd=cwd)


def write(path: Path, text: str) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def commit_all(repo: bh.Repo, message: str = "update") -> None:
    """Commit every tracked change of the leader (`start` refuses a dirty leader)."""
    repo.git("add", "-A")
    repo.git("-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "--allow-empty", "-m", message)


def team(repo: bh.Repo, text: str) -> Path:
    """Write and commit the team pin file `.agent-flow/team.yaml` (tracked)."""
    path = write(repo.leader / ".agent-flow" / "team.yaml", text)
    commit_all(repo, "team pin")
    return path


SPEC = (
    "# SPEC\n\n"
    "- S1: adds a --flag option (verify: test test_flag)\n"
    "- S2: documents the flag in the README (verify: manual)\n"
)


def git_wrapper(tmp_path: Path, *, fail: str | None = None, fail_times: int = 0,
                stderr: str = "") -> tuple[Path, Path]:
    """A git that logs every call (argv + selected env) and execs /usr/bin/git.

    ``fail``: a git subcommand (first non-option word) that exits 128 with
    ``stderr`` for its first ``fail_times`` calls (all calls when 0).
    Returns (wrapper path, log path).
    """
    directory = tmp_path / "toolbin"
    directory.mkdir(parents=True, exist_ok=True)
    log = directory / "git.log"
    counter = directory / "git.count"
    wrapper = directory / "git"
    script = f"""#!/bin/sh
sub=""
skip=0
for a in "$@"; do
  if [ "$skip" = 1 ]; then skip=0; continue; fi
  case "$a" in
    -c|-C) skip=1 ;;
    -*) ;;
    *) sub="$a"; break ;;
  esac
done
printf '%s\\t%s\\t%s\\t%s\\t%s\\n' "$sub" "${{GIT_OPTIONAL_LOCKS-unset}}" "${{LC_ALL-unset}}" "${{LANG-unset}}" "$*" >> {log}
if [ -n "{fail or ''}" ] && [ "$sub" = "{fail or ''}" ]; then
  n=$(cat {counter} 2>/dev/null || echo 0)
  n=$((n+1))
  echo $n > {counter}
  if [ {fail_times} = 0 ] || [ $n -le {fail_times} ]; then
    printf '%s\\n' "{stderr}" >&2
    exit 128
  fi
fi
if [ "$sub" = "status" ] && [ -e {directory}/slow ]; then sleep 3; fi
exec /usr/bin/git "$@"
"""
    counter.unlink(missing_ok=True)
    wrapper.write_text(script, encoding="utf-8")
    wrapper.chmod(0o755)
    return wrapper, log


def git_log(log: Path) -> list[dict]:
    if not log.exists():
        return []
    out = []
    for line in log.read_text("utf-8").splitlines():
        sub, locks, lc_all, lang, argv = line.split("\t", 4)
        out.append({"sub": sub, "optional_locks": locks, "lc_all": lc_all, "lang": lang, "argv": argv})
    return out


def mode(path: Path) -> int:
    return stat.S_IMODE(os.lstat(path).st_mode)


def attempt_token(repo: bh.Repo, run: str, task: str = "t1") -> str:
    """The latest attempt token of a real run (design §4.2: HMAC(run secret, canonical[task, attempt, nonce]))."""
    import hashlib
    import hmac
    import ledger_fixture as lf
    reserved = [r["payload"] for r in of_type(repo, run, "attempt.reserved") if r["payload"]["task"] == task][-1]
    secret = (lf.run_dir(repo.common, run) / "secret").read_bytes()
    message = lf.canonical([task, reserved["attempt"], reserved["nonce"]])
    return hmac.new(secret, message, hashlib.sha256).hexdigest()


def handoff_binding(repo: bh.Repo, run: str, ws: Path) -> dict:
    """The current `{invocation, attempt, spec_rev, plan_rev, sha}` a handoff binds to (design §8.3 G-P16)."""
    invocation = ""
    for r in records(repo, run):
        if r["type"] == "node.entered":
            invocation = r["payload"]["invocation"]
        elif r["type"] == "edge.taken":
            invocation = r["payload"]["to_invocation"]
    attempt = of_type(repo, run, "attempt.reserved")[-1]["payload"]["attempt"]
    plan_rev = of_type(repo, run, "plan.validated")[-1]["payload"]["rev"]
    revs = [r["payload"]["rev"] for r in records(repo, run) if r["type"] in ("spec.baselined", "spec.delta_confirmed")]
    sha = repo.git("rev-parse", "HEAD", cwd=ws)
    return {"invocation": invocation, "attempt": attempt, "spec_rev": max(revs, default=1), "plan_rev": plan_rev,
            "sha": sha}


def handoff_doc(repo: bh.Repo, run: str, ws: Path, objective: str = "the work", **fields) -> dict:
    """A design-shaped handoff (§8.3): objective, decisions, criteria, blockers, evidence refs, binding."""
    doc = {"schema": 1, "binding": handoff_binding(repo, run, ws), "objective": objective, "non_goals": [],
           "decisions": [], "remaining_criteria": [], "blockers": [], "evidence_refs": [],
           "uncommitted_diff_digest": None}
    doc.update(fields)
    return doc
