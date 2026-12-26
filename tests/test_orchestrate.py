"""`orchestrate@1`: the first unit of orchestrate mode (proposal `docs/design/proposals/orchestrate-mode.md`
§0–§5, §7 and §9, on top of `parallel@1`, proposal `parallel-fanout.md` and its §10 implementation record).

    spec → survey → findings → plan → fan_out[each: task-verify@1] → integrate → verify_run → review_run
         → spec_check → done;   findings.unbound → survey;   verify_run.fail → plan (the next round)

A lead agent — the orchestrator, a host session bound to the run's own attempt (task `_run`) — surveys the
code (a report-only commit the controller checks), splits the work into slices (plan revs with disjoint write
scopes and a `frozen` set no slice may write, rule S), and re-plans after it has seen the integrated result.
The slices run as managed workers; the controller enforces the split, the scopes, the join, the integration,
the verify of the integrated tree and the round cap (1 + `max_plan_revs`). The orchestrator writes no code
and has no command that marks a slice complete.

The graph is opt-in and candidate status like `parallel@1`: not in the kit composition list or the routing
table, started only as ``af start --managed --composition orchestrate@1``.

Fixtures: the orchestrator is this test acting as the host session (commits in the integration workspace,
``af`` commands from it, and Claude Code hook payloads for the bound session in the O9 guard); the "provider"
pinned as ``codex`` is the scripted worker of ``worker.py`` when it runs as a managed worker and the fixture
reviewer otherwise; ``claude`` is the fixture reviewer. No model is called.

Tests that stop processes stop only processes they started themselves, by the PID they recorded.

Read here: the ledger, ``continue``/``status``/``run-tasks``/``plan submit`` reports, the hook outputs, the
controller repository's refs, the integration workspace and the leader. Nothing here imports the
implementation.
"""

from __future__ import annotations

import hashlib
import hmac
import json
import re
import subprocess
import uuid
from pathlib import Path

import pytest

import boundary_helpers as bh
import decl_helpers as dh
import install_helpers as ih
import ledger_fixture as lf
import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh
from test_parallel import (COMBINED, allocation, common_git, done_with, evidenced_only_from_receipts, int_git,
                           launch, leader_state, of_task, published_anywhere, records, status_row, wait)

REPO = Path(__file__).resolve().parent.parent
ASSET = REPO / "assets" / "compositions" / "opt-in" / "orchestrate" / "1.yaml"
ROUTING = REPO / "assets" / "compositions" / "routing.yaml"
ROUTING_SHA256 = "32b751f47d79e2880b4bea500354541a33914862629879746faae07839a97824"

# The graph of the proposal §4, as written there.
DESIGN_GRAPH = """\
id: orchestrate
version: 1
kind: graph
entry: spec
nodes:
  spec:       {kind: spec, phase: spec_pending}
  survey:     {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/orchestrate-survey.md,
               collector: true, rounds_max: policy.review_rounds_max}
  findings:   {kind: findings, phase: planned}
  plan:       {kind: plan, phase: planned, max_tasks: 2, collector: true, rounds_max: policy.max_plan_revs}
  fan_out:    {kind: fan_out, phase: executing, each: {subgraph: task-verify@1}}
  integrate:  {kind: integrate, phase: integrating}
  verify_run: {kind: verify, phase: verifying, scope: run}
  review_run: {kind: review, phase: verifying, scope: run, min_approvals: 2}
  spec_check: {kind: spec_check, phase: verifying}
  done:       {kind: done, disposition: pr}
routes:
  spec:       {baselined: survey}
  survey:     {exited: findings}
  findings:   {bound: plan, unbound: survey}
  plan:       {validated: fan_out}
  fan_out:    {joined: integrate}
  integrate:  {merged: verify_run, conflict: fan_out}
  verify_run: {green: review_run, fail: plan, error: '@blocked'}
  review_run: {approve: spec_check, request-changes: plan}
  spec_check: {met: done, unmet: plan}
"""

SPEC = ("# SPEC\n\n- S1: the first slice's screen works (verify: test test_s1)\n"
        "- S2: the second slice's screen works (verify: test test_s2)\n")
SIDEBAR = "src/layout/Sidebar.tsx"
SIDEBAR_TEXT = "export const Sidebar = () => 'shared';\n"
BASE_FILES = {
    SIDEBAR: SIDEBAR_TEXT,
    "src/screens/analytics/index.tsx": "export const Analytics = 1;\n",
    "src/screens/account/index.tsx": "export const Account = 1;\n",
    "src/a/base.txt": "a\n", "src/b/base.txt": "b\n",
}
# The motivating example of §0, reduced: two screens, the shared sidebar frozen.
SCREENS = [
    {"task_id": "t1", "title": "the analytics screen", "criteria": ["S1"], "write_scope": ["src/screens/analytics/**"]},
    {"task_id": "t2", "title": "the account screen", "criteria": ["S2"], "write_scope": ["src/screens/account/**"]},
]
FROZEN = [SIDEBAR]
REPORT = ("# Survey\n\nTwo screens change independently: analytics (S1) and account (S2).\n"
          "The sidebar is shared by both: it stays as it is (frozen).\n")


def slices(n: int) -> list[dict]:
    """Round ``n``'s two slices: ``a<n>`` under src/a, ``b<n>`` under src/b (task ids change every round)."""
    return [{"task_id": f"a{n}", "title": f"slice a, round {n}", "criteria": ["S1"], "write_scope": ["src/a/**"]},
            {"task_id": f"b{n}", "title": f"slice b, round {n}", "criteria": ["S2"], "write_scope": ["src/b/**"]}]


