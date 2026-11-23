"""M0 Fault-Injection Matrix — Run column (`af abort --run`) + X26/X42/X47 + Determinism S0–S3 + M0-9 (SPEC/M0.md §6.4, §7, §8).

Zero pytest.skip / xfail; P6 pure (only `af` CLI commands and OS signals).
"""

from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import time

TESTS_ROOT = Path(__file__).resolve().parent.parent.parent
if str(TESTS_ROOT) not in sys.path:
    sys.path.insert(0, str(TESTS_ROOT))

from afdesk import harness, session_driver  # noqa: E402 — sys.path bootstrap precedes afdesk import
from afdesk.matrix import cells, scenario as sc  # noqa: E402 — sys.path bootstrap precedes afdesk import


def _first_err_line(stderr: str) -> str:
    return stderr.splitlines()[0] if stderr else ""


def _snapshot_files(paths: list[Path]) -> dict[Path, bytes | None]:
    return {p: hashlib.sha256(p.read_bytes()).digest() if p.exists() else None for p in paths}


def _guarded_pin_files(cell: sc.MatrixCell, run_id: str | None = None) -> list[Path]:
    files = [
        cell.repo.common / "agent-flow" / "skills-staging.json",
        cell.repo.common / "agent-flow" / "stacks-staging.json",
        cell.repo.path / ".agent-flow" / "team.yaml",
        cell.repo.path / ".agent-flow" / "skills.local.yaml",
        cell.repo.path / ".agent-flow" / "stacks.local.yaml",
    ]
    if run_id is not None:
        run_dir = cell.repo.common / "agent-flow" / "runs" / run_id
        files.extend((run_dir / "ledger.jsonl", run_dir / "scope.json"))
    return files


def test_x01_run_pre_intent_kill(tmp_path: Path):
    cells.run_x01(tmp_path / "x01", column="run")


def test_x02_run_intent_written_kill(tmp_path: Path):
    cells.run_x02(tmp_path / "x02", column="run")


def test_x03_run_mid_abort_kills(tmp_path: Path):
    cells.run_x03(tmp_path / "x03", column="run")


def test_x04_run_fork_loop_recorded_kill(tmp_path: Path):
    cells.run_x04(tmp_path / "x04", column="run")


def test_x05_run_reconcile_killed_kill(tmp_path: Path):
    cells.run_x05_x06_x07(tmp_path / "x05", column="run", fault="reconcile.killed:kill")


def test_x06_run_reconcile_claim_kill(tmp_path: Path):
    cells.run_x05_x06_x07(tmp_path / "x06", column="run", fault="reconcile.claim:kill")


def test_x07_run_reconcile_residue_kill(tmp_path: Path):
    cells.run_x05_x06_x07(tmp_path / "x07", column="run", fault="reconcile.residue:kill", hold_index_lock=True)


def test_x08a_run_supervisor_sigkill_before_abort(tmp_path: Path):
    cells.run_x08a(tmp_path / "x08a", column="run")


def test_x08b_run_supervisor_sigkill_during_frozen_hang(tmp_path: Path):
    cells.run_x08b(tmp_path / "x08b", column="run")


def test_x11_run_ignore_term_setsid_nohup_chdir(tmp_path: Path):
    cells.run_x11(tmp_path / "x11", column="run")


def test_x12_run_verify_owner_sigkill(tmp_path: Path):
    cells.run_x12(tmp_path / "x12", column="run")


def test_x13_run_review_and_provision_abort(tmp_path: Path):
    cells.run_x13(tmp_path / "x13", column="run")


def test_x15a_run_stuck_lock_holder_evicted(tmp_path: Path):
    cells.run_x15a(tmp_path / "x15a", column="run")


def test_x15b_run_stuck_lock_no_evidence_then_sigcont(tmp_path: Path):
    cells.run_x15b(tmp_path / "x15b", column="run")


def test_x16a_run_corrupt_ledger_abort_marker(tmp_path: Path):
    cells.run_x16a(tmp_path / "x16a", column="run")


