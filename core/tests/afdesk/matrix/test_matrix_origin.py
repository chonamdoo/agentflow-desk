"""M0 Fault-Injection Matrix — Origin column (`af abort --origin`) + X14 / X14(b) / X25 + #62 UUID checks (SPEC/M0.md §6.4).

Zero pytest.skip / xfail; P6 pure (only `af` CLI commands and OS signals).
"""

from __future__ import annotations

import json
import os
from pathlib import Path
import signal
import sys
import time

TESTS_ROOT = Path(__file__).resolve().parent.parent.parent
if str(TESTS_ROOT) not in sys.path:
    sys.path.insert(0, str(TESTS_ROOT))

from afdesk import harness  # noqa: E402 — sys.path bootstrap precedes afdesk import
from afdesk.matrix import cells, scenario as sc  # noqa: E402 — sys.path bootstrap precedes afdesk import


def test_x14_origin_pre_genesis_cancel_and_idempotent_retry(tmp_path: Path):
    run_x14_origin(tmp_path)


def run_x14_origin(tmp_path: Path, *, grade: str = "A"):
    """X14 (origin): start.requested:hang / start.worktree:hang / start.worktree:kill / start.genesis:kill + same request-id retry + #62 full UUID."""
    for fault in (
        "start.requested:hang",
        "start.worktree:hang",
        "start.worktree:kill",
        "start.genesis:kill",
    ):
        tag = fault.replace(".", "_").replace(":", "_")
        with sc.open_cell(tmp_path / tag, grade=grade) as cell:
            req_id = sc.fresh_uuid()
            assert len(req_id) == 36
            origin = f"card:x14-{tag}"
            flog = cell.root_dir / f"{tag}.log"
            start_args = [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(cell.spec_file),
                "--request-id",
                req_id,
                "--origin",
                origin,
            ]
            p = cell.popen_af(
                start_args,
                env={"AF_TEST_FAULT": fault, "AF_TEST_FAULT_LOG": str(flog)},
            )
            try:
                worktree = None
                if fault.endswith(":hang"):
                    requested = sc.wait_requested_line(p, timeout_s=30.0)
                    hit = harness.wait_fault(flog, fault.split(":")[0], timeout=30.0)
                    if fault == "start.worktree:hang":
                        start_scope = cell.scope_root / f"start-{req_id}"
                        assert start_scope.is_dir() == (grade == "A"), start_scope
                        assert hit.pid == p.pid, hit
                        sc.wait_proc_state(p.pid, ("T", "t"))
                        lock = cell.repo.common / "agent-flow" / "worktree-create.lock"
                        holders = cells._proc_locks_entries_for(lock)
                        assert [pid for pid, _ in holders] == [p.pid], holders
                        dup = cell.popen_af(
                            start_args,
                            env={"AF_TEST_LOCK_DEADLINE_S": "10,60"} if grade == "C" else None,
                        )
                        deadline = time.monotonic() + 75.0
                        try:
                            if grade == "C":
                                harness.wait_until(
                                    lambda: (
                                        (dup.pid, holders[0][1])
                                        in cells._proc_locks_entries_for(lock, waiting=True),
                                        f"duplicate {dup.pid} not waiting for {lock} held by {p.pid}",
                                    ),
                                    timeout_s=30.0,
                                    interval_s=0.02,
                                )
                                assert harness._proc_state(p.pid) in ("T", "t"), p.pid
                                assert cells._proc_locks_entries_for(lock) == holders, holders
                            out, err = dup.communicate(timeout=max(0.0, deadline - time.monotonic()))
                            assert p.poll() is None, (p.returncode, out, err)
                            assert harness._proc_state(p.pid) in ("T", "t"), p.pid
                            assert cells._proc_locks_entries_for(lock) == holders, holders
                            assert dup.returncode == 3, out + err
                            assert "busy" in err, out + err
                            if grade == "C":
                                assert f"lock {lock} is held by pid {p.pid} (start)" in err, err
                            ledger = cell.repo.common / "agent-flow" / "runs" / requested["run"] / "ledger.jsonl"
                            assert not ledger.exists(), ledger
                        finally:
                            sc.cleanup_proc(dup)
                else:
                    p.wait(timeout=30)
                    assert p.returncode != 0
                    requested = sc.wait_requested_line(p, timeout_s=30.0)

                journal = cell.repo.common / "agent-flow" / "starts" / f"{requested['run']}.json"
                if fault.startswith("start.worktree:"):
                    assert journal.is_file(), journal
                    worktree = Path(json.loads(journal.read_text(encoding="utf-8"))["ws"])
                    assert worktree.is_dir(), worktree
                    registered = harness.run_git(cell.repo.path, "worktree", "list", "--porcelain", "-z")
                    assert registered.returncode == 0, registered.stderr
                    assert f"worktree {worktree}" in registered.stdout.split("\0"), registered.stdout

                ab = cell.abort(column="origin", origin=origin)
                assert ab.returncode == 0, ab.stdout + ab.stderr
                if grade == "C":
                    assert harness.parse_report(ab)["guarantee"] == "best_effort"
                if fault.endswith(":hang"):
                    try:
                        os.kill(p.pid, signal.SIGCONT)
                    except OSError:
                        pass
                    p.wait(timeout=15)
                    ab2 = cell.abort(column="origin", origin=origin)
                    assert ab2.returncode == 0, ab2.stdout + ab2.stderr
                    if grade == "C":
                        assert p.returncode != 0, p.returncode

                b = cell.board()
                matching_runs = [r for r in b["runs"] if r.get("request_id") == req_id]
                assert len(matching_runs) <= 1, matching_runs
                if matching_runs:
                    assert matching_runs[0]["desired"] == "aborted", matching_runs[0]
                else:
                    req_row = next(r for r in b["requests"] if r["request_id"] == req_id)
                    assert req_row["state"] == "cancelled", req_row
                    assert req_row["card_state"] == "CANCELLED", req_row
                    assert req_row["cleanup"]["pending"] == [], req_row
                    assert not journal.exists() and not journal.is_symlink(), journal
                    if worktree is not None:
                        assert not worktree.exists() and not worktree.is_symlink(), worktree
                        registered = harness.run_git(cell.repo.path, "worktree", "list", "--porcelain", "-z")
                        assert registered.returncode == 0, registered.stderr
                        assert f"worktree {worktree}" not in registered.stdout.split("\0"), registered.stdout
            finally:
                sc.cleanup_proc(p)

    with sc.open_cell(tmp_path / "uuid_isolation", hook_git_wrapper=True, grade=grade) as cell:
        bad = cell.run_af(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(cell.spec_file),
                "--request-id",
                "0196f3a0-111",
                "--origin",
                "card:x14-baduuid",
            ]
        )
        assert bad.returncode == 2, bad.stdout + bad.stderr
        assert "invalid_request_id" in bad.stderr, bad.stderr
        assert cell.board()["requests"] == []

        marker = cell.root_dir / "r1-hook.pid"
        hook_path = cell.repo.common / "hooks" / "post-checkout"
        hook_path.parent.mkdir(parents=True, exist_ok=True)
        hook_path.write_text(
            "#!/bin/sh\n"
            f"setsid /bin/sh -c 'echo $$ > \"{marker}\"; exec sleep 60' </dev/null >/dev/null 2>&1 &\n"
            "exit 0\n",
            encoding="utf-8",
        )
        hook_path.chmod(0o755)
        r1 = "0196f3a0-1111-7222-8333-444444444441"
        r2 = "0196f3a0-1111-7222-8333-444444444442"
        assert r1[:35] == r2[:35] and r1 != r2
        flog1 = cell.root_dir / "r1.log"
        flog2 = cell.root_dir / "r2.log"
        p1 = cell.popen_af(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(cell.spec_file),
                "--request-id",
                r1,
                "--origin",
                "card:x14-iso1",
            ],
            env={"AF_TEST_FAULT": "start.worktree:hang", "AF_TEST_FAULT_LOG": str(flog1)},
        )
        p2 = None
        hook_pid = None
        try:
            sc.wait_requested_line(p1, timeout_s=30.0)
            harness.wait_fault(flog1, "start.worktree", timeout=30.0)
            harness.wait_until(lambda: (marker.is_file(), "waiting for r1 hook child"), timeout_s=15.0)
            hook_pid = int(marker.read_text(encoding="utf-8").strip())
            assert (cell.scope_root / f"start-{r1}").is_dir() == (grade == "A")

            p2 = cell.popen_af(
                [
                    "start",
                    "--composition",
                    harness.DEFAULT_COMPOSITION,
                    "--spec",
                    str(cell.spec_file),
                    "--request-id",
                    r2,
                    "--origin",
                    "card:x14-iso2",
                ],
                env={"AF_TEST_FAULT": "start.requested:hang", "AF_TEST_FAULT_LOG": str(flog2)},
            )
            sc.wait_requested_line(p2, timeout_s=30.0)
            harness.wait_fault(flog2, "start.requested", timeout=30.0)
            ab2 = cell.abort(column="origin", origin="card:x14-iso2")
            assert ab2.returncode == 0, ab2.stdout + ab2.stderr
            if grade == "C":
                assert harness.parse_report(ab2)["guarantee"] == "best_effort"
            time.sleep(0.3)
            assert p1.poll() is None, "cancelling R2 killed R1 sharing 35-char prefix!"
            assert harness._proc_state(hook_pid) not in (None, "Z"), "cancelling R2 killed R1 hook child!"
            os.kill(p1.pid, signal.SIGCONT)
            p1.wait(timeout=30)
            assert p1.returncode == 0
            os.kill(p2.pid, signal.SIGCONT)
            p2.wait(timeout=30)
            assert p2.returncode == 2
        finally:
            if hook_pid is not None and hook_pid > 1:
                try:
                    os.kill(hook_pid, signal.SIGKILL)
                except OSError:
                    pass
            sc.cleanup_proc(p1)
            sc.cleanup_proc(p2)


