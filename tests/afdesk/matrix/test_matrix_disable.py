"""M0 §6.5 Disable-to-Fail Matrix — ALL 21 tests proving every safety mechanism actually guards (M0-3).

Every test disables the specific `AF_TEST_DISABLE` device from SPEC/M0.md §6.5 and asserts that
the exact corresponding safety judgement FAILS when the device is turned off.
Zero pytest.skip / xfail; P6 pure.
"""

from __future__ import annotations

import fcntl
import json
import os
from pathlib import Path
import shlex
import shutil
import signal
import subprocess
import sys
import time

TESTS_ROOT = Path(__file__).resolve().parent.parent.parent
if str(TESTS_ROOT) not in sys.path:
    sys.path.insert(0, str(TESTS_ROOT))

from afdesk import harness, session_driver  # noqa: E402 — sys.path bootstrap precedes afdesk import
from afdesk.matrix import cells, scenario as sc  # noqa: E402 — sys.path bootstrap precedes afdesk import


def test_disable_01_spawn_gate(tmp_path: Path):
    with sc.open_cell(tmp_path / "d01") as cell:
        run = cell.start_run(origin="card:d01")
        assert run.run_id is not None
        ab = cell.abort(column="run", run_id=run.run_id)
        assert ab.returncode == 0, ab.stdout + ab.stderr
        probe = cell.popen_af(
            [
                "scope",
                "exec",
                "--run",
                run.run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                "/bin/sleep",
                "5",
            ],
            env={"AF_TEST_DISABLE": "spawn_gate"},
        )
        try:
            ok, _why = harness.p4_stays_dead(
                cell.scope_root,
                run.run_id,
                duration_s=3.0,
                interval_s=0.2,
                allow_no_stimulate=True,
            )
            assert not ok, "P4 unexpectedly passed with AF_TEST_DISABLE=spawn_gate!"
        finally:
            sc.cleanup_proc(probe)


def test_disable_02_cgroup_kill(tmp_path: Path):
    p1a_ok, _why = cells.run_x08a(tmp_path / "d02", column="run", disable="cgroup_kill")
    assert not p1a_ok, "P1a unexpectedly passed with AF_TEST_DISABLE=cgroup_kill!"


def test_disable_03_sweep(tmp_path: Path):
    ok, _why = cells.run_x28b(tmp_path / "d03", column="run", disable_sweep=True)
    assert not ok, "P1–P3 unexpectedly passed with AF_TEST_DISABLE=sweep!"


def test_disable_04_sweep_handover(tmp_path: Path):
    p3_ok, _why = cells.run_x28b_prime(tmp_path / "d04", column="run", disable_handover=True)
    assert not p3_ok, "P3 unexpectedly passed with AF_TEST_DISABLE=sweep_handover!"


def test_disable_05_control_leaf(tmp_path: Path):
    with sc.open_cell(tmp_path / "d05", done_capable=True) as cell:
        run = cell.start_run(origin="card:d05")
        assert run.run_id is not None and run.ws_path is not None
        sc.prepare_work_handoff(cell, run.run_id, run.ws_path)
        flog = cell.root_dir / "d05.log"
        cont = cell.popen_af(
            ["continue", "--run", run.run_id],
            env={
                "AF_TEST_DISABLE": "control_leaf",
                "AF_TEST_FAULT": "verify.unlocked:hang",
                "AF_TEST_FAULT_LOG": str(flog),
            },
            cwd=run.ws_path,
        )
        try:
            harness.wait_fault(flog, "verify.unlocked", timeout=30.0)
            cell.abort(column="run", run_id=run.run_id)
            p1a_ok, _why = harness.p1a_members_dead([cont.pid])
            assert not p1a_ok, "P1a unexpectedly passed with AF_TEST_DISABLE=control_leaf!"
        finally:
            sc.cleanup_proc(cont)