def test_x16b_run_unreadable_ledger_then_reconcile(tmp_path: Path):
    cells.run_x16b(tmp_path / "x16b", column="run")


def test_x17_run_append_failure_then_reconcile(tmp_path: Path):
    cells.run_x17(tmp_path / "x17", column="run")


def test_x18_run_silent_ignore_term(tmp_path: Path):
    cells.run_x18(tmp_path / "x18", column="run")


def test_x19_run_post_abort_and_live_stimuli_p4(tmp_path: Path):
    cells.run_x19(tmp_path / "x19", column="run", p4_duration_s=60.0)


def test_x23_run_concurrent_aborts_10x(tmp_path: Path):
    cells.run_x23(tmp_path / "x23", column="run", rounds=10)


def test_x24_run_in_scope_self_abort(tmp_path: Path):
    cells.run_x24(tmp_path / "x24", column="run")


def test_x26_run_orphan_setsid_reclaimed_on_reexec(tmp_path: Path):
    """X26: live run — SIGKILL worker & supervisor leaving setsid children -> new `af scope exec` -> admitted, old children dead, 1 worker leaf."""
    with sc.open_cell(tmp_path / "x26") as cell:
        run = cell.start_run(origin="card:x26")
        assert run.run_id is not None
        wproc, rep = cells._start_worker_and_wait(cell, run.run_id, ["--setsid-children", "2"], tag="x26")
        try:
            cells._wait_worker_leaf_live(cell, run.run_id)
            for victim in (rep["pid"], wproc.pid):
                try:
                    os.kill(victim, signal.SIGKILL)
                except ProcessLookupError:
                    pass
            wproc.wait(timeout=10)
            st_file = cell.root_dir / "x26-new.status"
            rep2_path = cell.root_dir / "x26-new-report.json"
            wproc2 = cell.spawn_worker(
                run.run_id,
                ["--silent", "--exit-after", "10"],
                report_path=rep2_path,
                status_file=st_file,
            )
            try:
                sc.wait_report(rep2_path, timeout_s=30.0)
                assert "admitted" in st_file.read_text(encoding="utf-8")
                ok, why = harness.p1a_members_dead(rep["child_pids"])
                assert ok, f"old setsid children survived re-exec: {why}"
                b = cell.board(run_id=run.run_id)
                worker_leaves = [l for l in b["runs"][0]["scope"]["leaves"] if l["leaf"].startswith("worker-")]
                assert len(worker_leaves) == 1, worker_leaves
            finally:
                sc.cleanup_proc(wproc2)
        finally:
            sc.cleanup_proc(wproc)


def test_x27_run_outside_continue_provision_killed_no_wake(tmp_path: Path):
    cells.run_x27(tmp_path / "x27", column="run")


def test_x27b_run_outside_continue_before_join_killed(tmp_path: Path):
    cells.run_x27b(tmp_path / "x27b", column="run")


def test_x28a_run_single_recovery_actor_guard_and_supervisor(tmp_path: Path):
    cells.run_x28a(tmp_path / "x28a", column="run")


def test_x28b_run_single_followup_continue_sweeps(tmp_path: Path):
    cells.run_x28b(tmp_path / "x28b", column="run")


def test_x28b_prime_run_sweep_handover_stuck_lock(tmp_path: Path):
    cells.run_x28b_prime(tmp_path / "x28bp", column="run")


def test_x28c_run_no_followup_m0_9_visibility_and_reconcile(tmp_path: Path):
    cells.run_x28c(tmp_path / "x28c", column="run")


def test_x28d_run_stopped_guard_replaced(tmp_path: Path):
    cells.run_x28d(tmp_path / "x28d", column="run")


def test_x30_run_default_build_lock_holder_sigstop(tmp_path: Path):
    cells.run_x30(tmp_path / "x30", column="run")


