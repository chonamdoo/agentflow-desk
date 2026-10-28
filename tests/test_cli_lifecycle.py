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