def test_disable_06_run_scope_pin(tmp_path: Path):
    with sc.open_cell(tmp_path / "d06") as cell:
        run = cell.start_run(origin="card:d06")
        assert run.run_id is not None
        wproc, rep = cells._start_worker_and_wait(cell, run.run_id, ["--setsid-children", "2"], tag="d06")
        alt_state = tmp_path / "alt-state"
        alt_state.mkdir()
        alt_cg = harness.default_cgroup_parent() / f"afdesk-d06-alt-{os.getpid()}"
        try:
            cells._wait_worker_leaf_live(cell, run.run_id)
            init2 = cell.run_af(
                ["scope", "init", "--root", str(alt_cg)],
                env={"AGENT_FLOW_STATE_ROOT": str(alt_state)},
            )
            assert init2.returncode == 0, init2.stdout + init2.stderr
            cell.abort(
                column="run",
                run_id=run.run_id,
                env={
                    "AGENT_FLOW_STATE_ROOT": str(alt_state),
                    "AF_TEST_DISABLE": "run_scope_pin,sup_watch",
                },
            )
            p1a_ok, _why = harness.p1a_members_dead(rep["all_pids"], cell.scope_root / f"run-{run.run_id}")
            assert not p1a_ok, "P1a unexpectedly passed with AF_TEST_DISABLE=run_scope_pin!"
        finally:
            sc.cleanup_proc(wproc)
            harness.cleanup_scope_root(alt_cg)


def test_disable_07_sup_watch(tmp_path: Path):
    with sc.open_cell(tmp_path / "d07") as cell:
        run = cell.start_run(origin="card:d07")
        assert run.run_id is not None
        rep_path = cell.root_dir / "d07-report.json"
        wproc = cell.spawn_worker(
            run.run_id,
            ["--setsid-children", "2", "--call", f"{shlex.quote(str(cell.seam_bin))} abort --run $AF_RUN"],
            report_path=rep_path,
            env={"AF_TEST_DISABLE": "sup_watch,guard,timer"},
        )
        try:
            rep = sc.wait_report(rep_path, timeout_s=30.0)
            harness.wait_until(
                lambda: (
                    json.loads(rep_path.read_text(encoding="utf-8")).get("call_exit_code") is not None,
                    "waiting for in-scope abort exit code",
                ),
                timeout_s=30.0,
            )
            final_rep = json.loads(rep_path.read_text(encoding="utf-8"))
            assert final_rep["call_exit_code"] == 4, final_rep
            intent_path = cell.repo.common / "agent-flow" / "runs" / run.run_id / "abort.intent"
            assert intent_path.is_file(), intent_path
            time.sleep(2.0)
            p1a_ok, _why = harness.p1a_members_dead(rep["all_pids"], cell.scope_root / f"run-{run.run_id}")
            assert not p1a_ok, "P1a unexpectedly passed with AF_TEST_DISABLE=sup_watch!"
        finally:
            sc.cleanup_proc(wproc)


def test_disable_08_intent_lock_evidence(tmp_path: Path):
    _rc, p1a_ok, _why = cells.run_x15b(tmp_path / "d08", column="run", disable="intent,lock_evidence")
    assert not p1a_ok, "P1a unexpectedly passed with AF_TEST_DISABLE=intent,lock_evidence!"


def test_disable_09_frozen_wait_pre_record_kill(tmp_path: Path):
    fork_log, fault_log = cells.run_x04(
        tmp_path / "d09",
        column="run",
        extra_disable="frozen_wait",
    )
    p7_ok, why = harness.p7_no_fork_after_recorded(fork_log, fault_log)
    assert not p7_ok and "fork at" in why, f"P7 unexpectedly held with AF_TEST_DISABLE=frozen_wait,pre_record_kill: {why}"