def test_x42_run_stopped_old_supervisor_new_worker_safe(tmp_path: Path):
    """X42: stopped old supervisor -> normal exec already_running -> gate_live_sup new worker attaches -> SIGCONT old -> new worker survives."""
    with sc.open_cell(tmp_path / "x42") as cell:
        run = cell.start_run(origin="card:x42")
        assert run.run_id is not None
        flog = cell.root_dir / "x42-old.log"
        old_report = cell.root_dir / "x42-old-report.json"
        old_sup = cell.spawn_worker(
            run.run_id,
            ["--exit-after", "1"],
            report_path=old_report,
            env={"AF_TEST_FAULT": "sup.child_exited:hang", "AF_TEST_FAULT_LOG": str(flog)},
        )
        new_sup = None
        try:
            old_hit = harness.wait_fault(flog, "sup.child_exited", timeout=30.0)
            sc.wait_proc_state(old_hit.pid, ("T", "t"))
            old_runtime = Path(sc.wait_report(old_report)["runtime_dir"])
            old_runtime_dir = old_runtime.resolve(strict=True)

            r_refuse = cell.run_af(
                ["scope", "exec", "--run", run.run_id, "--role", "worker", "--attempt", "1", "--", "true"],
            )
            assert r_refuse.returncode == 2, r_refuse.stdout + r_refuse.stderr
            assert "already_running:" in _first_err_line(r_refuse.stderr), r_refuse.stderr
            assert old_runtime.is_dir(), old_runtime

            rep2_path = cell.root_dir / "x42-new-report.json"
            new_sup = cell.spawn_worker(
                run.run_id,
                ["--silent", "--exit-after", "15"],
                report_path=rep2_path,
                env={"AF_TEST_DISABLE": "gate_live_sup"},
            )
            rep2 = sc.wait_report(rep2_path, timeout_s=30.0)
            assert not os.path.lexists(old_runtime), old_runtime
            assert not old_runtime_dir.exists(), old_runtime_dir

            os.kill(old_hit.pid, signal.SIGCONT)
            old_sup.wait(timeout=15)
            assert old_sup.returncode == 0
            time.sleep(0.5)
            assert harness._proc_state(rep2["pid"]) not in (None, "Z"), f"new worker died: {rep2}"
            assert new_sup.poll() is None
            new_runtime = Path(rep2["runtime_dir"])
            assert new_runtime.is_dir(), new_runtime
        finally:
            sc.cleanup_proc(old_sup)
            sc.cleanup_proc(new_sup)


def test_x43_run_intent_fsync_order_and_eio(tmp_path: Path):
    cells.run_x43(tmp_path / "x43", column="run")


def _assert_x47_grade_d_worker(status_file: Path, run_id: str, reported: dict) -> None:
    admitted = json.loads(status_file.read_text(encoding="utf-8"))
    assert admitted["scope"] == "admitted", admitted
    assert admitted["run"] == run_id == reported["run"], (admitted, reported)
    assert admitted["leaf"] == reported["leaf"] == "worker-1", (admitted, reported)
    assert admitted["pid"] == reported["pid"] == reported["pgid"], (admitted, reported)


