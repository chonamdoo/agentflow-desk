from __future__ import annotations

import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import time
import uuid

from afdesk import harness, session_driver

FAKE_WORKER = Path(__file__).resolve().parent / "fake_worker.py"


def test_reboot_tombstoned_request_without_cgroup_root(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()
    ctx = harness.new_repo(
        tmp_path / "repo",
        binary=binary,
        state_root=tmp_path / "state",
        home=tmp_path / "home",
    )
    root = harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=binary)
    req = str(uuid.uuid4())
    start_scope = root / f"start-{req}"
    spec = tmp_path / "spec.md"
    spec.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    env = {
        "AF_TEST_BOOT_ID": "00000000-0000-0000-0000-000000000001",
        "AF_TEST_DISABLE": "guard,timer",
    }

    def af(args: list[str], **overrides: str) -> subprocess.CompletedProcess[str]:
        return harness.run_af_env(
            args,
            cwd=ctx.path,
            binary=binary,
            state_root=ctx.state_root,
            home=ctx.home,
            env={**env, **overrides},
        )

    try:
        start = af(
            [
                "start",
                "--composition", harness.DEFAULT_COMPOSITION,
                "--spec", str(spec),
                "--request-id", req,
                "--origin", "card:reboot-request",
            ],
            AF_TEST_FAULT="start.worktree:kill",
        )
        assert start.returncode == -signal.SIGKILL, start.stdout + start.stderr
        aborted = af(["abort", "--request", req], AF_TEST_FAULT="abort.tombstoned:kill")
        assert aborted.returncode == -signal.SIGKILL, aborted.stdout + aborted.stderr
        before = af(["status", "--board"])
        assert before.returncode == 0, before.stdout + before.stderr
        row = next(r for r in json.loads(before.stdout)["requests"] if r["request_id"] == req)
        run = row["run"]
        assert "start_journal" in row["cleanup"]["pending"], row
        journal = ctx.common / "agent-flow" / "starts" / f"{run}.json"
        assert journal.is_file()
        assert not (ctx.common / "agent-flow" / "runs" / run / "ledger.jsonl").exists()
        assert list(ctx.state_root.glob(f"worktrees/**/int-{run}"))

        assert start_scope.is_dir()
        harness.cleanup_scope_root(start_scope)
        harness.cleanup_scope_root(root)
        assert not root.exists()
        env["AF_TEST_BOOT_ID"] = "00000000-0000-0000-0000-000000000002"
        after = af(["status", "--board"])
        assert after.returncode == 0, after.stdout + after.stderr
        row = next(r for r in json.loads(after.stdout)["requests"] if r["request_id"] == req)
        assert row["cleanup"]["pending"] == ["start_journal"], row

        reconciled = af(["reconcile", "--run", run])
        assert reconciled.returncode == 0, reconciled.stdout + reconciled.stderr
        body = json.loads(reconciled.stdout)
        assert body["converged"] and body["desired"] == "aborted", body
        assert not journal.exists()
        assert not list(ctx.state_root.glob(f"worktrees/**/int-{run}"))
        final = af(["status", "--board"])
        assert final.returncode == 0, final.stdout + final.stderr
        row = next(r for r in json.loads(final.stdout)["requests"] if r["request_id"] == req)
        assert row["cleanup"]["pending"] == [], row
    finally:
        harness.cleanup_scope_root(start_scope)
        harness.cleanup_scope_root(root)


def _kill_proc(proc: subprocess.Popen | None) -> None:
    if proc is None:
        return
    if proc.poll() is None:
        try:
            os.kill(proc.pid, signal.SIGCONT)
        except OSError:
            pass
        try:
            proc.kill()
        except OSError:
            pass
        try:
            proc.wait(timeout=2.0)
        except (subprocess.TimeoutExpired, OSError):
            pass


