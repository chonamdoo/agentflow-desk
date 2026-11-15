"""int_moved 면제(별개 결함, 사용자 결정 대기) — 통합 노드 안에서 제어기가 자기 대기 단계로 보는 관측이 실은 사용자 바이트를
담고 있으면 `continue`가 기록 없이 `merge`를 되풀이한다.

재현: 가지가 모두 끝난 뒤 통합 중 제어기가 `integration.merged` 기록 뒤(`recorded:<task>`) 또는 int ref CAS 뒤·checkout 전
(`moved:<task>`)에 죽는다(`AF_TEST_INTEGRATE_PAUSE`, test_parallel F8과 같은 장치). 그 사이 사용자가 int ws에 무시되지 않는
untracked 파일을 둔다. 다음 `continue`의 관측은 `evidence.tree{sha: 기록된 head 또는 그 앞 head, clean: false}`다.
`int_moved(integrating=true)`(crates/af-core/src/next.rs:2848-2853)의 면제 `merged.is_some() && (sha == expected ||
previous == Some(&sha))`는 clean과 무관하게 이 관측을 제어기의 대기 단계로 보아 Blocked를 내지 않고 Decision은 `merge`다.
`integrate::run`의 `materialize`는 사용자 파일 때문에 `clean(previous)`가 false라 거부하고(옳다: 사용자 바이트 불가침)
`Ran{int_moved}`를 기록 없이 돌려준다. 다음 `continue`도 같다 — rc 0, `merge`, 레코드 0.

기대(이 시험이 고정하려는 것): 기록된 `blocked(int_moved)`(재평가형)이고 파일은 그대로다. 사용자가 파일을 치우면 같은 run이
`done`에 닿고 각 가지는 정확히 한 번 merge된다. main(fa1211a)에서는 네 cut 모두 실패한다(RED).
"""

from __future__ import annotations

import subprocess
from pathlib import Path

import pytest

import install_helpers as ih
import start_helpers as sh
import test_parallel as tp
import test_spec_revision_fanout as sr

USER_BYTES = "user bytes\n"
TRACKED = "README.md"  # tracked in the integration workspace, written by no branch (scope src/a, src/b)


def killed_during_integration(rp, body, cut: str, extra_env: dict | None = None) -> None:
    """`continue` stopped at ``cut`` (SIGSTOP from the fail-only seam), then killed."""
    paused = subprocess.Popen([str(rp.binary), "continue", "--run", body["run"]], cwd=rp.leader,
                              env=ih.env(rp.home, {"AF_TEST_INTEGRATE_PAUSE": cut, **(extra_env or {})}),
                              stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, text=True, start_new_session=True)
    status = Path(f"/proc/{paused.pid}/status")
    try:
        tp.wait(lambda: paused.poll() is None and status.exists() and
                any(line.startswith("State:") and "T" in line for line in status.read_text().splitlines()), 120)
    finally:
        # Always kill and reap the paused controller, also when the wait fails.
        paused.kill()
        paused.communicate(timeout=10)


@pytest.mark.parametrize("cut", ["recorded:t1", "moved:t1", "recorded:t2", "moved:t2"])
def test_a_user_file_in_the_integration_workspace_after_a_crash_is_a_recorded_int_moved(af_bin: Path, tmp_path: Path,
                                                                                        cut: str):
    rp, body = tp.setup(af_bin, tmp_path)
    tp.to_spawn(rp, body)
    assert tp.done_with(tp.launch(rp, body))[0] == 0
    killed_during_integration(rp, body, cut)
    mine = sh.ws_of(body) / "users-own-file.txt"
    mine.write_text(USER_BYTES, encoding="utf-8")
    seen = []
    for _ in range(3):
        before = len(sh.records(rp, body["run"]))
        result = sh.cont(rp, body["run"])
        step = (result.returncode, tp.decision(result), len(sh.records(rp, body["run"])) - before)
        assert not (seen and seen[-1][:2] == step[:2] == (0, {"decision": "merge"}) and step[2] == 0), \
            f"`continue` repeats `merge` (rc 0) and records nothing: {seen + [step]}"
        seen.append(step)
        if step[1].get("decision") == "blocked":
            break
    assert seen[-1][1] == {"decision": "blocked", "reason": "int_moved"}, seen
    assert sh.of_type(rp, body["run"], "run.blocked")[-1]["payload"] == {"reason": "int_moved"}
    assert mine.read_text(encoding="utf-8") == USER_BYTES
    mine.unlink()
    resumed = sh.cont(rp, body["run"])
    assert tp.decision(resumed) == {"decision": "done"}, resumed.stdout + resumed.stderr
    assert [m["task"] for m in tp.records(rp, body, "integration.merged")] == ["t1", "t2"]


