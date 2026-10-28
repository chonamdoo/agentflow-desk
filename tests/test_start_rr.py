"""PR 9 re-review guards (design v2.10.11 §32.11; Opus re-review X1–X10, N7).

Fault seams (design §19 T3): `AF_TEST_START_FAULT=<step>` makes `start` fail
or die at a named step (`kill_after_genesis`: right after the genesis ledger
is durable, before the claim); `AF_TEST_CONTINUE_FAULT=contended` makes every
observation round of `continue` see a moved ledger tail.
"""

from __future__ import annotations

import json
import os
import subprocess
from pathlib import Path

import boundary_helpers as bh
import install_helpers as ih
import ledger_fixture as lf
import start_helpers as sh

PY = {"pyproject.toml": "[project]\nname = \"x\"\n"}
TOKEN = "ghp_0123456789abcdefghijABCDEFGHIJ012345"


def _journals(rp) -> list[Path]:
    directory = rp.common / "agent-flow" / "starts"
    return sorted(directory.glob("*.json")) if directory.exists() else []


def _interrupted(rp) -> list[dict]:
    return sh.report(sh.af(rp, "status"))["interrupted_starts"]


def _kill_after_worktree(rp) -> dict:
    killed = sh.start(rp, extra_env={"AF_TEST_START_FAULT": "kill_after_worktree"})
    assert killed.returncode not in (0, 1, 2), killed.returncode
    [orphan] = _interrupted(rp)
    return orphan


# --- X1: the genesis ledger is the commit point ----------------------------------------------