def test_disable_10_commit_gate(tmp_path: Path):
    with sc.open_cell(tmp_path / "d10", done_capable=True) as cell:
        run = cell.start_run(origin="card:d10")
        assert run.run_id is not None and run.ws_path is not None
        sc.prepare_work_handoff(cell, run.run_id, run.ws_path)
        flog = cell.root_dir / "d10.log"
        ab_log = cell.root_dir / "d10-abort.log"
        w_done = cell.popen_af(
            ["continue", "--run", run.run_id],
            env={
                "AF_TEST_DISABLE": "commit_gate",
                "AF_TEST_FAULT": "append.checked:hang",
                "AF_TEST_FAULT_LOG": str(flog),
            },
            cwd=run.ws_path,
        )
        ab_proc = None
        try:
            occ = 0
            hit = None
            while True:
                occ += 1
                hit = harness.wait_fault(flog, "append.checked", timeout=30.0, occurrence=occ)
                sc.wait_proc_state(hit.pid, ("T", "t"))
                recs_now = harness.ledger_records(cell.repo.common, run.run_id)
                done_edge_idx = next(
                    (i for i, r in enumerate(recs_now) if r["type"] == "edge.taken" and r["payload"].get("to_path") == "done"),
                    None,
                )
                if done_edge_idx is not None and any(r["type"] == "cost.call" for r in recs_now[done_edge_idx + 1 :]):
                    break
                os.kill(hit.pid, signal.SIGCONT)

            assert not any(r.get("type") == "run.done" for r in harness.ledger_records(cell.repo.common, run.run_id))
            ab_proc = cell.popen_af(
                ["abort", "--run", run.run_id],
                env={
                    "AF_TEST_DISABLE": "commit_gate,guard,timer,sup_watch",
                    "AF_TEST_FAULT": "abort.intent_written:hang",
                    "AF_TEST_FAULT_LOG": str(ab_log),
                },
            )
            ab_hit = harness.wait_fault(ab_log, "abort.intent_written", timeout=30.0)
            sc.wait_proc_state(ab_hit.pid, ("T", "t"))

            os.kill(hit.pid, signal.SIGCONT)
            w_done.wait(timeout=15)
            recs = harness.ledger_records(cell.repo.common, run.run_id)
            assert any(r.get("type") == "run.done" for r in recs), (
                f"expected run.done to commit after intent with AF_TEST_DISABLE=commit_gate: {[r.get('type') for r in recs]}"
            )
            os.kill(ab_hit.pid, signal.SIGCONT)
            ab_proc.wait(timeout=15)
        finally:
            sc.cleanup_proc(ab_proc)
            sc.cleanup_proc(w_done)


def test_disable_11_gate_recheck(tmp_path: Path):
    with sc.open_cell(tmp_path / "d11") as cell:
        run = cell.start_run(origin="card:d11")
        assert run.run_id is not None
        flog = cell.root_dir / "d11.log"
        ran_marker = cell.root_dir / "child-ran.txt"
        wproc = cell.popen_af(
            [
                "scope",
                "exec",
                "--run",
                run.run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                "/bin/sh",
                "-c",
                f"echo ran > '{ran_marker}'",
            ],
            env={
                "AF_TEST_DISABLE": "gate_recheck,sup_watch",
                "AF_TEST_FAULT": "scope.joined:hang",
                "AF_TEST_FAULT_LOG": str(flog),
            },
        )
        try:
            harness.wait_fault(flog, "scope.joined", timeout=30.0)
            cell.abort(
                column="run",
                run_id=run.run_id,
                env={"AF_TEST_FAULT": "abort.intent_written:kill", "AF_TEST_DISABLE": "guard,timer"},
            )
            os.kill(wproc.pid, signal.SIGCONT)
            wproc.wait(timeout=15)
            assert ran_marker.is_file(), "child did not run when AF_TEST_DISABLE=gate_recheck!"
        finally:
            sc.cleanup_proc(wproc)


def test_disable_12_relock_recheck(tmp_path: Path):
    with sc.open_cell(tmp_path / "d12") as cell:
        run = cell.start_run(origin="card:d12")
        assert run.run_id is not None
        w1, rep1 = cells._start_worker_and_wait(cell, run.run_id, ["--ignore-term"], tag="d12-w1")
        os.kill(w1.pid, signal.SIGKILL)
        try:
            os.kill(int(rep1["pid"]), signal.SIGKILL)
        except OSError:
            pass
        w1.wait(timeout=10)

        flog = cell.root_dir / "d12.log"
        rec_p = cell.popen_af(
            ["reconcile", "--run", run.run_id],
            env={
                "AF_TEST_DISABLE": "relock_recheck",
                "AF_TEST_FAULT": "reconcile.read:hang",
                "AF_TEST_FAULT_LOG": str(flog),
            },
        )
        w2 = None
        try:
            harness.wait_fault(flog, "reconcile.read", timeout=30.0)
            sc.wait_proc_state(rec_p.pid, ("T", "t"))
            w2, rep2 = cells._start_worker_and_wait(cell, run.run_id, ["--ignore-term", "--exit-after", "20"], tag="d12-w2")
            os.kill(rec_p.pid, signal.SIGCONT)
            rec_p.wait(timeout=20)
            p1a_ok, _ = harness.p1a_members_dead([rep2["pid"]])
            assert p1a_ok, "new worker survived stale reconcile even with AF_TEST_DISABLE=relock_recheck!"
        finally:
            sc.cleanup_proc(rec_p)
            sc.cleanup_proc(w2)


