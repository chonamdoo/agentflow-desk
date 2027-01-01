"""Command dispatch guards (design §6, packaging r1 §5.1 (1) `agent-flow-kit <dir>` shorthand, #200).

Also the sandbox process-lifecycle guards (design §9, §20.2 PR 8): timeouts,
descendant kill and reaping under ``af sandbox exec``.
"""

from __future__ import annotations

import json
import re
import subprocess
import sys
import time
from pathlib import Path

import pytest

import install_helpers as ih
from sandbox_helpers import Layout, base_env, exec_args, installed_layout, sandbox_exec, shell


@pytest.fixture
def home(tmp_path: Path) -> Path:
    path = tmp_path / "home"
    path.mkdir()
    return path


def test_known_subcommand_is_never_shadowed_by_a_directory(af_bin: Path, tmp_path: Path, home: Path):
    """원장 #200 — 유지(`agent-flow-kit <dir>`는 같은 installer flag schema의 install이고, 알려진 subcommand는 동명 디렉터리에 가려지지 않는다)."""
    leader = ih.make_repo(tmp_path / "leader")
    for name in ("status", "install", "continue", "kit", "replay", "hook", "start", "abort", "doctor"):
        (leader / name).mkdir()
    before = ih.tree_state(leader)
    result = ih.run(af_bin, "status", cwd=leader, home=home)
    assert result.returncode == 0, result.stderr
    assert json.loads(result.stdout)["install"]["state"] == "missing"
    assert ih.tree_state(leader) == before
    for word in ("start", "abort"):
        shadow = ih.run(af_bin, word, cwd=leader, home=home)
        assert shadow.returncode == 2 and shadow.stdout == "", word
        assert ih.tree_state(leader) == before, word
    # `doctor` (1b, §32.x feat/1b-host-conformance) runs as itself: a read-only report, no install.
    doctor = ih.run(af_bin, "doctor", cwd=leader, home=home)
    assert doctor.returncode == 1 and json.loads(doctor.stdout)["doctor"]["installed"] is False
    assert ih.tree_state(leader) == before

    project = ih.make_repo(tmp_path / "project")
    result = ih.run(af_bin, str(project), cwd=tmp_path, home=home)
    assert result.returncode == 0, result.stderr
    assert (project / ".agent-flow").is_dir()
    other = ih.make_repo(tmp_path / "other")
    result = ih.run(af_bin, ".", "--profile", "python", cwd=other, home=home)
    assert result.returncode == 0, result.stderr
    assert ih.kit_json(other)["profile"]["selected"] == "python"
    flagged = ih.run(af_bin, str(project), "--bogus", cwd=tmp_path, home=home)
    assert flagged.returncode == 2 and "--bogus" in flagged.stderr


def test_the_home_directory_and_filesystem_root_are_refused_as_projects(af_bin: Path, home: Path):
    """원장 #200 — 유지(home·파일시스템 루트는 프로젝트로 거부된다 — 디렉터리 지름길에서도)."""
    ih.git(home, "init", "-q", "-b", "main")
    for target, cwd in ((str(home), home), (".", home), ("/", home)):
        result = ih.run(af_bin, target, cwd=cwd, home=home)
        assert result.returncode == 2, target
    assert not (home / ".agent-flow").exists() and not (home / ".git" / "agent-flow").exists()


def test_install_is_not_lifecycle_exempt_and_verbs_stay_four(run_af):
    """원장 해당 없음 — 설계 §6: `install`·`hook`·`uninstall`·`doctor`는 lifecycle 면제 밖, 면제 동사는 4개 그대로."""
    constants = json.loads(run_af("boundary", "--dump-constants").stdout)
    assert constants["lifecycle_exempt"] == ["continue", "run", "start", "status"]
    for verb in ("install", "hook", "uninstall", "doctor", "plan", "handoff"):
        assert verb not in constants["lifecycle_exempt"]


# --- recovery commands and own-abort under the hooks (PR 5) --------------------------

import boundary_helpers as bh  # noqa: E402
import ledger_fixture as lf  # noqa: E402

# Every `blocked` reason of design §6 (1a: 32), with the detail its payload needs.
BLOCKED = {
    "budget": {}, "budget_unknown": {}, "timeout": {}, "unknown_unresolved": {}, "schema_ahead": {},
    "bundle_invalid": {}, "io": {}, "ledger_corrupt": {}, "drift_unmeasured": {}, "review_cap": {},
    "review_unavailable": {}, "plan_revs_exhausted": {}, "gate_unavailable": {},
    "leader_head_drift": {"kind": "non_ff"}, "leader_status_drift": {}, "repo_metadata_tampered": {},
    "hook_integrity": {}, "claim_missing": {}, "cross_repo_scope": {}, "attempt_cap": {}, "rework_cap": {},
    "graph_fuel": {}, "graph_declared": {"node": "verify_run", "key": "fail"},
    "approval_unavailable": {}, "done_unmet": {"missing": ["S1"]}, "verify_invalid": {}, "revision_cap": {},
    "render_overflow": {"sections": ["P3"], "est_tokens": 9000, "max": 8000},
    "provider_unavailable": {"category": "overloaded", "retry_after": None, "exhausted": True},
    "schema_error_cap": {"count": 11, "max": 10}, "exec_unavailable": {}, "ci_repair_cap": {},
}


def test_recovery_command_passes_in_every_blocked_state(af_bin: Path, tmp_path: Path):
    """원장 #87 — 유지(복구 명령(`status`·`continue`·`abort`)은 어떤 blocked·검증 실패 상태에서도 hook과 CLI를 통과하고, 셸 문자열로 write를 사전 판정하는 방식을 되살리지 않는다).

    원장 #88 — 유지(경계 재강화가 정상 작업·복구 명령을 막는 풀 수 없는 데드락을 만들지 않는다).
    원장 #89 — 유지(경계 위반 감지가 풀 수 없는 마커로 resume·복구를 막지 않는다 — leader drift 중에도 통과).
    설계 §4.3 INV-9·§33(2026-10-28): 어떤 blocked 상태도 에이전트에게 단계 완료 파일을 쓰라고 요구하지 않는다 — `status_json.required_artifact`는 항상 `null`이고 `next_command`는 `af` 동사다(v1 `implement.md` 미결속 세션 교착의 재발 방지).
    """
    rp = bh.setup_repo(af_bin, tmp_path)
    assert len(BLOCKED) == 32
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    base = list(a.records)
    (rp.leader / "drift.txt").write_text("the user edits the leader\n")
    states = [(reason, [*base, lf.run_blocked(reason, **detail)]) for reason, detail in sorted(BLOCKED.items())]
    for reason, records in [*states, ("damaged", None)]:
        if records is None:
            ledger = lf.run_dir(rp.common, a.run) / "ledger.jsonl"
            ledger.write_bytes(ledger.read_bytes()[:-20])
        else:
            lf.write_run(rp.common, a.run, records)
        for command, cwd in (("af status", a.path), ("af status", rp.leader), (f"af continue --run {a.run}", a.path),
                             (f"af continue --run {a.run}", rp.leader), (f"{rp.binary} abort --run {a.run}", a.path)):
            assert bh.allowed(rp, bh.pre_bash(command, cwd)), (reason, command, cwd)
            assert bh.tripwire(rp, command, cwd).returncode == 0, (reason, command)
            assert bh.allowed(rp, bh.pre_bash(command, cwd, "sess-other")), (reason, command, cwd)
        assert bh.af(rp, "status", cwd=a.path).returncode == 0, reason
        cont = bh.af(rp, "continue", "--run", a.run, cwd=a.path)
        assert cont.returncode in (0, 2) and "installation" not in cont.stderr, (reason, cont.stderr)
        # No state asks the agent to write a stage file (v1 `implement.md`
        # under `.agent-flow/runs/` was unwritable for an unbound session and
        # left the run with zero ways out, INV-9): progress is an `af` verb.
        line = next((l for l in cont.stdout.splitlines() if l.startswith("status_json: ")), None)
        if line is not None:
            status = json.loads(line[len("status_json: "):])
            assert status["required_artifact"] is None, (reason, status)
            assert status["next_command"] is None or status["next_command"].startswith("af "), (reason, status)
    assert bh.af(rp, "abort", "--run", a.run, cwd=a.path).returncode == 0


def test_bound_own_abort_recovers_only_its_run(af_bin: Path, tmp_path: Path):
    """원장 #371 — 유지(bound 세션이 설치 launcher로 부른 자기 `abort`는 leader drift 중에도 hook을 통과하고 그 run만 닫는다; 다른 run을 가리키는 abort는 hook·CLI 모두 거절, sibling run은 그대로)."""
    rp = bh.setup_repo(af_bin, tmp_path)
    a = bh.make_run(rp, 1)
    b = bh.make_run(rp, 2)
    bh.ok_bind(rp, a, "sess-A")
    bh.ok_bind(rp, b, "sess-B")
    (rp.leader / "drift.txt").write_text("leader drifted\n")
    own = f"{rp.binary} abort --run {a.run}"
    assert bh.allowed(rp, bh.pre_bash(own, a.path, "sess-A"))
    assert bh.tripwire(rp, own, a.path, "sess-A").returncode == 0
    bh.blocked(rp, bh.pre_bash(f"{rp.binary} abort --run {b.run}", a.path, "sess-A"), "protected_path_literal")
    before = bh.ledger_bytes(rp, b)
    foreign = bh.af(rp, "abort", "--run", b.run, cwd=a.path)
    assert foreign.returncode == 2 and bh.ledger_bytes(rp, b) == before
    result = bh.af(rp, "abort", "--run", a.run, cwd=a.path)
    assert result.returncode == 0 and json.loads(result.stdout)["action"] == "recorded"
    runs = {r["run"]: r for r in bh.status(rp)["runs"]}
    assert runs[a.run]["active"] is False and runs[b.run]["active"] is True
    assert bh.allowed(rp, bh.pre_write(b.path / "f.py", b.path, "sess-B"))