def test_x14b_origin_stopped_starter_and_hook_descendants(tmp_path: Path):
    """X14 (b) (origin): stopped starter + post-checkout hook setsid child -> `af abort --origin` without wake -> 60s worktree absent."""
    with sc.open_cell(tmp_path / "x14b", hook_git_wrapper=True) as cell:
        marker = cell.root_dir / "hook-child.pid"
        recreate_dir = cell.root_dir / "recreated-marker"
        hook_path = cell.repo.common / "hooks" / "post-checkout"
        hook_path.parent.mkdir(parents=True, exist_ok=True)
        hook_path.write_text(
            "#!/bin/sh\n"
            f"setsid /bin/sh -c 'echo $$ > \"{marker}\"; sleep 5; mkdir -p \"{recreate_dir}\"' </dev/null >/dev/null 2>&1 &\n"
            "exit 0\n",
            encoding="utf-8",
        )
        hook_path.chmod(0o755)

        req_id = sc.fresh_uuid()
        assert len(req_id) == 36
        origin = "card:x14b"
        flog = cell.root_dir / "x14b.log"
        p = cell.popen_af(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(cell.spec_file),
                "--request-id",
                req_id,
                "--origin",
                origin,
            ],
            env={"AF_TEST_FAULT": "start.worktree:hang", "AF_TEST_FAULT_LOG": str(flog)},
        )
        try:
            sc.wait_requested_line(p, timeout_s=30.0)
            harness.wait_fault(flog, "start.worktree", timeout=30.0)
            harness.wait_until(lambda: (marker.is_file(), "waiting for hook child pid"), timeout_s=15.0)
            assert (cell.scope_root / f"start-{req_id}").is_dir()
            child_pid = int(marker.read_text(encoding="utf-8").strip())
            ab = cell.abort(column="origin", origin=origin)
            assert ab.returncode == 0, ab.stdout + ab.stderr
            ok, why = harness.p1a_members_dead([p.pid, child_pid])
            assert ok, f"starter/hook descendant survived X14b: {why}"
            b = cell.board()
            req_row = next(r for r in b["requests"] if r["request_id"] == req_id)
            assert req_row["cleanup"]["pending"] == [], req_row
            deadline = time.monotonic() + 60.0
            while time.monotonic() < deadline:
                assert not recreate_dir.exists(), "hook child survived and recreated marker!"
                time.sleep(2.0)
        finally:
            sc.cleanup_proc(p)