def test_disable_13_landlock(tmp_path: Path):
    with sc.open_cell(tmp_path / "d13") as cell:
        run = cell.start_run(origin="card:d13")
        assert run.run_id is not None
        target_procs = cell.scope_root / "cgroup.procs"
        probe_py = (
            "import os, sys\n"
            f"p = {str(target_procs)!r}\n"
            "try:\n"
            "    fd = os.open(p, os.O_WRONLY)\n"
            "    os.close(fd)\n"
            "    print('OPEN_ALLOWED')\n"
            "except PermissionError as e:\n"
            "    print(f'BLOCKED:{e.errno}')\n"
        )
        res = cell.run_af(
            [
                "scope",
                "exec",
                "--run",
                run.run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                sys.executable,
                "-c",
                probe_py,
            ],
            env={"AF_TEST_DISABLE": "landlock"},
        )
        assert res.returncode == 0, res.stdout + res.stderr
        assert "OPEN_ALLOWED" in res.stdout, f"expected migration open allowed without landlock, got: {res.stdout}{res.stderr}"


def test_disable_14_guard_validity(tmp_path: Path):
    p3_ok, _why = cells.run_x28d(tmp_path / "d14", column="run", disable_guard_validity=True)
    assert not p3_ok, "P3 unexpectedly passed with AF_TEST_DISABLE=guard_validity!"


def test_disable_15_empty_under_lock_lock_evidence(tmp_path: Path):
    with sc.open_cell(tmp_path / "d15", done_capable=True) as cell:
        run = cell.start_run(origin="card:d15")
        assert run.run_id is not None and run.ws_path is not None
        sc.prepare_work_handoff(cell, run.run_id, run.ws_path)
        prime = cell.run_af(
            ["continue", "--run", run.run_id],
            env={"AF_TEST_FAULT": "verify.unlocked:fail"},
            cwd=run.ws_path,
        )
        assert prime.returncode != 0
        run_scope_dir = cell.scope_root / f"run-{run.run_id}"
        assert run_scope_dir.is_dir()

        flog = cell.root_dir / "d15.log"
        cont = cell.popen_af(
            ["continue", "--run", run.run_id],
            env={
                "AF_TEST_FAULT": "control.checked:hang",
                "AF_TEST_FAULT_LOG": str(flog),
            },
            cwd=run.ws_path,
        )
        try:
            harness.wait_fault(flog, "control.checked", timeout=30.0)
            sc.wait_proc_state(cont.pid, ("T", "t"))
            ab = cell.abort(
                column="run",
                run_id=run.run_id,
                env={"AF_TEST_DISABLE": "lock_evidence,guard,timer,sweep", "AF_TEST_LOCK_DEADLINE_S": "1"},
            )
            assert ab.returncode == 4, ab.stdout + ab.stderr
            assert run_scope_dir.is_dir()

            rec = cell.run_af(
                ["reconcile", "--run", run.run_id],
                env={"AF_TEST_DISABLE": "empty_under_lock,lock_evidence,guard,timer,sweep", "AF_TEST_LOCK_DEADLINE_S": "1"},
            )
            assert rec.returncode == 0, rec.stdout + rec.stderr
            assert harness._proc_state(cont.pid) not in (None, "Z")
            p2_ok, _ = harness.p2_no_residue(cell.repo.common, cell.state_root, run.run_id, leader=cell.repo.path)
            assert not p2_ok, "run.lock unexpectedly unlocked before SIGCONT!"
            p3_ok, _ = harness.p3_ledger_aborted(
                cell.seam_bin, cell.repo.path, cell.repo.common, run.run_id, state_root=cell.state_root, home=cell.home
            )
            assert not p3_ok, "run.aborted unexpectedly promoted without run.lock!"
            assert not run_scope_dir.exists(), "disabled empty_under_lock must delete scope before lock!"

            os.kill(cont.pid, signal.SIGCONT)
            out_c, err_c = cont.communicate(timeout=15)
            assert cont.returncode == 2, out_c + err_c
            assert "run_not_live" in (out_c + err_c), out_c + err_c
            assert run_scope_dir.exists(), "expected woken cont to recreate run-<run> scope dir (P1b fail)"
            assert not list((cell.state_root / "verify").glob(f"*/{run.run_id}")), "§5.2(1) post-join recheck must block verify dir"
        finally:
            sc.cleanup_proc(cont)