# --- 관측자(`managed::observe_tree`)의 P2 재기술과 면제 축소를 따로 고정하는 가드 ------------------------------------------
#
# 위 시험은 "사용자 파일 → 기록된 blocked"만 본다. 아래는 그 고침의 두 조각이 각각 떨어져 나가는 변이를 잡는다.
# 특히 P2(`moved:` cut: HEAD = 기록된 head, index·worktree = 이전 head의 tree)를 관측자가 "이전 head, clean"으로 기술하는
# 블록을 지워도, 확장된 SPEC overlay가 같은 상태를 `spec_overlay: true`인 clean 관측으로 덮어 주므로 위 시험은 계속 통과한다.
# (a)가 그 차이(`spec_overlay` 유무)를 직접 본다.

def to_integration(af_bin: Path, tmp_path: Path, *, parallel_run=None):
    """가지가 모두 끝난 run과, 통합 `continue` 직전의 int head(첫 `integration.merged`의 이전 head)."""
    if parallel_run is None:
        rp, body = tp.setup(af_bin, tmp_path)
        tp.to_spawn(rp, body)
        assert tp.done_with(tp.launch(rp, body))[0] == 0
    else:
        rp, body = parallel_run.rp, parallel_run.body
        tp.to_spawn(rp, body)
        assert parallel_run.finished(parallel_run.launch())[0] == 0
    return rp, body, ih.git(sh.ws_of(body), "rev-parse", "HEAD")


def previous_head(rp, body, first_base: str) -> str:
    """int chain의 끝 바로 앞 head: 기록된 merge가 하나면 통합 전 head, 둘이면 첫 merge의 결과."""
    heads = [first_base] + [m["payload"]["sha"] for m in tp.records(rp, body, "integration.merged")]
    assert len(heads) >= 2, heads
    return heads[-2]


@pytest.mark.parametrize("cut", ["moved:t1", "moved:t2"])
def test_a_crash_between_the_ref_move_and_the_checkout_is_observed_as_the_clean_previous_head_without_overlay(
        af_bin: Path, tmp_path: Path, cut: str):
    """P2 재기술 가드 — `moved:<task>`(int ref는 CAS로 움직였고 checkout 전에 제어기가 죽음)에서 사용자가 아무것도 바꾸지 않으면
    int ws는 HEAD = 기록된 head, index·worktree = 이전 head의 tree다. 다음 `continue`가 기록하는 `evidence.tree`는 그 내용이
    속한 commit을 말해야 한다: `{sha: 이전 head, clean: true}`이고 `tree_hash`는 그 commit의 tree(int ws의
    `git rev-parse <이전>^{tree}`). `spec_overlay`가 붙으면 안 된다 — 이 상태는 SPEC 편집이 아니라 제어기 자신의 대기 단계이므로
    관측자가 직접 기술해야 하고, SPEC overlay가 우연히 같은 clean 모양을 내는 것에 기대면 안 된다. 관측자의 이 블록만 지우면
    overlay가 `spec_overlay: true`를 달아 이 시험이 RED가 된다(af-core 축소·SPEC overlay 확장만으로는 위 사용자 파일 시험이 통과한다)."""
    rp, body, base = to_integration(af_bin, tmp_path)
    killed_during_integration(rp, body, cut)
    previous = previous_head(rp, body, base)
    ws = sh.ws_of(body)
    assert ih.git(ws, "rev-parse", "HEAD") != previous, "the ref has moved"
    assert ih.git(ws, "status", "--porcelain", "--untracked-files=no") != "", "the checkout has not happened"
    before = len(tp.records(rp, body))
    result = sh.cont(rp, body["run"])
    assert result.returncode == 0, result.stdout + result.stderr
    final = tp.records(rp, body, "integration.merged")[-1]["payload"]["sha"]
    trees = [r["payload"] for r in tp.records(rp, body, "evidence.tree")]
    # Observations this `continue` added before the integration ended: the observer's description of the crash state.
    # Where the controller had already recorded the same observation (`moved:t1`: the head before any merge, clean) the
    # identical row is not recorded again, so there may be none; what is recorded must be the previous head, clean.
    added = [r["payload"] for r in tp.records(rp, body)[before:] if r["type"] == "evidence.tree"
             and r["payload"]["sha"] != final]
    assert all((t["sha"], t["clean"]) == (previous, True) for t in added), added
    assert all("spec_overlay" not in t for t in trees), [t for t in trees if "spec_overlay" in t]
    latest = [t for t in trees if t["sha"] == previous][-1]
    assert latest["clean"] is True and latest["tree_hash"] == ih.git(ws, "rev-parse", f"{previous}^{{tree}}"), latest
    assert tp.decision(result) in ({"decision": "merge"}, {"decision": "done"}), result.stdout