def _setup_scoped_run(
    tmp_path: Path,
    *,
    binary: Path,
    subdir: str = "case",
    install_args: tuple[str, ...] = ("--ci",),
    spec_text: str = harness.DEFAULT_SPEC,
    origin: str | None = None,
    extra_env: dict[str, str | None] | None = None,
    finish: bool = False,
) -> tuple[harness.RepoContext, Path, harness.RunResult, dict[str, str | None]]:
    base = tmp_path / subdir
    base.mkdir(parents=True, exist_ok=True)
    files = None
    profile = None
    if finish:
        fixtures = harness.write_fixture_reviewers(base / "fixture-bin", {})
        files = {
            "gate.py": harness.PASS_GATE_SCRIPT,
            ".agent-flow/profiles/fixture.yaml": harness.FIXTURE_PROFILE_YAML,
            ".agent-flow/profiles/fixture.local.yaml": "judge_inputs:\n  - gate.py\n",
        }
        profile = "fixture"
        install_args += (
            "--toolchain", f"claude={fixtures['claude']}",
            "--toolchain", f"codex={fixtures['codex']}",
        )
    ctx = harness.new_repo(
        base / "repo",
        files=files,
        binary=binary,
        state_root=base / "state",
        home=base / "home",
        install_args=install_args,
    )
    env: dict[str, str | None] = dict(extra_env or {})
    sroot = harness.scope_root(home=ctx.home, state_root=ctx.state_root, binary=binary)
    started = harness.start_run(
        ctx,
        binary=binary,
        composition=harness.DEFAULT_COMPOSITION,
        profile=profile,
        spec_text=spec_text,
        origin=origin,
        request_id=str(uuid.uuid4()) if origin is not None else None,
        env=env,
    )
    return ctx, sroot, started, env


def _spawn_worker(
    ctx: harness.RepoContext,
    run_id: str,
    *,
    binary: Path,
    worker_args: list[str],
    status_file: Path,
    task: str | None = None,
    attempt: int = 1,
    extra_env: dict[str, str | None] | None = None,
) -> subprocess.Popen[str]:
    argv = ["scope", "exec", "--run", run_id, "--role", "worker"]
    if task is not None:
        argv.extend(["--task", task])
    argv.extend(
        [
            "--attempt",
            str(attempt),
            "--status-file",
            str(status_file),
            "--",
            sys.executable,
            str(FAKE_WORKER),
            *worker_args,
        ]
    )
    return harness.popen_af_env(
        argv,
        cwd=ctx.path,
        binary=binary,
        home=ctx.home,
        state_root=ctx.state_root,
        env=harness.inherited_test_env(extra_env or {}),
    )


def _wait_worker_report(
    report_path: Path, proc: subprocess.Popen[str], timeout_s: float = 15.0,
    *, call_finished: bool = False,
) -> dict:
    def _pred() -> tuple[bool, str]:
        if report_path.is_file():
            raw = report_path.read_text(encoding="utf-8").strip()
            if raw:
                try:
                    data = json.loads(raw)
                    if data.get("all_pids") and (
                        not call_finished or data.get("call_exit_code") is not None
                    ):
                        return True, "ok"
                except json.JSONDecodeError:
                    pass
        if proc.poll() is not None:
            return False, f"proc exited rc={proc.returncode}"
        return False, "waiting report"

    harness.wait_until(_pred, timeout_s=timeout_s, interval_s=0.02)
    return json.loads(report_path.read_text(encoding="utf-8"))


def test_reboot_aborted_run_converges(tmp_path: Path) -> None:
    for selector in ("--run", "--origin"):
        for recovery in ("abort", "reconcile"):
            _assert_aborted_run_converges(tmp_path / selector[2:] / recovery, selector, recovery)
    _assert_committed_start_scope_removed(tmp_path / "all", finish=False)
    _assert_committed_start_scope_removed(tmp_path / "end-workers", finish=True)