# The scripted worker: TASK and ATTEMPT from its own checkout and binding; fixed commits in its scope.
WORKER = r'''
import errno, json, os, subprocess, sys, time
from pathlib import Path
BINDING = json.loads(os.environ["AF_MANAGED_BINDING"])
TASK = Path.cwd().parent.name.rsplit("-", 2)[1]
ATTEMPT = BINDING["attempt"]
SCOPES = {"t1": "src/screens/analytics/", "t2": "src/screens/account/", "t3": "src/screens/account/"}
SCOPE = SCOPES.get(TASK, "src/" + TASK[0] + "/")
def git(*args, cwd=None):
    return subprocess.check_output(["/usr/bin/git", "-c", "user.name=w", "-c", "user.email=w@e",
                                    "-c", "commit.gpgsign=false", *args], text=True, cwd=cwd).strip()
def commit(files, message="work", remove=()):
    for rel in remove:
        git("rm", "-q", "--", rel)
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
def work_files():
    return [p for d in ('src/a', 'src/b') if P(d).is_dir() for p in P(d).glob('*.txt')
            if p.name not in ('base.txt', 'red.txt')]
bad = bool({condition})
junit([('test_s1', 'failed' if bad else 'passed'), ('test_s2', 'failed' if bad else 'passed')])
raise SystemExit(1 if bad else 0)
""")


# A slice tree holds the integration head plus one slice's file; an integrated round adds two. With task ids that
# change every round the work-file count of every slice tree is odd and of every integrated tree even:
RED_EVERY_ROUND = gate("len(work_files()) >= 2 and len(work_files()) % 2 == 0 or list(P('src').rglob('red.txt'))")
RED_FIRST_ROUND = gate("len(work_files()) == 2")


# --- harness -------------------------------------------------------------------------------------------

def setup(af_bin: Path, tmp_path: Path, *, worker: str = DEFAULT, gate_py: str = GATE_OK, team: str | None = None,
          report: str | None = REPORT):
    """An installed leader (fixture worker/reviewers pinned), a started orchestrate run whose spec is committed
    and whose survey node renders; with ``report``, the orchestrator's survey commit is made and the run
    renders its plan node."""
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
    sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml",
             vh.profile_yaml([vh.gate("test", ["python3", "gate.py"])], judge_inputs=["gate.py"]))
    if team is not None:
        sh.team(rp, team)
    spec = sh.spec_file(rp, SPEC)
    body, _ = sh.ok_start(rp, "--managed", "--profile", vh.PROFILE, "--model", "worker=codex:gpt-6.1-sol",
                          "--spec", str(spec), composition="orchestrate@1")
    sh.commit_spec(rp, sh.ws_of(body))
    first = sh.cont(rp, body["run"])
    assert decision(first) == {"decision": "render"}, first.stdout + first.stderr
    if report is not None:
        surveyed = survey(rp, body, report)
        assert decision(surveyed) == {"decision": "render"}, surveyed.stdout + surveyed.stderr
        assert active_path(rp, body) == "plan"
    return rp, body


def attest(rp, body) -> None:
    """The orchestrator's handoff bound to the int ws HEAD with `open_decisions` stated (design §35 4; the survey
    comes before any plan, so no plan rev is bound)."""
    run, ws = body["run"], sh.ws_of(body)
    invocation = ""
    for r in sh.records(rp, run):
        if r["type"] == "node.entered":
            invocation = r["payload"]["invocation"]
        elif r["type"] == "edge.taken":
            invocation = r["payload"]["to_invocation"]
    attempt = [r for r in sh.of_type(rp, run, "attempt.reserved") if r["payload"]["task"] == "_run"][-1]
    binding = {"invocation": invocation, "attempt": attempt["payload"]["attempt"], "spec_rev": 1, "plan_rev": None,
               "sha": rp.git("rev-parse", "HEAD", cwd=ws)}
    doc = {"schema": 1, "binding": binding, "objective": "the survey", "non_goals": [], "decisions": [],
           "remaining_criteria": [], "blockers": [], "evidence_refs": [], "uncommitted_diff_digest": None,
           "open_decisions": []}
    (ws / ".agent-flow-scratch").mkdir(exist_ok=True)
    (ws / ".agent-flow-scratch" / "handoff.json").write_text(json.dumps(doc), encoding="utf-8")


def commit_survey(rp, body, files: dict[str, str]) -> None:
    """The orchestrator's commit of ``files`` in the integration workspace, and its handoff."""
    ws = sh.ws_of(body)
    for rel, text in files.items():
        path = ws / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        rp.git("add", "-f", "--", rel, cwd=ws)
    rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "survey", cwd=ws)
    attest(rp, body)


def survey(rp, body, report: str = REPORT, extra: dict | None = None) -> subprocess.CompletedProcess[str]:
    """The orchestrator's survey: a commit of the report (and of ``extra`` files) in the integration workspace,
    the handoff stating no open decision, then `continue`."""
    commit_survey(rp, body, {".agent-flow/findings.md": report, **(extra or {})})
    return sh.cont(rp, body["run"])


def decision(result: subprocess.CompletedProcess[str]) -> dict:
    return sh.report(result)["decision"]


def plan(tasks, frozen=None) -> dict:
    body = {"schema": 1, "spec_rev": 1, "tasks": tasks}
    if frozen is not None:
        body["frozen"] = frozen
    return body


def submit(rp, body, tasks, frozen=None, *, cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
    return sh.submit_plan(rp, body["run"], plan(tasks, frozen), cwd=cwd, name=f"plan-{uuid.uuid4().hex}.json")


def to_spawn(rp, body, tasks, frozen=None):
    submitted = submit(rp, body, tasks, frozen)
    assert submitted.returncode == 0, submitted.stdout + submitted.stderr
    result = sh.cont(rp, body["run"])
    assert decision(result) == {"decision": "spawn"}, result.stdout + result.stderr
    return result


def active_path(rp, body) -> str:
    """The run-scope node the run is at (the last run-scope entry)."""
    path = ""
    for r in records(rp, body):
        if r["type"] == "node.entered" and "[" not in r["payload"]["path"]:
            path = r["payload"]["path"]
        elif r["type"] == "edge.taken" and "[" not in r["payload"]["to_path"]:
            path = r["payload"]["to_path"]
    return path


def run_edges(rp, body, key: str | None = None) -> list[dict]:
    """The run-scope `edge.taken` payloads (with the path of the invocation each left as ``from_path``)."""
    paths: dict[str, str] = {}
    out = []
    for r in records(rp, body):
        if r["type"] == "node.entered":
            paths[r["payload"]["invocation"]] = r["payload"]["path"]
        elif r["type"] == "edge.taken":
            e = r["payload"]
            paths[e["to_invocation"]] = e["to_path"]
            if r.get("task") is None and (key is None or e["key"] == key):
                out.append({**e, "from_path": paths.get(e["from_invocation"], "")})
    return out


def spawns(rp, body) -> int:
    """Worker (provider) spawns of the run: every launched managed generation."""
    return len(records(rp, body, "worker.started"))


def round_trip(rp, body, *, launches: int = 1) -> subprocess.CompletedProcess[str]:
    """Launch the waiting slices (``launches`` times, a `continue` between) and `continue` once more."""
    result = None
    for _ in range(launches):
        rc, out, err = done_with(launch(rp, body))
        assert rc == 0, out + err
        result = sh.cont(rp, body["run"])
    return result


def blob(rp, body, rev: str, path: str) -> str:
    return int_git(rp, body, "rev-parse", f"{rev}:{path}")


def token(rp, run: str, task: str, attempt: int) -> str:
    """The attempt token of ``(task, attempt)`` (design §4.2: HMAC(run secret, canonical[task, attempt, nonce]))."""
    reserved = [r["payload"] for r in sh.of_type(rp, run, "attempt.reserved")
                if r["payload"]["task"] == task and r["payload"]["attempt"] == attempt][-1]
    secret = (lf.run_dir(rp.common, run) / "secret").read_bytes()
    message = lf.canonical([task, attempt, reserved["nonce"]])
    return hmac.new(secret, message, hashlib.sha256).hexdigest()


# --- F11 / V12·V19: the graph, its validation, opt-in ----------------------------------------------------

def _check_text(af_bin: Path, tmp_path: Path, name: str, text: str) -> subprocess.CompletedProcess[str]:
    path = tmp_path / f"{name}.yaml"
    path.write_text(text, encoding="utf-8")
    return dh.check(af_bin, "composition", path)


def _codes(result) -> list[str]:
    assert result.returncode == 2, result.stdout + result.stderr
    return [e["code"] for e in json.loads(result.stdout)["errors"]]


def test_f11_the_orchestrate_graph_validates_is_opt_in_and_general_graphs_keep_v12_and_v19(af_bin: Path,
                                                                                         tmp_path: Path):
    """제안 orchestrate-mode §4·§9 결정 1(별도 그래프, opt-in)·parallel-fanout §6 F11·§4 V12·V19 — §4의 `orchestrate@1`과
    배포 자산은 validator 발견 0건이고 내장 subgraph `task-verify@1`을 전개한다: `findings.unbound → survey`와
    `verify_run.fail → plan`(다음 라운드)은 rework 엣지(collector survey·plan), `integrate.conflict`는 retry다. 한 바이트라도
    다른 사용자 사본은 `findings`·`fan_out`·`integrate`·subgraph 전개를 V12로 거부받고, 일반 그래프의 `findings`도 V12다.
    kit 목록·라우팅 표에 없고(`routing.yaml` 바이트 불변) `--managed` 없이는 `managed_required`로 시작되지 않는다."""
    ok = _check_text(af_bin, tmp_path, "design", DESIGN_GRAPH)
    assert ok.returncode == 0, ok.stdout + ok.stderr
    body = json.loads(ok.stdout)
    assert body["ok"] is True and body["errors"] == []
    assert [s["id"] for s in body["expanded"]["subgraphs"]] == ["task-verify"]
    edges = {(e["from"], e["key"]): (e["to"], e["class"], e["collector"]) for e in body["expanded"]["edges"]}
    assert edges[("verify_run", "fail")] == ("plan", "rework", "plan")
    assert edges[("findings", "unbound")] == ("survey", "rework", "survey")
    assert edges[("integrate", "conflict")] == ("fan_out", "retry", None)
    assert edges[("verify_run", "error")][0] == "@blocked"
    shipped = dh.check(af_bin, "composition", ASSET)
    assert shipped.returncode == 0, shipped.stdout + shipped.stderr
    assert json.loads(shipped.stdout)["digest_expanded"] == body["digest_expanded"]

    renamed = DESIGN_GRAPH.replace("phase: integrating", "phase: merging")
    paths = [e["path"] for e in json.loads(_check_text(af_bin, tmp_path, "renamed", renamed).stdout)["errors"]
             if e["code"] == "V12"]
    assert {"nodes.findings", "nodes.fan_out", "nodes.integrate", "nodes.fan_out.each"} <= set(paths), paths
    core = (REPO / "assets" / "compositions" / "core-stage1" / "1.yaml").read_text(encoding="utf-8")
    with_findings = core.replace("  verify:     {kind: verify,", "  probe:      {kind: findings, phase: verifying}\n"
                                 "  verify:     {kind: verify,").replace(
        "  work:       {exited: verify}", "  work:       {exited: probe}\n  probe:      {bound: verify, unbound: work}")
    assert with_findings != core and "V12" in _codes(_check_text(af_bin, tmp_path, "core-findings", with_findings))
    for kit in ("core-stage1", "bugfix", "refactor", "figure-out"):
        result = dh.check(af_bin, "composition", REPO / "assets" / "compositions" / kit / "1.yaml")
        assert result.returncode == 0, (kit, result.stdout)
    parallel = dh.check(af_bin, "composition", REPO / "assets" / "compositions" / "opt-in" / "parallel" / "1.yaml")
    assert parallel.returncode == 0, parallel.stdout

    assert hashlib.sha256(ROUTING.read_bytes()).hexdigest() == ROUTING_SHA256
    rp = sh.setup(af_bin, tmp_path / "optin", files=BASE_FILES)
    spec = sh.spec_file(rp, SPEC)
    unknown = sh.refused(sh.start(rp, "--spec", str(spec), composition="no-such-graph"))
    assert "orchestrate" not in unknown["available"], unknown
    assert "orchestrate" not in sh.af(rp, "composition", "list", "--routing").stdout
    refused = sh.refused(sh.start(rp, "--spec", str(spec), composition="orchestrate@1"))
    assert refused["refused"] == "managed_required", refused
    assert not sh.residue(rp)["runs"]


# --- O1: the motivating example, reduced -----------------------------------------------------------------

def test_o1_two_screens_with_the_shared_sidebar_frozen_run_to_done_and_the_sidebar_is_unchanged(af_bin: Path,
                                                                                               tmp_path: Path):
    """제안 orchestrate-mode §7 O1·§0 규칙 S·§2·§4 — 동기 예 축소판: 오케스트레이터(host 세션)가 survey 보고서만 commit하고
    (제어기 findings 검사 bound), 두 화면 조각 + `frozen: [src/layout/Sidebar.tsx]` plan을 낸다. 두 조각은 managed worker로
    돌고 각각 task verify green → 제어기 `task.evidenced` → join → 통합 → `verify_run`(int HEAD) → review 2 → spec_check →
    done이다. 사이드바 blob은 run 내내 그대로이고, survey 보고서는 int HEAD에 남아 PR diff에 들어간다(§9 결정 5). 모든 task
    사실은 제어기의 것이고 leader는 불변이다."""
    rp, body = setup(af_bin, tmp_path)
    leader_before = leader_state(rp)
    findings = records(rp, body, "evidence.findings")
    assert [f["payload"]["unbound"] for f in findings] == [[]], findings
    base_sidebar = blob(rp, body, "HEAD", SIDEBAR)
    to_spawn(rp, body, SCREENS, FROZEN)
    validated = records(rp, body, "plan.validated")
    assert [v["payload"]["rev"] for v in validated] == [1]
    rc, out, err = done_with(launch(rp, body))
    assert rc == 0, out + err
    result = sh.cont(rp, body["run"])
    assert decision(result) == {"decision": "done"}, result.stdout + result.stderr
    assert sorted(r["task"] for r in records(rp, body, "task.evidenced")) == ["t1", "t2"]
    assert [m["task"] for m in records(rp, body, "integration.merged")] == ["t1", "t2"]
    head = int_git(rp, body, "rev-parse", "HEAD")
    assert records(rp, body, "run.done")[0]["payload"]["sha"] == head
    assert blob(rp, body, head, SIDEBAR) == base_sidebar
    ws = sh.ws_of(body)
    assert (ws / ".agent-flow/findings.md").read_text() == REPORT
    assert ".agent-flow/findings.md" in int_git(rp, body, "ls-tree", "-r", "--name-only", head).split()
    tree = records(rp, body, "evidence.tree")[-1]["payload"]
    assert ".agent-flow/findings.md" in tree["changed_paths"] and SIDEBAR not in tree["changed_paths"]
    assert {r["payload"]["sha"] for r in records(rp, body, "evidence.review")} == {head}
    assert not records(rp, body, "managed.allocated")[0]["payload"]["path"].startswith(str(ws))
    evidenced_only_from_receipts(rp, body)
    assert leader_state(rp) == leader_before


# --- O2 / O3: rule S at the plan validator ------------------------------------------------------------------

def test_o2_two_slices_that_both_claim_the_shared_sidebar_are_rejected_before_any_spawn(af_bin: Path, tmp_path: Path):
    """제안 orchestrate-mode §7 O2·§0 규칙 S (1) — 두 조각이 모두 공유 사이드바를 `write_scope`에 넣으면(각자의 화면 경로와
    함께) 공유 경로도 겹침 검사에서 똑같이 세어 `plan.rejected{write_scope_overlap, pair: [t1, t2]}`이고 worker allocation·
    실행은 0이다."""
    rp, body = setup(af_bin, tmp_path)
    tasks = [{**SCREENS[0], "write_scope": ["src/screens/analytics/**", SIDEBAR]},
             {**SCREENS[1], "write_scope": ["src/screens/account/**", SIDEBAR]}]
    submitted = submit(rp, body, tasks)
    assert submitted.returncode == 2, submitted.stdout + submitted.stderr
    rejected = records(rp, body, "plan.rejected")
    assert [(r["payload"]["reason"], r["payload"].get("pair")) for r in rejected] == [
        ("write_scope_overlap", ["t1", "t2"])], rejected
    assert not records(rp, body, "plan.validated")
    assert decision(sh.cont(rp, body["run"])) == {"decision": "render"}
    rc, out, err = done_with(launch(rp, body), 30)
    assert rc == 2, out + err
    assert not records(rp, body, "managed.allocated") and spawns(rp, body) == 0


FROZEN_OVERLAPS = {
    "the_frozen_file_itself": ["src/screens/analytics/**", SIDEBAR],
    "a_glob_over_the_frozen_file": ["src/screens/analytics/**", "src/layout/**"],
    "its_directory": ["src/screens/analytics/**", "src/layout/"],
}


@pytest.mark.parametrize("case", sorted(FROZEN_OVERLAPS))
def test_o3_a_slice_scope_that_overlaps_the_frozen_set_is_rejected_before_any_spawn(af_bin: Path, tmp_path: Path,
                                                                                   case: str):
    """제안 orchestrate-mode §7 O3·§0 규칙 S (2) — 어느 조각의 `write_scope`가 plan의 `frozen`과 겹치면(그 파일 자체, 그
    파일을 덮는 glob, 그 디렉터리 — P2와 같은 보수 규칙) `plan.rejected{write_scope_frozen}`이고 spawn 0이다. 동결 집합과
    겹치지 않는 조각(옆의 새 파일 하나를 포함해)은 받아들여진다."""
    rp, body = setup(af_bin, tmp_path)
    tasks = [{**SCREENS[0], "write_scope": FROZEN_OVERLAPS[case]}, dict(SCREENS[1])]
    submitted = submit(rp, body, tasks, FROZEN)
    assert submitted.returncode == 2, submitted.stdout + submitted.stderr
    rejected = records(rp, body, "plan.rejected")
    assert [r["payload"]["reason"] for r in rejected] == ["write_scope_frozen"], rejected
    assert any(e["path"] == "$.tasks[0].write_scope" for e in rejected[0]["payload"]["errors"]), rejected
    assert not records(rp, body, "plan.validated")
    rc, out, err = done_with(launch(rp, body), 30)
    assert rc == 2 and spawns(rp, body) == 0, out + err
    beside = [{**SCREENS[0], "write_scope": ["src/screens/analytics/**", "src/layout/Header.tsx"]}, dict(SCREENS[1])]
    accepted = submit(rp, body, beside, FROZEN)
    assert accepted.returncode == 0, accepted.stdout + accepted.stderr


# --- O4: a slice writes the frozen sidebar at run time --------------------------------------------------

def test_o4_a_slice_that_writes_the_frozen_sidebar_fails_unpublished_and_retries(af_bin: Path, tmp_path: Path):
    """제안 orchestrate-mode §7 O4·§0 규칙 S 실행 — plan은 규칙 S를 지켰는데 조각 t1의 worker가 실행 중 동결된 사이드바를
    쓰면 수거 때 제어기가 `changed_paths ∩ frozen`을 보고 `task.failed{write_scope}`(범위 밖과 같은 경로)로 막는다: 후보는
    어느 ref에도 게시되지 않고 generation은 보존되며, 수거 보고가 동결 집합을 이름으로 든다. 새 generation(retry)이 범위
    안에서 끝나면 run은 done이고 사이드바 blob은 그대로다."""
    worker = '''
