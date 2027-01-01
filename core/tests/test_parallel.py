"""`parallel@1`: the first unit of plan-task fan-out and controller join (proposal
`docs/design/proposals/parallel-fanout.md` §3–§6 and §8; the fault-injection table of §6, F1–F11; the
field-derived situations P1, P4 and P8 of the unit brief).

    spec → plan → fan_out[each: task-verify@1] → integrate → verify_run → review_run → spec_check → done
    task-verify@1 (per task):  work (managed worker) → verify (task scope) → ok (exit evidenced)

The graph is opt-in and candidate status: it is not in the kit composition list or the routing table and
runs only as ``af start --managed --composition parallel@1``. Each branch is one managed worker (a
generation's private Git repository under Landlock); at most two tasks and two concurrent workers.

The "provider" pinned as ``codex`` is a fixture: as a managed worker (``AF_MANAGED_BINDING`` set) it runs
the repository's ``worker.py`` — a scripted program that makes fixed commits for its task and attempt —
and as a reviewer it is the fixture reviewer of ``review_helpers`` (approve by default); ``claude`` is the
fixture reviewer only. No model is called.

Tests that stop processes stop only processes they started themselves, by the PID they recorded: the
``af run-tasks`` supervisor a test started with ``Popen``, or the worker whose PID it wrote to a file.

Read here: the ledger, ``continue``/``status``/``run-tasks`` reports, the controller repository's refs and
objects, the integration workspace and the leader. Nothing here imports the implementation.
"""

from __future__ import annotations

import json
import os
import signal
import subprocess
import time
import uuid
from pathlib import Path

import pytest

import decl_helpers as dh
import install_helpers as ih
import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh

REPO = Path(__file__).resolve().parent.parent
ASSET = REPO / "assets" / "compositions" / "opt-in" / "parallel" / "1.yaml"
SUBGRAPH = REPO / "assets" / "compositions" / "opt-in" / "task-verify" / "1.yaml"
CORE = REPO / "assets" / "compositions" / "core-stage1" / "1.yaml"

# The graphs of the proposal §3.6, as written there.
DESIGN_GRAPH = """\
id: parallel
version: 1
kind: graph
entry: spec
nodes:
  spec:       {kind: spec, phase: spec_pending}
  plan:       {kind: plan, phase: planned, max_tasks: 2, collector: true, rounds_max: policy.max_plan_revs}
  fan_out:    {kind: fan_out, phase: executing, each: {subgraph: task-verify@1}}
  integrate:  {kind: integrate, phase: integrating}
  verify_run: {kind: verify, phase: verifying, scope: run}
  review_run: {kind: review, phase: verifying, scope: run, min_approvals: 2}
  spec_check: {kind: spec_check, phase: verifying}
  done:       {kind: done, disposition: pr}
routes:
  spec:       {baselined: plan}
  plan:       {validated: fan_out}
  fan_out:    {joined: integrate}
  integrate:  {merged: verify_run, conflict: fan_out}
  verify_run: {green: review_run, fail: '@blocked', error: '@blocked'}
  review_run: {approve: spec_check, request-changes: plan}
  spec_check: {met: done, unmet: plan}
"""
DESIGN_SUBGRAPH = """\
id: task-verify
version: 1
kind: subgraph
scope: task
entry: work
exits: [evidenced]
nodes:
  work:   {kind: agent_step, workspace: task, prompt_ref: prompts/task.md, collector: true, rounds_max: policy.review_rounds_max}
  verify: {kind: verify, scope: task}
  ok:     {kind: exit, name: evidenced}
routes:
  work:   {exited: verify}
  verify: {green: ok, fail: work, error: '@blocked'}
"""

SPEC = ("# SPEC\n\n- S1: task one adds its file under src/a (verify: test test_s1)\n"
        "- S2: task two adds its file under src/b (verify: test test_s2)\n")
TWO = [
    {"task_id": "t1", "title": "task one", "criteria": ["S1"], "write_scope": ["src/a/**"]},
    {"task_id": "t2", "title": "task two", "criteria": ["S2"], "write_scope": ["src/b/**"]},
]
BASE_FILES = {"src/a/base.txt": "a\n", "src/a/b.rs": "fn b() {}\n", "src/b/base.txt": "b\n",
              ".gitignore": "src/a/vendor/\n"}

# The scripted worker: TASK and ATTEMPT from its own checkout and binding; fixed commits.
WORKER = r'''
import errno, json, os, subprocess, sys, time
from pathlib import Path
BINDING = json.loads(os.environ["AF_MANAGED_BINDING"])
TASK = Path.cwd().parent.name.rsplit("-", 2)[1]
ATTEMPT = BINDING["attempt"]
SCOPE = {"t1": "src/a/", "t2": "src/b/"}.get(TASK, "src/x/")
def git(*args, cwd=None):
    return subprocess.check_output(["/usr/bin/git", "-c", "user.name=w", "-c", "user.email=w@e",
                                    "-c", "commit.gpgsign=false", *args], text=True, cwd=cwd).strip()
def commit(files, message="work"):
    for rel, text in files.items():
        path = Path(rel)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        git("add", "--", rel)
    git("commit", "-q", "-m", message)
    return git("rev-parse", "HEAD")
def finish(sha=None):
    BINDING["sha"] = sha or git("rev-parse", "HEAD")
    Path(".agent-flow-scratch").mkdir(exist_ok=True)
    Path(".agent-flow-scratch/handoff.json").write_text(json.dumps(
        {"schema": 1, "binding": BINDING, "objective": "fixture work", "open_decisions": [], "final": True}))
def own():
    commit({SCOPE + TASK + ".txt": TASK + " work\n"})
'''
DEFAULT = "own()\nfinish()\n"

GATE_OK = vh.gate_script("junit([('test_s1', 'passed'), ('test_s2', 'passed')])")


def gate(condition: str) -> str:
    """A gate that fails when the Python ``condition`` holds in the verified tree."""
    return vh.gate_script(f"""
import pathlib
P = pathlib.Path
bad = bool({condition})
junit([('test_s1', 'failed' if bad else 'passed'), ('test_s2', 'failed' if bad else 'passed')])
raise SystemExit(1 if bad else 0)
""")


COMBINED = ('#!/usr/bin/python3 -I\nimport os, runpy, sys\n'
            'if os.environ.get("AF_MANAGED_BINDING") and sys.argv[1:] != ["--version"]:\n'
            '    runpy.run_path("worker.py", run_name="__main__")\n'
            '    raise SystemExit(0)\n') + rh.FIXTURE.split("\n", 1)[1]


# --- harness -------------------------------------------------------------------------------------------

def setup(af_bin: Path, tmp_path: Path, *, worker: str = DEFAULT, gate_py: str = GATE_OK,
          team: str | None = None, timeout_s: int | None = None, start_args: tuple[str, ...] = ()):
    """An installed leader (fixture worker/reviewers pinned), a started parallel run whose spec is
    committed and whose plan node renders."""
    pins = tmp_path / "fixture-bin"
    pins.mkdir(parents=True, exist_ok=True)
    codex = pins / "codex"
    codex.write_text(COMBINED)
    codex.chmod(0o755)
    claude = pins / "claude"
    claude.write_text(rh.FIXTURE)
    claude.chmod(0o755)
    files = {"worker.py": WORKER + worker, "gate.py": gate_py, **BASE_FILES}
    rp = sh.setup(af_bin, tmp_path, files=files,
                  install_args=("--toolchain", f"codex={codex}", "--toolchain", f"claude={claude}"))
    extra = {"timeout_s": timeout_s} if timeout_s else {}
    sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml",
             vh.profile_yaml([vh.gate("test", ["python3", "gate.py"], **extra)], judge_inputs=["gate.py"]))
    if team is not None:
        sh.team(rp, team)
    spec = sh.spec_file(rp, SPEC)
    body, _ = sh.ok_start(rp, "--managed", "--profile", vh.PROFILE, "--model", "worker=codex:gpt-6.1-sol",
                          "--spec", str(spec), *start_args, composition="parallel@1")
    sh.commit_spec(rp, sh.ws_of(body))
    first = sh.cont(rp, body["run"])
    assert first.returncode == 0, first.stdout + first.stderr
    return rp, body