def test_x25_origin_restart_then_cancel_by_origin(tmp_path: Path):
    run_x25_origin(tmp_path)


def run_x25_origin(tmp_path: Path, *, grade: str = "A"):
    """X25 (origin): cancel run 1 -> new start on same origin -> `{requested}` -> `af abort --origin` -> no run 2, run 1 untouched."""
    with sc.open_cell(tmp_path / "x25", grade=grade) as cell:
        origin = "card:x25"
        r1 = cell.start_run(origin=origin)
        assert r1.run_id is not None
        ab1 = cell.abort(column="origin", origin=origin)
        assert ab1.returncode == 0, ab1.stdout + ab1.stderr
        if grade == "C":
            assert harness.parse_report(ab1)["guarantee"] == "best_effort"
        r1_recs_before = harness.ledger_records(cell.repo.common, r1.run_id)

        req2 = sc.fresh_uuid()
        flog = cell.root_dir / "x25.log"
        p2 = cell.popen_af(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(cell.spec_file),
                "--request-id",
                req2,
                "--origin",
                origin,
            ],
            env={"AF_TEST_FAULT": "start.requested:hang", "AF_TEST_FAULT_LOG": str(flog)},
        )
        try:
            sc.wait_requested_line(p2, timeout_s=30.0)
            harness.wait_fault(flog, "start.requested", timeout=30.0)
            ab2 = cell.abort(column="origin", origin=origin)
            assert ab2.returncode == 0, ab2.stdout + ab2.stderr
            os.kill(p2.pid, signal.SIGCONT)
            p2.wait(timeout=15)
            assert p2.returncode == 2
            b = cell.board()
            assert len(b["runs"]) == 1 and b["runs"][0]["run"] == r1.run_id, b["runs"]
            assert harness.ledger_records(cell.repo.common, r1.run_id) == r1_recs_before
            req2_row = next(r for r in b["requests"] if r["request_id"] == req2)
            assert req2_row["state"] == "cancelled", req2_row
            if grade == "C":
                assert harness.parse_report(ab2)["guarantee"] == "best_effort"
                assert req2_row["cleanup"]["pending"] == [], req2_row
        finally:
            sc.cleanup_proc(p2)


