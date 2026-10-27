"""Command dispatch guards (design §6, packaging r1 §5.1 (1) `agent-flow-kit <dir>` shorthand, #200)."""

from __future__ import annotations

import json
from pathlib import Path

import pytest

import install_helpers as ih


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
    for word in ("start", "abort", "doctor"):
        shadow = ih.run(af_bin, word, cwd=leader, home=home)
        assert shadow.returncode == 2 and shadow.stdout == "", word
        assert ih.tree_state(leader) == before, word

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