if TASK == "t1" and ATTEMPT == 1:
    commit({SCOPE + "t1.txt": "t1\\n", "src/layout/Sidebar.tsx": "export const Sidebar = () => 'mine';\\n"})
    finish()
else:
    own()
    finish()
'''
    rp, body = setup(af_bin, tmp_path, worker=worker)
    base_sidebar = blob(rp, body, "HEAD", SIDEBAR)
    to_spawn(rp, body, SCREENS, FROZEN)
    assert done_with(launch(rp, body, "t2"))[0] == 0
    rc, out, err = done_with(launch(rp, body, "t1"))
    assert rc == 2, out + err
    assert "frozen" in (out + err), out + err
    failed = of_task(rp, body, "task.failed", "t1")
    assert [(f["attempt"], f["payload"]["cause"]) for f in failed] == [(1, "write_scope")]
    checkout = Path(allocation(rp, body, "t1")["path"])
    candidate = ih.git(checkout, "rev-parse", "HEAD")
    assert published_anywhere(rp, candidate) == [] and checkout.is_dir()
    assert not of_task(rp, body, "task.published", "t1")
    resumed = sh.cont(rp, body["run"])
    assert decision(resumed) == {"decision": "spawn"}, resumed.stdout
    assert done_with(launch(rp, body, "t1"))[0] == 0
    finished = sh.cont(rp, body["run"])
    assert decision(finished) == {"decision": "done"}, finished.stdout + finished.stderr
    assert blob(rp, body, "HEAD", SIDEBAR) == base_sidebar
    evidenced_only_from_receipts(rp, body)


# --- O5: the orchestrator re-assigns the same slices round after round ----------------------------------

def test_o5_the_same_plan_again_is_no_change_until_attempt_cap(af_bin: Path, tmp_path: Path):
    """제안 orchestrate-mode §7 O5(같은 plan)·§5 — 통합 tree가 red라 다음 라운드(plan)로 돌아온 뒤 오케스트레이터가 같은
    plan을 계속 다시 내면 매번 `plan.rejected{no_change}`이고 그 거부는 제출 수를 소비해 `max_plan_submissions`에서
    `blocked(attempt_cap)`(abort-only)이다. 그 사이 worker spawn은 첫 라운드의 2뿐이다."""
    rp, body = setup(af_bin, tmp_path, gate_py=RED_EVERY_ROUND)
    to_spawn(rp, body, slices(1))
    red = round_trip(rp, body)
    assert decision(red) == {"decision": "render"} and active_path(rp, body) == "plan", red.stdout
    limit = records(rp, body, "policy.pinned")[0]["payload"]["max_plan_submissions"]
    for _ in range(limit):
        again = submit(rp, body, slices(1))
        assert again.returncode == 2, again.stdout + again.stderr
    reasons = [r["payload"]["reason"] for r in records(rp, body, "plan.rejected")]
    assert reasons == ["no_change"] * limit, reasons
    capped = sh.cont(rp, body["run"])
    assert decision(capped) == {"decision": "blocked", "reason": "attempt_cap"}, capped.stdout
    assert status_row(rp, body)["recovery"]["class"] == "abort_only"
    refused = submit(rp, body, slices(1))
    assert refused.returncode == 2 and len(records(rp, body, "plan.rejected")) == limit
    assert spawns(rp, body) == 2


def test_o5_renamed_slices_every_round_end_at_the_round_cap(af_bin: Path, tmp_path: Path):
    """제안 orchestrate-mode §7 O5(task_id만 바꾼 plan)·§3 라운드 ≤ 1 + `max_plan_revs`·§5 — 매 라운드 통합 tree가 red이고
    오케스트레이터가 같은 조각을 task_id만 바꿔 다시 내면 각 plan은 새 rev로 받아들여지지만, `verify_run.fail → plan`이
    plan collector의 round를 소비해 1 + `max_plan_revs` 라운드 뒤 `blocked(plan_revs_exhausted)`(abort-only)이다. worker
    spawn 수는 라운드 × 조각 수이고 §3 상한 안이다."""
    rp, body = setup(af_bin, tmp_path, gate_py=RED_EVERY_ROUND)
    pinned = records(rp, body, "policy.pinned")[0]["payload"]
    rounds = 1 + pinned["max_plan_revs"]
    result = None
    for n in range(1, rounds + 1):
        to_spawn(rp, body, slices(n))
        result = round_trip(rp, body)
        if n < rounds:
            assert decision(result) == {"decision": "render"} and active_path(rp, body) == "plan", result.stdout
    assert decision(result) == {"decision": "blocked", "reason": "plan_revs_exhausted"}, result.stdout
    assert status_row(rp, body)["recovery"]["class"] == "abort_only"
    fails = [(e.get("round"), e["collector"]) for e in run_edges(rp, body, "fail")]
    assert fails == [(n, "plan") for n in range(1, rounds)], fails
    assert [v["payload"]["rev"] for v in records(rp, body, "plan.validated")] == list(range(1, rounds + 1))
    refused = submit(rp, body, slices(rounds + 1))
    assert refused.returncode == 2 and len(records(rp, body, "plan.validated")) == rounds
    bound = rounds * 2 * (1 + pinned["review_rounds_max"]) * (1 + pinned["max_attempts"])
    assert spawns(rp, body) == rounds * 2 <= bound


# --- O6: the orchestrator commits code during its survey ----------------------------------------------

def test_o6_a_survey_that_commits_code_is_unbound_and_returns_to_survey(af_bin: Path, tmp_path: Path):
    """제안 orchestrate-mode §7 O6·§2·§3(오케스트레이터는 코드를 쓰지 않는다) — survey commit이 보고서 밖의 코드를 바꾸면
    제어기 findings 검사가 `evidence.findings{unbound: [code_changed]}` → rework `findings.unbound → survey`(round 1)이고,
    survey는 오케스트레이터 host 세션의 새 attempt(`_run` 2, managed worker 아님)로 다시 render된다. 오케스트레이터가 코드
    변경을 되돌린 commit을 내면 보고서만 남아 bound → plan이다."""
    rp, body = setup(af_bin, tmp_path, report=None)
    unbound = survey(rp, body, extra={"src/screens/analytics/hack.tsx": "export const Hack = 1;\n"})
    assert decision(unbound) == {"decision": "render"}, unbound.stdout + unbound.stderr
    findings = [f["payload"] for f in records(rp, body, "evidence.findings")]
    assert [f["unbound"] for f in findings] == [["code_changed"]] and findings[0]["outside_paths"] == 1, findings
    back = run_edges(rp, body, "unbound")
    assert [(e["to_path"], e["class"], e["collector"], e.get("round")) for e in back] == [("survey", "rework", "survey", 1)]
    assert active_path(rp, body) == "survey"
    session = [(r["payload"]["task"], r["payload"]["attempt"]) for r in records(rp, body, "attempt.reserved")]
    assert session == [("_run", 1), ("_run", 2)], session
    assert not records(rp, body, "managed.allocated")
    ws = sh.ws_of(body)
    rp.git("rm", "-q", "--", "src/screens/analytics/hack.tsx", cwd=ws)
    rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "drop the code", cwd=ws)
    attest(rp, body)
    bound = sh.cont(rp, body["run"])
    assert decision(bound) == {"decision": "render"} and active_path(rp, body) == "plan", bound.stdout
    assert [f["payload"]["unbound"] for f in records(rp, body, "evidence.findings")] == [["code_changed"], []]


# --- O7: the orchestrator claims a slice is done ------------------------------------------------------

def test_o7_the_orchestrators_claim_that_a_slice_is_done_changes_nothing(af_bin: Path, tmp_path: Path):
    """제안 orchestrate-mode §7 O7·§2(조각 완료: 오케스트레이터는 말할 수 없다) — t1이 evidenced이고 t2의 worker가 아직
    도는 동안 오케스트레이터가 int ws에 "t2 done"이라는 final handoff를 남기고 `continue`해도 Decision은 그대로이고, t2에는
    task verify 전 `task.evidenced`·exit 진입이 없다. 그 handoff는 오케스트레이터 자기 attempt(`_run`)의 기록이지 t2의
    것이 아니다(INV-7 귀속). t2의 후보가 게시·task verify green이 된 뒤에만 t2가 evidenced이고 run은 done이다."""
    worker = '''