def test_disable_16_gate_live_sup_sup_identity(tmp_path: Path):
    with sc.open_cell(tmp_path / "d16") as cell:
        run = cell.start_run(origin="card:d16")
        assert run.run_id is not None
        flog = cell.root_dir / "d16.log"
        dis = "gate_live_sup,sup_identity"
        old_sup = cell.spawn_worker(
            run.run_id,
            ["--exit-after", "1"],
            env={
                "AF_TEST_DISABLE": dis,
                "AF_TEST_FAULT": "sup.child_exited:hang",
                "AF_TEST_FAULT_LOG": str(flog),
            },
        )
        new_sup = None
        try:
            old_hit = harness.wait_fault(flog, "sup.child_exited", timeout=30.0)
            sc.wait_proc_state(old_hit.pid, ("T", "t"))
            rep2_path = cell.root_dir / "d16-new-report.json"
            new_sup = cell.spawn_worker(
                run.run_id,
                ["--silent", "--exit-after", "15"],
                report_path=rep2_path,
                env={"AF_TEST_DISABLE": dis},
            )
            rep2 = sc.wait_report(rep2_path, timeout_s=30.0)
            os.kill(old_hit.pid, signal.SIGCONT)
            old_sup.wait(timeout=15)
            time.sleep(0.5)
            alive = harness._proc_state(rep2["pid"]) not in (None, "Z")
            assert not alive, "new worker unexpectedly survived with AF_TEST_DISABLE=gate_live_sup,sup_identity!"
        finally:
            sc.cleanup_proc(old_sup)
            sc.cleanup_proc(new_sup)


def test_disable_17_start_scope(tmp_path: Path):
    with sc.open_cell(tmp_path / "d17", hook_git_wrapper=True) as cell:
        marker = cell.root_dir / "d17-hook.pid"
        recreate_dir = cell.root_dir / "d17-recreated"
        hook_path = cell.repo.common / "hooks" / "post-checkout"
        hook_path.parent.mkdir(parents=True, exist_ok=True)
        hook_path.write_text(
            "#!/bin/sh\n"
            f"setsid /bin/sh -c 'echo $$ > \"{marker}\"; sleep 2; mkdir -p \"{recreate_dir}\"' </dev/null >/dev/null 2>&1 &\n"
            "exit 0\n",
            encoding="utf-8",
        )
        hook_path.chmod(0o755)
        req_id = sc.fresh_uuid()
        origin = "card:d17"
        flog = cell.root_dir / "d17.log"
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
            env={
                "AF_TEST_DISABLE": "start_scope",
                "AF_TEST_FAULT": "start.worktree:hang",
                "AF_TEST_FAULT_LOG": str(flog),
            },
        )
        try:
            sc.wait_requested_line(p, timeout_s=30.0)
            harness.wait_fault(flog, "start.worktree", timeout=30.0)
            harness.wait_until(lambda: (marker.is_file(), "waiting for hook child pid"), timeout_s=15.0)
            cell.abort(column="origin", origin=origin, env={"AF_TEST_DISABLE": "start_scope"})
            harness.wait_until(
                lambda: (recreate_dir.exists(), "expected hook child to survive and recreate dir"),
                timeout_s=10.0,
            )
            assert recreate_dir.exists()
        finally:
            sc.cleanup_proc(p)