# --- start · status · continue (PR 9) ---------------------------------------------------

import hashlib  # noqa: E402
import os  # noqa: E402

import start_helpers as sh  # noqa: E402

PY = {"pyproject.toml": "[project]\nname = \"x\"\n"}


def _started(af_bin: Path, tmp_path: Path, *args: str, **kw):
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, result = sh.ok_start(rp, *args, **kw)
    return rp, body, result


def _row(result, run: str) -> dict:
    return {r["run"]: r for r in sh.report(result)["runs"]}[run]


def test_start_output_binds_the_session_to_the_new_int_ws(af_bin: Path, tmp_path: Path):
    """원장 #291 — 유지(binding은 줄 머리 `next_command:`만 읽는다) — 설계 §5: `start`의 v1 호환 출력(`status_json:`·`next_command: af continue --worktree int-<run>`)으로 bind hook이 그 int ws에 결속한다."""
    rp, body, result = _started(af_bin, tmp_path)
    run, ws = body["run"], f"int-{body['run']}"
    status = sh.status_json(result)
    assert set(status) == {"status", "run", "task", "current_phase", "reason", "detail", "required_artifact",
                           "report", "next_command", "approval_command"}
    assert status["run"] == run and status["current_phase"] == "spec_pending"
    assert sh.lines(result)["next_command"] == f"af continue --worktree {ws}" == status["next_command"]
    assert status["approval_command"] is None
    bound = sh.bind_output(rp, result, f"af start --composition {sh.COMPOSITION}", rp.leader)
    assert bound.returncode == 0, bound.stderr
    [binding] = bh.bindings(rp)
    assert (binding["run"], binding["ws"], binding["checkout"]) == (run, ws, str(sh.ws_of(body)))
    assert binding["attempt"] == 1