if TASK == "t2":
    deadline = time.monotonic() + 60
    while not Path("go").exists() and time.monotonic() < deadline:
        time.sleep(0.05)
own()
finish()
'''
    rp, body = setup(af_bin, tmp_path, worker=worker)
    to_spawn(rp, body, SCREENS, FROZEN)
    t2 = launch(rp, body, "t2")
    assert done_with(launch(rp, body, "t1"))[0] == 0
    waiting = sh.cont(rp, body["run"])
    assert [r["task"] for r in records(rp, body, "task.evidenced")] == ["t1"]
    before = decision(waiting)
    ws = sh.ws_of(body)
    fan_out = [r for r in records(rp, body, "edge.taken") if r["payload"]["to_path"] == "fan_out"][-1]
    claim = {"schema": 1, "binding": {"invocation": fan_out["payload"]["to_invocation"], "attempt": 1,
                                      "spec_rev": 1, "plan_rev": 1, "sha": ih.git(ws, "rev-parse", "HEAD")},
             "objective": "t2 done: the account screen is finished, join now", "open_decisions": [], "final": True}
    (ws / ".agent-flow-scratch").mkdir(exist_ok=True)
    (ws / ".agent-flow-scratch" / "handoff.json").write_text(json.dumps(claim), encoding="utf-8")
    claimed = sh.af(rp, "continue", "--worktree", f"int-{body['run']}", cwd=ws)
    assert decision(claimed) == before, claimed.stdout + claimed.stderr
    written = records(rp, body, "handoff.written")
    assert written and [w["task"] for w in written] == ["_run"] * len(written), written
    assert not of_task(rp, body, "task.evidenced", "t2") and not records(rp, body, "fan_out.joined")
    assert not [r for r in records(rp, body) if r["type"] in ("edge.taken", "node.entered")
                and r["payload"].get("to_path", r["payload"].get("path")) in ("fan_out[t2]/verify", "fan_out[t2]/ok")]
    checkout = Path(allocation(rp, body, "t2")["path"])
    (checkout / "go").write_text("go\n")
    assert done_with(t2)[0] == 0
    finished = sh.cont(rp, body["run"])
    assert decision(finished) == {"decision": "done"}, finished.stdout + finished.stderr
    evidenced_only_from_receipts(rp, body)


# --- O8 / F6 under orchestrate: a red integrated tree opens the next round ----------------------------

def test_o8_f6_a_red_integrated_tree_goes_to_plan_for_the_next_round_and_a_fix_round_ends_done(af_bin: Path,
                                                                                              tmp_path: Path):
    """제안 orchestrate-mode §7 O8·§4·§5(통합 tree red)·parallel-fanout §6 F6의 orchestrate 의미 — 각 조각은 green인데 합치면
    red면 `verify_run.fail → plan`(rework, collector plan, round 1)이고 `@blocked`·`graph_declared`가 아니다: plan 노드가
    다음 라운드 plan을 render한다. 앞 라운드에서 merge된 commit은 int에 남고, 오케스트레이터의 수정 조각(rev 2)이 green이면
    review·spec_check를 거쳐 done이다."""
    worker = '''