def test_disable_18_intent_fsync(tmp_path: Path):
    strace_bin = shutil.which("strace")
    assert strace_bin is not None, "strace required for intent_fsync disable test"
    with sc.open_cell(tmp_path / "d18") as cell:
        run = cell.start_run(origin="card:d18")
        assert run.run_id is not None
        wproc, _rep = cells._start_worker_and_wait(cell, run.run_id, ["--setsid-children", "2"], tag="d18")
        trace_file = cell.root_dir / "d18-trace.log"
        run_dir_real = os.path.realpath(cell.repo.common / "agent-flow" / "runs" / run.run_id)
        try:
            cells._wait_worker_leaf_live(cell, run.run_id)
            subprocess.run(
                [
                    strace_bin,
                    "-y",
                    "-f",
                    "-e",
                    "trace=linkat,fsync,write",
                    "-o",
                    str(trace_file),
                    str(cell.seam_bin),
                    "abort",
                    "--run",
                    run.run_id,
                ],
                cwd=str(cell.repo.path),
                env=cell.env({"AF_TEST_DISABLE": "intent_fsync,guard,timer"}),
                capture_output=True,
                text=True,
                timeout=30,
            )
            lines = trace_file.read_text(encoding="utf-8", errors="replace").splitlines()
            idx_link = next((i for i, l in enumerate(lines) if "linkat(" in l and "abort.intent" in l), None)
            idx_kill = next((i for i, l in enumerate(lines) if idx_link is not None and i > idx_link and "cgroup.kill" in l), None)
            assert idx_link is not None and idx_kill is not None, lines[-40:]
            dir_fsync_between = [
                l
                for l in lines[idx_link + 1 : idx_kill]
                if "fsync(" in l and f"<{run_dir_real}>" in l
            ]
            assert not dir_fsync_between, f"run_dir fsync still occurred with AF_TEST_DISABLE=intent_fsync: {dir_fsync_between}"
        finally:
            sc.cleanup_proc(wproc)


def test_disable_19_inleaf_no_sweep(tmp_path: Path):
    with sc.open_cell(tmp_path / "d19") as cell:
        run_ab = cell.start_run(origin="card:d19-ab")
        run_live = cell.start_run(origin="card:d19-live")
        assert run_live.run_id is not None and run_live.ws_path is not None
        assert run_ab.run_id is not None

        ready_file = cell.root_dir / "d19-ready"
        go_file = cell.root_dir / "d19-go"
        finish_file = cell.root_dir / "d19-finish"
        out_file = cell.root_dir / "d19-inleaf.json"
        guard_log = cell.root_dir / "d19-guard.log"
        script = (
            "import json, os, pathlib, subprocess, time\n"
            f"pathlib.Path({str(ready_file)!r}).write_text('READY')\n"
            f"go = pathlib.Path({str(go_file)!r})\n"
            "deadline = time.monotonic() + 60.0\n"
            "while not go.exists() and time.monotonic() < deadline:\n"
            "    time.sleep(0.02)\n"
            "env = dict(os.environ)\n"
            "env['AF_TEST_FAULT'] = 'guard.started:hang'\n"
            f"env['AF_TEST_FAULT_LOG'] = {str(guard_log)!r}\n"
            "env['AF_TEST_LOCK_DEADLINE_S'] = '2'\n"
            f"r = subprocess.run([{str(cell.seam_bin)!r}, 'continue', '--run', {run_live.run_id!r}], cwd={str(run_live.ws_path)!r}, env=env, capture_output=True, text=True)\n"
            f"pathlib.Path({str(out_file)!r}).write_text(json.dumps({{'rc': r.returncode, 'err': r.stderr}}))\n"
            f"finish = pathlib.Path({str(finish_file)!r})\n"
            "deadline = time.monotonic() + 120.0\n"
            "while not finish.exists() and time.monotonic() < deadline:\n"
            "    time.sleep(0.05)\n"
        )
        sup = cell.popen_af(
            [
                "scope",
                "exec",
                "--run",
                run_live.run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                sys.executable,
                "-c",
                script,
            ],
            env={"AF_TEST_DISABLE": "inleaf_no_sweep"},
        )
        lock_log = cell.root_dir / "d19-lock.log"
        holder = cell.popen_af(
            ["continue", "--run", run_ab.run_id],
            env={
                "AF_TEST_FAULT": "continue.locked:hang",
                "AF_TEST_FAULT_LOG": str(lock_log),
                "AF_TEST_LOCK_DEADLINE_S": "2",
            },
        )
        guard_hit = None
        try:
            harness.wait_until(lambda: (ready_file.is_file(), "waiting for d19 worker ready"), timeout_s=15.0)
            harness.wait_fault(lock_log, "continue.locked", timeout=30.0)
            ab_log = cell.root_dir / "d19-ab.log"
            ab = cell.abort(
                column="run",
                run_id=run_ab.run_id,
                env={
                    "AF_TEST_FAULT": "abort.intent_written:kill",
                    "AF_TEST_FAULT_LOG": str(ab_log),
                    "AF_TEST_DISABLE": "guard,sup_watch,timer",
                },
            )
            assert ab.returncode != 0, f"expected abort.intent_written:kill nonzero rc, got {ab.returncode}"
            harness.wait_fault(ab_log, "abort.intent_written", timeout=10.0)
            b_before = cell.board(run_id=run_ab.run_id)
            assert b_before["runs"][0]["intent_pending"] is True, f"non-vacuous check failed: {b_before}"

            go_file.write_text("GO", encoding="utf-8")
            guard_hit = harness.wait_fault(guard_log, "guard.started", timeout=30.0)
            guard_lock = cell.repo.common / "agent-flow" / "runs" / run_ab.run_id / "guard.lock"
            holders = [pid for pid, _ in cells._proc_locks_entries_for(guard_lock)]
            assert guard_hit.pid in holders, f"guard {guard_hit.pid} does not hold guard.lock: {holders}"
            holder_cgroup = Path(f"/proc/{guard_hit.pid}/cgroup").read_text(encoding="utf-8")
            assert f"run-{run_live.run_id}" in holder_cgroup, (
                f"K3 inleaf_no_sweep invariant unexpectedly held with AF_TEST_DISABLE=inleaf_no_sweep: "
                f"guard.lock holder {guard_hit.pid} is not a leaf member: {holder_cgroup!r}"
            )
        finally:
            finish_file.write_text("DONE", encoding="utf-8")
            if guard_hit is not None:
                cells._safe_kill_pid(guard_hit.pid, cells._proc_start_time(guard_hit.pid))
            sc.cleanup_proc(holder)
            sc.cleanup_proc(sup)


