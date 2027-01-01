"""PR 9 final review guards (design v2.10.11 §32.11 "최종 리뷰 개정"; Opus F1, Codex 1–3).

Fault seams (design §19 T3, `AF_TEST_START_FAULT=<step>`): `kill_after_run_dir`
dies after the setup copy and the run directory, before the genesis;
`delay_before_write` waits before the creation lock; `delay_before_genesis`
holds the write phase (with its journal) for a while before the run directory.
"""

from __future__ import annotations

import json
import subprocess
import time
from pathlib import Path

import install_helpers as ih
import start_helpers as sh

PY = {"pyproject.toml": "[project]\nname = \"x\"\n"}


def _interrupted(rp) -> list[dict]:
    return sh.report(sh.af(rp, "status"))["interrupted_starts"]


def _aside(ws: Path, run: str) -> Path:
    [moved] = [p for p in (ws.parent / ".aborted").iterdir() if p.name.startswith(f"{run}-")]
    return moved


# --- F1 / Codex 1: abort never deletes user data in an interrupted start's ws ----------------


def test_abort_quarantines_a_ws_holding_ignored_user_files(af_bin: Path, tmp_path: Path):
    """원장 #91 — 유지(미커밋 worktree는 정리하지 않음) — 설계 §32.11 최종 리뷰 개정: `git status --ignored`까지 깨끗하지 않으면 ws를 지우지 않고 `<central>/.aborted/<run>-<n>/`로 격리, 등록만 prune(F1·Codex 1)."""
    rp = sh.setup(af_bin, tmp_path, files={**PY, ".gitignore": "notes/\n*.local\n"})
    killed = sh.start(rp, extra_env={"AF_TEST_START_FAULT": "kill_after_worktree"})
    assert killed.returncode not in (0, 1, 2)
    [row] = _interrupted(rp)
    ws = Path(row["ws"])
    (ws / "notes").mkdir()
    (ws / "notes" / "design.txt").write_text("user notes\n")
    (ws / "secrets.local").write_text("user secret\n")
    closed = sh.af(rp, "abort", "--run", row["run"])
    assert closed.returncode == 0, closed.stdout + closed.stderr
    moved = _aside(ws, row["run"])
    assert (moved / "notes" / "design.txt").read_text() == "user notes\n"
    assert (moved / "secrets.local").read_text() == "user secret\n"
    assert str(ws) not in sh.worktree_list(rp)  # the registration is pruned
    assert str(moved) in json.dumps(sh.report(closed))
    assert _interrupted(rp) == []


def _carrying(af_bin: Path, tmp_path: Path):
    rp = sh.setup(af_bin, tmp_path, files={**PY, ".gitignore": "local.properties\n"})
    (rp.leader / "local.properties").write_text("sdk.dir=/opt/sdk\n")
    sh.write(rp.leader / ".agent-flow" / "profiles" / "python.local.yaml",
             "branching:\n  worktree_setup:\n    copy: [local.properties]\n")
    killed = sh.start(rp, "--allow-dirty", extra_env={"AF_TEST_START_FAULT": "kill_after_run_dir"})
    assert killed.returncode not in (0, 1, 2), killed.returncode
    [row] = _interrupted(rp)
    return rp, row, Path(row["ws"])


def test_abort_quarantines_a_ws_whose_carried_file_was_edited(af_bin: Path, tmp_path: Path):
    """원장 #91 — 유지 — 설계 §32.11 최종 리뷰 개정: 복사한 setup 파일이 복사 시점 digest와 다르면(사용자가 고침) ws를 격리한다(F1)."""
    rp, row, ws = _carrying(af_bin, tmp_path)
    (ws / "local.properties").write_text("sdk.dir=/home/me/sdk\n")
    closed = sh.af(rp, "abort", "--run", row["run"])
    assert closed.returncode == 0, closed.stdout + closed.stderr
    assert (_aside(ws, row["run"]) / "local.properties").read_text() == "sdk.dir=/home/me/sdk\n"
    assert not ws.exists()


def test_abort_removes_a_ws_holding_only_unchanged_carried_files(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(잔류 0) — 설계 §32.11 최종 리뷰 개정: 복사한 파일이 digest 그대로이고 그 밖이 깨끗하면 ws는 지워진다(격리 없음)."""
    rp, row, ws = _carrying(af_bin, tmp_path)
    closed = sh.af(rp, "abort", "--run", row["run"])
    assert closed.returncode == 0, closed.stdout + closed.stderr
    assert not ws.exists() and not (ws.parent / ".aborted").exists()
    assert str(ws) not in sh.worktree_list(rp)


# --- Codex 2: repo-id restore under the repository lock ---------------------------------------


def test_parallel_starts_on_a_damaged_repo_id_converge_on_one_id(af_bin: Path, tmp_path: Path):
    """원장 #140 — 유지(identity 불변) — 설계 §3·§32.11 최종 리뷰 개정: 손상 `repo-id`의 복원·교체는 저장소 lock 아래 재확인 뒤 — 병렬 start는 한 id로 수렴한다(Codex 2)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    (rp.common / "agent-flow" / "repo-id").write_text("garbage\n")
    env = ih.env(rp.home, {"AF_TEST_START_FAULT": "delay_before_write"})
    procs = [subprocess.Popen([str(rp.binary), "start", "--composition", "core-stage1"], cwd=rp.leader,
                              env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
             for _ in range(4)]
    outs = [p.communicate(timeout=120) for p in procs]
    ok = [json.loads(o.splitlines()[0]) for (o, _), p in zip(outs, procs) if p.returncode == 0]
    assert ok, outs
    recorded = (rp.common / "agent-flow" / "repo-id").read_text().strip()
    ids = {sh.one(rp, body["run"], "run.created")["repo_id"] for body in ok}
    assert ids == {recorded}, (ids, recorded)
    assert all(p.returncode in (0, 1) for p in procs)


# --- Codex 3: abort decides pre-genesis under the creation lock ---------------------------------


def test_an_abort_overlapping_an_in_flight_start_ends_the_run_or_fails(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6·§32.11 최종 리뷰 개정: 진행 중인 같은 run의 start와 겹친 `abort --run`은 생성 lock 뒤에 다시 판정 — rc 0이면 run은 끝나 있다(Codex 3)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    start = subprocess.Popen([str(rp.binary), "start", "--composition", "core-stage1"], cwd=rp.leader,
                             env=ih.env(rp.home, {"AF_TEST_START_FAULT": "delay_before_genesis"}),
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    starts = rp.common / "agent-flow" / "starts"
    deadline = time.monotonic() + 30
    journal = None
    while journal is None and time.monotonic() < deadline:
        found = list(starts.glob("*.json")) if starts.exists() else []
        journal = found[0] if found else None
        time.sleep(0.02)
    assert journal is not None
    run = journal.stem
    aborted = sh.af(rp, "abort", "--run", run)
    out, err = start.communicate(timeout=60)
    assert start.returncode == 0, out + err
    if aborted.returncode == 0:
        assert sh.records(rp, run)[-1]["type"] == "run.aborted", aborted.stdout
        assert not sh.claim(rp, run).exists()