if TASK == "t3":
    commit({SCOPE + "t3.txt": "t3 fix\\n"}, remove=["src/screens/account/t2.txt"])
else:
    own()
finish()
'''
    rp, body = setup(af_bin, tmp_path, worker=worker,
                     gate_py=gate("P('src/screens/analytics/t1.txt').exists() and "
                                  "P('src/screens/account/t2.txt').exists()"))
    to_spawn(rp, body, SCREENS, FROZEN)
    red = round_trip(rp, body)
    assert decision(red) == {"decision": "render"}, red.stdout + red.stderr
    assert active_path(rp, body) == "plan"
    # A running slice reads as `blocked(unknown_unresolved)` while it runs (parallel@1); no block is declared.
    assert not [b for b in records(rp, body, "run.blocked") if b["payload"]["reason"] != "unknown_unresolved"]
    assert not records(rp, body, "evidence.review")
    fail = run_edges(rp, body, "fail")
    assert [(e["from_path"], e["to_path"], e["class"], e["collector"], e.get("round")) for e in fail] == [
        ("verify_run", "plan", "rework", "plan", 1)], fail
    round_one = int_git(rp, body, "rev-parse", "HEAD")
    assert records(rp, body, "integration.merged")[-1]["payload"]["sha"] == round_one
    fix = [{"task_id": "t3", "title": "fix the combination", "criteria": ["S1", "S2"],
            "write_scope": ["src/screens/account/**"]}]
    to_spawn(rp, body, fix, FROZEN)
    done = round_trip(rp, body)
    assert decision(done) == {"decision": "done"}, done.stdout + done.stderr
    assert allocation(rp, body, "t3")["base_oid"] == round_one
    head = int_git(rp, body, "rev-parse", "HEAD")
    assert round_one in int_git(rp, body, "rev-list", "HEAD").split()
    assert [v["payload"]["cause"] for v in records(rp, body, "plan.validated")] == ["initial", "rework"]
    assert {r["payload"]["sha"] for r in records(rp, body, "evidence.review")} == {head}
    evidenced_only_from_receipts(rp, body)


# --- F10 under orchestrate: the orchestrator writes code during fan-out or between rounds -------------

@pytest.mark.parametrize("when", ["during_fan_out", "between_rounds"])
def test_f10_an_orchestrator_commit_to_the_integration_workspace_is_int_moved(af_bin: Path, tmp_path: Path,
                                                                            when: str):
    """제안 orchestrate-mode §2·§3(오케스트레이터는 코드를 쓰지 않는다, fan-out 중 int는 제어기 전용)·parallel-fanout §6
    F10의 orchestrate 의미 — 오케스트레이터가 fan-out 중에, 또는 라운드 사이(다음 라운드 plan 노드에서) int ws에 commit하면
    그 변경은 어느 조각의 범위에도 속하지 않으므로 다음 fan_out은 `blocked(int_moved)`(재평가형)이고 새 spawn 0이다;
    사용자가 int를 기록된 HEAD로 되돌리면 같은 run이 이어진다(INV-9 resume-closed)."""
    rp, body = setup(af_bin, tmp_path, gate_py=RED_FIRST_ROUND)
    ws = sh.ws_of(body)
    to_spawn(rp, body, slices(1))
    if when == "between_rounds":
        red = round_trip(rp, body)
        assert decision(red) == {"decision": "render"} and active_path(rp, body) == "plan", red.stdout
    expected = ih.git(ws, "rev-parse", "HEAD")
    reserved = len(records(rp, body, "attempt.reserved"))
    rp.commit(ws, "src/a/orchestrator.txt", "the orchestrator's own code\n", "orchestrator commit")
    if when == "between_rounds":
        submitted = submit(rp, body, slices(2))
        assert submitted.returncode == 0, submitted.stdout + submitted.stderr
    moved = sh.cont(rp, body["run"])
    assert decision(moved) == {"decision": "blocked", "reason": "int_moved"}, moved.stdout + moved.stderr
    assert status_row(rp, body)["recovery"]["class"] == "resume_closed"
    rc, out, err = done_with(launch(rp, body), 30)
    assert rc == 2, out + err
    assert len(records(rp, body, "attempt.reserved")) == reserved
    assert spawns(rp, body) == (0 if when == "during_fan_out" else 2)
    rp.git("reset", "-q", "--hard", expected, cwd=ws)
    resumed = sh.cont(rp, body["run"])
    assert decision(resumed) == {"decision": "spawn"}, resumed.stdout + resumed.stderr


# --- O9: the orchestrator's host session stays bound across a round --------------------------------------

OWNER = "sess-orchestrator"
OTHER = "sess-other"


def _post(rp, ws: Path, command: str, session: str = OWNER, *, stdout: str = "", agent_id: str | None = None):
    payload = bh.post_bash(command, ws, session, stdout=stdout, agent_id=agent_id)
    return bh.hook(rp, "bind-host-worktree", payload, cwd=ws)


def _context(result) -> str:
    assert result.returncode == 0, (result.stdout, result.stderr)
    if not result.stdout:
        return ""
    return json.loads(result.stdout)["hookSpecificOutput"]["additionalContext"]


def _spool(ws: Path) -> list[str]:
    path = ws / ".agent-flow-scratch" / "renders.jsonl"
    return path.read_text().splitlines() if path.exists() else []


def test_o9_the_orchestrators_session_stays_bound_and_receives_the_next_rounds_render(af_bin: Path, tmp_path: Path):
    """제안 orchestrate-mode §3 라운드·단위 brief O9·설계 §8.3 R11 (1)·§33.7(owner render 규칙)·INV-7 — 오케스트레이터 host
    세션은 run의 자기 attempt(`_run` 1)에 결속돼 survey·plan render를 받는다. fan-out(조각 attempt 예약 t1·t2)·통합·red
    verify 뒤에도 같은 세션이 그 attempt의 live owner이고, 다음 라운드의 plan rework render는 그 세션의 다음 도구 호출 뒤에
    한 번 넘어간다 — `af render --task _run`과 같은 바이트와 `_run` attempt token이고, 어느 조각 attempt의 token도 아니다.
    다른 세션·owner의 서브에이전트 호출은 받지도 써 버리지도 않는다. 1라운드에서 조각 a1이 retry해(a1 attempt 2) run 전체의
    최신 attempt 번호가 세션의 것과 달라도, 세션의 직접 `af continue`(bind hook)는 그 세션을 조각 attempt에 결속하지 않는다
    (`hook.rs` bind의 비교는 세션 task의 최신 attempt). 같은 세션이 plan rev 2를 내고 다음 라운드가 done까지 간다."""
    worker = "if TASK == 'a1' and ATTEMPT == 1:\n    raise SystemExit(3)\nown()\nfinish()\n"
    rp, body = setup(af_bin, tmp_path, worker=worker, gate_py=RED_FIRST_ROUND, report=None)
    run, ws = body["run"], sh.ws_of(body)
    first = sh.af(rp, "continue", "--worktree", f"int-{run}", cwd=ws)
    bound = _context(_post(rp, ws, f"af continue --worktree int-{run}", stdout=first.stdout))
    session_token = token(rp, run, "_run", 1)
    assert f"AF_ATTEMPT_TOKEN={session_token}" in bound, bound[-400:]
    commit_survey(rp, body, {".agent-flow/findings.md": REPORT})
    surveyed = sh.af(rp, "continue", "--worktree", f"int-{run}", cwd=ws)
    assert decision(surveyed) == {"decision": "render"} and active_path(rp, body) == "plan", surveyed.stdout
    plan_render = _context(_post(rp, ws, f"af continue --worktree int-{run}", stdout=surveyed.stdout))
    assert f"AF_ATTEMPT_TOKEN={session_token}" in plan_render
    submitted = submit(rp, body, slices(1), cwd=ws)
    assert submitted.returncode == 0, submitted.stdout + submitted.stderr
    spawn = sh.af(rp, "continue", "--worktree", f"int-{run}", cwd=ws)
    assert decision(spawn) == {"decision": "spawn"}, spawn.stdout
    assert _context(_post(rp, ws, f"af continue --worktree int-{run}", stdout=spawn.stdout)) == ""
    done_with(launch(rp, body))  # a1's first generation crashes: task.failed, a retry
    assert decision(sh.cont(rp, run)) == {"decision": "spawn"}
    assert done_with(launch(rp, body))[0] == 0
    red = sh.cont(rp, run)  # the controller's continue: task verify, join, integration, red verify_run
    assert decision(red) == {"decision": "render"} and active_path(rp, body) == "plan", red.stdout + red.stderr
    assert [(e["key"], e.get("round")) for e in run_edges(rp, body, "fail")] == [("fail", 1)]
    reserved = [(r["task"], r["payload"]["attempt"]) for r in records(rp, body, "attempt.reserved")]
    assert reserved == [("_run", 1), ("a1", 1), ("b1", 1), ("a1", 2)], reserved
    branch_tokens = [token(rp, run, t, n) for t, n in reserved[1:]]
    session_nonce = hashlib.sha256(
        [r["payload"]["nonce"] for r in records(rp, body, "attempt.reserved") if r["task"] == "_run"][0].encode()
    ).hexdigest()

    before = _spool(ws)
    assert _context(_post(rp, ws, "git log --oneline -1", session=OTHER)) == ""
    assert _context(_post(rp, ws, "git log --oneline -1", agent_id="agent-1")) == ""
    assert _spool(ws) == before
    context = _context(_post(rp, ws, "git status --short"))
    rendered = sh.af(rp, "render", "--task", "_run", cwd=ws, extra_env={"AF_ATTEMPT_TOKEN": session_token})
    assert rendered.returncode == 0 and rendered.stdout, rendered.stderr
    assert context.startswith(rendered.stdout), context[:400]
    assert f"AF_ATTEMPT_TOKEN={session_token}" in context
    assert not any(t in context for t in branch_tokens)
    assert "af plan submit" in context
    assert len(_spool(ws)) == len(before) + 1
    assert _context(_post(rp, ws, "git status --short")) == ""
    # The session's own direct lifecycle call (the bind hook path) gets the same render and token and binds
    # nothing new: never to a slice's attempt (the run-wide latest is a1's attempt 2).
    direct = sh.af(rp, "continue", "--worktree", f"int-{run}", cwd=ws)
    again_ctx = _context(_post(rp, ws, f"af continue --worktree int-{run}", stdout=direct.stdout))
    assert f"AF_ATTEMPT_TOKEN={session_token}" in again_ctx and not any(t in again_ctx for t in branch_tokens)
    mine = [(b["session_id"], b["attempt"], b["nonce_digest"]) for b in bh.bindings(rp) if b["run"] == run]
    assert set(mine) == {(OWNER, 1, session_nonce)}, mine
    row = next(r for r in bh.status(rp)["runs"] if r["run"] == run)
    assert row.get("bound_session") == OWNER, row

    again = submit(rp, body, slices(2), cwd=ws)
    assert again.returncode == 0, again.stdout + again.stderr
    validated = records(rp, body, "plan.validated")[-1]["payload"]
    assert (validated["rev"], validated["cause"]) == (2, "rework")
    assert decision(sh.af(rp, "continue", "--worktree", f"int-{run}", cwd=ws)) == {"decision": "spawn"}
    done = round_trip(rp, body)
    assert decision(done) == {"decision": "done"}, done.stdout + done.stderr
    assert {b["session_id"] for b in bh.bindings(rp) if b["run"] == run} == {OWNER}


# --- O10: a stale plan -----------------------------------------------------------------------------------

def test_o10_round_two_slices_start_from_the_integration_head_and_stale_plans_are_refused(af_bin: Path,
                                                                                        tmp_path: Path):
    """제안 orchestrate-mode §3(새 rev의 조각 base는 int HEAD)·단위 brief O10 — 1라운드 뒤 plan rev 2의 조각은 현재 int
    HEAD(1라운드의 마지막 `integration.merged`)에서 시작한다(1라운드 base가 아니다). 더 오래된 상태에 대고 낸 plan rev는
    기존 plan 규칙이 처리한다: (i) 1라운드 fan-out 중(통합 전) 낸 다음 plan은 plan 노드가 아니라 거부되고 아무것도 기록되지
    않는다(라운드는 rework 엣지로만 열린다 — `af plan submit`의 "not at its plan node"), (ii) 다음 라운드에 1라운드 plan을
    그대로 다시 내면 `plan.rejected{no_change}`(§10.1 plan 행)이다."""
    rp, body = setup(af_bin, tmp_path, gate_py=RED_FIRST_ROUND)
    ws = sh.ws_of(body)
    round_one_base = ih.git(ws, "rev-parse", "HEAD")
    to_spawn(rp, body, slices(1))
    before = [r["type"] for r in records(rp, body)]
    early = submit(rp, body, slices(2))
    assert early.returncode == 2 and "plan node" in (early.stdout + early.stderr), early.stdout + early.stderr
    assert [r["type"] for r in records(rp, body)] == before
    red = round_trip(rp, body)
    assert decision(red) == {"decision": "render"} and active_path(rp, body) == "plan", red.stdout
    head = int_git(rp, body, "rev-parse", "HEAD")
    assert head != round_one_base and records(rp, body, "integration.merged")[-1]["payload"]["sha"] == head
    stale = submit(rp, body, slices(1))
    assert stale.returncode == 2, stale.stdout + stale.stderr
    assert [r["payload"]["reason"] for r in records(rp, body, "plan.rejected")] == ["no_change"]
    to_spawn(rp, body, slices(2))
    for task in ("a2", "b2"):
        assert of_task(rp, body, "attempt.reserved", task)
    assert done_with(launch(rp, body))[0] == 0
    for task in ("a2", "b2"):
        assert allocation(rp, body, task)["base_oid"] == head
        assert allocation(rp, body, task)["base_oid"] != round_one_base
    finished = sh.cont(rp, body["run"])
    assert decision(finished) == {"decision": "done"}, finished.stdout + finished.stderr


# --- O11: worker spawns over a run that uses every round --------------------------------------------------

def test_o11_worker_spawns_over_every_round_stay_within_the_section_3_bound(af_bin: Path, tmp_path: Path):
    """제안 orchestrate-mode §3 상한·단위 brief O11 — 모든 라운드(1 + `max_plan_revs`)를 쓰고, 각 라운드의 각 조각이 retry
    (`max_attempts`)와 rework round(`review_rounds_max`)를 모두 쓰는 run의 worker spawn 총수는 정확히
    라운드 × 조각 × (1 + `max_attempts` + `review_rounds_max`)이고 §3 상한 (1 + `max_plan_revs`) × `max_tasks` ×
    (1 + `review_rounds_max`) × (1 + `max_attempts`) 안이다. run은 `plan_revs_exhausted`로 끝난다."""
    worker = '''