def test_disable_20_pin_verb_guard(tmp_path: Path):
    pin_files = {
        "pyproject.toml": '[project]\nname = "d20-pin"\n',
        "package.json": '{"dependencies": {"next": "14"}}\n',
        ".agent-flow/team.yaml": "schema: 1\nstacks:\n  - {id: default, profile: fixture, root: .}\n",
        ".agent-flow/local-skills/house-rules/SKILL.md": (
            "---\nname: house-rules\ndescription: d20\n---\n# House rules\nAlways test first.\n"
        ),
    }
    with sc.open_cell(tmp_path / "d20", done_capable=True, extra_files=pin_files) as cell:
        run = cell.start_run(origin="card:d20")
        assert run.run_id is not None
        out_f = cell.root_dir / "d20-out.json"
        empty_state = cell.root_dir / "d20-empty-state"
        empty_state.mkdir(parents=True, exist_ok=True)
        w_script = (
            "import json, os, pathlib, subprocess\n"
            f"af_bin = {str(cell.seam_bin)!r}\n"
            f"cwd = {str(cell.repo.path)!r}\n"
            "cmds = [['skill', 'attach', 'house-rules', '--node', 'work'], ['stack', 'confirm', '--from-detect', '--select', 'python:.']]\n"
            "rows = []\n"
            "env1 = os.environ.copy()\n"
            "env1['AF_HUMAN_SURFACE'] = '1'\n"
            "env1['CLAUDECODE'] = '1'\n"
            "for argv in cmds:\n"
            "    r = subprocess.run([af_bin, *argv], cwd=cwd, env=env1, capture_output=True, text=True, timeout=15)\n"
            "    rows.append({'mode': 'normal', 'argv': argv, 'rc': r.returncode, 'stdout': r.stdout, 'stderr': r.stderr})\n"
            "env2 = env1.copy()\n"
            f"env2['AGENT_FLOW_STATE_ROOT'] = {str(empty_state)!r}\n"
            "env2['AF_TEST_DISABLE'] = 'pin_verb_guard,run_scope_pin'\n"
            "r_err = subprocess.run([af_bin, 'stack', 'set', 'default', '--profile', 'fixture', '--root', '.', '--gates-always'], cwd=cwd, env=env2, capture_output=True, text=True, timeout=15)\n"
            "rows.append({'mode': 'scope_err', 'argv': ['stack', 'set'], 'rc': r_err.returncode, 'stdout': r_err.stdout, 'stderr': r_err.stderr})\n"
            f"pathlib.Path({str(out_f)!r}).write_text(json.dumps(rows), encoding='utf-8')\n"
        )
        res = cell.run_af(
            [
                "scope",
                "exec",
                "--run",
                run.run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                sys.executable,
                "-c",
                w_script,
            ],
            env={"AF_TEST_DISABLE": "pin_verb_guard"},
        )
        assert res.returncode == 0, res.stdout + res.stderr
        rows = json.loads(out_f.read_text(encoding="utf-8"))
        for row in rows:
            assert row["rc"] == 0, f"expected staging verb to bypass with pin_verb_guard disabled: {row}"
            assert json.loads(row["stdout"]).get("staged"), row