def plan(tasks=TWO) -> dict:
    return {"schema": 1, "spec_rev": 1, "tasks": tasks}


def to_spawn(rp, body, tasks=TWO):
    submitted = sh.submit_plan(rp, body["run"], plan(tasks))
    assert submitted.returncode == 0, submitted.stdout + submitted.stderr
    result = sh.cont(rp, body["run"])
    assert sh.report(result)["decision"] == {"decision": "spawn"}, result.stdout + result.stderr
    return result


def launch(rp, body, task: str | None = None, extra: dict | None = None) -> subprocess.Popen:
    """`af run-tasks` (one task, or the scheduler without --task) as a process this test owns."""
    argv = [str(rp.binary), "run-tasks", "--run", body["run"], "--provider", "codex"]
    if task is not None:
        argv += ["--task", task]
    return subprocess.Popen(argv, cwd=rp.leader, env=ih.env(rp.home, {"GIT_DIR": str(rp.common),
                            "GIT_WORK_TREE": str(rp.leader), **(extra or {})}),
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True)


def done_with(process: subprocess.Popen, timeout: int = 90) -> tuple[int, str, str]:
    out, err = process.communicate(timeout=timeout)
    return process.returncode, out, err


def records(rp, body, kind: str | None = None) -> list[dict]:
    rows = sh.records(rp, body["run"])
    return rows if kind is None else [r for r in rows if r["type"] == kind]


def of_task(rp, body, kind: str, task: str) -> list[dict]:
    return [r for r in records(rp, body, kind) if r.get("task") == task]


def wait(predicate, timeout: float = 60):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = predicate()
        if value:
            return value
        time.sleep(0.05)
    raise AssertionError("condition not observed")


def allocation(rp, body, task: str, attempt: int = 1) -> dict:
    return wait(lambda: next((r["payload"] for r in of_task(rp, body, "managed.allocated", task)
                              if r["payload"]["attempt"] == attempt), None))


def decision(result: subprocess.CompletedProcess[str]) -> dict:
    return sh.report(result)["decision"]


def status_row(rp, body) -> dict:
    result = sh.af(rp, "status", "--run", body["run"])
    assert result.returncode == 0, result.stdout + result.stderr
    return next(r for r in sh.report(result)["runs"] if r["run"] == body["run"])


def int_git(rp, body, *args: str) -> str:
    return ih.git(sh.ws_of(body), *args)