def test_x47_inscope_pin_verbs_and_apply_guard(tmp_path: Path):
    """X47 (#65 DC-1a): 14 write pin verbs refused (rc 2 forbidden_in_leaf), 9 read verbs allowed, scope error fail-closed, apply != Human."""
    darwin = sys.platform == "darwin"
    open_cell = sc.open_cell
    if darwin:
        from afdesk.test_grade_d import open_grade_d_cell

        open_cell = open_grade_d_cell

    pin_files = {
        "pyproject.toml": '[project]\nname = "x47-pin"\n',
        "package.json": '{"dependencies": {"next": "14"}}\n',
        ".agent-flow/team.yaml": "schema: 1\nstacks:\n  - {id: default, profile: fixture, root: .}\n",
        ".agent-flow/local-skills/house-rules/SKILL.md": (
            "---\nname: house-rules\ndescription: x47\n---\n# House rules\nAlways test first.\n"
        ),
    }

    with open_cell(tmp_path / "verbs", done_capable=True, extra_files=pin_files) as cell:
        run = cell.start_run(origin="card:x47-verbs")
        assert run.run_id is not None
        guarded = _guarded_pin_files(cell, run.run_id)
        before_files = _snapshot_files(guarded)
        before_ledger = harness.ledger_records(cell.repo.common, run.run_id)

        write_cmds = [
            ["skill", "attach", "house-rules", "--node", "work"],
            ["skill", "attach", "house-rules", "--node", "work", "--dry-run"],
            ["skill", "detach", "house-rules", "--node", "work"],
            ["skill", "detach", "house-rules", "--node", "work", "--dry-run"],
            ["skill", "add", ".agent-flow/local-skills/house-rules"],
            ["skill", "add", ".agent-flow/local-skills/house-rules", "--dry-run"],
            ["skill", "add", "house-rules@localsrc"],
            ["skill", "add", "house-rules@localsrc", "--dry-run"],
            ["skill", "apply"],
            ["skill", "apply", "--dry-run"],
            ["skill", "remove", "house-rules"],
            ["skill", "remove", "house-rules", "--dry-run"],
            ["skill", "source", "add", "localsrc", "--kind", "path", "--url", "../localsrc"],
            ["skill", "source", "add", "localsrc", "--kind", "path", "--url", "../localsrc", "--dry-run"],
            ["skill", "source", "remove", "localsrc"],
            ["skill", "source", "remove", "localsrc", "--dry-run"],
            ["skill", "sync"],
            ["skill", "sync", "--dry-run"],
            ["skill", "update", "--all"],
            ["skill", "update", "--all", "--dry-run"],
            ["stack", "confirm", "--from-detect", "--select", "python:."],
            ["stack", "confirm", "--from-detect", "--select", "python:.", "--dry-run"],
            ["stack", "set", "default", "--profile", "fixture", "--root", ".", "--gates-always"],
            ["stack", "set", "default", "--profile", "fixture", "--root", ".", "--gates-always", "--dry-run"],
            ["stack", "remove", "default"],
            ["stack", "remove", "default", "--dry-run"],
            ["stack", "apply"],
            ["stack", "apply", "--dry-run"],
            ["skill"],
        ]
        read_cmds = [
            ["skill", "list"],
            ["skill", "show", "house-rules"],
            ["skill", "check"],
            ["skill", "search", "house"],
            ["skill", "source", "list"],
            ["skill", "completion", "bash"],
            ["stack", "list"],
            ["stack", "check"],
            ["stack", "detect", "--json"],
        ]
        out_file = cell.root_dir / "x47-verbs-out.json"
        status_file = cell.root_dir / "x47-verbs.status"
        roles = ["role-pm-x47", "role-orchestrator-x47"] if darwin else []
        worker_script = (
            "import fcntl, json, os, pathlib, pty, select, subprocess, termios\n"
            f"af_bin = {str(cell.seam_bin)!r}\n"
            f"cwd = {str(cell.repo.path)!r}\n"
            f"write_cmds = {write_cmds!r}\n"
            f"read_cmds = {read_cmds!r}\n"
            f"roles = {roles!r}\n"
            "env = os.environ.copy()\n"
            "env['AF_HUMAN_SURFACE'] = '1'\n"
            "env['CLAUDECODE'] = '1'\n"
            "env.pop('CI', None)\n"
            "def run_pty_pick():\n"
            "    m_fd, s_fd = pty.openpty()\n"
            "    def attach():\n"
            "        os.setsid()\n"
            "        fcntl.ioctl(0, termios.TIOCSCTTY, 0)\n"
            "    p = subprocess.Popen([af_bin, 'skill'], cwd=cwd, env=env, stdin=s_fd, stdout=subprocess.PIPE, stderr=s_fd, preexec_fn=attach, close_fds=True)\n"
            "    os.close(s_fd)\n"
            "    buf = bytearray()\n"
            "    try:\n"
            "        while True:\n"
            "            rlist, _, _ = select.select([m_fd], [], [], 5.0)\n"
            "            if not rlist:\n"
            "                if p.poll() is not None:\n"
            "                    break\n"
            "                continue\n"
            "            try:\n"
            "                chunk = os.read(m_fd, 4096)\n"
            "            except OSError:\n"
            "                break\n"
            "            if not chunk:\n"
            "                break\n"
            "            buf.extend(chunk)\n"
            "        out_b, _ = p.communicate(timeout=10)\n"
            "    finally:\n"
            "        os.close(m_fd)\n"
            "    return p.returncode, out_b.decode('utf-8', errors='replace'), buf.decode('utf-8', errors='replace')\n"
            "def write_rows():\n"
            "    rows = []\n"
            "    for argv in write_cmds:\n"
            "        if argv == ['skill']:\n"
            "            rc, out, err = run_pty_pick()\n"
            "        else:\n"
            "            r = subprocess.run([af_bin, *argv], cwd=cwd, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=15)\n"
            "            rc, out, err = r.returncode, r.stdout, r.stderr\n"
            "        rows.append({'argv': argv, 'rc': rc, 'stdout': out, 'stderr': err})\n"
            "    return rows\n"
            "wrows = write_rows()\n"
            "rrows = []\n"
            "for argv in read_cmds:\n"
            "    r = subprocess.run([af_bin, *argv], cwd=cwd, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=15)\n"
            "    rrows.append({'argv': argv, 'rc': r.returncode, 'stdout': r.stdout, 'stderr': r.stderr})\n"
            "scope = {'pid': os.getpid(), 'pgid': os.getpgid(0), 'run': env.get('AF_RUN'), 'leaf': env.get('AF_SCOPE_LEAF')}\n"
            "role_rows = {}\n"
            "for role in roles:\n"
            "    env['AF_SCOPE_LEAF'] = role\n"
            "    role_rows[role] = write_rows()\n"
            f"pathlib.Path({str(out_file)!r}).write_text(json.dumps({{'scope': scope, 'writes': wrows, 'reads': rrows, 'roles': role_rows}}), encoding='utf-8')\n"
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
                "--status-file",
                str(status_file),
                "--",
                sys.executable,
                "-c",
                worker_script,
            ],
            env={"AF_HUMAN_SURFACE": "1"},
        )
        assert res.returncode == 0, res.stdout + res.stderr
        payload = json.loads(out_file.read_text(encoding="utf-8"))
        if darwin:
            _assert_x47_grade_d_worker(status_file, run.run_id, payload["scope"])
        assert [row["argv"] for row in payload["writes"]] == write_cmds
        assert [row["argv"] for row in payload["reads"]] == read_cmds
        assert list(payload["roles"]) == roles
        for role in roles:
            assert [row["argv"] for row in payload["roles"][role]] == write_cmds
            for row in payload["roles"][role]:
                assert row["rc"] == 2 and row["stdout"] == "", row
                assert _first_err_line(row["stderr"]).startswith("af: forbidden_role:"), row
        for row in payload["writes"]:
            assert row["rc"] == 2, row
            assert _first_err_line(row["stderr"]).startswith("af: forbidden_in_leaf:"), row
            assert row["stdout"] == "", row
        for row in payload["reads"]:
            assert row["rc"] == 0, row
            assert "forbidden_in_leaf" not in row["stderr"], row
        assert _snapshot_files(guarded) == before_files
        assert harness.ledger_records(cell.repo.common, run.run_id) == before_ledger

    with open_cell(tmp_path / "scope_err", done_capable=True, extra_files=pin_files) as cell:
        run = cell.start_run(origin="card:x47-err")
        assert run.run_id is not None
        if darwin:
            run_pin = cell.repo.common / "agent-flow" / "runs" / run.run_id / "scope.json"
            pin = json.loads(run_pin.read_text(encoding="utf-8"))
            assert pin["grade"] == "D" and Path(pin["state_root"]).resolve() == cell.state_root.resolve(), pin
        empty_state = cell.root_dir / "empty-state"
        empty_state.mkdir(parents=True, exist_ok=True)
        corrupt_state = cell.root_dir / "corrupt-state"
        corrupt_state.write_text("not-a-directory", encoding="utf-8")
        guarded = _guarded_pin_files(cell, run.run_id)
        before_files = _snapshot_files(guarded)
        out_err = cell.root_dir / "x47-err.json"
        status_file = cell.root_dir / "x47-err.status"
        err_script = (
            "import json, os, pathlib, subprocess\n"
            f"af_bin = {str(cell.seam_bin)!r}\n"
            f"cwd = {str(cell.repo.path)!r}\n"
            "cmds = [['skill', 'attach', 'house-rules', '--node', 'work'], ['stack', 'set', 'default', '--profile', 'fixture', '--root', '.', '--gates-always']]\n"
            "rows = []\n"
            "scope = {'pid': os.getpid(), 'pgid': os.getpgid(0), 'run': os.environ.get('AF_RUN'), 'leaf': os.environ.get('AF_SCOPE_LEAF')}\n"
            f"for sr in ({str(empty_state)!r}, {str(corrupt_state)!r}):\n"
            "    env = os.environ.copy()\n"
            "    env['AGENT_FLOW_STATE_ROOT'] = sr\n"
            "    env['AF_HUMAN_SURFACE'] = '1'\n"
            "    env['CLAUDECODE'] = '1'\n"
            "    env['AF_TEST_DISABLE'] = 'run_scope_pin'\n"
            "    for argv in cmds:\n"
            "        r = subprocess.run([af_bin, *argv], cwd=cwd, env=env, capture_output=True, text=True, timeout=15)\n"
            "        rows.append({'sr': sr, 'argv': argv, 'rc': r.returncode, 'stdout': r.stdout, 'stderr': r.stderr})\n"
            f"pathlib.Path({str(out_err)!r}).write_text(json.dumps({{'scope': scope, 'rows': rows}}), encoding='utf-8')\n"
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
                "--status-file",
                str(status_file),
                "--",
                sys.executable,
                "-c",
                err_script,
            ],
            env={"AF_TEST_DISABLE": "run_scope_pin"},
        )
        assert res.returncode == 0, res.stdout + res.stderr
        payload = json.loads(out_err.read_text(encoding="utf-8"))
        if darwin:
            _assert_x47_grade_d_worker(status_file, run.run_id, payload["scope"])
        assert [row["sr"] for row in payload["rows"]] == [str(empty_state)] * 2 + [str(corrupt_state)] * 2
        for row in payload["rows"]:
            assert row["rc"] == 2, row
            assert _first_err_line(row["stderr"]).startswith("af: forbidden_in_leaf:"), row
            assert row["stdout"] == "", row
        assert _snapshot_files(guarded) == before_files
        if darwin:
            denied_out = cell.root_dir / "x47-pin-denied.json"
            denied_status = cell.root_dir / "x47-pin-denied.status"
            profile = '(version 1) (allow default) (deny file-read* (literal (param "RUN_PIN")))'
            denied_script = (
                "import json, os, pathlib, subprocess\n"
                f"af_bin = {str(cell.default_bin)!r}\n"
                f"cwd = {str(cell.repo.path)!r}\n"
                f"pin = {str(run_pin.resolve(strict=True))!r}\n"
                f"prof = {profile!r}\n"
                f"sr = {str(empty_state)!r}\n"
                "cmds = [['skill', 'attach', 'house-rules', '--node', 'work'], ['stack', 'set', 'default', '--profile', 'fixture', '--root', '.', '--gates-always']]\n"
                "rows = []\n"
                "env = os.environ.copy()\n"
                "env['AGENT_FLOW_STATE_ROOT'] = sr\n"
                "env['AF_HUMAN_SURFACE'] = '1'\n"
                "env['CLAUDECODE'] = '1'\n"
                "env.pop('AF_TEST_DISABLE', None)\n"
                "for argv in cmds:\n"
                "    r = subprocess.run(['/usr/bin/sandbox-exec', '-D', f'RUN_PIN={pin}', '-p', prof, '--', af_bin, *argv], cwd=cwd, env=env, capture_output=True, text=True, timeout=15)\n"
                "    rows.append({'argv': argv, 'rc': r.returncode, 'stdout': r.stdout, 'stderr': r.stderr})\n"
                f"pathlib.Path({str(denied_out)!r}).write_text(json.dumps(rows), encoding='utf-8')\n"
            )
            res_denied = cell.run_af(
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
                    "--status-file",
                    str(denied_status),
                    "--",
                    sys.executable,
                    "-c",
                    denied_script,
                ],
                binary=cell.default_bin,
            )
            assert res_denied.returncode == 0, res_denied.stdout + res_denied.stderr
            denied_rows = json.loads(denied_out.read_text(encoding="utf-8"))
            for row in denied_rows:
                assert row["rc"] == 2, row
                assert _first_err_line(row["stderr"]).startswith("af: forbidden_in_leaf:"), row
                assert row["stdout"] == "", row
            assert _snapshot_files(guarded) == before_files

    apply_kit = {"binary": harness.seam_af_bin()} if darwin else {}
    with open_cell(
        tmp_path / "apply_human", done_capable=True, extra_files=pin_files, **apply_kit,
    ) as cell:
        run = cell.start_run(origin="card:x47-apply")
        assert run.run_id is not None and run.ws_path is not None
        ready_f = cell.root_dir / "x47-ready"
        go_f = cell.root_dir / "x47-go"
        out_f = cell.root_dir / "x47-apply.json"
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
            env={"AF_TEST_DISABLE": "pin_verb_guard"},
        )
        try:
            harness.wait_until(lambda: (ready_f.is_file(), "waiting for x47 apply worker"), timeout_s=15.0)
            session_driver.drive_session(
                cell.repo.path,
                run_id=run.run_id,
                af_bin=cell.seam_bin,
                mode="done",
                env=cell.delegate_env,
                state_root=cell.state_root,
                home=cell.home,
            )
            assert harness.ledger_records(cell.repo.common, run.run_id)[-1]["type"] == "run.done"
            assert cell.run_af(["skill", "attach", "house-rules", "--node", "work"]).returncode == 0
            assert cell.run_af(["stack", "set", "default", "--profile", "fixture", "--root", ".", "--gates-always"]).returncode == 0
            guarded = _guarded_pin_files(cell, run.run_id)
            before_files = _snapshot_files(guarded)
            go_f.write_text("GO", encoding="utf-8")
            out_s, err_s = sup.communicate(timeout=30.0)
            assert sup.returncode == 0, out_s + err_s
            rows = json.loads(out_f.read_text(encoding="utf-8"))
            assert [row["argv"] for row in rows] == [["skill", "apply"], ["stack", "apply"]]
            for row in rows:
                assert row["rc"] == 2, row
                assert _first_err_line(row["stderr"]).startswith("af: forbidden_in_leaf:"), row
                assert "refused for non-human principal (worker)" in row["stderr"], row
                assert row["stdout"] == "", row
            assert _snapshot_files(guarded) == before_files
            for argv in (["skill", "apply"], ["stack", "apply"]):
                hum = cell.run_af(argv, env={"CLAUDECODE": "1", "AF_HUMAN_SURFACE": "1"})
                assert hum.returncode == 0, hum.stdout + hum.stderr
        finally:
            sc.cleanup_proc(sup)


def test_determinism_s0_done(tmp_path: Path):
    ok, detail = sc.compare_deterministic_pair("S0", tmp_path / "det-s0", tmp_path / "out-s0")
    assert ok, f"S0 determinism failed:\n{detail}"


def test_determinism_s1_abort_origin(tmp_path: Path):
    ok, detail = sc.compare_deterministic_pair("S1", tmp_path / "det-s1", tmp_path / "out-s1")
    assert ok, f"S1 determinism failed:\n{detail}"


def test_determinism_s2_cancel_request(tmp_path: Path):
    ok, detail = sc.compare_deterministic_pair("S2", tmp_path / "det-s2", tmp_path / "out-s2")
    assert ok, f"S2 determinism failed:\n{detail}"


def test_determinism_s3_restart_then_cancel_origin(tmp_path: Path):
    ok, detail = sc.compare_deterministic_pair("S3", tmp_path / "det-s3", tmp_path / "out-s3")
    assert ok, f"S3 determinism failed:\n{detail}"