def _assert_committed_start_scope_removed(tmp_path: Path, *, finish: bool) -> None:
    af_bin = harness.seam_af_bin()
    env = {"AF_TEST_DISABLE": "sweep,timer,guard"}
    ctx, sroot, started, _ = _setup_scoped_run(
        tmp_path, binary=af_bin, origin="card:reboot-start", extra_env=env, finish=finish
    )
    run = started.run_id
    assert run
    try:
        if finish:
            session_driver.drive_session(
                ctx.path,
                run_id=run,
                af_bin=af_bin,
                state_root=ctx.state_root,
                home=ctx.home,
                env=env,
            )
            assert harness.ledger_records(ctx.common, run)[-1]["type"] == "run.done"
        start_scopes = [p for p in sroot.iterdir() if p.name.startswith("start-") and p.is_dir()]
        assert len(start_scopes) == 1, start_scopes
        selector = ["--run", run, "--end-workers"] if finish else ["--all"]
        rec = harness.run_af_env(
            ["reconcile", *selector],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=env,
        )
        assert rec.returncode == 0, rec.stdout + rec.stderr
        body = json.loads(rec.stdout)
        assert body["converged"] is True, body
        assert body["pending"] == [], body
        assert body["desired"] == ("done" if finish else "all"), body
        assert "start_scope" in body["done"], body
        assert [p.name for p in sroot.iterdir() if p.is_dir()] == []
    finally:
        harness.cleanup_repo_scopes(ctx)
        harness.cleanup_scope_root(sroot)