@pytest.mark.parametrize("cut", ["recorded:t1", "moved:t1", "recorded:t2", "moved:t2"])
def test_a_modified_tracked_file_after_a_crash_is_a_recorded_int_moved_and_stays_until_restored(
        af_bin: Path, tmp_path: Path, cut: str):
    """추적 파일 수정 가드 — 위 시험의 사용자 바이트는 untracked 파일이다. 통합 중 int ws의 **추적** 파일(어떤 가지도 쓰지 않는
    `README.md`)을 바꾸면 index·worktree는 어느 commit의 tree와도 같지 않다. 관측자는 이전 head로 재기술하지 않고(내용이 다르다)
    있는 그대로 dirty로 기록하며, 면제는 clean인 이전 head 관측에만 적용되므로 기록된 `blocked(int_moved)`다. 수정은 그대로 남고
    (`merge`의 `read-tree -u`가 덮지 않는다), 사용자가 되돌리면 같은 run이 `done`에 닿고 가지마다 merge 1회다. 면제를 clean과
    무관하게 되돌리면 이 시험이 무기록 `merge` 루프로 RED가 된다."""
    rp, body, _ = to_integration(af_bin, tmp_path)
    killed_during_integration(rp, body, cut)
    tracked = sh.ws_of(body) / TRACKED
    original = tracked.read_text(encoding="utf-8")
    assert original, f"{TRACKED} must be tracked and non-empty in the integration workspace"
    tracked.write_text(original + USER_BYTES, encoding="utf-8")
    seen = []
    for _ in range(3):
        before = len(sh.records(rp, body["run"]))
        result = sh.cont(rp, body["run"])
        step = (result.returncode, tp.decision(result), len(sh.records(rp, body["run"])) - before)
        assert not (seen and seen[-1][:2] == step[:2] == (0, {"decision": "merge"}) and step[2] == 0), \
            f"`continue` repeats `merge` (rc 0) and records nothing: {seen + [step]}"
        seen.append(step)
        if step[1].get("decision") == "blocked":
            break
    assert seen[-1][1] == {"decision": "blocked", "reason": "int_moved"}, seen
    assert sh.of_type(rp, body["run"], "run.blocked")[-1]["payload"] == {"reason": "int_moved"}
    assert tracked.read_text(encoding="utf-8") == original + USER_BYTES
    tracked.write_text(original, encoding="utf-8")
    resumed = sh.cont(rp, body["run"])
    assert tp.decision(resumed) == {"decision": "done"}, resumed.stdout + resumed.stderr
    assert [m["task"] for m in tp.records(rp, body, "integration.merged")] == ["t1", "t2"]


def test_a_spec_edit_does_not_hide_a_user_file_in_the_integration_workspace(af_bin: Path, tmp_path: Path):
    """SPEC overlay 한계 가드 — 통합 중 죽은 뒤(`moved:t1`: ref 이동 후 checkout 전) host가 SPEC artifact를 편집한 상태는 이전
    head의 tree + SPEC 편집이라 `{sha: 이전 head, clean: true, spec_overlay: true}`로 기술돼 `spec.observed`가 된다
    (test_spec_revision_fanout의 부분 통합 시험과 같은 상태). 그 옆에 무시되지 않은 사용자 파일이 함께 있으면 overlay는 SPEC
    경로 하나만의 차이일 때만 적용되므로 거부하고 dirty 그대로 기록되어 기록된 `blocked(int_moved)`다: overlay가 사용자 파일을
    덮으면 안 된다. 두 변경 모두 그대로 남고, 사용자 파일을 치우면 run은 SPEC 편집을 `spec.observed`로 받아 `wait(spec_delta_pending)`로
    진행한다."""
    run = sr.parallel(af_bin, tmp_path)
    try:
        rp, body, _ = to_integration(af_bin, tmp_path, parallel_run=run)
        killed_during_integration(rp, body, "moved:t1", sr.HOST)
        run.edit(sr.S2)
        spec = (run.ws / sh.SPEC_PATH).read_text(encoding="utf-8")
        mine = run.ws / "users-own-file.txt"
        mine.write_text(USER_BYTES, encoding="utf-8")
        blocked = run.cont()
        assert tp.decision(blocked) == {"decision": "blocked", "reason": "int_moved"}, blocked.stdout + blocked.stderr
        assert sh.of_type(rp, body["run"], "run.blocked")[-1]["payload"] == {"reason": "int_moved"}
        assert mine.read_text(encoding="utf-8") == USER_BYTES
        assert (run.ws / sh.SPEC_PATH).read_text(encoding="utf-8") == spec
        mine.unlink()
        resumed = run.cont()
        assert tp.decision(resumed) == {"decision": "wait", "on": "spec_delta_pending"}, resumed.stdout + resumed.stderr
        assert run.digest(), "the SPEC edit became the run's spec.observed"
        assert (run.ws / sh.SPEC_PATH).read_text(encoding="utf-8") == spec
    finally:
        run.close()