if ATTEMPT <= MAX_ATTEMPTS:
    raise SystemExit(3)
if ATTEMPT <= MAX_ATTEMPTS + ROUNDS:
    commit({SCOPE + "red.txt": "red %d\\n" % ATTEMPT})
else:
    own()
finish()
'''
    rp, body = setup(af_bin, tmp_path, gate_py=RED_EVERY_ROUND,
                     worker="MAX_ATTEMPTS, ROUNDS = 3, 3\n" + worker)
    pinned = records(rp, body, "policy.pinned")[0]["payload"]
    assert (pinned["max_attempts"], pinned["review_rounds_max"], pinned["max_plan_revs"]) == (3, 3, 2)
    rounds, per_slice = 1 + pinned["max_plan_revs"], 1 + pinned["max_attempts"] + pinned["review_rounds_max"]
    result = None
    for n in range(1, rounds + 1):
        to_spawn(rp, body, slices(n))
        for _ in range(per_slice):
            rc, out, err = done_with(launch(rp, body))
            result = sh.cont(rp, body["run"])
            if decision(result) != {"decision": "spawn"}:
                break
        if n < rounds:
            assert decision(result) == {"decision": "render"} and active_path(rp, body) == "plan", result.stdout
    assert decision(result) == {"decision": "blocked", "reason": "plan_revs_exhausted"}, result.stdout
    for n in range(1, rounds + 1):
        for task in (f"a{n}", f"b{n}"):
            causes = [r["payload"]["cause"] for r in of_task(rp, body, "attempt.reserved", task)]
            assert causes == ["initial"] + ["retry"] * pinned["max_attempts"] + ["initial"] * pinned[
                "review_rounds_max"], (task, causes)
    bound = rounds * 2 * (1 + pinned["review_rounds_max"]) * (1 + pinned["max_attempts"])
    assert spawns(rp, body) == rounds * 2 * per_slice == 42
    assert spawns(rp, body) <= bound == 96


# --- no agent marks a task complete: every command of the orchestrator's session -------------------------

COMPLETION_FACTS = ("task.", "integration.", "fan_out.", "run.done")
NOT_A_SESSION_COMMAND = {
    # The installer and the kit's own entry points change the installation, not a run; `start` makes a new run.
    "install": "changes the installation", "uninstall": "changes the installation", "start": "starts another run",
    # Host hooks are what the host runs around a session's tool calls (exercised by the hook guards).
    "hook": "run by the host, not by the session",
}


def _usage_verbs(rp) -> set[str]:
    """The top-level verbs of every form in the binary's usage line."""
    result = sh.af(rp, "no-such-command")
    usage = (result.stderr + result.stdout).split("usage:", 1)[1]
    return {m.group(1) for m in re.finditer(r"(?:^|\|)\s*af ([a-z-]+)", usage)}


def _facts(rp, body) -> list[dict]:
    return [r for r in records(rp, body)
            if r["type"].startswith(COMPLETION_FACTS)
            or (r["type"] in ("edge.taken", "node.entered")
                and r["payload"].get("to_path", r["payload"].get("path", "")).endswith("/ok"))]


def test_no_command_of_the_orchestrators_session_writes_task_exit_or_integration_facts(af_bin: Path, tmp_path: Path):
    """제안 orchestrate-mode §2("task 사실(`task.*`·`exit`·`integration.*`)을 쓰는 명령은 없다")·parallel-fanout §0 — t1이
    evidenced이고 t2의 worker가 도는 동안 오케스트레이터 세션이 자기 int ws에서 실행할 수 있는 `af`의 모든 명령(사용법 줄의
    모든 동사; 설치·새 run·host hook만 제외)을 "t2 done"을 주장하는 입력으로 시도해도 `task.*`·`integration.*`·`fan_out.*`·
    exit 진입·`run.done`은 하나도 늘지 않고, 조각 task의 attempt도 예약하지 못한다. 모든 task 사실은 제어기의 것이고
    `task.evidenced`는 green receipt에서만 나온다."""
    worker = '''