def _assert_aborted_run_converges(tmp_path: Path, selector: str, recovery: str) -> None:
    af_bin = harness.seam_af_bin()
    boot1_env = {
        "AF_TEST_BOOT_ID": "00000000-0000-0000-0000-000000000001",
        "AF_TEST_DISABLE": "sup_watch,timer,guard,sweep",
    }
    origin = "card:reboot-abort" if selector == "--origin" else None
    ctx, sroot, started, _ = _setup_scoped_run(
        tmp_path, binary=af_bin, subdir="aborted_conv", origin=origin, extra_env=boot1_env
    )
    run_id = started.run_id
    assert run_id and started.ws_path
    run_scope = sroot / f"run-{run_id}"
    if origin is not None:
        start_scopes = [p for p in sroot.iterdir() if p.is_dir() and p != run_scope]
        assert len(start_scopes) == 1, start_scopes
        if recovery == "reconcile":
            live_rec = harness.run_af_env(
                ["reconcile", "--run", run_id],
                cwd=ctx.path,
                binary=af_bin,
                home=ctx.home,
                state_root=ctx.state_root,
                env=boot1_env,
            )
            assert live_rec.returncode == 0, live_rec.stdout + live_rec.stderr
            live_body = json.loads(live_rec.stdout)
            assert live_body["converged"] is True, live_body
            assert "start_scope" in live_body["done"], live_body
            assert [p.name for p in sroot.iterdir() if p.is_dir()] == []
    run_dir = ctx.common / "agent-flow" / "runs" / run_id
    request = run_dir / "pause.request"
    report = tmp_path / "aborted_conv" / "worker.json"
    status_file = tmp_path / "aborted_conv" / "status.jsonl"
    wproc = None
    try:
        wproc = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=[
                "--report", str(report), "--exit-after", "60",
                "--call", f"{af_bin} pause --run {run_id}",
            ],
            status_file=status_file,
            extra_env=boot1_env,
        )
        worker = _wait_worker_report(report, wproc, call_finished=True)
        assert worker["call_exit_code"] == 4, worker
        assert request.is_file()

        fault_log = tmp_path / "aborted_conv" / "abort-faults.log"
        abort_fault_env = {
            **boot1_env,
            "AF_TEST_FAULT": "abort.killed:kill",
            "AF_TEST_FAULT_LOG": str(fault_log),
        }
        ab = harness.run_af_env(
            ["abort", selector, origin or run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=abort_fault_env,
        )
        assert ab.returncode == -signal.SIGKILL, ab.stdout + ab.stderr
        assert any(
            point.split()[0] == "abort.killed"
            for point in fault_log.read_text(encoding="utf-8").splitlines()
        )

        intent_file = run_dir / "abort.intent"
        assert intent_file.is_file(), "abort.intent must be written before kill"

        st1 = harness.run_af_env(
            ["status", "--board", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=boot1_env,
        )
        assert st1.returncode == 0, st1.stdout + st1.stderr
        st1_body = json.loads(st1.stdout)
        rc1 = next(r for r in st1_body["runs"] if r["run"] == run_id)
        assert rc1["desired"] == "aborted"
        assert len(rc1["cleanup"]["pending"]) > 0

        harness.wait_until(lambda: harness.p1a_members_dead(worker["all_pids"], run_scope))
        wproc.wait(timeout=10)
        cleanup = harness.run_af_env(
            ["reconcile", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env={**boot1_env, "AF_TEST_REBOOT_SCOPE": "1"},
        )
        assert cleanup.returncode == 0, cleanup.stdout + cleanup.stderr
        assert not run_scope.exists()
        assert [p.name for p in sroot.iterdir() if p.is_dir()] == []
        assert request.is_file()
        assert not any(
            r["type"] == "run.aborted" for r in harness.ledger_records(ctx.common, run_id)
        )
        before_reboot = harness.run_af_env(
            ["status", "--board", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=boot1_env,
        )
        assert before_reboot.returncode == 0, before_reboot.stdout + before_reboot.stderr
        card = next(r for r in json.loads(before_reboot.stdout)["runs"] if r["run"] == run_id)
        assert "promote" in card["cleanup"]["pending"], card
        assert "pause.request" in card["cleanup"]["pending"], card

        boot2_env = {
            **boot1_env,
            "AF_TEST_BOOT_ID": "00000000-0000-0000-0000-000000000002",
        }
        if recovery == "abort":
            ab = harness.run_af_env(
                ["abort", selector, origin or run_id],
                cwd=ctx.path,
                binary=af_bin,
                home=ctx.home,
                state_root=ctx.state_root,
                env=boot2_env,
            )
            assert ab.returncode == 0, ab.stdout + ab.stderr
            aborted = json.loads(ab.stdout)
            assert aborted["action"] == "recorded", aborted
            assert len(aborted["appended"]) == 1, aborted
        rec = harness.run_af_env(
            ["reconcile", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=boot2_env,
        )
        assert rec.returncode == 0, rec.stdout + rec.stderr
        body = json.loads(rec.stdout)
        assert body["run"] == run_id
        assert body["desired"] == "aborted"
        assert body["converged"] is True
        assert body["pending"] == []
        assert ("promote" in body["done"]) == (recovery == "reconcile"), body
        assert not request.exists()
        ok, reason = harness.p3_ledger_aborted(
            af_bin, ctx.path, ctx.common, run_id,
            home=ctx.home, state_root=ctx.state_root, env=boot2_env,
        )
        assert ok, reason

        st = harness.run_af_env(
            ["status", "--board", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=boot2_env,
        )
        assert st.returncode == 0, st.stdout + st.stderr
        st_body = json.loads(st.stdout)
        run_card = next(r for r in st_body["runs"] if r["run"] == run_id)
        assert run_card["desired"] == "aborted"
        assert run_card["cleanup"]["pending"] == []
        assert "supervisor" not in run_card["cleanup"]["recovery"]
        assert run_card["scope"]["leaves"] == []
    finally:
        _kill_proc(wproc)
        harness.cleanup_repo_scopes(ctx)
        harness.cleanup_scope_root(sroot)


def test_reboot_live_run_attaches(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    boot1_env = {"AF_TEST_BOOT_ID": "00000000-0000-0000-0000-000000000001"}
    ctx, sroot, started, _ = _setup_scoped_run(
        tmp_path, binary=af_bin, subdir="live_att", extra_env=boot1_env
    )
    run_id = started.run_id
    assert run_id and started.ws_path
    report1 = tmp_path / "live_att" / "worker1.json"
    status1 = tmp_path / "live_att" / "status1.jsonl"
    report2 = tmp_path / "live_att" / "worker2.json"
    status2 = tmp_path / "live_att" / "status2.jsonl"
    wproc1 = None
    wproc2 = None
    try:
        wproc1 = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--report", str(report1), "--exit-after", "60"],
            status_file=status1,
            extra_env=boot1_env,
        )
        data1 = _wait_worker_report(report1, wproc1)
        assert data1.get("all_pids")

        st1 = harness.run_af_env(
            ["status", "--board", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=boot1_env,
        )
        assert st1.returncode == 0
        st1_body = json.loads(st1.stdout)
        rc1 = next(r for r in st1_body["runs"] if r["run"] == run_id)
        assert any(l["supervisor_alive"] for l in rc1["scope"]["leaves"])

        boot2_env = {"AF_TEST_BOOT_ID": "00000000-0000-0000-0000-000000000002"}
        st = harness.run_af_env(
            ["status", "--board", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=boot2_env,
        )
        assert st.returncode == 0, st.stdout + st.stderr
        st_body = json.loads(st.stdout)
        run_card = next(r for r in st_body["runs"] if r["run"] == run_id)
        assert run_card["desired"] == "live"
        old_leaf = next(l for l in run_card["scope"]["leaves"] if l["leaf"] == "worker-1")
        assert old_leaf["supervisor_alive"] is False
        assert wproc1.poll() is None

        os.kill(wproc1.pid, signal.SIGSTOP)

        def stopped() -> tuple[bool, str]:
            pid, status = os.waitpid(wproc1.pid, os.WUNTRACED | os.WNOHANG)
            return pid == wproc1.pid and os.WIFSTOPPED(status), "waiting for SIGSTOP"

        harness.wait_until(stopped)
        for pid in data1["all_pids"]:
            os.kill(pid, signal.SIGKILL)
        run_scope = sroot / f"run-{run_id}"
        harness.wait_until(lambda: harness.p1a_members_dead(data1["all_pids"], run_scope))

        receipt = ctx.common / "agent-flow" / "runs" / run_id / "scope" / "worker-1.json"
        old_receipt = json.loads(receipt.read_text(encoding="utf-8"))
        assert old_receipt["boot_id"] == boot1_env["AF_TEST_BOOT_ID"]
        assert old_receipt["supervisor"]["pid"] == wproc1.pid
        assert run_scope.is_dir()

        cleanup = harness.run_af_env(
            ["reconcile", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env={**boot1_env, "AF_TEST_REBOOT_SCOPE": "1"},
        )
        assert cleanup.returncode == 0, cleanup.stdout + cleanup.stderr
        assert not run_scope.exists()
        assert json.loads(receipt.read_text(encoding="utf-8")) == old_receipt
        assert wproc1.poll() is None

        boot2_worker_env = dict(boot2_env)
        boot2_worker_env["AF_TEST_DISABLE"] = "sweep"
        wproc2 = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=["--report", str(report2), "--exit-after", "60"],
            status_file=status2,
            extra_env=boot2_worker_env,
        )
        data2 = _wait_worker_report(report2, wproc2)
        assert data2.get("all_pids"), "worker2 must attach and report live pids"

        st2 = harness.run_af_env(
            ["status", "--board", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=boot2_env,
        )
        assert st2.returncode == 0, st2.stdout + st2.stderr
        st2_body = json.loads(st2.stdout)
        run_card2 = next(r for r in st2_body["runs"] if r["run"] == run_id)
        live_leaves = [l for l in run_card2["scope"]["leaves"] if l["supervisor_alive"]]
        assert len(live_leaves) == 1
        active_leaf_name = live_leaves[0]["leaf"]
        leaf_procs_file = run_scope / active_leaf_name / "cgroup.procs"
        procs = leaf_procs_file.read_text(encoding="utf-8").split()
        assert str(data2["pid"]) in procs, (data2, procs)
        assert wproc1.poll() is None
        wproc1.kill()
        assert wproc1.wait(timeout=10) == -signal.SIGKILL
    finally:
        _kill_proc(wproc1)
        _kill_proc(wproc2)
        harness.cleanup_repo_scopes(ctx)
        harness.cleanup_scope_root(sroot)


def test_reboot_drops_pause_request(tmp_path: Path) -> None:
    af_bin = harness.seam_af_bin()
    boot1_env = {
        "AF_TEST_BOOT_ID": "00000000-0000-0000-0000-000000000001",
        "AF_TEST_DISABLE": "sup_watch",
    }
    ctx, sroot, started, _ = _setup_scoped_run(
        tmp_path, binary=af_bin, subdir="pause_req", extra_env=boot1_env
    )
    run_id = started.run_id
    assert run_id and started.ws_path
    report = tmp_path / "pause_req" / "worker.json"
    status_file = tmp_path / "pause_req" / "status.jsonl"
    wproc = None
    try:
        wproc = _spawn_worker(
            ctx,
            run_id,
            binary=af_bin,
            worker_args=[
                "--ignore-term",
                "--exit-after",
                "60",
                "--run",
                run_id,
                "--af-bin",
                str(af_bin),
                "--call",
                f"{af_bin} pause --run {run_id}",
                "--report",
                str(report),
            ],
            status_file=status_file,
            extra_env=boot1_env,
        )
        worker = _wait_worker_report(report, wproc, call_finished=True)
        assert worker["call_exit_code"] == 4, worker
        req_file = ctx.common / "agent-flow" / "runs" / run_id / "pause.request"
        assert req_file.is_file(), "pause.request must exist"

        assert wproc.poll() is None, "supervisor must still be alive"

        st1 = harness.run_af_env(
            ["status", "--board", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=boot1_env,
        )
        assert st1.returncode == 0, st1.stdout + st1.stderr
        st1_body = json.loads(st1.stdout)
        rc1 = next(r for r in st1_body["runs"] if r["run"] == run_id)
        assert rc1["pause_request"] is True

        boot2_env = {
            "AF_TEST_BOOT_ID": "00000000-0000-0000-0000-000000000002",
            "AF_TEST_DISABLE": "sup_watch",
        }
        st2 = harness.run_af_env(
            ["status", "--board", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=boot2_env,
        )
        assert st2.returncode == 0, st2.stdout + st2.stderr
        st2_body = json.loads(st2.stdout)
        rc2 = next(r for r in st2_body["runs"] if r["run"] == run_id)
        assert rc2["pause_request"] is False
        assert "pause.request" in rc2["cleanup"]["pending"], rc2

        assert wproc.poll() is None, "supervisor was alive when mismatch evaluated"

        rec = harness.run_af_env(
            ["reconcile", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=boot2_env,
        )
        assert rec.returncode == 0, rec.stdout + rec.stderr
        assert not req_file.exists(), f"reconcile must drop stale pause.request: {rec.stdout}"

        st3 = harness.run_af_env(
            ["status", "--board", "--run", run_id],
            cwd=ctx.path,
            binary=af_bin,
            home=ctx.home,
            state_root=ctx.state_root,
            env=boot2_env,
        )
        assert st3.returncode == 0, st3.stdout + st3.stderr
        st3_body = json.loads(st3.stdout)
        rc3 = next(r for r in st3_body["runs"] if r["run"] == run_id)
        assert rc3["desired"] == "live"
        assert "pause.request" not in rc3["cleanup"]["pending"], rc3
    finally:
        _kill_proc(wproc)
        harness.cleanup_repo_scopes(ctx)
        harness.cleanup_scope_root(sroot)