def test_x01_origin_pre_intent_kill(tmp_path: Path):
    cells.run_x01(tmp_path / "x01-orig", column="origin")


def test_x02_origin_intent_written_kill(tmp_path: Path):
    cells.run_x02(tmp_path / "x02-orig", column="origin")


def test_x03_origin_mid_abort_kills(tmp_path: Path):
    cells.run_x03(tmp_path / "x03-orig", column="origin")


def test_x04_origin_fork_loop_recorded_kill(tmp_path: Path):
    cells.run_x04(tmp_path / "x04-orig", column="origin")


def test_x05_origin_reconcile_killed_kill(tmp_path: Path):
    cells.run_x05_x06_x07(tmp_path / "x05-orig", column="origin", fault="reconcile.killed:kill")


def test_x06_origin_reconcile_claim_kill(tmp_path: Path):
    cells.run_x05_x06_x07(tmp_path / "x06-orig", column="origin", fault="reconcile.claim:kill")


def test_x07_origin_reconcile_residue_kill(tmp_path: Path):
    cells.run_x05_x06_x07(tmp_path / "x07-orig", column="origin", fault="reconcile.residue:kill", hold_index_lock=True)


def test_x08a_origin_supervisor_sigkill_before_abort(tmp_path: Path):
    cells.run_x08a(tmp_path / "x08a-orig", column="origin")