def test_disable_21_pin_verb_guard_apply_human_only(tmp_path: Path):
    pin_files = {
        "pyproject.toml": '[project]\nname = "d21-pin"\n',
        "package.json": '{"dependencies": {"next": "14"}}\n',
        ".agent-flow/team.yaml": "schema: 1\nstacks:\n  - {id: default, profile: fixture, root: .}\n",
        ".agent-flow/local-skills/house-rules/SKILL.md": (
            "---\nname: house-rules\ndescription: d21\n---\n# House rules\nAlways test first.\n"
        ),
    }
    with sc.open_cell(tmp_path / "d21", done_capable=True, extra_files=pin_files) as cell:
        run = cell.start_run(origin="card:d21")
        assert run.run_id is not None
        ready_f = cell.root_dir / "d21-ready"
        go_f = cell.root_dir / "d21-go"
        out_f = cell.root_dir / "d21-out.json"
        w_script = (
            "import json, os, pathlib, subprocess, time\n"
            f"pathlib.Path({str(ready_f)!r}).write_text('READY', encoding='utf-8')\n"
            f"go = pathlib.Path({str(go_f)!r})\n"
            "deadline = time.monotonic() + 120.0\n"
            "while not go.exists() and time.monotonic() < deadline:\n"
            "    time.sleep(0.05)\n"
            "assert go.exists()\n"
            "env = os.environ.copy()\n"
            "env['AF_HUMAN_SURFACE'] = '1'\n"
            "env['CLAUDECODE'] = '1'\n"
            "rows = []\n"
            "for argv in (['skill', 'apply'], ['stack', 'apply']):\n"
            f"    r = subprocess.run([{str(cell.seam_bin)!r}, *argv], cwd={str(cell.repo.path)!r}, env=env, capture_output=True, text=True, timeout=30)\n"
            "    rows.append({'argv': argv, 'rc': r.returncode, 'stdout': r.stdout, 'stderr': r.stderr})\n"
            f"pathlib.Path({str(out_f)!r}).write_text(json.dumps(rows), encoding='utf-8')\n"
        )
        sup = cell.popen_af(
            [
                "scope",
                "exec",
                "--run",
                run.run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                sys.executable,
                "-c",
                w_script,
            ],
            env={"AF_TEST_DISABLE": "pin_verb_guard,apply_human_only"},
        )
        try:
            harness.wait_until(lambda: (ready_f.is_file(), "waiting for d21 apply worker"), timeout_s=15.0)
            session_driver.drive_session(
                cell.repo.path,
                run_id=run.run_id,
                af_bin=cell.seam_bin,
                mode="done",
                env=cell.delegate_env,
                state_root=cell.state_root,
                home=cell.home,
            )
            assert cell.run_af(["skill", "attach", "house-rules", "--node", "work"]).returncode == 0
            assert cell.run_af(["stack", "set", "default", "--profile", "fixture", "--root", ".", "--gates-always"]).returncode == 0
            go_f.write_text("GO", encoding="utf-8")
            out_s, err_s = sup.communicate(timeout=30.0)
            assert sup.returncode == 0, out_s + err_s
            rows = json.loads(out_f.read_text(encoding="utf-8"))
            assert len(rows) == 2
            for row in rows:
                assert row["rc"] == 0, f"expected apply to pass with pin_verb_guard,apply_human_only disabled: {row}"
            assert "gates_always: true" in (cell.repo.path / ".agent-flow" / "team.yaml").read_text(encoding="utf-8")
        finally:
            sc.cleanup_proc(sup)
