from __future__ import annotations

import fcntl
import subprocess
import time
from pathlib import Path

import start_helpers as sh


def _worktrees(repo: Path) -> list[str]:
    out = subprocess.check_output(["git", "worktree", "list", "--porcelain"], cwd=repo, text=True)
    return [line.split(" ", 1)[1] for line in out.splitlines() if line.startswith("worktree ")]


def test_start_at_capacity_refuses_before_worktree_create_lock_and_leaks_zero_worktrees(
    af_bin: Path, tmp_path: Path
):
    repo = sh.setup(af_bin, tmp_path)
    set_res = sh.af(
        repo,
        "project",
        "set",
        "--max-live-runs",
        "1",
        extra_env={"AF_HUMAN_SURFACE": "1"},
    )
    assert set_res.returncode == 0, set_res.stdout + set_res.stderr

    sh.ok_start(repo)
    wts_before = _worktrees(repo.leader)
    assert len(wts_before) == 2

    wt_lock_path = repo.common / "agent-flow" / "worktree-create.lock"
    wt_lock_path.parent.mkdir(parents=True, exist_ok=True)
    with open(wt_lock_path, "a+b") as lock_file:
        fcntl.flock(lock_file, fcntl.LOCK_EX)
        started = time.monotonic()
        r2 = sh.start(repo)
        elapsed = time.monotonic() - started
        fcntl.flock(lock_file, fcntl.LOCK_UN)

    assert r2.returncode == 2, (r2.returncode, r2.stdout, r2.stderr)
    refusal = sh.report(r2)
    assert refusal["refused"] == "at_capacity", refusal
    assert "at_capacity" in r2.stderr, r2.stderr
    assert elapsed < 5.0, elapsed
    assert _worktrees(repo.leader) == wts_before
    journal_dir = repo.common / "agent-flow" / "start-journals"
    leftovers = list(journal_dir.glob("*.json")) if journal_dir.exists() else []
    assert leftovers == [], leftovers