def test_a_start_killed_after_genesis_is_a_run_recovery_never_deletes(af_bin: Path, tmp_path: Path):
    """원장 #81·#91 — 유지(잔류 0은 commit 전까지; 미커밋 ws 작업 보존) — 설계 §6·§14.1 v2.10.11·INV-6: genesis ledger 뒤에 죽은 start의 run은 `continue`로 이어지고, 다른 `start`의 복구는 그 run의 ledger·ws·작업을 지우지 않는다(X1)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    killed = sh.start(rp, extra_env={"AF_TEST_START_FAULT": "kill_after_genesis"})
    assert killed.returncode not in (0, 1, 2), killed.returncode
    [run] = sh.residue(rp)["runs"]
    ws = Path(sh.one(rp, run, "ws.allocated")["path"])
    resumed = sh.af(rp, "continue", "--run", run, cwd=ws)
    assert resumed.returncode == 0, resumed.stdout + resumed.stderr
    assert sh.claim(rp, run).exists()
    (ws / "work.txt").write_text("uncommitted work\n")
    before = sh.ledger_path(rp, run).read_bytes()
    second, _ = sh.ok_start(rp)
    assert sh.ledger_path(rp, run).read_bytes() == before
    assert (ws / "work.txt").read_text() == "uncommitted work\n"
    assert {run, second["run"]} <= set(sh.residue(rp)["runs"])
    assert _journals(rp) == [] and _interrupted(rp) == []


# --- X2: journal fields are validated ---------------------------------------------------------


def test_a_forged_journal_is_reported_and_never_acted_on(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 v2.10.11·INV-3·INV-8: journal 필드가 run id에서 유도한 값과 다르면 손대지 않는다 — 위조 journal로 임의 디렉터리 삭제·leader 브랜치 삭제 0(X2)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    victim = tmp_path / "victim"
    (victim / "sub").mkdir(parents=True)
    (victim / "sub" / "keep.txt").write_text("user data\n")
    rp.git("branch", "victim")
    oid = rp.git("rev-parse", "refs/heads/victim")
    run = "01a18000-0000-7000-8000-000000000001"
    directory = rp.common / "agent-flow" / "starts"
    directory.mkdir(parents=True, exist_ok=True)
    for branch in ("refs/heads/victim", "refs/heads/main"):
        (directory / f"{run}.json").write_text(json.dumps({
            "run": run, "ws_name": f"int-{run}", "ws": str(victim), "branch": branch, "base": oid,
            "reuse": False, "dirs": [str(tmp_path)], "worktree_added": True, "branch_created": True}))
        sh.ok_start(rp)
        assert (victim / "sub" / "keep.txt").exists()
        assert {"refs/heads/victim", "refs/heads/main"} <= set(sh.branches(rp))
        [row] = _interrupted(rp)
        assert row["run"] == run and row["state"] == "damaged", row


# --- X3: spec ids ----------------------------------------------------------------------------------


def test_secret_shaped_and_overlong_spec_ids_are_refused(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(잔류 0) — 설계 §5·§6 v2.10.11: `spec_id`는 64자 상한 + 열거 자유 문자열 — 비밀 모양 id는 `secret_shaped` rc 2·원문 0(X3)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    before = sh.residue(rp)
    spec = sh.write(tmp_path / "spec.md", f"- {TOKEN}: a (verify: manual)\n")
    result = sh.start(rp, "--spec", str(spec))
    assert sh.refused(result)["refused"] == "secret_shaped"
    assert TOKEN not in result.stdout + result.stderr
    spec = sh.write(tmp_path / "spec.md", f"- {'S' * 65}: a (verify: manual)\n")
    assert sh.refused(sh.start(rp, "--spec", str(spec)))["refused"] == "spec_invalid"
    assert sh.residue(rp) == before


# --- X4: isolation and closing ----------------------------------------------------------------------


def test_a_journal_that_cannot_be_undone_blocks_no_other_start_and_abort_closes_it(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지 — 설계 §6·§14.1 v2.10.11(3차 리뷰)·INV-8·INV-9: 중단 journal(잠긴 orphan worktree)은 그 run만의 `pending` 항목 — 다른 start는 rc 0, `abort --run`이 journal을 닫고 남긴 것을 보고(X4)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    orphan = _kill_after_worktree(rp)
    rp.git("worktree", "lock", orphan["ws"])
    for _ in range(2):
        sh.ok_start(rp)
    [row] = _interrupted(rp)
    assert row["run"] == orphan["run"] and row["state"] == "pending", row
    assert f"af abort --run {orphan['run']}" in row["recovery"]
    closed = sh.af(rp, "abort", "--run", orphan["run"])
    assert closed.returncode == 0, closed.stdout + closed.stderr
    assert orphan["ws"] in json.dumps(sh.report(closed)["left"])
    assert _interrupted(rp) == [] and _journals(rp) == []


def test_recovery_keeps_an_orphan_ws_that_has_work(af_bin: Path, tmp_path: Path):
    """원장 #91·#126 — 유지(미커밋·커밋 작업이 있는 ws는 지우지 않음) — 설계 §6 v2.10.11(3차 리뷰): 다른 start는 손대지 않고, `abort --run`은 base 그대로인 ws만 지운다(X4)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    orphan = _kill_after_worktree(rp)
    ws = Path(orphan["ws"])
    head = rp.commit(ws, "x.txt", "x\n", "work in the orphan")
    sh.ok_start(rp)
    assert ws.is_dir() and rp.git("rev-parse", "HEAD", cwd=ws) == head
    assert f"refs/heads/int-{orphan['run']}" in sh.branches(rp)
    [row] = _interrupted(rp)
    assert row["state"] == "pending"
    assert sh.af(rp, "abort", "--run", orphan["run"]).returncode == 0
    # 최종 리뷰 개정: the ws with work is moved aside (never deleted), its commits stay on the branch.
    [moved] = list((ws.parent / ".aborted").iterdir())
    assert (moved / "x.txt").read_text() == "x\n" and _interrupted(rp) == []
    assert f"refs/heads/int-{orphan['run']}" in sh.branches(rp)
    assert rp.git("rev-parse", f"refs/heads/int-{orphan['run']}") == head