def test_failed_start_leaves_no_claim_or_binding(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(run 시작에 실패하면 binding·active 표식·ws·브랜치가 남지 않고, 실패 출력은 binding을 만들지 않는다)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    before = sh.residue(rp)
    failures = [
        sh.start(rp, composition="no-such-graph"),
        sh.start(rp, "--profile", "no-such-profile"),
        sh.start(rp, "--model", "worker=nope"),
        sh.start(rp, "--spec", str(tmp_path / "missing.md")),
    ]
    sh.write(rp.leader / ".agent-flow" / "profiles" / "python.local.yaml", "branching:\n  base: nope\n")
    failures.append(sh.start(rp))
    for result in failures:
        assert result.returncode == 2, result.stdout + result.stderr
        assert sh.lines(result) == {}
        assert sh.bind_output(rp, result, "af start --composition core-stage1", rp.leader).returncode == 0
    assert sh.residue(rp) == before
    # A failure after the workspace exists is rolled back: the claim cannot be
    # published (`.agent-flow/runs` is a file), so the new ws, branch and run go.
    (rp.leader / ".agent-flow" / "profiles" / "python.local.yaml").unlink()
    (rp.leader / ".agent-flow" / "runs").write_text("blocked\n")
    late = sh.start(rp)
    assert late.returncode == 1, late.stdout + late.stderr
    (rp.leader / ".agent-flow" / "runs").unlink()
    assert sh.residue(rp) == before


def test_start_pins_profile_base_oid_and_rejects_missing_base(af_bin: Path, tmp_path: Path):
    """원장 #159 — 유지(profile이 선언한 base와 PR target은 ws 생성에 그대로 쓰이고 존재하지 않는 base는 거부; `run.created`에 `integration_base_oid`·`target_ref` pin)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    main = rp.git("rev-parse", "HEAD")
    rp.git("branch", "release")
    rp.commit(rp.leader, "on-main.txt", "x\n")
    sh.write(rp.leader / ".agent-flow" / "profiles" / "python.local.yaml",
             "branching:\n  base: release\n  integration: release\npr:\n  target_branch: release\n")
    body, _ = sh.ok_start(rp)
    created = sh.one(rp, body["run"], "run.created")
    assert created["integration_base_oid"] == main
    assert created["target_ref"] == "refs/heads/release"
    assert ih.git(sh.ws_of(body), "rev-parse", "HEAD") == main
    # A tag with the base's name does not stand in for a missing branch.
    rp.git("tag", "gone")
    sh.write(rp.leader / ".agent-flow" / "profiles" / "python.local.yaml", "branching:\n  base: gone\n")
    before = sh.residue(rp)
    assert sh.refused(sh.start(rp))["refused"] == "missing_base"
    assert sh.residue(rp) == before


def test_start_from_linked_worktree_reuses_only_with_explicit_flag(af_bin: Path, tmp_path: Path):
    """원장 #116 — 유지(linked worktree에서 시작한 run은 몰래 새 worktree·브랜치를 만들지 않고, detached·protected branch는 rc 2; 명시 `--reuse-existing-worktree`만 그 checkout을 int ws로 쓴다)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    wt = ih.linked_worktree(rp.leader, tmp_path / "work", "feature")
    before = sh.residue(rp)
    body = sh.refused(sh.start(rp, cwd=wt))
    assert body["refused"] == "linked_checkout" and "--reuse-existing-worktree" in body["message"]
    assert sh.residue(rp) == before
    detached = ih.linked_worktree(rp.leader, tmp_path / "det", "det")
    ih.git(detached, "checkout", "-q", "--detach")
    assert sh.refused(sh.start(rp, "--reuse-existing-worktree", cwd=detached))["refused"] == "detached_head"
    protected = tmp_path / "prot"
    rp.git("worktree", "add", "-q", "-b", "develop", str(protected))
    assert sh.refused(sh.start(rp, "--reuse-existing-worktree", cwd=protected))["refused"] == "protected_branch"
    assert sh.residue(rp)["runs"] == []
    listed = sh.worktree_list(rp)
    reused, _ = sh.ok_start(rp, "--reuse-existing-worktree", cwd=wt)
    assert sh.ws_of(reused) == wt.resolve()
    allocated = sh.one(rp, reused["run"], "ws.allocated")
    assert allocated["path"] == str(wt.resolve()) and allocated["branch"] == "refs/heads/feature"
    assert sh.worktree_list(rp) == listed  # no third checkout


def test_reuse_existing_worktree_banners_an_unconfirmed_spec_delta(af_bin: Path, tmp_path: Path):
    """원장 #116 — 유지(명시 재사용은 그 자리에서) / #162 — 유지(초기 SPEC 무승인 baseline — 거부하지 않고 배너만) — 설계 §32.x `feat/1b-prompt-context`(midrun r1 J L6): 끝난 이전 run이 확인하지 않은 SPEC delta가 그 checkout의 artifact에 남아 있으면 `start --reuse-existing-worktree`는 `W-SPEC-DELTA` 배너(`<kind> <spec_id>`만, 요구문 없음)를 내고, ledger에는 아무것도 남기지 않는다; delta가 없으면 배너 0."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    wt = ih.linked_worktree(rp.leader, tmp_path / "work", "feature")
    first, _ = sh.ok_start(rp, "--reuse-existing-worktree", "--spec", str(sh.spec_file(rp)), cwd=wt)
    assert all(b["code"] != "W-SPEC-DELTA" for b in first["banners"])
    run = first["run"]
    sh.to_work(rp, run, ws=wt)
    baseline = (wt / sh.SPEC_PATH).read_text()
    (wt / sh.SPEC_PATH).write_text(baseline + "- S9: counts the failures (verify: manual)\n")
    assert sh.report(sh.af(rp, "continue", "--run", run, cwd=wt))["observed"]["spec"] == "recorded"
    assert sh.af(rp, "abort", "--run", run).returncode == 0
    again, _ = sh.ok_start(rp, "--reuse-existing-worktree", cwd=wt)
    [banner] = [b for b in again["banners"] if b["code"] == "W-SPEC-DELTA"]
    assert run in banner["text"] and "rev 1" in banner["text"] and "added S9" in banner["text"]
    assert "counts the failures" not in banner["text"]
    assert "W-SPEC-DELTA" not in json.dumps(sh.records(rp, again["run"]))
    assert sh.af(rp, "abort", "--run", again["run"]).returncode == 0
    (wt / sh.SPEC_PATH).write_text(baseline)
    quiet, _ = sh.ok_start(rp, "--reuse-existing-worktree", cwd=wt)
    assert all(b["code"] != "W-SPEC-DELTA" for b in quiet["banners"]), [b for b in quiet["banners"] if b["code"] == "W-SPEC-DELTA"]


def test_reuse_existing_worktree_takes_an_identical_spec_as_its_baseline(af_bin: Path, tmp_path: Path):
    """원장 #116 — 유지(명시 재사용은 그 자리에서) / #162 — 유지(초기 SPEC 무승인 baseline — 새 승인 경로 없음) — 설계 §32.x `feat/1b-freeze-defaults` V4: 끝난 run의 artifact가 남은 checkout을 `--reuse-existing-worktree`로 채택할 때 그 `.agent-flow/spec.md`와 같은 바이트의 `--spec`은 통과해 rev 1 baseline이 되고(파일은 다시 쓰지 않는다), 다른 바이트는 "never overwritten"으로 거부되며 아무것도 남기지 않는다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    wt = ih.linked_worktree(rp.leader, tmp_path / "work", "feature")
    spec = sh.spec_file(rp)
    first, _ = sh.ok_start(rp, "--reuse-existing-worktree", "--spec", str(spec), cwd=wt)
    assert sh.af(rp, "abort", "--run", first["run"]).returncode == 0
    artifact = wt / sh.SPEC_PATH
    kept = (artifact.read_bytes(), artifact.stat().st_mtime_ns, artifact.stat().st_ino)
    assert kept[0] == spec.read_bytes()
    # Different bytes: still never overwritten, nothing left behind.
    other = sh.spec_file(rp, sh.SPEC + "- S9: counts the failures (verify: manual)\n", name="other.md")
    before = sh.residue(rp)
    body = sh.refused(sh.start(rp, "--reuse-existing-worktree", "--spec", str(other), cwd=wt), 1)
    assert "never overwritten" in body["message"]
    assert sh.residue(rp) == before
    assert (artifact.read_bytes(), artifact.stat().st_mtime_ns, artifact.stat().st_ino) == kept
    # The same bytes: the start goes through and they are the rev-1 baseline.
    again, _ = sh.ok_start(rp, "--reuse-existing-worktree", "--spec", str(spec), cwd=wt)
    assert sh.ws_of(again) == wt.resolve()
    baselined = sh.one(rp, again["run"], "spec.baselined")
    assert baselined["rev"] == 1 and baselined["cause"] == "initial"
    assert baselined["artifact_path"] == sh.SPEC_PATH
    assert (artifact.read_bytes(), artifact.stat().st_mtime_ns, artifact.stat().st_ino) == kept
    # Its own abort leaves the user's artifact where it was.
    assert sh.af(rp, "abort", "--run", again["run"]).returncode == 0
    assert artifact.read_bytes() == kept[0]


def test_adoption_of_a_checkout_owned_by_another_run_is_refused(af_bin: Path, tmp_path: Path):
    """원장 #152 — 유지(경로·등록만으로 checkout을 신뢰하지 않고 활성 run 중 채택은 거절 — 다른 run의 int ws를 `--reuse-existing-worktree`로 가로채지 못한다)."""
    rp, a, _ = _started(af_bin, tmp_path)
    before = sh.residue(rp)
    body = sh.refused(sh.start(rp, "--reuse-existing-worktree", cwd=sh.ws_of(a)))
    assert body["refused"] in ("owned_by_run", "active_run")
    assert sh.residue(rp) == before


def test_leader_status_with_two_runs_emits_no_binding_line(af_bin: Path, tmp_path: Path):
    """원장 #136 — 유지(암묵 selector는 attach 금지 — leader에서 활성 run ≥2면 `status`는 `status_json:`·`next_command:` 줄 없는 목록, `continue`·`abort`는 `--run` 필수; multi r1 D-M12)."""
    rp, a, _ = _started(af_bin, tmp_path)
    b, _ = sh.ok_start(rp)
    status = sh.af(rp, "status")
    assert status.returncode == 0 and sh.lines(status) == {}
    for body in (a, b):
        assert _row(status, body["run"])["next_command"] == f"af status --worktree int-{body['run']}"
    cont = sh.af(rp, "continue")
    assert cont.returncode == 2 and cont.stdout == ""
    assert a["run"] in cont.stderr and b["run"] in cont.stderr
    assert sh.af(rp, "abort").returncode == 2
    one = sh.af(rp, "status", "--run", a["run"])
    assert sh.status_json(one)["run"] == a["run"]
    assert sh.lines(one)["next_command"] == f"af continue --worktree int-{a['run']}"
    inside = sh.af(rp, "status", cwd=sh.ws_of(b))
    assert sh.status_json(inside)["run"] == b["run"]


def test_implicit_selector_never_attaches_registered_worktree(af_bin: Path, tmp_path: Path):
    """원장 #136 — 유지(이름에서 나온 암묵 selector는 등록된 worktree에 조용히 attach하지 않는다; 명시 selector는 run의 int ws만)."""
    rp, a, _ = _started(af_bin, tmp_path)
    # A lookalike that differs from the run id in its last hex digit (never equal to it).
    last = "e" if a["run"].endswith("f") else "f"
    other = ih.linked_worktree(rp.leader, tmp_path / f"int-{a['run'][:-1]}{last}", "lookalike")
    before = sh.ledger_path(rp, a["run"]).read_bytes()
    for args, cwd in ((("status", "--worktree", other.name), rp.leader),
                      (("continue", "--worktree", other.name), rp.leader),
                      (("continue",), other)):
        result = sh.af(rp, *args, cwd=cwd)
        assert result.returncode == 2, (args, result.stdout, result.stderr)
        assert result.stdout == ""
    inside = sh.af(rp, "status", cwd=other)
    assert inside.returncode == 0 and sh.lines(inside) == {}
    assert sh.ledger_path(rp, a["run"]).read_bytes() == before
    assert bh.bindings(rp) == []


def test_continue_without_run_at_leader_selects_the_single_active_run(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 `continue`(`--run` 생략은 활성 run M=1일 때만) / #237 — 유지(없는 run을 빈 run으로 보고하지 않음)."""
    rp, a, _ = _started(af_bin, tmp_path)
    result = sh.af(rp, "continue")
    assert result.returncode == 0, result.stdout + result.stderr
    assert sh.report(result)["run"] == a["run"]
    sh.af(rp, "abort", "--run", a["run"])
    none = sh.af(rp, "continue")
    assert none.returncode == 2 and none.stdout == "" and "no active run" in none.stderr


def test_the_no_silent_repeat_contract_is_narrow(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 공통 계약(`start_helpers.repeats_work_without_progress`; `lifecycle.rs`의 `decision == Decision::Merge`
    분기는 그 호출이 통합을 직접 수행한다): `continue` 자신이 그 호출 안에서 끝내야 하는 일(오늘은 `merge`)을 Decision으로 낸
    뒤, 진행 증거(`integration.merged`/`integration.conflict`)·명시적 대기(다른 Decision)·기록된 `run.blocked`·오류(rc≠0) 없이
    같은 Decision을 rc 0으로 다시 내면 위반이다. 임의의 다른 기록(진단 `evidence.tree`)은 진행 증거가 아니다. 계약은 좁다:
    사용자 작업·승인·실행 중 worker/reviewer를 기다리는 `continue`는 기록 없이 같은 응답을 되풀이해도 된다
    (`next.rs` `needs_blocked_record`: 서 있는 blocked는 다시 기록하지 않는다)."""
    # (a) A stage-1 run waiting for host work: the same standing response twice with no record is fine.
    rp, body, _ = _started(af_bin, tmp_path)
    steps = sh.continue_without_silent_repeat(rp, body["run"], limit=3)
    assert len(steps) == 3 and {s[0] for s in steps} == {0}
    assert steps[-1][1] == steps[-2][1] != sh.DONE and steps[-1][2] == (), steps
    # (b) The predicate on fabricated steps.
    merge, wait = {"decision": "merge"}, {"decision": "wait"}
    first = (0, merge, ("integration.merged",))

    def repeats(rc: int, decision: dict, *appended: str, previous=first) -> bool:
        return sh.repeats_work_without_progress(previous, (rc, decision, appended))

    assert repeats(0, merge)  # nothing recorded
    assert repeats(0, merge, "evidence.tree")  # a diagnostic record is not progress
    assert repeats(0, merge, "evidence.tree", "cost.call")
    assert not repeats(0, merge, "integration.merged")
    assert not repeats(0, merge, "evidence.tree", "integration.conflict")
    assert not repeats(0, merge, "run.blocked")
    assert not repeats(2, {})  # an error
    assert not repeats(0, wait)  # an explicit wait
    assert not repeats(0, {"decision": "blocked", "reason": "int_moved"}, "run.blocked")
    assert not sh.repeats_work_without_progress(None, (0, merge, ()))  # nothing to repeat yet
    standing = (0, {"decision": "render"}, ())
    assert not sh.repeats_work_without_progress(standing, standing)  # waiting for host work is no work of `continue`


def test_status_and_continue_use_the_pinned_profile(af_bin: Path, tmp_path: Path):
    """원장 #238 — 유지(status·완료 판정은 runner와 같은 런타임 profile — v2: start가 pin한 profile; 이후 env·profile 파일 변경이 선택을 바꾸지 않는다)."""
    rp, a, _ = _started(af_bin, tmp_path)
    pinned = sh.one(rp, a["run"], "bundle.pinned")["profile"]["stacks"][0]
    sh.write(rp.leader / ".agent-flow" / "profiles" / "python.local.yaml", "pr:\n  merge_strategy: rebase\n")
    for env in ({"AGENT_FLOW_PROFILE": "node"}, None):
        row = _row(sh.af(rp, "status", "--run", a["run"], extra_env=env), a["run"])
        assert row["stacks"] == [{k: pinned[k] for k in ("id", "profile", "root", "selected_by")}]
        assert row["profile_digests"] == {"default": pinned["digest"]}
        sh.af(rp, "continue", "--run", a["run"], extra_env=env)
    assert sh.one(rp, a["run"], "bundle.pinned")["profile"]["stacks"][0] == pinned


def test_status_and_verify_done_use_the_profile_pinned_at_start(af_bin: Path, tmp_path: Path):
    """원장 #236 — 변경(runner·status·완료 판정이 단일 선택 규칙을 공유 → v2: start 1회 선택의 pin만 읽는다; status·continue 표면과 `verify-done`(설계 §6 — 출력은 ledger만의 함수, env를 읽지 않는다))."""
    rp, a, _ = _started(af_bin, tmp_path, extra_env={"AGENT_FLOW_PROFILE": "node"})
    [stack] = sh.one(rp, a["run"], "bundle.pinned")["profile"]["stacks"]
    assert (stack["profile"], stack["selected_by"]) == ("node", "env")
    row = _row(sh.af(rp, "status", "--run", a["run"]), a["run"])  # no env now
    assert row["stacks"][0]["profile"] == "node"
    verdicts = [sh.af(rp, "verify-done", "--run", a["run"], extra_env=env) for env in (None, {"AGENT_FLOW_PROFILE": "python"})]
    assert [v.returncode for v in verdicts] == [2, 2], [v.stderr for v in verdicts]
    assert verdicts[0].stdout == verdicts[1].stdout and json.loads(verdicts[0].stdout)["decision"] == row["decision"]


def test_status_never_creates_or_restores_a_checkout(af_bin: Path, tmp_path: Path):
    """원장 #218 — 유지(status 경로 표시는 read-only, missing·stale·foreign 대상을 생성·복원하지 않고 legacy·memory 폴더를 선생성하지 않는다)."""
    rp, a, _ = _started(af_bin, tmp_path)
    ws = sh.ws_of(a)
    ih.git(rp.leader, "worktree", "remove", "--force", str(ws))
    common_before = ih.tree_state(rp.common, skip=("agent-flow/cache",))
    leader_before = ih.tree_state(rp.leader, skip=(".git", ".agent-flow/cache"))
    for args in (("status",), ("status", "--run", a["run"]), ("status", "--worktree", f"int-{a['run']}")):
        result = sh.af(rp, *args)
        assert result.returncode == 0, result.stderr
        assert _row(result, a["run"])["ws"]["present"] is False
    assert sh.af(rp, "status", "--worktree", "int-nope").returncode == 2
    assert not ws.exists()
    assert not (rp.leader / ".agent-flow" / "worktrees").exists()
    assert not (rp.leader / ".agent-flow" / "memory").exists()
    assert ih.tree_state(rp.common, skip=("agent-flow/cache",)) == common_before
    assert ih.tree_state(rp.leader, skip=(".git", ".agent-flow/cache")) == leader_before


def test_status_shows_last_progress_waiting_on_and_stale_without_writing(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 product-gaps G-P12·G-P14: `status` run 행은 사실에서 유도한 `last_progress_at`·`waiting_on`·`stale`·라벨·`block_count`를 쓰기 없이 보인다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    requirement = "adds a very long requirement title that goes past forty characters"
    spec = sh.write(tmp_path / "spec.md", f"- S1: {requirement} (verify: manual)\n")
    a, _ = sh.ok_start(rp, "--spec", str(spec))
    run = a["run"]
    common_before = ih.tree_state(rp.common, skip=("agent-flow/cache",))
    row = _row(sh.af(rp, "status"), run)
    assert row["label"] == f"{requirement[:40]} · core-stage1"
    assert row["last_progress_at"] == sh.records(rp, run)[0]["ts"]
    assert row["waiting_on"] == "none" and row["stale"] is False and row["block_count"] == {}
    assert ih.tree_state(rp.common, skip=("agent-flow/cache",)) == common_before
    # Age the run (rewrite the ledger timestamps): beyond `stale_run_days` it is stale.
    old = [{**{k: v for k, v in r.items() if k not in ("seq", "prev_hash", "hash", "run")},
            "ts": "2020-01-01T00:00:00Z"} for r in sh.records(rp, run)]
    old.append(lf.run_blocked("leader_status_drift"))
    old.append(lf.run_blocked("provider_unavailable", category="overloaded", retry_after=None, exhausted=False))
    lf.write_run(rp.common, run, old)
    row = _row(sh.af(rp, "status"), run)
    assert row["stale"] is True and row["last_progress_at"] == "2020-01-01T00:00:00Z"
    assert row["block_count"] == {"leader_status_drift": 1, "provider_unavailable": 1}
    assert row["idle_for_s"] > 86400 * 365


def test_continue_refuses_a_kit_whose_version_differs_from_the_run_pin(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §15 실행 kit 고정(v2.10 high 5): `continue`는 `kit_version ≠ run.created.kit_version`이면 rc 2·기록 0, `status`·`abort`·`replay`는 어느 kit에서도."""
    rp, a, _ = _started(af_bin, tmp_path)
    run = a["run"]
    records = [{k: v for k, v in r.items() if k not in ("seq", "prev_hash", "hash", "run")}
               for r in sh.records(rp, run)]
    records[0]["payload"]["kit_version"] = "1.9.0"
    lf.write_run(rp.common, run, records)
    before = sh.ledger_path(rp, run).read_bytes()
    result = sh.af(rp, "continue", "--run", run, cwd=sh.ws_of(a))
    assert result.returncode == 2 and result.stdout == ""
    assert "1.9.0" in result.stderr and "kit" in result.stderr
    assert sh.ledger_path(rp, run).read_bytes() == before
    row = _row(sh.af(rp, "status", "--run", run), run)
    assert row["kit_version"]["pinned"] == "1.9.0" and row["kit_version"]["running"] != "1.9.0"
    assert sh.af(rp, "replay", "--run", run).returncode in (0, 1)
    assert sh.af(rp, "abort", "--run", run).returncode == 0


def test_clear_stale_lock_removes_only_this_runs_index_lock_under_the_ledger_lock_and_records_a_fact(
        af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 `continue --clear-stale-lock`(v2.10 high 10·D-M11): 이 run int ws gitdir의 `index.lock` 한 파일만, `stale_lock_min_age_s` 경과 뒤, `ws.lock_cleared` fact; leader·다른 run·젊은 lock은 거부(INV-9 — 사람이 `.git` 아래 파일을 지우는 단계 0)."""
    rp, a, _ = _started(af_bin, tmp_path)
    b, _ = sh.ok_start(rp)
    gitdir = lambda body: rp.common / "worktrees" / f"int-{body['run']}"  # noqa: E731
    lock_a, lock_b, leader_lock = gitdir(a) / "index.lock", gitdir(b) / "index.lock", rp.common / "index.lock"
    for lock in (lock_a, lock_b, leader_lock):
        lock.write_text("")
    row = _row(sh.af(rp, "status", "--run", a["run"]), a["run"])
    assert row["stale_index_lock"]["path"] == str(lock_a)
    # v2.10.11: the hint is run from the int ws (the call-site rule of §6).
    assert row["stale_index_lock"]["command"] == "af continue --clear-stale-lock"
    assert row["stale_index_lock"]["cwd"] == str(sh.ws_of(a))
    young = sh.af(rp, "continue", "--run", a["run"], "--clear-stale-lock", cwd=sh.ws_of(a))
    assert young.returncode == 2 and lock_a.exists() and "younger" in young.stderr
    old = 1_700_000_000
    for lock in (lock_a, lock_b, leader_lock):
        os.utime(lock, (old, old))
    foreign = sh.af(rp, "continue", "--run", b["run"], "--clear-stale-lock", cwd=sh.ws_of(a))
    assert foreign.returncode == 2 and lock_b.exists()
    before = len(sh.records(rp, a["run"]))
    result = sh.af(rp, "continue", "--run", a["run"], "--clear-stale-lock", cwd=sh.ws_of(a))
    assert result.returncode == 0, result.stdout + result.stderr
    assert not lock_a.exists() and lock_b.exists() and leader_lock.exists()
    cleared = sh.of_type(rp, a["run"], "ws.lock_cleared")
    assert len(cleared) == 1 and cleared[0]["seq"] > before
    fact = cleared[0]["payload"]
    assert fact["ws"] == f"int-{a['run']}" and fact["path"] == f"worktrees/int-{a['run']}/index.lock"
    assert fact["mtime"] == old and fact["age_s"] > 30 and fact["attempt"] == 1
    again = sh.af(rp, "continue", "--run", a["run"], "--clear-stale-lock", cwd=sh.ws_of(a))
    assert again.returncode == 0 and len(sh.of_type(rp, a["run"], "ws.lock_cleared")) == 1


def test_takeover_is_an_attempt_rotation_with_a_single_commit_point(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(take-over는 `attempt.reserved{cause: takeover}` CAS append가 유일 commit 지점 — 티켓·receipt 파일 없음, binding은 투영; multi r1 U1)."""
    rp, a, result = _started(af_bin, tmp_path)
    run, ws = a["run"], f"int-{a['run']}"
    assert sh.bind_output(rp, result, "af start --composition core-stage1", rp.leader, "sess-A").returncode == 0
    assert sh.af(rp, "continue", "--take-over", cwd=rp.leader).returncode == 2  # explicit --worktree only
    before = len(sh.records(rp, run))
    take = sh.af(rp, "continue", "--worktree", ws, "--take-over", cwd=rp.leader)
    assert take.returncode == 0, take.stdout + take.stderr
    added = sh.records(rp, run)[before:]
    # The rotation, the new attempt's pre-record, and the old attempt's call
    # confirmed unobserved (design §16.2: null, never zero) — no advance.
    assert [r["type"] for r in added] == ["attempt.reserved", "cost.call", "cost.call"]
    assert added[2]["payload"]["status"] == "unobserved" and added[2]["payload"]["usd"] is None
    assert added[2]["payload"]["attempt"] == 1
    reserved = added[0]["payload"]
    assert reserved["cause"] == "takeover" and reserved["attempt"] == 2 and reserved["supersedes_attempt"] == 1
    assert reserved["principal"] == "ci" and reserved["recorded_by"]["kind"] == "agent"
    assert added[1]["payload"]["kind"] == "host" and added[1]["payload"]["status"] == "incomplete"
    nonce_digest = hashlib.sha256(reserved["nonce"].encode()).hexdigest()
    assert sh.lines(take)["binding_takeover"] == f"2:{nonce_digest}"
    assert sh.lines(take)["next_command"] == f"af continue --worktree {ws}"
    rebind = sh.bind_output(rp, take, f"af continue --worktree {ws} --take-over", rp.leader, "sess-B")
    assert rebind.returncode == 0, rebind.stderr
    assert {b["session_id"] for b in bh.live_bindings(rp)} >= {"sess-B"}
    again = sh.af(rp, "continue", "--worktree", ws, "--take-over", cwd=rp.leader)
    assert again.returncode == 0
    assert sh.of_type(rp, run, "attempt.reserved")[-1]["payload"]["attempt"] == 3
    files = sorted(p.name for p in lf.run_dir(rp.common, run).iterdir())
    assert not any("ticket" in f or "takeover" in f for f in files), files


def test_blocked_guidance_command_is_runnable_where_it_points(af_bin: Path, tmp_path: Path):
    """원장 #73 — 유지(차단 메시지가 안내하는 복구 명령은 그 경계 밖에서 실제로 실행할 수 있다 — `next_command`의 `--worktree` selector가 leader·int ws 어디서나 같은 run을 가리킨다)."""
    rp, a, _ = _started(af_bin, tmp_path)
    (rp.leader / "README.md").write_text("user edit\n")
    blocked = sh.af(rp, "continue", "--run", a["run"], cwd=sh.ws_of(a))
    assert blocked.returncode == 2
    command = sh.lines(blocked)["next_command"]
    assert command == f"af status --worktree int-{a['run']}"
    for cwd in (rp.leader, sh.ws_of(a)):
        result = sh.af(rp, *command.split()[1:], cwd=cwd)
        assert result.returncode == 0, (cwd, result.stderr)
        assert sh.status_json(result)["run"] == a["run"]


def test_drift_refresh_guidance_points_to_read_only_status(af_bin: Path, tmp_path: Path):
    """원장 #80 — 유지(복구 안내 명령은 run 상태를 바꾸지 않는 read-only — blocked·drift의 `next_command`는 `af status --worktree`, 관측 fact 기록 없음)."""
    rp, a, _ = _started(af_bin, tmp_path)
    (rp.leader / "README.md").write_text("user edit\n")
    blocked = sh.af(rp, "continue", "--run", a["run"], cwd=sh.ws_of(a))
    assert sh.report(blocked)["decision"]["reason"] == "leader_status_drift"
    ledger = sh.ledger_path(rp, a["run"]).read_bytes()
    argv = sh.lines(blocked)["next_command"].split()[1:]
    assert argv[0] == "status"
    for _ in range(3):
        result = sh.af(rp, *argv)
        assert result.returncode == 0
        assert _row(result, a["run"])["observed_now"]["leader"] == "same"
    (rp.leader / "README.md").write_text("another edit\n")
    row = _row(sh.af(rp, *argv), a["run"])
    assert row["observed_now"]["leader"] == "changed"
    assert "continue" in row["observed_now"]["hint"]
    assert sh.ledger_path(rp, a["run"]).read_bytes() == ledger


def test_continue_classifies_leader_changes_on_three_axes(af_bin: Path, tmp_path: Path):
    """원장 #165 — 유지(정상 pull은 정지 사유가 아니고 leader 변화는 HEAD·status·보안 digest 세 축으로 분류) / #169 — 유지(HEAD·보안 축은 승인 불가, status 축만 승인 가능)."""
    rp, a, _ = _started(af_bin, tmp_path)
    run, ws = a["run"], sh.ws_of(a)
    cont = lambda: sh.af(rp, "continue", "--run", run, cwd=ws)  # noqa: E731
    first = cont()
    # Nothing about the leader is recorded (the spec node renders once).
    assert first.returncode == 0
    assert [r["type"] for r in sh.records(rp, run) if r["seq"] in sh.report(first)["appended"]] in (
        [], ["render.emitted"])
    baseline = rp.git("rev-parse", "HEAD")
    # (d) the run's own commit merged into the leader before DONE.
    ih.git(ws, "-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "--allow-empty", "-m", "run work")
    rp.git("merge", "-q", "--ff-only", f"int-{run}")
    merged = cont()
    assert sh.report(merged)["decision"] == {"decision": "blocked", "reason": "leader_head_drift",
                                              "kind": "run_commits"}
    assert "approval_command" not in sh.lines(merged)
    rp.git("reset", "-q", "--hard", baseline)  # back to the accepted HEAD: unchanged
    assert sh.report(cont())["decision"].get("reason") != "leader_head_drift"
    # A normal pull (recorded same-branch fast-forward) is not a stop reason.
    bh.fast_forward_leader(rp)
    pulled = cont()
    # (PR 10: the run commit is now verified — the python profile's `pytest` gate
    # without a lock is `gate_unavailable`; that is not a leader axis.)
    assert sh.report(pulled)["decision"].get("reason") not in {
        "leader_head_drift", "leader_status_drift", "repo_metadata_tampered"}, pulled.stdout
    assert sh.of_type(rp, run, "leader.observed")[-1]["payload"].get("head_drift") is None
    (rp.common / "info" / "attributes").write_text("* filter=evil\n")
    tampered = cont()
    assert sh.report(tampered)["decision"] == {"decision": "blocked", "reason": "repo_metadata_tampered"}
    assert "approval_command" not in sh.lines(tampered)
    (rp.common / "info" / "attributes").unlink()
    assert sh.report(cont())["decision"].get("reason") != "repo_metadata_tampered"


def test_continue_regenerates_a_lost_claim_and_int_ws_loss_is_claim_missing(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §7.1 D-M16: claim은 ledger `ws.allocated`의 투영 — 소실되면 `continue`가 멱등 재생성하고, int ws 자체 부재·교체만 `blocked(claim_missing)`(`ws.observed` fact)."""
    rp, a, _ = _started(af_bin, tmp_path)
    run, ws = a["run"], sh.ws_of(a)
    claim = sh.claim(rp, run)
    original = claim.read_bytes()
    claim.unlink()
    result = sh.af(rp, "continue", "--run", run)
    assert result.returncode == 0, result.stdout + result.stderr
    assert claim.read_bytes() == original
    ih.git(rp.leader, "worktree", "remove", "--force", str(ws))
    gone = sh.af(rp, "continue", "--run", run)
    assert gone.returncode == 2
    assert sh.report(gone)["decision"] == {"decision": "blocked", "reason": "claim_missing"}
    assert sh.of_type(rp, run, "ws.observed")[-1]["payload"]["state"] == "absent"
    sh.af(rp, "continue", "--run", run)
    assert len(sh.of_type(rp, run, "ws.observed")) == 1  # recorded on change only


def test_ended_run_stale_claim_is_removed_by_continue_and_abort(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §7.1·multi r1 D-M16·afdesk/1 X19: 종결된 run의 stale claim은 `status`가 안내하고, `run.aborted` run의 `continue`는 `run_not_live`(rc 2)로 거부하며 stale claim을 제거하고 `abort`가 멱등 정리하며, `run.done` run의 `continue`는 rc 0(`claim_released: true`)으로 제거한다."""
    rp, a, _ = _started(af_bin, tmp_path)
    run = a["run"]
    claim = sh.claim(rp, run)
    saved = claim.read_bytes()
    assert sh.af(rp, "abort", "--run", run).returncode == 0
    claim.parent.mkdir(parents=True, exist_ok=True)
    claim.write_bytes(saved)  # the claim survived (death between append and release)
    row = _row(sh.af(rp, "status"), run)
    assert row["stale_claim"] is True
    assert f"af abort --run {run}" in row["hint"] and f"af continue --run {run}" not in row["hint"]
    result = sh.af(rp, "continue", "--run", run)
    assert result.returncode == 2 and "run_not_live" in result.stderr and not claim.exists()

    # Separate aborted run: `af abort --run <run>` removes restored stale claim with rc=0 (`claim_released=True`).
    b, _ = sh.ok_start(rp)
    run_b = b["run"]
    claim_b = sh.claim(rp, run_b)
    saved_b = claim_b.read_bytes()
    assert sh.af(rp, "abort", "--run", run_b).returncode == 0
    claim_b.parent.mkdir(parents=True, exist_ok=True)
    claim_b.write_bytes(saved_b)
    row_b = _row(sh.af(rp, "status"), run_b)
    assert row_b["stale_claim"] is True
    assert f"af abort --run {run_b}" in row_b["hint"] and f"af continue --run {run_b}" not in row_b["hint"]
    abort_b = sh.af(rp, "abort", "--run", run_b)
    assert abort_b.returncode == 0 and not claim_b.exists()
    assert sh.report(abort_b)["claim_released"] is True

    # `run.done` run: `status` suggests `af continue --run <run>`, and `af continue` exits 0 with `claim_released=True`.
    done_run = lf.run_id(99)
    lf.write_run(rp.common, done_run, [*lf.base_run(), lf.rec("run.done", {"sha": lf.SHA_A})])
    claim_d = sh.claim(rp, done_run)
    claim_d.parent.mkdir(parents=True, exist_ok=True)
    claim_obj = json.loads(saved.decode("utf-8"))
    claim_obj["run"] = done_run
    claim_d.write_text(json.dumps(claim_obj) + "\n", encoding="utf-8")
    row_d = _row(sh.af(rp, "status"), done_run)
    assert row_d["stale_claim"] is True and f"af continue --run {done_run}" in row_d["hint"]
    cont_d = sh.af(rp, "continue", "--run", done_run)
    assert cont_d.returncode == 0 and not claim_d.exists(), cont_d.stdout + cont_d.stderr
    assert sh.report(cont_d)["claim_released"] is True


def test_abort_records_the_principal_and_seals_damaged_ledgers_in_the_state_root(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 `abort`·§13 principal 유도(PR 4 이월): `run.aborted.authorized_by`는 CLI principal(CI env·TTY·host env 없음 → `ci`, host 세션 → `human/chat`), 손상 ledger는 원본을 상태 루트 archive에 digest 봉인(v2.10.10 `seal.json{kind: corrupt, files}`)."""
    rp, a, _ = _started(af_bin, tmp_path)
    b, _ = sh.ok_start(rp)
    result = sh.af(rp, "abort", "--run", a["run"], extra_env={"CLAUDECODE": "1"})
    assert result.returncode == 0, result.stderr
    aborted = sh.one(rp, a["run"], "run.aborted")
    assert aborted["authorized_by"]["kind"] == "human" and aborted["authorized_by"]["channel"] == "chat"
    ledger = sh.ledger_path(rp, b["run"])
    damaged = ledger.read_bytes()[:-10]
    ledger.write_bytes(damaged)
    result = sh.af(rp, "abort", "--run", b["run"])
    assert result.returncode == 0, result.stderr
    out = json.loads(result.stdout.splitlines()[0])
    archive = Path(out["archive"])
    assert archive.is_relative_to(sh.state_root(rp) / "archive")
    seal = json.loads((archive / "seal.json").read_text())
    assert seal["kind"] == "corrupt" and seal["run"] == b["run"]  # v2.10.10 §5 directory archive
    assert (archive / "ledger.jsonl").read_bytes() == damaged
    assert seal["files"] == [{"path": "ledger.jsonl", "sha256": hashlib.sha256(damaged).hexdigest(),
                              "bytes": len(damaged)}]
    assert ledger.read_bytes() == damaged  # never modified (INV-6)
    assert (lf.run_dir(rp.common, b["run"]) / "aborted.json").exists()
# Every name this module puts into a fixture (ledger #390: no real company,
# package or application names in test data).
FIXTURE_NAMES = ("fixture-descendant", "fixture-leaked", "fixture-pid")
NEUTRAL_NAME = re.compile(r"^fixture-[a-z0-9-]+$")


@pytest.fixture
def layout(af_bin: Path, tmp_path: Path) -> Layout:
    return installed_layout(af_bin, tmp_path)


def _proc_entry_gone(pid: int) -> bool:
    return not Path(f"/proc/{pid}").exists()


def test_command_timeout_kills_descendant_processes(af_bin: Path, layout: Layout):
    """원장 #31 — 유지(외부 명령 timeout 시 자손 프로세스까지 종료; v2는 pgid 종료).

    A background descendant that would write a marker after the timeout
    never gets to write it: the whole process group dies with the timed-out
    command.
    """
    marker = layout.scratch / "fixture-leaked"
    script = f"( sleep 1; printf fixture-leaked > '{marker}' ) & sleep 30"
    started = time.monotonic()
    outcome = shell(af_bin, "reviewer", layout, script, timeout_ms=300)
    assert time.monotonic() - started < 4.5, "a TERM-respecting group must not wait for the kill grace"
    assert outcome["timed_out"] is True
    assert outcome["exit_code"] is None
    assert outcome["signal"] == 15
    time.sleep(1.5)
    assert not marker.exists()


def test_worker_timeout_kills_descendants_and_fixtures_use_no_real_names(af_bin: Path, layout: Layout):
    """원장 #390 — 유지(timeout으로 죽인 하위 프로세스는 reap된 뒤 확인; 테스트 fixture에 실제 회사·앱 이름 금지).

    ``af`` returns only after the killed group is reaped, so the descendant's
    ``/proc`` entry is gone the moment the outcome is printed (no polling).
    The outcome names the supervised process by ``(pid, start_time)`` and its
    own process group. Every fixture name in this module is neutral.
    """
    for name in FIXTURE_NAMES:
        assert NEUTRAL_NAME.match(name), name
    pid_file = layout.scratch / "fixture-pid"
    script = f"sleep 120 & printf '%s' \"$!\" > '{pid_file}'; wait"
    outcome = shell(af_bin, "reviewer", layout, script, timeout_ms=500)
    assert outcome["timed_out"] is True
    descendant = int(pid_file.read_text("utf-8"))
    assert _proc_entry_gone(descendant), "descendant not reaped when af returned"
    assert _proc_entry_gone(outcome["pid"])
    assert outcome["unreaped"] is False
    assert outcome["pgid"] == outcome["pid"]
    assert isinstance(outcome["start_time"], int) and outcome["start_time"] > 0


# Runs ``af`` beneath an ancestor that is a child subreaper and never reaps:
# an orphaned descendant re-parented to it would stay a zombie, so the
# descendant is gone at return only if ``af`` reaps it itself.
NON_REAPING_ANCESTOR = """
import ctypes, json, os, subprocess, sys
libc = ctypes.CDLL(None, use_errno=True)
assert libc.prctl(36, 1, 0, 0, 0) == 0  # PR_SET_CHILD_SUBREAPER
pid_file = sys.argv[1]
result = subprocess.run(sys.argv[2:], capture_output=True, text=True, timeout=60)
outcome = json.loads(result.stdout)
descendant = int(open(pid_file).read())
print(json.dumps({"outcome": outcome, "descendant_gone": not os.path.exists(f"/proc/{descendant}")}))
"""


def test_supervisor_reaps_descendants_itself_under_a_non_reaping_ancestor(af_bin: Path, layout: Layout):
    """원장 #390 — 유지(kill한 하위 프로세스는 reap된 뒤 확인; 조상 프로세스의 reap에 기대지 않는다).

    The supervisor is a child subreaper: a descendant orphaned by the killed
    shell is re-parented to ``af`` and reaped before the outcome is printed,
    even when an ancestor above ``af`` would never reap it.
    """
    pid_file = layout.scratch / "fixture-pid"
    script = f"sleep 120 & printf '%s' \"$!\" > '{pid_file}'; wait"
    args = exec_args(af_bin, "reviewer", layout, ["/bin/sh", "-c", script], timeout_ms=500)
    result = subprocess.run(
        [sys.executable, "-I", "-c", NON_REAPING_ANCESTOR, str(pid_file), *args],
        cwd=layout.root,
        env=base_env(layout),
        capture_output=True,
        text=True,
        timeout=90,
        check=False,
    )
    assert result.returncode == 0, result.stderr
    report = json.loads(result.stdout)
    assert report["outcome"]["timed_out"] is True
    assert report["outcome"]["unreaped"] is False
    assert report["descendant_gone"] is True


def test_timeout_escalates_from_sigterm_to_sigkill_after_the_grace(af_bin: Path, layout: Layout):
    """원장 해당 없음 — 설계 §6·§20.2 PR 8: timeout은 pgid SIGTERM → 5s → SIGKILL.

    A group that ignores SIGTERM survives the first signal and is killed by
    SIGKILL no earlier than the 5 s grace; its descendant is gone as well.
    """
    pid_file = layout.scratch / "fixture-pid"
    script = f"trap '' TERM; sleep 60 & printf '%s' \"$!\" > '{pid_file}'; while :; do sleep 1; done"
    started = time.monotonic()
    outcome = shell(af_bin, "reviewer", layout, script, timeout_ms=300, outer_timeout=30)
    elapsed = time.monotonic() - started
    assert outcome["timed_out"] is True
    assert outcome["signal"] == 9
    assert outcome["exit_code"] is None
    assert 5.0 <= elapsed < 9.0, elapsed
    assert _proc_entry_gone(int(pid_file.read_text("utf-8")))


def test_normal_exit_reports_the_exit_code_and_reaps_the_group(af_bin: Path, layout: Layout):
    """원장 해당 없음 — 설계 §6·§20.2 PR 8: 정상 종료는 exit code 그대로, 남은 group 구성원은 종료·reap 뒤 반환."""
    pid_file = layout.scratch / "fixture-pid"
    script = f"sleep 60 & printf '%s' \"$!\" > '{pid_file}'; exit 7"
    started = time.monotonic()
    outcome = shell(af_bin, "reviewer", layout, script, timeout_ms=20000)
    assert time.monotonic() - started < 10
    assert outcome["exit_code"] == 7
    assert outcome["signal"] is None
    assert outcome["timed_out"] is False
    assert _proc_entry_gone(int(pid_file.read_text("utf-8")))


def test_exec_failure_is_reported_without_running_anything(af_bin: Path, layout: Layout):
    """원장 해당 없음 — 설계 §9(`unavailable`의 관측 원천): exec 이전 실패는 exit code가 아니라 `spawn_error`로 보고된다."""
    outcome = sandbox_exec(af_bin, "reviewer", layout, [str(layout.scratch / "fixture-missing")])
    assert outcome["spawn_error"] == "ENOENT"
    assert outcome["exit_code"] is None
    assert outcome["timed_out"] is False


def _session_or_group_members(ids: set[int]) -> list[int]:
    """Live pids whose session or process group is one of ``ids``."""
    found = []
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            stat = (entry / "stat").read_text()
        except OSError:
            continue
        fields = stat[stat.rfind(")") + 2 :].split()
        pgrp, session = int(fields[2]), int(fields[3])
        if pgrp in ids or session in ids:
            found.append(int(entry.name))
    return found


ESCAPE_SETPGID = "import os, time; os.setpgid(0, 0); time.sleep(120)"


@pytest.mark.parametrize("ending", ("timeout", "exit"))
def test_descendants_that_left_the_process_group_are_killed_and_reaped(af_bin: Path, layout: Layout, ending: str):
    """원장 #390 — 유지(kill한 하위 프로세스는 reap된 뒤 확인; `setsid`·`setpgid`로 그룹을 벗어난 자손도 subreaper 열거로 kill·reap — 설계 §9 v2.10.2 (d)).

    Three descendants leave the supervised group: ``setsid sleep``, a
    ``setsid`` shell that writes into the checkout after a delay, and a
    process that calls ``setpgid(0, 0)``. Whether the command times out or
    exits by itself, none of them (nor anything in their sessions or groups)
    is alive when ``af`` returns, ``unreaped`` is false, and the delayed
    write never lands in the checkout.
    """
    late = layout.checkout / "fixture-late-write"
    pids = layout.scratch
    script = "\n".join(
        [
            f"setsid sleep 120 & printf '%s' \"$!\" > '{pids}/fixture-a'",
            f"setsid sh -c \"sleep 2.5; printf fixture-leaked > '{late}'\" & printf '%s' \"$!\" > '{pids}/fixture-b'",
            f"/usr/bin/python3 -I -c '{ESCAPE_SETPGID}' & printf '%s' \"$!\" > '{pids}/fixture-c'",
            "sleep 0.3",
            "sleep 30" if ending == "timeout" else "exit 4",
        ]
    )
    outcome = shell(af_bin, "verify", layout, script, timeout_ms=1500)
    escaped = {int((pids / name).read_text("utf-8")) for name in ("fixture-a", "fixture-b", "fixture-c")}
    assert outcome["unreaped"] is False
    assert outcome["timed_out"] is (ending == "timeout")
    if ending == "exit":
        assert outcome["exit_code"] == 4
    for pid in escaped:
        assert _proc_entry_gone(pid), pid
    assert _session_or_group_members(escaped) == []
    time.sleep(3)
    assert not late.exists()


@pytest.mark.parametrize("wrap", [
    pytest.param("{cmd} 2>&1 | head -80", id="pipe_and_redirect"),
    pytest.param("{cmd} | tail -60", id="pipe"),
    pytest.param("{cmd} 2>&1", id="redirect"),
    pytest.param("cd {leader} && {cmd}", id="cd_and"),
])
def test_a_wrapped_lifecycle_command_never_leaves_the_session_silently_unbound(af_bin: Path, tmp_path: Path, wrap: str):
    """원장 #291 — 유지(binding은 단일 직접 호출의 줄 머리 `next_command:`만 읽는다) — 설계 §4.3 INV-9·§8.2 bind exit 2(2026-10-28, v1 agent-flow 0.3.21 실사용 교착 재현): `af start|continue|status`를 파이프·리다이렉트·`cd … &&`로 감싸 실행하면 명령은 돌고 출력도 나오지만 binding은 기록되지 않는다 — 그때 bind hook은 조용히 통과하지 않고 exit 2 + stderr로 "감싸지 않은 직접 호출로 다시 실행"을 그 명령 그대로 안내하며, 직접 호출하면 같은 세션이 결속된다; 이미 결속된 세션의 감싼 `status`에는 안내를 내지 않는다."""
    rp, body, result = _started(af_bin, tmp_path)
    run = body["run"]
    command = wrap.format(cmd=f"af start --composition {sh.COMPOSITION}", leader=rp.leader)
    wrapped = sh.bind_output(rp, result, command, rp.leader, "sess-wrapped")
    assert bh.bindings(rp) == [], "a wrapped command must not bind"
    assert wrapped.returncode == 2, (wrapped.returncode, wrapped.stdout, wrapped.stderr)
    assert "no binding was recorded" in wrapped.stderr
    assert f"af continue --worktree int-{run}" in wrapped.stderr
    direct = sh.bind_output(rp, result, f"af start --composition {sh.COMPOSITION}", rp.leader, "sess-wrapped")
    assert direct.returncode == 0, direct.stderr
    [binding] = bh.bindings(rp)
    assert binding["run"] == run
    status = sh.af(rp, "status", cwd=sh.ws_of(body))
    piped = sh.bind_output(rp, status, "af status | head -5", sh.ws_of(body), "sess-wrapped")
    assert piped.returncode == 0 and piped.stderr == "", piped.stderr


def test_continue_and_status_project_whether_the_current_attempt_has_a_bound_session(af_bin: Path, tmp_path: Path):
    """원장 #291 — 유지(binding은 직접 호출의 출력에서만) / #181 — 유지(차단 0, 표시만) — 설계 §33.8 (2)(2026-10-28, G46): 결속 여부는 binding 로그의 투영이다 — 현재 attempt에 live owner binding이 없으면 `continue`의 `observed.binding`은 `unbound`이고 stderr `binding_hint:` 줄이 감싸지 않은 직접 호출을 안내하며(stdout v1 줄 집합은 닫힌 그대로) `status` run 행도 `binding: unbound`다; 직접 호출로 결속한 뒤에는 `bound`이고 안내 줄이 없다. Decision은 두 경우 같다."""
    rp, body, result = _started(af_bin, tmp_path)
    run, ws = body["run"], sh.ws_of(body)
    before = sh.af(rp, "continue", "--run", run, cwd=ws)
    assert sh.report(before)["observed"]["binding"] == "unbound"
    hint = [l for l in before.stderr.splitlines() if l.startswith("binding_hint: ")]
    assert len(hint) == 1 and f"af continue --worktree int-{run}" in hint[0], before.stderr
    sh.lines(before)  # the v1 stdout line set stays closed (#291)
    assert _row(sh.af(rp, "status", cwd=rp.leader), run)["binding"] == "unbound"
    bound = sh.bind_output(rp, result, f"af start --composition {sh.COMPOSITION}", rp.leader, "sess-owner")
    assert bound.returncode == 0, bound.stderr
    after = sh.af(rp, "continue", "--run", run, cwd=ws)
    assert sh.report(after)["observed"]["binding"] == "bound"
    assert not any(l.startswith("binding_hint: ") for l in after.stderr.splitlines())
    assert _row(sh.af(rp, "status", cwd=rp.leader), run)["binding"] == "bound"
    assert sh.report(after)["decision"] == sh.report(before)["decision"]


def test_continue_names_what_keeps_the_tree_dirty_and_the_spec_artifact_is_committed_with_the_work(af_bin, tmp_path):
    """원장 #291 — 유지(조용한 막힘 0: 출력이 다음 행동을 말한다) — 설계 §33.13(2026-10-29 on arm 실관측): 작업을 commit했지만 run의 spec artifact `.agent-flow/spec.md`를 commit하지 않은 ws에서 `continue`는 stderr `tree_hint:`로 commit되지 않은 경로를 이름 붙이고(stdout v1 줄 집합은 닫힌 그대로), 경로는 ledger에 들어가지 않는다; 다 commit하면 hint가 사라지고 verify로 간다. work prompt와 P1 금지 문장은 spec artifact를 작업과 함께 commit하라고 말한다."""
    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.to_work(rp, run)
    (ws / "feature.txt").write_text("done\n", encoding="utf-8")
    rp.git("add", "feature.txt", cwd=ws)
    rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "work", cwd=ws)
    dirty = sh.af(rp, "continue", "--run", run, cwd=ws)
    assert dirty.returncode == 0, dirty.stderr
    [hint] = [l for l in dirty.stderr.splitlines() if l.startswith("tree_hint:")]
    assert ".agent-flow/spec.md" in hint.split("—")[1] and "feature.txt" not in hint
    assert "tree_hint" not in dirty.stdout
    ledger = (rp.common / "agent-flow" / "runs" / run / "ledger.jsonl").read_text()
    assert "not committed" not in ledger
    rendered = [r["payload"] for r in sh.records(rp, run) if r["type"] == "render.emitted"][-1]
    text = (rp.common / "agent-flow" / rendered["render_ref"]["path"]).read_text()
    assert "commit `.agent-flow/spec.md` with your work" in text and "commit it with your work" in text
    sh.commit_spec(rp, ws)
    clean = sh.af(rp, "continue", "--run", run, cwd=ws)
    assert "tree_hint:" not in clean.stderr
    types = [r["type"] for r in sh.records(rp, run)]
    assert "evidence.verify" in types or "evidence.tree" in types


def test_work_committed_before_the_work_node_is_entered_still_exits_the_first_round(af_bin, tmp_path):
    """원장 #291 — 유지(조용한 막힘 0) — 설계 §32.14 agent_step 종료 키(2026-10-29 개정, C-skill Stage P 실관측): 세션이 plan 제출 뒤·plan→work 전환 `continue` 전에 작업을 commit하면 그 tree는 work 진입 전에 기록된다. 첫 라운드의 창은 그 invocation이 결속한 `plan.validated`부터라 승인 뒤의 그 commit이 이 노드의 작업이고(그 전의 spec commit은 시작점), 다음 `continue`가 `exited`로 verify에 간다 — 빈 commit을 요구하지 않는다. rework 라운드는 여전히 진입 시점 tree와 다른 새 commit이 있어야 끝난다."""
    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.commit_spec(rp, ws)
    assert sh.cont(rp, run).returncode == 0  # spec → plan
    assert sh.submit_plan(rp, run).returncode == 0
    (ws / "feature.txt").write_text("done\n", encoding="utf-8")
    rp.git("add", "feature.txt", cwd=ws)
    rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "early work", cwd=ws)
    head = rp.git("rev-parse", "HEAD", cwd=ws).strip()
    # plan → work, observing the early commit; with PR 12 the same call may run
    # on through verify to the review node (rc 2 = blocked review_unavailable here).
    assert sh.cont(rp, run).returncode in (0, 2)
    # §35 4: the work leaves with the handoff that states its open decisions.
    scratch = ws / ".agent-flow-scratch"
    scratch.mkdir(exist_ok=True)
    (scratch / "handoff.json").write_text(json.dumps(sh.handoff_doc(rp, run, ws, "early", open_decisions=[])))
    sh.cont(rp, run)
    edges = [r["payload"] for r in sh.records(rp, run) if r["type"] == "edge.taken"]
    assert any(e["key"] == "exited" for e in edges), [e["key"] for e in edges]
    records = {r["seq"]: r for r in sh.records(rp, run)}
    [exited] = [e for e in edges if e["key"] == "exited"]
    assert records[exited["facts"][0]]["payload"]["sha"] == head  # the early commit is this round's work


def test_work_committed_and_observed_at_the_plan_node_still_exits_the_first_round(af_bin, tmp_path):
    """원장 #291 — 유지(조용한 막힘 0) — 설계 §32.14 agent_step 종료 키(2026-11-07 개정, Stage 3 파일럿 실관측 3/6 run): 세션이 plan을 내기 **전에** 작업을 commit하고 `continue`가 그 tree를 plan 노드에서 기록하면, `plan.validated`부터 여는 창으로는 그 commit이 work의 시작점이 되어 첫 라운드가 끝나지 않는다(유효한 handoff 뒤에도 `render` — 교착). 첫 라운드의 창은 plan 노드 진입부터다: spec commit(그 전)은 여전히 시작점이고, plan 노드에서 기록된 commit은 이 노드의 작업이라 handoff 뒤 `continue`가 `exited`로 verify에 간다. rework 라운드 규칙은 그대로."""
    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.commit_spec(rp, ws)
    assert sh.cont(rp, run).returncode == 0  # spec → plan
    (ws / "feature.txt").write_text("done\n", encoding="utf-8")
    rp.git("add", "feature.txt", cwd=ws)
    rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "work before the plan", cwd=ws)
    head = rp.git("rev-parse", "HEAD", cwd=ws).strip()
    sh.cont(rp, run)  # still the plan node: the early commit is recorded here
    trees = [r for r in sh.records(rp, run) if r["type"] == "evidence.tree"]
    assert trees and trees[-1]["payload"]["sha"] == head
    assert sh.submit_plan(rp, run).returncode == 0
    assert sh.cont(rp, run).returncode in (0, 2)  # plan → work
    scratch = ws / ".agent-flow-scratch"
    scratch.mkdir(exist_ok=True)
    (scratch / "handoff.json").write_text(json.dumps(sh.handoff_doc(rp, run, ws, "early", open_decisions=[])))
    sh.cont(rp, run)
    edges = [r["payload"] for r in sh.records(rp, run) if r["type"] == "edge.taken"]
    assert any(e["key"] == "exited" for e in edges), [e["key"] for e in edges]
    records = {r["seq"]: r for r in sh.records(rp, run)}
    [exited] = [e for e in edges if e["key"] == "exited"]
    assert records[exited["facts"][0]]["payload"]["sha"] == head


# --- §18 R12·R13 / §10 names closed by `feat/1a-guard-coherence` (design §32.x) -------------


def test_commit_graph_rewrite_is_observed_not_blocked(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §7.2 보안 digest 집합(multi r1 U4·R13 D-M5): `objects/info/commit-graph`는 관측 축이다 — run 중 사용자(또는 host 세션)의 `git commit-graph write`는 `repo_metadata_tampered`가 아니고 같은 run이 그대로 전진한다(대조군: `info/attributes` 변경은 차단)."""
    rp, a, _ = _started(af_bin, tmp_path)
    run, ws = a["run"], sh.ws_of(a)
    cont = lambda: sh.af(rp, "continue", "--run", run, cwd=ws)  # noqa: E731
    before = sh.report(cont())["decision"]
    rp.git("commit-graph", "write", "--reachable")
    assert (rp.common / "objects" / "info" / "commit-graph").is_file()
    after = cont()
    assert after.returncode == 0, after.stdout + after.stderr
    assert sh.report(after)["decision"] == before
    assert sh.report(after)["decision"].get("reason") != "repo_metadata_tampered"
    (rp.common / "info" / "attributes").write_text("* filter=evil\n")
    assert sh.report(cont())["decision"] == {"decision": "blocked", "reason": "repo_metadata_tampered"}


def test_current_phase_projection_matches_v1_phase_names(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §5 `status_json` v1 바이트 호환·§10.3 노드 `phase`(§10 그래프 1단계 guard): `status_json.current_phase`는 활성 노드의 core-stage1 `phase` 선언 — spec `spec_pending` → plan `planned` → work `executing` → verify·review `verifying` — 이고 v1 phase 이름 밖의 값은 없다."""
    import review_helpers as rh
    import verify_helpers as vh

    rp = sh.setup(af_bin, tmp_path, files={"gate.py": rh.PASS_GATE})
    sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml", rh.profile_yaml())
    body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp, rh.SPEC)))
    run, ws = body["run"], sh.ws_of(body)
    phase = lambda: sh.status_json(sh.af(rp, "status", "--run", run))["current_phase"]  # noqa: E731
    assert phase() == "spec_pending"
    sh.commit_spec(rp, ws)
    assert sh.cont(rp, run).returncode == 0
    assert phase() == "planned"
    assert sh.submit_plan(rp, run).returncode == 0
    assert sh.cont(rp, run).returncode == 0
    assert phase() == "executing"
    vh.work(rp, body, {"flag.txt": "x\n"})
    result = vh.cont(rp, body)
    assert vh.decision(result) == {"decision": "blocked", "reason": "review_unavailable"}, result.stdout
    assert phase() == "verifying"
