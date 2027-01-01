"""Workspace lookup and removal guards (design §7.5, §7.1; §20.2 PR 9 — the 1a destructive path is the rollback of a failed `start`).

Lookups and removals go through the git registry (`git worktree list
--porcelain -z`, the registered path), never a normalized name; a registry
that cannot be listed is never an empty list, and nothing is removed then.
"""

from __future__ import annotations

from pathlib import Path

import install_helpers as ih
import start_helpers as sh

PY = {"pyproject.toml": "[project]\nname = \"x\"\n"}


def test_listing_failure_never_degrades_to_empty_and_blocks_removal(af_bin: Path, tmp_path: Path):
    """원장 #126 — 유지(파괴·판정 경로의 worktree 조회 실패는 빈 목록으로 강등되지 않고 멈추며, leader를 증명하지 못하면 제거하지 않는다)."""
    wrapper, log = sh.git_wrapper(tmp_path)
    rp = sh.setup(af_bin, tmp_path, files=PY, install_args=("--toolchain", f"git={wrapper}"))
    before = sh.residue(rp)
    sh.git_wrapper(tmp_path, fail="worktree", stderr="fatal: unable to read worktrees")
    body = sh.refused(sh.start(rp), code=1)
    assert body["refused"] == "git_unavailable" and "worktree" in body["message"]
    sh.git_wrapper(tmp_path)
    assert sh.residue(rp) == before
    # The registry lists the checkouts of the repository; an unreadable one is
    # reported as such by status, never as "no checkouts".
    started, _ = sh.ok_start(rp)
    registry = rp.common / "worktrees" / f"int-{started['run']}"
    (registry / "gitdir").chmod(0o000)
    status = sh.report(sh.af(rp, "status"))
    paths = [c["path"] for c in status["checkouts"]]
    (registry / "gitdir").chmod(0o644)
    assert status["checkouts"] and str(rp.leader) in paths


def test_lookup_and_removal_use_git_registry_path_not_normalized_name(af_bin: Path, tmp_path: Path):
    """원장 #129 — 유지(`.git`이 있으면 non-repo로 접지 않고, 관측 실패를 빈 값으로 강등하지 않으며, 이름 정규화는 생성에만 — 조회·제거는 git 등록부 경로로)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    odd = tmp_path / "Feature Dir.v2"
    ih.linked_worktree(rp.leader, odd, "feature/odd")
    body, _ = sh.ok_start(rp, "--reuse-existing-worktree", cwd=odd)
    allocated = sh.one(rp, body["run"], "ws.allocated")
    assert allocated["path"] == str(odd.resolve()) and allocated["ws"] == f"int-{body['run']}"
    assert allocated["branch"] == "refs/heads/feature/odd"
    by_name = sh.af(rp, "status", "--worktree", f"int-{body['run']}")
    assert sh.status_json(by_name)["run"] == body["run"]
    assert {r["run"]: r for r in sh.report(by_name)["runs"]}[body["run"]]["ws"]["present"] is True
    for alias in ("feature-dir-v2", "Feature Dir.v2", "feature/odd"):
        assert sh.af(rp, "status", "--worktree", alias).returncode == 2, alias
    # Rollback of a later failed start removes only the checkout it registered itself.
    (rp.leader / ".agent-flow" / "runs" / body["run"]).rename(tmp_path / "saved-claim")
    sh.af(rp, "abort", "--run", body["run"])
    listed = sh.worktree_list(rp)
    (rp.leader / ".agent-flow" / "runs").rename(tmp_path / "saved-runs")
    (rp.leader / ".agent-flow" / "runs").write_text("blocks the claim\n")
    assert sh.start(rp).returncode == 1
    (rp.leader / ".agent-flow" / "runs").unlink()
    assert sh.worktree_list(rp) == listed and odd.is_dir()


def test_unmerged_or_uncommitted_workspace_is_never_removed(af_bin: Path, tmp_path: Path):
    """원장 #91/#140 유지: abort는 stop/cleanup 증거가 아니며 private 미머지/미커밋 자료·owner를 보존."""
    import managed_helpers as mh
    program = mh.FINISH + '\nPath("uncommitted.txt").write_text("keep")\ntime.sleep(60)\n'
    rp, body = mh.setup(af_bin, tmp_path, program)
    process = mh.start(rp, body)
    allocation = mh.allocated(rp, body)
    checkout = Path(allocation["path"])
    mh.wait(lambda: (checkout / "uncommitted.txt").exists())
    sha = ih.git(checkout, "rev-parse", "HEAD")
    assert sha != allocation["base_oid"]
    abort = sh.af(rp, "abort", "--run", body["run"])
    assert abort.returncode == 0, abort.stdout + abort.stderr
    process.communicate(timeout=30)
    assert checkout.is_dir() and (checkout / "uncommitted.txt").read_text() == "keep"
    assert ih.git(checkout, "rev-parse", "HEAD") == sha
    assert (checkout.parent / ".af-managed-task/launch.json").is_file()
    assert not mh.records(rp, body, "managed.applied")
    assert ih.git(sh.ws_of(body), "rev-parse", "HEAD") == allocation["expected_integration"]