def test_a_damaged_journal_is_reported_and_closed_by_abort(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6·§14.1 v2.10.11·INV-9: 손상 journal은 `damaged`로 보고되고 다른 start를 막지 않으며, `abort --run`이 run id에서 유도한 이름만 정리하고 닫는다 — 사람 파일 편집 0(X4)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    before = sh.residue(rp)
    orphan = _kill_after_worktree(rp)
    [journal] = _journals(rp)
    journal.write_text(journal.read_text()[:-20])
    [row] = _interrupted(rp)
    assert row["run"] == orphan["run"] and row["state"] == "damaged"
    sh.ok_start(rp)
    assert [r["run"] for r in _interrupted(rp)] == [orphan["run"]]
    closed = sh.af(rp, "abort", "--run", orphan["run"])
    assert closed.returncode == 0, closed.stdout + closed.stderr
    after = sh.residue(rp)
    assert orphan["ws"] not in after["worktrees"]
    assert f"refs/heads/int-{orphan['run']}" not in after["branches"]
    assert len(after["worktrees"]) == len(before["worktrees"]) + 1  # the second start's ws
    assert _interrupted(rp) == [] and _journals(rp) == []


# --- X5: reflog anchor expiry ------------------------------------------------------------------------


def test_an_expired_reflog_anchor_still_accepts_a_fast_forward(af_bin: Path, tmp_path: Path):
    """원장 #165 — 유지(정상 pull은 정지 사유가 아님) — 설계 §5 v2.10.11: 기준선 OID가 `new`인 reflog 줄이 만료로 사라져도 그 OID가 `old`인 첫 줄부터 검증 — 정상 ff는 `unrecorded`가 아니다(X5)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    run, ws = body["run"], sh.ws_of(body)
    baseline, _ = bh.fast_forward_leader(rp)
    reflog = rp.common / "logs" / "HEAD"
    entries = reflog.read_text().splitlines(keepends=True)
    first = next(i for i, line in enumerate(entries) if line.split(" ")[0] == baseline)
    reflog.write_text("".join(entries[first:]))  # what `git reflog expire` leaves behind
    result = sh.af(rp, "continue", "--run", run, cwd=ws)
    assert result.returncode == 0, result.stdout
    assert all(o["payload"].get("head_drift") is None for o in sh.of_type(rp, run, "leader.observed"))


# --- X6: repo-id ---------------------------------------------------------------------------------------


def test_install_creates_the_repo_id_and_a_damaged_one_is_restored_from_the_runs(af_bin: Path, tmp_path: Path):
    """원장 #140 — 유지(registration identity, 유도값 금지) — 설계 §3 v2.10.11: install이 `repo-id`를 만들고 run은 `run.created.repo_id`로 기록한다; 손상된 id는 활성 run의 기록이 일치하면 그 값으로 복원(새 id 아님), 활성 run의 기록이 없으면 `start`가 새 id를 만든다(3차 리뷰) — 사람 파일 편집 0(X6)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    path = rp.common / "agent-flow" / "repo-id"
    recorded = path.read_text().strip()
    body, _ = sh.ok_start(rp)
    assert sh.one(rp, body["run"], "run.created")["repo_id"] == recorded
    path.write_text("garbage\n")
    again, _ = sh.ok_start(rp)
    assert path.read_text().strip() == recorded and sh.ws_of(again).parent.name == recorded
    # No active run records an id: start makes a fresh one (3차 리뷰).
    fresh = sh.setup(af_bin, tmp_path / "fresh", files=PY)
    (fresh.common / "agent-flow" / "repo-id").write_text("garbage\n")
    made, _ = sh.ok_start(fresh)
    new = (fresh.common / "agent-flow" / "repo-id").read_text().strip()
    assert new != "garbage" and sh.ws_of(made).parent.name == new


def test_abort_seals_into_the_run_dir_when_the_repo_id_is_unusable(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §5 v2.10.11 archive 경계: `repo-id`를 쓸 수 없으면(손상 + 활성 run 기록이 갈림) run 디렉터리 안 `archive/`에 같은 형식으로 봉인하고 abort는 성공(X6·설계 정합 4)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    runs = [lf.run_id(7), lf.run_id(8)]
    for run, repo_id in zip(runs, ("01a18000-0000-7000-8000-0000000000a1", "01a18000-0000-7000-8000-0000000000b2")):
        records = lf.base_run()
        records[0] = lf.run_created(repo_id=repo_id)
        lf.write_run(rp.common, run, records)
    (rp.common / "agent-flow" / "repo-id").write_text("garbage\n")
    ledger = sh.ledger_path(rp, runs[0])
    ledger.write_bytes(ledger.read_bytes()[:-10])
    result = sh.af(rp, "abort", "--run", runs[0])
    assert result.returncode == 0, result.stderr
    archive = Path(sh.report(result)["archive"])
    assert archive.is_relative_to(lf.run_dir(rp.common, runs[0]))
    assert json.loads((archive / "seal.json").read_text())["kind"] == "corrupt"


# --- X7, X8, X10, N7 -------------------------------------------------------------------------------------


def test_the_stale_lock_hint_runs_where_it_says(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 v2.10.11: `status`의 `stale_index_lock{command, cwd}`를 그 `cwd`에서 실행하면 통과한다(X7)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    lock = rp.common / "worktrees" / f"int-{body['run']}" / "index.lock"
    lock.write_text("")
    os.utime(lock, (1_700_000_000, 1_700_000_000))
    [row] = [r for r in sh.report(sh.af(rp, "status"))["runs"] if r["run"] == body["run"]]
    hint = row["stale_index_lock"]
    words = hint["command"].split()
    assert words[0] == "af"
    result = sh.af(rp, *words[1:], cwd=Path(hint["cwd"]))
    assert result.returncode == 0, result.stdout + result.stderr
    assert not lock.exists()


def test_observation_contention_fails_closed(af_bin: Path, tmp_path: Path):
    """원장 #124 — 유지(CAS) — 설계 §5 v2.10.11: 재측정 상한 안에 tail이 멈추지 않으면 쓰기 0·rc 1 — 관측 없이 다음 step을 내지 않는다(X8)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    before = sh.ledger_path(rp, body["run"]).read_bytes()
    (rp.leader / "README.md").write_text("drift\n")
    result = sh.af(rp, "continue", "--run", body["run"], cwd=sh.ws_of(body),
                   extra_env={"AF_TEST_CONTINUE_FAULT": "contended"})
    assert result.returncode == 1, result.stdout + result.stderr
    assert "status_json:" not in result.stdout
    assert sh.ledger_path(rp, body["run"]).read_bytes() == before


def test_url_scoped_credential_helpers_are_refused(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §7.1 (2) v2.10.11: `credential.<url>.helper`도 실행 파일 지정 — rc 2(X10)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    rp.git("config", "credential.https://example.invalid.helper", "/bin/true")
    assert sh.refused(sh.start(rp))["refused"] == "repository"


def test_parallel_take_overs_rotate_the_attempt_once(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 v2.10.11·INV-4·INV-7: 경합하는 `--take-over` 묶음은 attempt를 한 번만 회전 — 진 호출은 rc 2(N7).

    `AF_TEST_CONTINUE_FAULT=delay_before_lock` holds every call between
    reading the ledger and taking the run lock, so all four race.
    """
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    # Every call reads the latest attempt before the run lock (seam: then waits).
    env = ih.env(rp.home, {"AF_TEST_CONTINUE_FAULT": "delay_before_lock"})
    procs = [subprocess.Popen([str(rp.binary), "continue", "--worktree", body["ws"]["name"], "--take-over"],
                              cwd=rp.leader, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
             for _ in range(4)]
    for p in procs:
        p.communicate(timeout=120)
    rotations = [r for r in sh.of_type(rp, body["run"], "attempt.reserved") if r["payload"]["cause"] == "takeover"]
    codes = sorted(p.returncode for p in procs)
    assert codes == [0, 2, 2, 2] and len(rotations) == 1, (codes, rotations)
    # Sequential take-overs each still rotate (the attempt each one read is the latest).
    assert sh.af(rp, "continue", "--worktree", body["ws"]["name"], "--take-over").returncode == 0