def test_x08b_origin_supervisor_sigkill_during_frozen_hang(tmp_path: Path):
    cells.run_x08b(tmp_path / "x08b-orig", column="origin")


def test_x11_origin_ignore_term_setsid_nohup_chdir(tmp_path: Path):
    cells.run_x11(tmp_path / "x11-orig", column="origin")


def test_x12_origin_verify_owner_sigkill(tmp_path: Path):
    cells.run_x12(tmp_path / "x12-orig", column="origin")


def test_x13_origin_review_and_provision_abort(tmp_path: Path):
    cells.run_x13(tmp_path / "x13-orig", column="origin")


def test_x15a_origin_stuck_lock_holder_evicted(tmp_path: Path):
    cells.run_x15a(tmp_path / "x15a-orig", column="origin")


def test_x15b_origin_stuck_lock_no_evidence_then_sigcont(tmp_path: Path):
    cells.run_x15b(tmp_path / "x15b-orig", column="origin")


def test_x16b_origin_unreadable_ledger_then_reconcile(tmp_path: Path):
    cells.run_x16b(tmp_path / "x16b-orig", column="origin")


def test_x17_origin_append_failure_then_reconcile(tmp_path: Path):
    cells.run_x17(tmp_path / "x17-orig", column="origin")


def test_x18_origin_silent_ignore_term(tmp_path: Path):
    cells.run_x18(tmp_path / "x18-orig", column="origin")


def test_x19_origin_post_abort_and_live_stimuli_p4(tmp_path: Path):
    cells.run_x19(tmp_path / "x19-orig", column="origin", p4_duration_s=60.0)


def test_x23_origin_concurrent_aborts_10x(tmp_path: Path):
    cells.run_x23(tmp_path / "x23-orig", column="origin", rounds=10)


def test_x24_origin_in_scope_self_abort(tmp_path: Path):
    cells.run_x24(tmp_path / "x24-orig", column="origin")


def test_x27_origin_outside_continue_provision_killed_no_wake(tmp_path: Path):
    cells.run_x27(tmp_path / "x27-orig", column="origin")


def test_x27b_origin_outside_continue_before_join_killed(tmp_path: Path):
    cells.run_x27b(tmp_path / "x27b-orig", column="origin")


def test_x28a_origin_single_recovery_actor_guard_and_supervisor(tmp_path: Path):
    cells.run_x28a(tmp_path / "x28a-orig", column="origin")


def test_x28b_origin_single_followup_continue_sweeps(tmp_path: Path):
    cells.run_x28b(tmp_path / "x28b-orig", column="origin")


def test_x28b_prime_origin_sweep_handover_stuck_lock(tmp_path: Path):
    cells.run_x28b_prime(tmp_path / "x28bp-orig", column="origin")


def test_x28c_origin_no_followup_m0_9_visibility_and_reconcile(tmp_path: Path):
    cells.run_x28c(tmp_path / "x28c-orig", column="origin")


def test_x28d_origin_stopped_guard_replaced(tmp_path: Path):
    cells.run_x28d(tmp_path / "x28d-orig", column="origin")


def test_x30_origin_default_build_lock_holder_sigstop(tmp_path: Path):
    cells.run_x30(tmp_path / "x30-orig", column="origin")


def test_x43_origin_intent_fsync_order_and_eio(tmp_path: Path):
    cells.run_x43(tmp_path / "x43-orig", column="origin")