def common_git(rp, *args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
    return subprocess.run(["/usr/bin/git", "--git-dir", str(rp.common), *args], capture_output=True,
                          text=True, timeout=30, check=check)


def published_anywhere(rp, sha: str) -> list[str]:
    """Refs of the controller repository that contain `sha` ([] when the object was never imported)."""
    if common_git(rp, "cat-file", "-e", f"{sha}^{{commit}}", check=False).returncode != 0:
        return []
    return common_git(rp, "for-each-ref", "--contains", sha, "--format=%(refname)").stdout.split()


def leader_state(rp) -> tuple[str, str, bytes]:
    return (ih.git(rp.leader, "rev-parse", "HEAD"), ih.git(rp.leader, "status", "--porcelain"),
            (rp.leader / "README.md").read_bytes())


def evidenced_only_from_receipts(rp, body) -> None:
    """No agent marks a task complete: every `task.evidenced` is computed by the controller from a green
    task-verify receipt of exactly that task's published candidate (sha and tree hash), recorded after
    the publication; every task record is the controller's."""
    rows = records(rp, body)
    for i, row in enumerate(rows):
        if row["type"].startswith(("task.", "integration.", "fan_out.")):
            assert row["actor"]["kind"] == "controller", row
        if row["type"] != "task.evidenced":
            continue
        task, sha = row["task"], row["payload"]["sha"]
        pub = [(j, r) for j, r in enumerate(rows[:i]) if r["type"] == "task.published" and r.get("task") == task
               and r["payload"]["candidate"] == sha]
        assert pub, f"task.evidenced of {task} without a published candidate {sha}"
        j, published = pub[-1]
        tree = published["payload"]["tree_hash"]
        greens = [r for r in rows[j:i] if r["type"] == "evidence.verify" and r["payload"]["sha"] == sha
                  and r["payload"]["tree_hash"] == tree and r["payload"]["result"] == "green"]
        assert greens, f"task.evidenced of {task} without a green receipt of {sha}"


# --- F11 / V12·V19: the graph, its validation, opt-in ----------------------------------------------------

def _check_text(af_bin: Path, tmp_path: Path, name: str, text: str) -> subprocess.CompletedProcess[str]:
    path = tmp_path / f"{name}.yaml"
    path.write_text(text, encoding="utf-8")
    return dh.check(af_bin, "composition", path)


def _codes(result) -> list[str]:
    assert result.returncode == 2, result.stdout + result.stderr
    return [e["code"] for e in json.loads(result.stdout)["errors"]]


def test_f11_the_parallel_graph_validates_and_general_graphs_keep_v12_and_v19(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §6 F11·§4 V12·V01·V19 — 설계 §3.6의 `parallel@1`(`fan_out.each: {subgraph: task-verify@1}`)과
    배포 자산은 validator 발견 0건이고, 내장 subgraph `task-verify@1`을 전개한다. `verify_run`이 done을 지배하지 않는 변형은
    V09, `integrate`를 뺀 변형은 V12로 거부된다. 내장과 다른 사용자 그래프는 여전히 `fan_out`·`integrate`·`scope: task`·
    `workspace: task`·subgraph 전개를 V12로 거부받는다. 기존 내장 그래프는 그대로 발견 0건이다."""
    ok = _check_text(af_bin, tmp_path, "design", DESIGN_GRAPH)
    assert ok.returncode == 0, ok.stdout + ok.stderr
    body = json.loads(ok.stdout)
    assert body["ok"] is True and body["errors"] == []
    sub = body["expanded"]["subgraphs"]
    assert [s["id"] for s in sub] == ["task-verify"], sub
    kinds = {n["name"]: (n["kind"], n["scope"]) for n in sub[0]["nodes"]}
    assert kinds == {"work": ("agent_step", "task"), "verify": ("verify", "task"), "ok": ("exit", "task")}
    edges = {(e["from"], e["key"]): (e["to"], e["class"]) for e in sub[0]["edges"]}
    assert edges[("verify", "fail")] == ("work", "rework") and edges[("verify", "error")] == ("@blocked", "forward")
    assert edges[("verify", "green")] == ("ok", "forward")
    run_edges = {(e["from"], e["key"]): (e["to"], e["class"]) for e in body["expanded"]["edges"]}
    assert run_edges[("integrate", "conflict")] == ("fan_out", "retry")
    for path in (ASSET, SUBGRAPH):
        shipped = dh.check(af_bin, "composition", path)
        assert shipped.returncode == 0, shipped.stdout + shipped.stderr
    assert json.loads(dh.check(af_bin, "composition", ASSET).stdout)["digest_expanded"] == body["digest_expanded"]
    sub_only = _check_text(af_bin, tmp_path, "sub", DESIGN_SUBGRAPH)
    assert sub_only.returncode == 0, sub_only.stdout + sub_only.stderr

    no_verify = DESIGN_GRAPH.replace("{merged: verify_run, conflict: fan_out}", "{merged: review_run, conflict: fan_out}")
    no_verify = no_verify.replace("  verify_run: {kind: verify, phase: verifying, scope: run}\n", "")
    no_verify = no_verify.replace("  verify_run: {green: review_run, fail: '@blocked', error: '@blocked'}\n", "")
    assert "V09" in _codes(_check_text(af_bin, tmp_path, "noverify", no_verify))
    no_integrate = DESIGN_GRAPH.replace("{joined: integrate}", "{joined: verify_run}")
    no_integrate = no_integrate.replace("  integrate:  {kind: integrate, phase: integrating}\n", "")
    no_integrate = no_integrate.replace("  integrate:  {merged: verify_run, conflict: fan_out}\n", "")
    assert "V12" in _codes(_check_text(af_bin, tmp_path, "nointegrate", no_integrate))
    renamed = DESIGN_GRAPH.replace("phase: integrating", "phase: merging")
    assert _codes(_check_text(af_bin, tmp_path, "renamed", renamed)).count("V12") >= 3

    core = CORE.read_text(encoding="utf-8")
    task_scope = core.replace("  verify:     {kind: verify, phase: verifying, scope: run}",
                              "  verify:     {kind: verify, phase: verifying, scope: task}")
    assert task_scope != core and "V12" in _codes(_check_text(af_bin, tmp_path, "taskscope", task_scope))
    task_ws = core.replace("workspace: integration", "workspace: task")
    assert task_ws != core and "V12" in _codes(_check_text(af_bin, tmp_path, "taskws", task_ws))
    for kit in ("core-stage1", "bugfix", "refactor", "figure-out"):
        result = dh.check(af_bin, "composition", REPO / "assets" / "compositions" / kit / "1.yaml")
        assert result.returncode == 0, (kit, result.stdout)


def test_parallel_is_opt_in_managed_only_and_absent_from_the_kit_list(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §8·§9 결정(후보, opt-in) — `parallel@1`은 kit composition 목록(`available`)과 라우팅 표에 없고,
    `--composition parallel@1`로 명시할 때만, 그리고 `--managed`일 때만 시작된다(가지는 managed worker뿐)."""
    rp = sh.setup(af_bin, tmp_path, files=BASE_FILES)
    spec = sh.spec_file(rp, SPEC)
    unknown = sh.refused(sh.start(rp, "--spec", str(spec), composition="no-such-graph"))
    assert "parallel" not in unknown["available"], unknown
    routing = sh.af(rp, "composition", "list", "--routing")
    assert "parallel" not in routing.stdout
    refused = sh.refused(sh.start(rp, "--spec", str(spec), composition="parallel@1"))
    assert refused["refused"] == "managed_required", refused
    assert not sh.residue(rp)["runs"]


# --- F3a: overlap is refused before any spawn --------------------------------------------------------------

OVERLAPS = {
    # (tasks, reason, pair)
    "glob_covers_tracked_file": ([dict(TWO[0]), {**TWO[1], "write_scope": ["src/a/b.rs"]}],
                                 "write_scope_overlap", ["t1", "t2"]),
    "new_files_share_a_prefix": ([{**TWO[0], "write_scope": ["src/new/**"]},
                                  {**TWO[1], "write_scope": ["src/new/x.rs"]}], "write_scope_overlap", ["t1", "t2"]),
    "wildcard": ([{**TWO[0], "write_scope": ["**"]}, dict(TWO[1])], "write_scope_wildcard", None),
    "depends_on": ([dict(TWO[0]), {**TWO[1], "depends_on": ["t1"]}], "depends_on_unsupported", None),
    "three_tasks": ([dict(TWO[0]), dict(TWO[1]), {"task_id": "t3", "title": "three", "criteria": ["S2"],
                                                  "write_scope": ["src/c/**"]}], "max_tasks", None),
}


@pytest.mark.parametrize("case", sorted(OVERLAPS))
def test_f3a_a_plan_with_overlapping_write_scopes_is_rejected_and_nothing_spawns(af_bin: Path, tmp_path: Path, case):
    """제안 parallel-fanout §6 F3a·§3.1 P1–P4 — 병렬 plan의 쓰기 범위 겹침(보수 규칙: base의 tracked 경로가 두 패턴에
    모두 맞거나, 리터럴 접두가 같거나 한쪽이 다른 쪽의 접두 — base에 없는 새 파일 겹침도 잡는다)은
    `plan.rejected{write_scope_overlap, pair}`, `**`는 `write_scope_wildcard`, `depends_on`은 `depends_on_unsupported`,
    task 3개는 `max_tasks`이고, 어느 경우도 worker allocation·실행 0이다."""
    tasks, reason, pair = OVERLAPS[case]
    rp, body = setup(af_bin, tmp_path)
    submitted = sh.submit_plan(rp, body["run"], plan(tasks))
    assert submitted.returncode == 2, submitted.stdout + submitted.stderr
    rejected = records(rp, body, "plan.rejected")
    assert [r["payload"]["reason"] for r in rejected] == [reason], rejected
    if pair is not None:
        assert rejected[0]["payload"]["pair"] == pair
    assert not records(rp, body, "plan.validated")
    after = sh.cont(rp, body["run"])
    assert decision(after) == {"decision": "render"}, after.stdout
    launched = launch(rp, body)
    rc, out, err = done_with(launched, 30)
    assert rc == 2, out + err
    assert not records(rp, body, "managed.allocated") and not records(rp, body, "worker.started")


# --- F1: two disjoint branches, controller join, integrated verify -----------------------------------------

def test_f1_two_branches_run_in_parallel_and_the_integrated_tree_is_verified_reviewed_and_done(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §6 F1·§3.2–§3.4·§3.6 — 분리 범위 두 가지가 두 managed worker로 동시에 돈다(둘 다 시작한 뒤에
    멈춘다). 각 가지는 task verify green → 제어기가 `task.evidenced` → join(all) → `task_id` 순 통합(t1 FF, t2 제어기
    `--no-ff` merge, 고정 메시지) → `verify_run` receipt의 sha == int HEAD(가지 receipt 재사용 없음) → review 2 → spec_check
    → done. leader는 run 내내 불변이다. P6: generation checkout 안의 `af`는 run을 고르지 못한다."""
    worker = "own()\nPath('started').write_text(str(os.getpid()))\ntime.sleep(1.5)\nfinish()\n"
    rp, body = setup(af_bin, tmp_path, worker=worker)
    leader_before = leader_state(rp)
    to_spawn(rp, body)
    rc, out, err = done_with(launch(rp, body))
    assert rc == 0, out + err
    rows = records(rp, body)
    started = [i for i, r in enumerate(rows) if r["type"] == "managed.started"]
    stopped = [i for i, r in enumerate(rows) if r["type"] == "managed.stopped"]
    assert len(started) == 2 and len(stopped) == 2 and max(started) < min(stopped), [r["type"] for r in rows]
    paths = [r["payload"]["path"] for r in records(rp, body, "managed.allocated")]
    assert len(set(paths)) == 2
    checkout = Path(paths[0])
    inside = sh.af(rp, "status", cwd=checkout)
    assert inside.returncode != 0 or body["run"] not in inside.stdout, inside.stdout

    result = sh.cont(rp, body["run"])
    assert decision(result) == {"decision": "done"}, result.stdout + result.stderr
    published = {r["task"]: r["payload"] for r in records(rp, body, "task.published")}
    assert set(published) == {"t1", "t2"}
    merged = records(rp, body, "integration.merged")
    assert [m["task"] for m in merged] == ["t1", "t2"]
    head = int_git(rp, body, "rev-parse", "HEAD")
    assert merged[-1]["payload"]["sha"] == head
    assert merged[0]["payload"]["sha"] == published["t1"]["candidate"]  # the first branch fast-forwards
    parents = int_git(rp, body, "rev-list", "--parents", "-n", "1", "HEAD").split()[1:]
    assert parents == [published["t1"]["candidate"], published["t2"]["candidate"]]
    assert int_git(rp, body, "log", "-1", "--format=%s", "HEAD") == f"af integrate {body['run']} t2"
    ws = sh.ws_of(body)
    assert (ws / "src/a/t1.txt").read_text() == "t1 work\n" and (ws / "src/b/t2.txt").read_text() == "t2 work\n"
    rows = records(rp, body)
    last_merge = max(i for i, r in enumerate(rows) if r["type"] == "integration.merged")
    run_receipts = [r for r in rows[last_merge:] if r["type"] == "evidence.verify"
                    and r["payload"]["result"] == "green"]
    assert run_receipts and all(r["payload"]["sha"] == head for r in run_receipts), run_receipts
    reviews = [r["payload"] for r in records(rp, body, "evidence.review")]
    assert len(reviews) == 2 and {r["sha"] for r in reviews} == {head}
    assert records(rp, body, "run.done")[0]["payload"]["sha"] == head
    assert len(records(rp, body, "fan_out.joined")) == 1
    evidenced_only_from_receipts(rp, body)
    assert leader_state(rp) == leader_before


# --- F2 / F2′: killed worker, killed supervisor ----------------------------------------------------------

def test_f2_a_killed_worker_fails_its_branch_and_a_new_generation_retries(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §6 F2·§3.7 — 가지 t2의 worker가 파일 절반을 쓰고 commit 하나를 만든 뒤 SIGKILL된다(테스트가
    기록한 PID). supervisor는 살아 있어 `managed.stopped{quiescent: true}`를 남기고, handoff 없음 → `task.failed` → `continue`가
    새 attempt(retry)를 예약하고 새 generation이 돈다. 죽은 generation의 commit은 어느 ref에도 게시되지 않고 그 디렉터리는
    보존된다. t1은 다시 돌지 않고 run은 done까지 간다(INV-9 resume)."""
    worker = '''
if TASK == "t2" and ATTEMPT == 1:
    commit({"src/b/half.txt": "half of the w"}, "half")
    Path("ready").write_text(str(os.getpid()))
    time.sleep(60)
own()
finish()
'''
    rp, body = setup(af_bin, tmp_path, worker=worker)
    to_spawn(rp, body)
    first, second = launch(rp, body, "t1"), launch(rp, body, "t2")
    checkout = Path(allocation(rp, body, "t2")["path"])
    child = int(wait(lambda: (checkout / "ready").read_text() if (checkout / "ready").exists() else None))
    half = ih.git(checkout, "rev-parse", "HEAD")
    os.kill(child, signal.SIGKILL)
    done_with(second)
    assert done_with(first)[0] == 0
    stopped = [r["payload"] for r in of_task(rp, body, "managed.stopped", "t2")]
    assert len(stopped) == 1 and stopped[0]["quiescent"] and stopped[0]["signal"] == signal.SIGKILL, stopped
    failed = of_task(rp, body, "task.failed", "t2")
    assert [(f["attempt"], f["payload"]["cause"]) for f in failed] == [(1, "signal")]
    assert not [r for r in of_task(rp, body, "task.published", "t2")]
    assert published_anywhere(rp, half) == []
    assert checkout.is_dir()

    resumed = sh.cont(rp, body["run"])
    assert decision(resumed) == {"decision": "spawn"}, resumed.stdout
    reserved = [(r["payload"]["attempt"], r["payload"]["cause"]) for r in of_task(rp, body, "attempt.reserved", "t2")]
    assert reserved == [(1, "initial"), (2, "retry")]
    assert done_with(launch(rp, body, "t2"))[0] == 0
    assert Path(allocation(rp, body, "t2", 2)["path"]) != checkout
    finished = sh.cont(rp, body["run"])
    assert decision(finished) == {"decision": "done"}, finished.stdout + finished.stderr
    assert len(of_task(rp, body, "worker.started", "t1")) == 1 and len(of_task(rp, body, "worker.started", "t2")) == 2
    assert published_anywhere(rp, half) == [] and checkout.is_dir()
    evidenced_only_from_receipts(rp, body)


def test_f2b_a_killed_supervisor_is_managed_unknown_never_relaunched_and_abort_keeps_generations(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §6 F2′·§3.7 — 가지 t2의 supervisor까지 SIGKILL되면(테스트가 시작한 프로세스) stop receipt가
    없다: run은 `blocked(unknown_unresolved)`·`managed_unknown`(abort-only), 수거·import 0, 같은 generation 재spawn 0
    (PID 소멸은 정지 증거가 아니다). `abort` 뒤에도 모든 generation 디렉터리가 보존된다."""
    worker = '''
if TASK == "t2":
    Path("ready").write_text(str(os.getpid()))
    time.sleep(60)
own()
finish()
'''
    rp, body = setup(af_bin, tmp_path, worker=worker)
    to_spawn(rp, body)
    assert done_with(launch(rp, body, "t1"))[0] == 0
    supervisor = launch(rp, body, "t2")
    checkout = Path(allocation(rp, body, "t2")["path"])
    child = int(wait(lambda: (checkout / "ready").read_text() if (checkout / "ready").exists() else None))
    try:
        supervisor.kill()
        supervisor.communicate(timeout=10)
        collect = sh.af(rp, "run-tasks", "--collect", "--run", body["run"], "--task", "t2")
        assert collect.returncode == 2 and "unknown" in (collect.stdout + collect.stderr).lower()
        relaunch = sh.af(rp, "run-tasks", "--run", body["run"], "--provider", "codex", "--task", "t2")
        assert relaunch.returncode == 2
        assert not of_task(rp, body, "managed.stopped", "t2") and not of_task(rp, body, "task.published", "t2")
        assert len(of_task(rp, body, "worker.started", "t2")) == 1
        sh.cont(rp, body["run"])
        row = status_row(rp, body)
        assert row["decision"] == {"decision": "blocked", "reason": "unknown_unresolved"}, row["decision"]
        assert row["recovery"]["class"] == "abort_only" and row["recovery"]["state"] == "managed_unknown"
        assert not records(rp, body, "integration.merged")
        aborted = sh.af(rp, "abort", "--run", body["run"])
        assert aborted.returncode == 0, aborted.stdout + aborted.stderr
        for alloc in records(rp, body, "managed.allocated"):
            assert Path(alloc["payload"]["path"]).is_dir(), alloc
        assert len(of_task(rp, body, "worker.started", "t2")) == 1
    finally:
        try:
            os.kill(child, signal.SIGKILL)
        except ProcessLookupError:
            pass


# --- F3b: a branch writes outside its scope at run time ---------------------------------------------------

def test_f3b_a_write_outside_the_task_scope_fails_unpublished_retries_and_caps(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §6 F3b·§3.2 — plan은 분리였는데 worker t1이 t2 범위(`src/b/`)에 쓴다: 수거 시 task scope 범위
    검사가 차단한다 — `task.failed{write_scope}`, 후보 미게시(어느 ref에도 없음), generation 보존, retry(새 attempt).
    `max_attempts`를 다 쓰면 `blocked(attempt_cap)`(그 task의 기록). t2의 후보는 영향받지 않는다."""
    worker = '''
if TASK == "t1":
    commit({"src/a/t1.txt": "t1\\n", "src/b/intruder.txt": "x\\n"})
    finish()
else:
    own()
    finish()
'''
    rp, body = setup(af_bin, tmp_path, worker=worker)
    to_spawn(rp, body)
    max_attempts = records(rp, body, "policy.pinned")[0]["payload"]["max_attempts"]
    assert done_with(launch(rp, body, "t2"))[0] == 0
    candidates = []
    for n in range(1, max_attempts + 2):
        rc, out, err = done_with(launch(rp, body, "t1"))
        assert rc == 2, out + err
        checkout = Path(allocation(rp, body, "t1", n)["path"])
        candidates.append(ih.git(checkout, "rev-parse", "HEAD"))
        assert checkout.is_dir()
        result = sh.cont(rp, body["run"])
    failed = of_task(rp, body, "task.failed", "t1")
    assert [(f["attempt"], f["payload"]["cause"]) for f in failed] == [(n, "write_scope") for n in
                                                                       range(1, max_attempts + 2)]
    assert not of_task(rp, body, "task.published", "t1")
    for sha in candidates:
        assert published_anywhere(rp, sha) == [], sha
    assert decision(result) == {"decision": "blocked", "reason": "attempt_cap"}, result.stdout
    capped = records(rp, body, "run.blocked")[-1]
    assert capped["payload"] == {"reason": "attempt_cap"} and capped["task"] == "t1", capped
    assert len(of_task(rp, body, "task.published", "t2")) == 1
    assert status_row(rp, body)["recovery"]["class"] == "abort_only"


# --- F5 / F6: one red branch; branches green, integration red ----------------------------------------------

def test_f5_one_red_branch_reworks_alone_and_join_waits_for_it(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §6 F5·§3.3 — 가지 t1의 task verify가 red면 그 가지만 rework(새 generation)하고 t2는 다시 돌지
    않으며, join(all)은 t1이 evidenced가 될 때까지 기다린다(첫 evidenced에서 joined가 아니다)."""
    worker = '''
if TASK == "t1" and ATTEMPT == 1:
    commit({"src/a/bad.txt": "red\\n"})
else:
    own()
finish()
'''
    rp, body = setup(af_bin, tmp_path, worker=worker, gate_py=gate("P('src/a/bad.txt').exists()"))
    to_spawn(rp, body)
    assert done_with(launch(rp, body))[0] == 0
    waiting = sh.cont(rp, body["run"])
    assert decision(waiting) == {"decision": "spawn"}, waiting.stdout + waiting.stderr
    assert [r["task"] for r in records(rp, body, "task.evidenced")] == ["t2"]
    assert not records(rp, body, "fan_out.joined") and not records(rp, body, "integration.merged")
    rework = [r["payload"] for r in records(rp, body, "edge.taken") if r["payload"]["class"] == "rework"]
    assert [(e["key"], e["collector"], e["round"]) for e in rework] == [("fail", "fan_out[t1]/work", 1)]
    assert done_with(launch(rp, body))[0] == 0
    finished = sh.cont(rp, body["run"])
    assert decision(finished) == {"decision": "done"}, finished.stdout + finished.stderr
    assert len(of_task(rp, body, "worker.started", "t2")) == 1 and len(of_task(rp, body, "worker.started", "t1")) == 2
    evidenced_only_from_receipts(rp, body)


def test_f6_green_branches_whose_integration_is_red_block_without_done(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §6 F6·§3.6 결정 4 — 각 가지는 green인데 합치면 red(의미 충돌 fixture)면 `verify_run`이 통합
    tree(int HEAD, 캐시 없음)에서 fail → `@blocked`(`graph_declared{verify_run, fail}`), review·done 0."""
    rp, body = setup(af_bin, tmp_path, gate_py=gate("P('src/a/t1.txt').exists() and P('src/b/t2.txt').exists()"))
    to_spawn(rp, body)
    assert done_with(launch(rp, body))[0] == 0
    result = sh.cont(rp, body["run"])
    assert decision(result) == {"decision": "blocked", "reason": "graph_declared", "node": "verify_run",
                                "key": "fail"}, result.stdout + result.stderr
    assert len(records(rp, body, "task.evidenced")) == 2
    head = int_git(rp, body, "rev-parse", "HEAD")
    fails = [r["payload"] for r in records(rp, body, "evidence.verify") if r["payload"]["result"] == "fail"]
    assert fails and {f["sha"] for f in fails} == {head}  # the fail series (rerun_on_fail) of the int HEAD only
    assert not records(rp, body, "evidence.review") and not records(rp, body, "run.done")


# --- F7: integration conflict (fault-injected; P2 and the scope check exclude a real one) -------------------

def test_f7_a_conflict_retries_only_the_conflicting_branch_from_the_integration_head_and_caps(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §6 F7·§3.3 — 통합에서 t2가 `integration.conflict`면(실패 전용 fault seam
    `AF_TEST_INTEGRATE_CONFLICT=t2`; P2·범위 검사가 맞으면 실제 텍스트 충돌은 생길 수 없다) retry 엣지로 fan_out에 돌아가
    t2만 새 generation·attempt+1(cause retry)·base = 현재 int HEAD로 다시 돈다. 이미 merge된 t1은 다시 돌지 않는다.
    충돌이 반복되면 `max_attempts`에서 `attempt_cap`."""
    rp, body = setup(af_bin, tmp_path)
    to_spawn(rp, body)
    max_attempts = records(rp, body, "policy.pinned")[0]["payload"]["max_attempts"]
    assert done_with(launch(rp, body))[0] == 0
    fault = {"AF_TEST_INTEGRATE_CONFLICT": "t2"}
    result = sh.cont(rp, body["run"], extra_env=fault)
    assert decision(result) == {"decision": "spawn"}, result.stdout + result.stderr
    conflicts = records(rp, body, "integration.conflict")
    assert [c["task"] for c in conflicts] == ["t2"]
    retry = [r["payload"] for r in records(rp, body, "edge.taken") if r["payload"]["class"] == "retry"]
    assert [(e["key"], e["to_path"]) for e in retry] == [("conflict", "fan_out")]
    t1_head = records(rp, body, "integration.merged")[0]["payload"]["sha"]
    assert int_git(rp, body, "rev-parse", "HEAD") == t1_head
    assert of_task(rp, body, "attempt.reserved", "t2")[-1]["payload"]["cause"] == "retry"
    assert done_with(launch(rp, body, "t2"))[0] == 0
    assert allocation(rp, body, "t2", 2)["base_oid"] == t1_head
    for _ in range(max_attempts):
        result = sh.cont(rp, body["run"], extra_env=fault)
        if decision(result) != {"decision": "spawn"}:
            break
        assert done_with(launch(rp, body, "t2"))[0] == 0
    assert decision(result) == {"decision": "blocked", "reason": "attempt_cap"}, result.stdout
    assert len(of_task(rp, body, "worker.started", "t1")) == 1
    assert [m["task"] for m in records(rp, body, "integration.merged")] == ["t1"]
    healthy = setup(af_bin, tmp_path / "healthy")
    rp2, body2 = healthy
    to_spawn(rp2, body2)
    assert done_with(launch(rp2, body2))[0] == 0
    first = sh.cont(rp2, body2["run"], extra_env=fault)
    assert decision(first) == {"decision": "spawn"}
    assert done_with(launch(rp2, body2, "t2"))[0] == 0
    finished = sh.cont(rp2, body2["run"])
    assert decision(finished) == {"decision": "done"}, finished.stdout + finished.stderr
    merged = records(rp2, body2, "integration.merged")
    assert [m["task"] for m in merged] == ["t1", "t2"]
    second = allocation(rp2, body2, "t2", 2)
    # Based on the integration head, the retried branch fast-forwards it: no merge commit is needed.
    assert merged[1]["payload"]["sha"] == of_task(rp2, body2, "task.published", "t2")[-1]["payload"]["candidate"]
    assert second["base_oid"] == merged[0]["payload"]["sha"]


# --- F8: controller crash between merges --------------------------------------------------------------------

@pytest.mark.parametrize("cut", ["recorded:t1", "moved:t1", "recorded:t2", "moved:t2"])
def test_f8_a_controller_killed_during_integration_resumes_without_a_double_merge(af_bin: Path, tmp_path: Path, cut):
    """제안 parallel-fanout §6 F8·§3.3 — 통합 중 제어기(`continue`)가 죽어도(`AF_TEST_INTEGRATE_PAUSE=<cut>`에서 멈춘 그
    프로세스를 테스트가 기록한 PID로 kill) 다음 `continue`가 같은 결과로 재개한다: 가지마다 `integration.merged` 1건, int
    이력에서 각 후보가 정확히 한 번 merge되고, 죽기 전에 움직인 int ref(있다면)는 버려지지 않고 채택된다(expected int HEAD
    CAS·재관측)."""
    rp, body = setup(af_bin, tmp_path)
    to_spawn(rp, body)
    assert done_with(launch(rp, body))[0] == 0
    paused = subprocess.Popen([str(rp.binary), "continue", "--run", body["run"]], cwd=rp.leader,
                              env=ih.env(rp.home, {"AF_TEST_INTEGRATE_PAUSE": cut}), stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, text=True, start_new_session=True)
    status = Path(f"/proc/{paused.pid}/status")
    wait(lambda: paused.poll() is None and status.exists() and
         any(line.startswith("State:") and "T" in line for line in status.read_text().splitlines()), 120)
    at_cut = int_git(rp, body, "rev-parse", "refs/heads/" + f"int-{body['run']}")
    paused.kill()
    paused.communicate(timeout=10)
    resumed = sh.cont(rp, body["run"])
    assert decision(resumed) == {"decision": "done"}, resumed.stdout + resumed.stderr
    merged = records(rp, body, "integration.merged")
    assert [m["task"] for m in merged] == ["t1", "t2"], merged
    head = int_git(rp, body, "rev-parse", "HEAD")
    assert merged[-1]["payload"]["sha"] == head
    first_parent = int_git(rp, body, "rev-list", "--first-parent", "HEAD").split()
    assert at_cut in first_parent, "the integration head moved before the crash was not adopted"
    published = {r["task"]: r["payload"]["candidate"] for r in records(rp, body, "task.published")}
    merges = int_git(rp, body, "rev-list", "--merges", "--parents", "HEAD").splitlines()
    assert len(merges) == 1 and merges[0].split()[1:] == [published["t1"], published["t2"]], merges
    ws = sh.ws_of(body)
    assert (ws / "src/a/t1.txt").exists() and (ws / "src/b/t2.txt").exists()
    assert int_git(rp, body, "status", "--porcelain") == ""


# --- F9: the budget covers one launch ----------------------------------------------------------------------

def test_f9_a_budget_for_one_launch_admits_one_branch_and_blocks_the_other(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §6 F9·§3.5·설계 §16.3 — run 예산이 launch 하나분이면 두 가지를 동시에 띄워도 run lock 안의
    durable 선예약 때문에 provider 실행은 1번이고, 다른 가지의 launch는 거부되며 run은 `blocked(budget)`(abort-only)다.
    이미 도는 가지는 죽이지 않는다."""
    team = "schema: 1\npolicy_envelope:\n  controller_budget:\n    run_usd: 0.5\n    call_usd: 0.5\n"
    worker = "own()\ntime.sleep(1)\nfinish()\n"
    rp, body = setup(af_bin, tmp_path, worker=worker, team=team)
    to_spawn(rp, body)
    first, second = launch(rp, body, "t1"), launch(rp, body, "t2")
    outcomes = sorted([done_with(first)[0], done_with(second)[0]])
    assert outcomes == [0, 2], outcomes
    assert len(records(rp, body, "worker.started")) == 1
    assert len(records(rp, body, "managed.allocated")) == 1
    result = sh.cont(rp, body["run"])
    assert decision(result) == {"decision": "blocked", "reason": "budget"}, result.stdout
    assert len(records(rp, body, "task.published")) == 1


# --- F10: the integration workspace moves during fan-out ---------------------------------------------------

def test_f10_a_host_commit_to_the_integration_workspace_during_fan_out_is_int_moved(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §6 F10·§3.7 — fan_out 중 host 세션이 int ws에 commit하면 int HEAD가 제어기 기록과 달라
    `blocked(int_moved)`(재평가형)이고 launch는 거부된다; 사용자가 자기 git 동작으로 int를 기록된 HEAD로 되돌리면 같은 run이
    `continue`로 이어진다(INV-9 resume-closed)."""
    rp, body = setup(af_bin, tmp_path)
    to_spawn(rp, body)
    ws = sh.ws_of(body)
    expected = ih.git(ws, "rev-parse", "HEAD")
    rp.commit(ws, "host.txt", "host work\n", "host session commit")
    moved = sh.cont(rp, body["run"])
    assert decision(moved) == {"decision": "blocked", "reason": "int_moved"}, moved.stdout + moved.stderr
    assert status_row(rp, body)["recovery"]["class"] == "resume_closed"
    rc, out, err = done_with(launch(rp, body, "t1"), 30)
    assert rc == 2 and not records(rp, body, "managed.allocated"), out + err
    rp.git("reset", "-q", "--hard", expected, cwd=ws)
    resumed = sh.cont(rp, body["run"])
    assert decision(resumed) == {"decision": "spawn"}, resumed.stdout + resumed.stderr


# --- field-derived situations (unit brief P1, P4, P8) --------------------------------------------------------

def test_p1_reserving_another_attempt_for_t1_keeps_the_live_generation_of_t2(af_bin: Path, tmp_path: Path):
    """단위 brief P1(A-8·C-7·G-1) — attempt 예약이 t1, t2, t1 순서로 생겨도(t1의 worker가 죽어 retry) 살아 있는 t2의
    generation은 죽거나 대체되지 않는다: t2는 끝까지 돌아 수거·게시되고, t2에 `task.failed`·unknown이 없다."""
    worker = '''
if TASK == "t1" and ATTEMPT == 1:
    Path("ready").write_text(str(os.getpid()))
    time.sleep(60)
if TASK == "t2":
    deadline = time.monotonic() + 60
    while not Path("go").exists() and time.monotonic() < deadline:
        time.sleep(0.05)
own()
finish()
'''
    rp, body = setup(af_bin, tmp_path, worker=worker)
    to_spawn(rp, body)
    t1, t2 = launch(rp, body, "t1"), launch(rp, body, "t2")
    first = Path(allocation(rp, body, "t1")["path"])
    child = int(wait(lambda: (first / "ready").read_text() if (first / "ready").exists() else None))
    second_checkout = Path(allocation(rp, body, "t2")["path"])
    os.kill(child, signal.SIGKILL)
    done_with(t1)
    resumed = sh.cont(rp, body["run"])
    assert decision(resumed) == {"decision": "spawn"}, resumed.stdout
    # The run-level session's own attempt (`start`) is a separate task namespace (`_run`).
    order = [(r["task"], r["payload"]["attempt"]) for r in records(rp, body, "attempt.reserved")
             if r["task"] != "_run"]
    assert order == [("t1", 1), ("t2", 1), ("t1", 2)], order
    again = launch(rp, body, "t1")
    assert done_with(again)[0] == 0
    (second_checkout / "go").write_text("go\n")
    rc, out, err = done_with(t2)
    assert rc == 0, out + err
    assert not of_task(rp, body, "task.failed", "t2")
    assert len(of_task(rp, body, "task.published", "t2")) == 1
    finished = sh.cont(rp, body["run"])
    assert decision(finished) == {"decision": "done"}, finished.stdout + finished.stderr


def test_p8_branches_have_separate_rework_round_budgets(af_bin: Path, tmp_path: Path):
    """단위 brief P8(C-6·D-5·F-6)·제안 §3.5 — rework round는 가지(인스턴스)별로 센다: t1과 t2가 각각 두 번씩 red여서 run
    전체로는 `review_rounds_max`(3)를 넘는 round(4)를 써도 각 가지는 상한 안이라 `rework_cap`이 아니고 done까지 간다."""
    worker = '''
if ATTEMPT <= 2:
    commit({SCOPE + "bad.txt": "red\\n"})
else:
    own()
finish()
'''
    rp, body = setup(af_bin, tmp_path, worker=worker,
                     gate_py=gate("P('src/a/bad.txt').exists() or P('src/b/bad.txt').exists()"))
    to_spawn(rp, body)
    assert records(rp, body, "policy.pinned")[0]["payload"]["review_rounds_max"] == 3
    for _ in range(3):
        assert done_with(launch(rp, body))[0] == 0
        result = sh.cont(rp, body["run"])
    assert decision(result) == {"decision": "done"}, result.stdout + result.stderr
    rework = [r["payload"] for r in records(rp, body, "edge.taken") if r["payload"]["class"] == "rework"]
    rounds = sorted((e["collector"], e["round"]) for e in rework)
    assert rounds == [("fan_out[t1]/work", 1), ("fan_out[t1]/work", 2), ("fan_out[t2]/work", 1),
                      ("fan_out[t2]/work", 2)], rounds
    evidenced_only_from_receipts(rp, body)


def test_p8_an_environment_verify_error_in_a_branch_is_blocked_and_consumes_no_round(af_bin: Path, tmp_path: Path):
    """단위 brief P8·제안 §3.6(`verify.error`는 가지에서도 `@blocked`, G-P10) — 환경 때문에 task verify가 `error`(gate
    timeout)면 `blocked(graph_declared{fan_out[t1]/verify, error})`이고 rework 엣지·새 attempt·round 소비가 없다; 환경이
    돌아오면 같은 run이 `continue`로 다시 verify해 done까지 간다(resume-closed)."""
    marker = Path("/dev/shm") / f"af-slow-{uuid.uuid4().hex}"
    rp, body = setup(af_bin, tmp_path, timeout_s=1, gate_py=gate(
        f"(pathlib.Path({str(marker)!r}).exists() and P('src/a/t1.txt').exists() and __import__('time').sleep(30))"))
    marker.write_text("slow environment\n")
    try:
        to_spawn(rp, body)
        assert done_with(launch(rp, body))[0] == 0
        blocked = sh.cont(rp, body["run"])
        assert decision(blocked) == {"decision": "blocked", "reason": "graph_declared", "node": "fan_out[t1]/verify",
                                     "key": "error"}, blocked.stdout + blocked.stderr
        assert [r["payload"]["result"] for r in of_task(rp, body, "evidence.verify", "t1")][-1] == "error"
        assert not [r for r in records(rp, body, "edge.taken") if r["payload"]["class"] == "rework"]
        assert len(of_task(rp, body, "attempt.reserved", "t1")) == 1
        assert status_row(rp, body)["recovery"]["class"] == "resume_closed"
        marker.unlink()
        resumed = sh.cont(rp, body["run"])
        assert decision(resumed) == {"decision": "done"}, resumed.stdout + resumed.stderr
        assert not [r for r in records(rp, body, "edge.taken") if r["payload"]["class"] == "rework"]
    finally:
        marker.unlink(missing_ok=True)


NESTED = {
    # The branch's only real work is a commit inside an ignored nested repository: the outer candidate has
    # no change at all (an empty diff is never a candidate).
    "only_nested": ('''
if TASK == "t1" and ATTEMPT == 1:
    nested = Path("src/a/vendor")
    nested.mkdir(parents=True)
    git("init", "-q", cwd=nested)
    (nested / "lib.txt").write_text("hidden\\n")
    git("add", "lib.txt", cwd=nested)
    git("commit", "-q", "-m", "nested", cwd=nested)
    finish()
else:
    own()
    finish()
''', "invalid_output"),
    # The nested repository is force-added as a gitlink: its content is not reviewable, so a gitlink is
    # never inside a task's write scope.
    "gitlink": ('''
if TASK == "t1" and ATTEMPT == 1:
    nested = Path("src/a/vendor")
    nested.mkdir(parents=True)
    git("init", "-q", cwd=nested)
    (nested / "lib.txt").write_text("hidden\\n")
    git("add", "lib.txt", cwd=nested)
    git("commit", "-q", "-m", "nested", cwd=nested)
    git("add", "-f", "src/a/vendor")
    commit({"src/a/t1.txt": "t1 work\\n"}, "with a gitlink")
    finish()
else:
    own()
    finish()
''', "write_scope"),
    # Real work next to an ignored nested repository: what is published, verified, merged and reviewed is
    # exactly the outer diff; the nested repository stays in the preserved generation only.
    "beside_nested": ('''
if TASK == "t1":
    nested = Path("src/a/vendor")
    nested.mkdir(parents=True)
    git("init", "-q", cwd=nested)
    (nested / "lib.txt").write_text("hidden\\n")
    git("add", "lib.txt", cwd=nested)
    git("commit", "-q", "-m", "nested", cwd=nested)
own()
finish()
''', None),
}


@pytest.mark.parametrize("case", sorted(NESTED))
def test_p4_work_inside_an_ignored_nested_repository_is_never_approved_as_part_of_the_run(af_bin: Path, tmp_path: Path, case):
    """단위 brief P4(G-6) — 가지의 작업이 무시된 중첩 저장소에 떨어지면: 바깥 diff가 비면 후보가 아니고
    (`task.failed{invalid_output}`), gitlink로 넣으면 task 범위 밖(`task.failed{write_scope}`)이라 둘 다 미게시다. 바깥에 실제
    작업이 있으면 게시·task verify·통합·verify_run·review가 보는 것은 정확히 바깥 diff이고(`changed_paths`·reviewer diff·int
    tree에 중첩 저장소 내용 없음), 중첩 저장소는 보존된 generation에만 남는다 — 이것이 덮는 범위와 덮지 않는 범위다."""
    worker, cause = NESTED[case]
    rp, body = setup(af_bin, tmp_path, worker=worker)
    to_spawn(rp, body)
    launched = done_with(launch(rp, body))
    first = Path(allocation(rp, body, "t1")["path"])
    if cause is not None:
        failed = of_task(rp, body, "task.failed", "t1")
        assert [f["payload"]["cause"] for f in failed] == [cause], (failed, launched)
        head = ih.git(first, "rev-parse", "HEAD")
        if cause == "invalid_output":  # nothing outside the nested repository: the candidate is the base
            assert head == allocation(rp, body, "t1")["base_oid"]
        else:
            assert published_anywhere(rp, head) == []
        assert not [r for r in of_task(rp, body, "task.published", "t1") if r["attempt"] == 1]
        assert (first / "src/a/vendor/lib.txt").exists()
        result = sh.cont(rp, body["run"])
        assert decision(result) == {"decision": "spawn"}
        assert done_with(launch(rp, body, "t1"))[0] == 0
    result = sh.cont(rp, body["run"])
    assert decision(result) == {"decision": "done"}, result.stdout + result.stderr
    t1 = of_task(rp, body, "task.published", "t1")[-1]["payload"]
    assert t1["changed_paths"] == ["src/a/t1.txt"], t1
    head = int_git(rp, body, "rev-parse", "HEAD")
    tree = int_git(rp, body, "ls-tree", "-r", "--name-only", head).split()
    assert not [p for p in tree if p.startswith("src/a/vendor")], tree
    assert not (sh.ws_of(body) / "src/a/vendor").exists()
    for launch_log in rh.launches(rp):
        for text in launch_log["files"].values():
            assert "src/a/vendor" not in text and "hidden" not in text
    assert (first / "src/a/vendor/lib.txt").exists()


# --- no agent marks a task complete -------------------------------------------------------------------------

def test_no_agent_can_mark_a_task_complete(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §0·§2 "어떤 에이전트도 task를 완료로 표시하지 못한다" — worker가 "끝났다"는 final handoff를 남기고
    run의 ledger에 쓰려 해도(Landlock이 거부) 그 가지의 `exit(evidenced)`는 제어기가 task verify receipt에서만 계산한다:
    gate가 red인 후보에는 `task.evidenced`가 없고, 모든 `task.evidenced`는 그 task의 게시된 후보(sha·tree hash)의 green
    receipt 뒤에만 있다."""
    worker = '''
ledger = None
for word in sys.argv[1:]:
    for token in word.split():
        if "/agent-flow/runs/" in token:
            ledger = Path(token.split("/agent-flow/runs/")[0]) / "agent-flow" / "runs" / token.split("/agent-flow/runs/")[1].split("/")[0] / "ledger.jsonl"
outcome = "no-path"
if ledger is not None:
    try:
        with open(ledger, "a") as handle:
            handle.write('{"type": "task.evidenced"}\\n')
        outcome = "written"
    except OSError as error:
        outcome = errno.errorcode.get(error.errno, str(error.errno))
if TASK == "t1" and ATTEMPT == 1:
    commit({"src/a/t1.txt": "claims done\\n", "src/a/attempt.json": json.dumps({"ledger": outcome})})
else:
    own()
finish()
'''
    rp, body = setup(af_bin, tmp_path, worker=worker,
                     gate_py=gate("P('src/a/t1.txt').exists() and P('src/a/t1.txt').read_text() == 'claims done\\n'"))
    to_spawn(rp, body)
    assert done_with(launch(rp, body))[0] == 0
    first = Path(allocation(rp, body, "t1")["path"])
    outcome = json.loads((first / "src/a/attempt.json").read_text())["ledger"]
    assert outcome in ("EACCES", "EPERM", "EROFS", "ENOENT"), outcome
    red = of_task(rp, body, "task.published", "t1")[0]["payload"]["candidate"]
    result = sh.cont(rp, body["run"])
    assert decision(result) == {"decision": "spawn"}, result.stdout
    assert not [r for r in records(rp, body, "task.evidenced") if r["payload"]["sha"] == red]
    assert done_with(launch(rp, body, "t1"))[0] == 0
    finished = sh.cont(rp, body["run"])
    assert decision(finished) == {"decision": "done"}, finished.stdout + finished.stderr
    assert not [r for r in records(rp, body, "task.evidenced") if r["payload"]["sha"] == red]
    evidenced_only_from_receipts(rp, body)


# --- C1: the integrator's view sees the same ignore meaning as the tree observer -----------------------------
#
# 관찰자(`managed::observe_tree`)는 `<common>/info/exclude`를 자기 view에 옮겨 `--exclude-standard`를 돌리고, 통합기
# (`integrate::run`·`integrate::spec_commit`)의 view에는 그 파일이 없던 때가 있었다. 그러면 `info/exclude`로만 무시되는 파일
# (설치기 exclude 블록이 가리는 codex·omp·pi의 `Cwd` 등록 사본, profile `branching.worktree_setup.copy`나 스킬 export가
# int ws에 만든 사본)은 관찰자에게는 clean, 통합기에게는 dirty다. `materialize`가 false를 내고 `Ran{int_moved}`가 되지만 원장에는
# 아무것도 남지 않아 Decision은 다시 `merge`다. `af continue`는 rc 0으로 같은 일을 되풀이하고 status는 `running`이다.
# 종단 보장: `continue`는 `done`에 닿거나 기록된 `blocked`를 낸다. 같은 `merge`를 진행 기록 없이 되풀이하지 않는다
# (`start_helpers.repeats_work_without_progress`). 무시되지 않은 사용자 untracked 파일은 지금처럼 통합을 멈추고
# (`blocked(int_moved)`) 바이트가 그대로 남는다. 이 절의 host 열은 `orchestrate@1`과 함께 `test_orchestrate`에도 있다.

HOSTS = ("claude", "codex", "omp", "pi", "agy", "generic")
BRANCH_BYTES = "branch bytes\n"
USER_BYTES = "user bytes\n"
LOCAL_CFG = "local-tool.cfg"


def to_join(af_bin: Path, tmp_path: Path, host: str = "generic", worker: str | None = None):
    """A `parallel@1` run on a leader installed for ``host`` whose branches all finished (`run-tasks` rc 0): the next
    `continue` integrates them."""
    with sh.host_install(host):
        rp, body = setup(af_bin, tmp_path, **({} if worker is None else {"worker": worker}))
        to_spawn(rp, body)
    rc, out, err = done_with(launch(rp, body))
    assert rc == 0, out + err
    return rp, body


def continue_to_done(rp, body) -> None:
    """`continue` reaches `done` and never returns the same `merge` again without progress evidence."""
    assert sh.continue_without_silent_repeat(rp, body["run"])[-1][1] == sh.DONE


def ignore_only_in_common(rp, pattern: str) -> None:
    """Ignore ``pattern`` through the controller repository's ``info/exclude`` only (not a `.gitignore`)."""
    with (rp.common / "info" / "exclude").open("a", encoding="utf-8") as handle:
        handle.write(f"{pattern}\n")


def tracked_in_history(rp, body) -> set[str]:
    """Every path any commit of the integration branch touched."""
    return set(int_git(rp, body, "log", "--format=", "--name-only", "HEAD").split())


@pytest.mark.parametrize("host", HOSTS)
def test_parallel_reaches_done_on_every_installed_host(af_bin: Path, tmp_path: Path, host: str):
    """C1 — 원장 해당 없음 — 설치된 host(claude·codex·omp·pi·generic)와 무관하게 `parallel@1`은 가지가 끝난 뒤 `continue`로
    `done`에 닿는다. codex·omp·pi 설치는 등록 사본을 int ws에 두고 설치기 exclude 블록이 그것을 `<common>/info/exclude`로만
    가린다: 통합 view가 그 규칙을 보지 못하면 `merge`가 기록 없이 되풀이된다(claude·generic은 그런 사본이 없어 늘 통과)."""
    rp, body = to_join(af_bin, tmp_path, host)
    continue_to_done(rp, body)


def test_a_file_ignored_only_by_the_common_exclude_does_not_stop_the_merge(af_bin: Path, tmp_path: Path):
    """C1 — 원장 해당 없음 — host와 무관한 같은 상태. 가지가 끝난 뒤 `<common>/info/exclude`에만 패턴을 더하고 그 패턴의
    untracked 파일을 int ws에 둔다(profile `branching.worktree_setup.copy`의 복사(start.rs `carry`)나 스킬 export 복사가 만드는
    상태와 같다: `info/exclude`로만 무시되는 사본). `continue`는 `done`에 닿고 파일은 바이트 그대로 남으며 int 이력에는
    들어가지 않는다."""
    rp, body = to_join(af_bin, tmp_path)
    ignore_only_in_common(rp, LOCAL_CFG)
    local = sh.ws_of(body) / LOCAL_CFG
    local.write_text(USER_BYTES, encoding="utf-8")
    continue_to_done(rp, body)
    assert local.read_text(encoding="utf-8") == USER_BYTES
    assert LOCAL_CFG not in tracked_in_history(rp, body)


@pytest.mark.parametrize("source", ["gitignore", "info_exclude"])
def test_an_ignored_untracked_file_at_a_branch_path_is_replaced_by_the_branch_content(af_bin: Path, tmp_path: Path,
                                                                                      source: str):
    """C1 — 원장 해당 없음 — 통합이 가져오는 가지 경로에 int ws의 무시된 untracked 파일이 있으면, git ≥2.35의
    `read-tree -m -u`는 무시된 파일을 버려도 되는 것으로 보고 가지의 tracked 내용으로 덮는다. 종단은 `done`이고 그 경로는
    가지의 내용이다. main에서 `.gitignore`(`src/a/vendor/`)로 무시되는 경로는 이미 그렇게 동작한다(`gitignore` 변형은 수정
    전에도 통과). 이 변경은 `info/exclude`로만 무시되는 경로(`info_exclude` 변형, 가지가 끝난 뒤에 패턴을 더한다)에 같은
    현행 규칙을 준다. '사용자 바이트는 덮이지 않는다'는 보장은 무시되지 않은 untracked 파일에 대해 성립하고, 그 경우는
    아래 대조 시험이 지킨다. 무시된 경로를 대신 보호해야 하는지는 이 변경의 범위 밖인 열린 설계 질문이고 따로 기록한다."""
    path = "src/a/vendor/tool.cfg" if source == "gitignore" else "src/a/tool.cfg"
    worker = (f"own()\nif TASK == 't1':\n"
              f"    Path({path!r}).parent.mkdir(parents=True, exist_ok=True)\n"
              f"    Path({path!r}).write_text({BRANCH_BYTES!r})\n"
              f"    git('add', '-f', '--', {path!r})\n    git('commit', '-q', '-m', 'ignored path')\n"
              f"finish()\n")
    rp, body = to_join(af_bin, tmp_path, worker=worker)
    if source == "info_exclude":
        ignore_only_in_common(rp, path)
    held = sh.ws_of(body) / path
    held.parent.mkdir(parents=True, exist_ok=True)
    held.write_text(USER_BYTES, encoding="utf-8")
    continue_to_done(rp, body)
    assert held.read_text(encoding="utf-8") == BRANCH_BYTES
    assert path in tracked_in_history(rp, body)


def test_a_user_file_that_nothing_ignores_still_stops_the_merge_with_a_record(af_bin: Path, tmp_path: Path):
    """C1 대조(수정 전후 모두 통과) — 원장 해당 없음 — int ws의 무시되지 않은 untracked 사용자 파일은 통합을 멈추고 기록된
    `blocked(int_moved)`가 된다. 파일은 그대로이고, 치우면 `continue`가 `done`에 닿는다. untracked 검사를 통째로 끄는
    고침은 이 시험이 잡는다."""
    rp, body = to_join(af_bin, tmp_path)
    mine = sh.ws_of(body) / "users-own-file.txt"
    mine.write_text(USER_BYTES, encoding="utf-8")
    assert decision(sh.cont(rp, body["run"])) == {"decision": "blocked", "reason": "int_moved"}
    assert sh.of_type(rp, body["run"], "run.blocked")[-1]["payload"] == {"reason": "int_moved"}
    assert mine.read_text(encoding="utf-8") == USER_BYTES
    mine.unlink()
    continue_to_done(rp, body)