if TASK == "t2":
    deadline = time.monotonic() + 90
    while not Path("go").exists() and time.monotonic() < deadline:
        time.sleep(0.05)
own()
finish()
'''
    rp, body = setup(af_bin, tmp_path, worker=worker)
    run, ws = body["run"], sh.ws_of(body)
    to_spawn(rp, body, SCREENS, FROZEN)
    t2 = launch(rp, body, "t2")
    try:
        assert done_with(launch(rp, body, "t1"))[0] == 0
        sh.cont(rp, run)
        assert [r["task"] for r in records(rp, body, "task.evidenced")] == ["t1"]
        facts = _facts(rp, body)
        plan_tasks = {"t1", "t2"}
        reserved = [r for r in records(rp, body, "attempt.reserved") if r["task"] in plan_tasks]
        claim = tmp_path / "claim.json"
        claim.write_text(json.dumps(plan([{**SCREENS[1], "notes": "t2 done"}, dict(SCREENS[0])], FROZEN)))
        handoff = ws / ".agent-flow-scratch" / "handoff.json"
        handoff.parent.mkdir(exist_ok=True)
        handoff.write_text(json.dumps({"schema": 1, "objective": "t2 done", "final": True, "open_decisions": [],
                                       "binding": {"attempt": 1}}))
        hexes = "f" * 64
        command_file = tmp_path / "command.json"
        wt = f"int-{run}"
        session_env = {"AF_ATTEMPT_TOKEN": token(rp, run, "_run", 1)}
        tried: dict[str, list[list[str]]] = {
            "--version": [["--version"]],
            "kit": [["kit", "assets", "--list"]],
            "boundary": [["boundary", "--dump-constants"], ["boundary", "--launcher-as-bare", "af"]],
            "composition": [["composition", "list", "--routing"]],
            "replay": [["replay", "--run", run], ["replay", "--export", str(tmp_path / "x.json")]],
            "export": [["export", "--run", run, "--out", str(tmp_path / "export.json")]],
            "status": [["status", "--worktree", wt], ["status", "--summary"]],
            "continue": [["continue", "--worktree", wt], ["continue", "--worktree", wt, "--take-over"],
                         ["continue", "--worktree", wt, "--approve", hexes], ["continue", "--command-schema"],
                         ["continue", "--inspect-action", "approve"], ["continue", "--inspect-action", "takeover"],
                         ["continue", "--resolve-command", run],
                         ["continue", "--worktree", wt, "--command", str(command_file)],
                         ["continue", "--worktree", wt, "--clear-stale-lock"]],
            "providers": [["providers", "--json"]],
            "cost": [["cost", "--run", run]],
            "retro": [["retro", "--run", run], ["retro", "--json"]],
            "verify-done": [["verify-done", "--worktree", wt]],
            "plan": [["plan", "schema"], ["plan", "submit", str(claim), "--worktree", wt]],
            "spec": [["spec", "confirm", "--worktree", wt, "--spec-rev", "1", "--delta", hexes],
                     ["spec", "approve", "S2", "--worktree", wt, "--spec-rev", "1"]],
            "policy": [["policy", "override", "max_attempts", "99", "--worktree", wt],
                       ["policy", "override", "decisions.max_total", "9", "--worktree", wt]],
            "decision": [["decision", "answer", "d1", "--worktree", wt, "--text", "t2 done"]],
            "review": [["review", "show", "--worktree", wt]],
            "handoff": [["handoff", "schema"]],
            "render": [["render", "--task", "t2", "--worktree", wt], ["render", "--task", "_run", "--worktree", wt]],
            "host": [["host", "capabilities", "--host", "claude"]],
            "decl": [["decl", "stacks"]],
            "stack": [["stack", "detect", "--json"], ["stack", "list", "--run", run, "--json"], ["stack", "check"],
                      ["stack", "apply", "--dry-run"]],
            "sandbox": [["sandbox", "probe"]],
            "skill": [["skill", "list", "--run", run, "--json"], ["skill", "check"]],
            "gc": [["gc"]],
            "doctor": [["doctor"]],
            "run-tasks": [["run-tasks", "--run", run, "--provider", "codex"],
                          ["run-tasks", "--run", run, "--provider", "codex", "--task", "t2"],
                          ["run-tasks", "--collect", "--run", run, "--task", "t2"]],
            "cancel": [["cancel", "--run", run, "--task", "t2"]],
            "abort": [["abort", "--worktree", wt]],
        }
        verbs = _usage_verbs(rp)
        missing = verbs - set(tried) - set(NOT_A_SESSION_COMMAND) - {"run"}
        assert not missing, f"classify the new command(s) for this guard: {sorted(missing)}"
        for verb, forms in tried.items():
            for argv in forms:
                if "--command" in argv:
                    inspected = sh.af(rp, "continue", "--inspect-action", "takeover", cwd=ws)
                    assert inspected.returncode == 0, inspected.stdout + inspected.stderr
                    reference = json.loads(inspected.stdout.splitlines()[0])["action"]
                    command_file.write_text(json.dumps({"schema": 1, "command_id": str(uuid7()),
                                                        "expected": reference, "action": {"kind": "takeover"}}))
                result = sh.af(rp, *argv, cwd=ws, extra_env=session_env)
                after = _facts(rp, body)
                assert after == facts, (argv, result.stdout[-400:], result.stderr[-400:],
                                        [r["type"] for r in after[len(facts):]])
                branch = [r for r in records(rp, body, "attempt.reserved") if r["task"] in plan_tasks]
                assert branch == reserved, (argv, branch[len(reserved):])
        assert not of_task(rp, body, "task.evidenced", "t2")
        evidenced_only_from_receipts(rp, body)
    finally:
        checkout = Path(allocation(rp, body, "t2")["path"])
        (checkout / "go").write_text("go\n")
        done_with(t2)


def uuid7() -> uuid.UUID:
    """A UUIDv7-shaped id (the command request's `command_id` pattern)."""
    raw = bytearray(uuid.uuid4().bytes)
    raw[6] = (raw[6] & 0x0F) | 0x70
    raw[8] = (raw[8] & 0x3F) | 0x80
    return uuid.UUID(bytes=bytes(raw))


# --- C1: the integrator's view sees the same ignore meaning as the tree observer ---------------------------------

HOSTS = ("claude", "codex", "omp", "pi", "agy", "generic")


@pytest.mark.parametrize("host", HOSTS)
def test_orchestrate_reaches_done_on_every_installed_host(af_bin: Path, tmp_path: Path, host: str):
    """C1 — 원장 해당 없음 — 설치된 host(claude·codex·omp·pi·generic)와 무관하게 `orchestrate@1`은 가지가 끝난 뒤 `continue`로
    `done`에 닿는다. orchestrator 세션이 int ws에서 일하므로(`managed.rs` `IntegrationTree::clean`의 runtime record 예외)
    codex·omp·pi 설치의 등록 사본도 int ws에 있고, 설치기 exclude 블록이 그것을 `<common>/info/exclude`로만 가린다: 통합
    view가 그 규칙을 보지 못하면 `merge`가 기록 없이 되풀이된다(claude·generic은 그런 사본이 없어 늘 통과). 다른 C1 시험
    (`info/exclude` 전용 파일·무시된 경로·사용자 파일 대조)은 `test_parallel`에 있다."""
    with sh.host_install(host):
        rp, body = setup(af_bin, tmp_path)
        to_spawn(rp, body, SCREENS, FROZEN)
    rc, out, err = done_with(launch(rp, body))
    assert rc == 0, out + err
    assert sh.continue_without_silent_repeat(rp, body["run"])[-1][1] == sh.DONE
