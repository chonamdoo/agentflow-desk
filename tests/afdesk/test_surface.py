from __future__ import annotations

import fcntl
import json
import os
from pathlib import Path
import re
import select
import shutil
import signal
import subprocess
import sys
import time
import uuid

import pytest

TESTS_ROOT = Path(__file__).resolve().parent.parent
if str(TESTS_ROOT) not in sys.path:
    sys.path.insert(0, str(TESTS_ROOT))

from afdesk import harness
import install_helpers as ih
import start_helpers as sh
from test_budget_admission import real_run as budget_run
import verify_helpers as vh

SPEC_WITH_MANUAL = """# Test Spec
- S1: automated gate (verify: test test_gate)
- -S2: manual check (verify: manual)
"""

DECISION_1 = {
    "id": "d1",
    "question": "Deploy now?",
    "options": ["yes", "no"],
    "blocking": True,
}

DECISION_FREE = {
    "id": "d2",
    "question": "Free text notes?",
    "options": [],
    "blocking": True,
}


@pytest.mark.parametrize("op, record_type", [
    ("spec_approve", "approval.spec_item"),
    ("decide", "approval.user_decision"),
])
def test_approval_recorders_recheck_registration_inside_commit_gate(
    tmp_path: Path, op: str, record_type: str,
) -> None:
    binary = harness.seam_af_bin()
    rp = sh.setup(binary, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.to_work(rp, run, ws=ws)
    vh.work(rp, body, {"a.txt": "work\n"}, attest=False)
    vh.attest_handoff(rp, body, open_decisions=[DECISION_1])
    opened = sh.cont(rp, run)
    assert opened.returncode == 0, opened.stdout + opened.stderr
    action = next(item for item in _board_run(rp, run, human=True)["actions"] if item["op"] == op)
    argv = action["argv"] if op == "spec_approve" else action["choices"][0]["argv"]
    ledger = sh.ledger_path(rp, run)
    before = ledger.read_bytes()
    log = tmp_path / "commit.fault"

    with subprocess.Popen(
        [str(binary), *argv], cwd=rp.leader, stdin=subprocess.DEVNULL,
        env=ih.env(rp.home, {"AF_HUMAN_SURFACE": "1", "AF_TEST_FAULT": "append.checked:hang",
                            "AF_TEST_FAULT_LOG": str(log)}),
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
    ) as proc:
        try:
            assert harness.wait_fault(log, "append.checked").pid == proc.pid
            assert os.WIFSTOPPED(os.waitpid(proc.pid, os.WUNTRACED)[1])
            for name in ("ledger.lock", "commit.gate"):
                with (ledger.parent / name).open("rb") as lock, pytest.raises(BlockingIOError):
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            [staged] = ledger.parent.glob(f".ledger.jsonl.tmp-{proc.pid}-*")
            assert staged.read_bytes().startswith(before)
            assert json.loads(staged.read_bytes()[len(before):])["type"] == record_type
            dotgit = (ws / ".git").read_bytes()
            inode = ws.stat().st_ino
            moved = ws.with_name(ws.name + "-moved")
            rp.git("worktree", "move", str(ws), str(moved))
            moved.rename(ws)
            assert ws.stat().st_ino == inode
            assert (ws / ".git").read_bytes() == dotgit
            proc.send_signal(signal.SIGCONT)
            stdout, stderr = proc.communicate(timeout=10)
        finally:
            if proc.poll() is None:
                proc.kill()
    assert proc.returncode == 2, stdout + stderr
    assert "integration workspace" in stderr
    assert ledger.read_bytes() == before


def test_external_board_and_sweep_retry_final_prepared_unlink(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()
    rp = sh.setup(binary, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)), "--harness")
    other, _ = sh.ok_start(rp, "--harness")
    run, ws = body["run"], sh.ws_of(body)
    ledger = sh.ledger_path(rp, run)
    (ws / sh.SPEC_PATH).write_text(sh.SPEC + "- S3: added check (verify: manual)\n", encoding="utf-8")
    observed = sh.cont(rp, run)
    assert observed.returncode == 0, observed.stdout + observed.stderr
    before = ledger.read_bytes()
    confirm = next(action["argv"] for action in _board_run(rp, run, human=True)["actions"]
                   if action["op"] == "spec_confirm")
    killed = sh.af(rp, *confirm, extra_env={"AF_TEST_FAULT": "spec_confirm.pre_rename:kill"})
    assert killed.returncode == -signal.SIGKILL, killed.stdout + killed.stderr
    [residue] = ledger.parent.glob(".ledger.jsonl.tmp-*")
    assert "stale_files" in _board_run(rp, run)["cleanup"]["pending"]
    fault = "cleanup.prepared_unlinked"
    log = tmp_path / "unlink.fault"

    with subprocess.Popen(
        [str(binary), "reconcile", "--run", run, "--timeout", "2"], cwd=rp.leader,
        env=ih.env(rp.home, {"AF_TEST_FAULT": f"{fault}:hang", "AF_TEST_FAULT_LOG": str(log)}),
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
    ) as proc:
        try:
            assert harness.wait_fault(log, fault).pid == proc.pid
            assert os.WIFSTOPPED(os.waitpid(proc.pid, os.WUNTRACED)[1])
            assert not residue.exists()
            time.sleep(2)
            proc.send_signal(signal.SIGCONT)
            stdout, stderr = proc.communicate(timeout=10)
        finally:
            if proc.poll() is None:
                proc.kill()
    assert proc.returncode == 4, stdout + stderr
    assert any(p["what"] == "stale_files" and "budget_expired" in p["why"] for p in json.loads(stdout)["pending"])
    assert "stale_files" in _board_run(rp, run)["cleanup"]["pending"]

    retry_log = tmp_path / "retry.fault"
    swept = sh.cont(rp, other["run"], extra_env={"AF_TEST_FAULT_LOG": str(retry_log)})
    assert swept.returncode == 0, swept.stdout + swept.stderr
    assert "cleanup.before_sync " in retry_log.read_text(encoding="utf-8")
    assert "stale_files" not in _board_run(rp, run)["cleanup"]["pending"]
    assert not residue.exists()
    assert ledger.read_bytes() == before


@pytest.mark.parametrize("phase, replace", [
    ("pre_rename", "spec"),
    ("pre_rename", "spec_directory"),
    ("pre_rename", "registration"),
    ("pre_rename", "worktree"),
    ("worktree_opened", "spec"),
    ("worktree_opened", "registration"),
    ("worktree_opened", "worktree"),
    ("before_worktree_recheck", "spec"),
    ("before_worktree_recheck", "spec_mode"),
    ("before_worktree_recheck", "spec_restored_mtime"),
    ("before_worktree_recheck", "registration"),
    ("before_worktree_recheck", "forward_pointer"),
    ("before_worktree_recheck", "registration_entry"),
    ("before_worktree_recheck", "worktree"),
])
def test_spec_confirm_refuses_replacement_before_ledger_rename(tmp_path: Path, phase: str, replace: str) -> None:
    binary = harness.seam_af_bin()
    rp = sh.setup(binary, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.write(tmp_path / "spec.md", SPEC_WITH_MANUAL)), "--harness")
    run = body["run"]
    ws = sh.ws_of(body)
    spec = ws / sh.SPEC_PATH
    changed = SPEC_WITH_MANUAL + "- S3: added check (verify: manual)\n"
    spec.write_text(changed, encoding="utf-8")
    observed = sh.af(rp, "continue", "--run", run)
    assert observed.returncode == 0, observed.stdout + observed.stderr
    [observation] = sh.of_type(rp, run, "spec.observed")
    assert observation["payload"]["delta_digest"]
    ledger = sh.ledger_path(rp, run)
    before = ledger.read_bytes()
    log = tmp_path / "confirm.fault"
    fault = f"spec_confirm.{phase}"
    with subprocess.Popen(
        [str(binary), "spec", "confirm", "--worktree", body["ws"]["name"], "--run", run,
         "--spec-rev", "1", "--delta", observation["payload"]["delta_digest"]],
        cwd=rp.leader,
        env=ih.env(rp.home, {"AF_TEST_FAULT": f"{fault}:hang", "AF_TEST_FAULT_LOG": str(log)}),
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    ) as proc:
        try:
            hit = harness.wait_fault(log, fault)
            assert hit.pid == proc.pid
            _, state = os.waitpid(proc.pid, os.WUNTRACED)
            assert os.WIFSTOPPED(state)
            with (ledger.parent / "commit.gate").open("rb") as gate:
                if phase == "before_worktree_recheck":
                    with pytest.raises(BlockingIOError):
                        fcntl.flock(gate, fcntl.LOCK_EX | fcntl.LOCK_NB)
                else:
                    fcntl.flock(gate, fcntl.LOCK_EX | fcntl.LOCK_NB)
            [staged] = ledger.parent.glob(f".ledger.jsonl.tmp-{proc.pid}-*")
            staged_bytes = staged.read_bytes()
            assert staged_bytes.startswith(before)
            assert json.loads(staged_bytes[len(before):])["type"] == "spec.delta_confirmed"
            if replace == "worktree" and phase == "pre_rename":
                _invalidate_worktree(rp, ws, "replace")
            elif replace == "worktree":
                ws.rename(ws.with_name(ws.name + "-old"))
            elif replace == "spec_directory":
                spec.parent.rename(ws / "old-spec-directory")
                spec.parent.mkdir()
                spec.write_text(changed + "- S4: newer check (verify: manual)\n", encoding="utf-8")
            elif replace == "registration":
                dotgit = (ws / ".git").read_bytes()
                ws_inode = ws.stat().st_ino
                moved = ws.with_name(ws.name + "-old")
                rp.git("worktree", "move", str(ws), str(moved))
                moved.rename(ws)
                assert (ws / ".git").read_bytes() == dotgit
                assert ws.stat().st_ino == ws_inode
            elif replace == "forward_pointer":
                (ws / ".git").write_text(f"gitdir: {ws / 'missing-entry'}\n", encoding="utf-8")
            elif replace == "registration_entry":
                dotgit = ws / ".git"
                entry = Path(dotgit.read_text(encoding="utf-8").strip().removeprefix("gitdir: "))
                moved = entry.rename(entry.with_name(entry.name + "-old"))
                shutil.copytree(moved, entry)
                dotgit.write_text(f"gitdir: {moved}\n", encoding="utf-8")
                assert entry.stat().st_ino != moved.stat().st_ino
            elif replace == "spec_mode":
                spec.chmod(spec.stat().st_mode ^ 0o100)
            elif replace == "spec_restored_mtime":
                before_edit = spec.stat()
                spec.write_text(changed.replace("added check", "other check"), encoding="utf-8")
                os.utime(spec, ns=(before_edit.st_atime_ns, before_edit.st_mtime_ns))
                after_edit = spec.stat()
                assert after_edit.st_ino == before_edit.st_ino
                assert after_edit.st_size == before_edit.st_size
                assert after_edit.st_mtime_ns == before_edit.st_mtime_ns
                assert after_edit.st_ctime_ns != before_edit.st_ctime_ns
            else:
                replacement = spec.with_name("replacement.md")
                replacement.write_text(changed + "- S4: newer check (verify: manual)\n", encoding="utf-8")
                replacement.replace(spec)
            proc.send_signal(signal.SIGCONT)
            stdout, stderr = proc.communicate(timeout=10)
        finally:
            if proc.poll() is None:
                proc.kill()
    assert proc.returncode == 2, stdout + stderr
    expected = (
        "changed during spec confirm" if replace.startswith("spec") else "no valid integration workspace"
    )
    assert expected in stderr, stderr
    assert ledger.read_bytes() == before
    assert not staged.exists()


def _run_in_pty(binary: Path, args: list[str], cwd: Path, env: dict[str, str]) -> tuple[int, str]:
    master, slave = os.openpty()
    proc = subprocess.Popen(
        [str(binary), *args],
        cwd=cwd,
        env=env,
        stdin=slave,
        stdout=slave,
        stderr=slave,
        close_fds=True,
    )
    os.close(slave)
    chunks = []
    while True:
        r, _, _ = select.select([master], [], [], 0.1)
        if r:
            try:
                data = os.read(master, 4096)
            except OSError:
                break
            if not data:
                break
            chunks.append(data)
        elif proc.poll() is not None:
            break
    os.close(master)
    proc.wait()
    output = b"".join(chunks).decode("utf-8", errors="replace")
    return proc.returncode, output


def _setup_det_cell(base_dir: Path, scenario_name: str) -> tuple[harness.RepoContext, dict[str, str]]:
    base_dir.mkdir(parents=True, exist_ok=True)
    clock_file = base_dir / "clock"
    seed_file = base_dir / "seed"
    clock_file.write_text("1735689600\n", encoding="utf-8")
    seed_file.write_text(f"det-seed-{scenario_name}\n", encoding="utf-8")
    repo_dir = base_dir / "repo"
    state_root = base_dir / "state"
    home = base_dir / "home"
    env = {
        "AF_TEST_CLOCK": str(clock_file),
        "AF_TEST_ID_SEED": str(seed_file),
        "AF_TEST_IDENTITY": "path",
        "GIT_AUTHOR_DATE": "1735689600 +0000",
        "GIT_COMMITTER_DATE": "1735689600 +0000",
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "AGENT_FLOW_STATE_ROOT": str(state_root),
        "HOME": str(home),
    }
    if "AF_TEST_DISABLE" in os.environ:
        env["AF_TEST_DISABLE"] = os.environ["AF_TEST_DISABLE"]
    binary = harness.seam_af_bin()
    ctx = harness.new_repo(
        repo_dir,
        files={"gate.py": harness.PASS_GATE_SCRIPT},
        binary=binary,
        env=env,
        state_root=state_root,
        home=home,
        install_args=("--ci",),
    )
    return ctx, env


def _wait_requested_line(proc: subprocess.Popen[str], timeout: float = 30.0) -> dict:
    assert proc.stdout is not None
    fd = proc.stdout.fileno()
    buf = b""
    deadline = harness.time.monotonic() + timeout
    while harness.time.monotonic() < deadline:
        rem = max(0.0, deadline - harness.time.monotonic())
        ready, _, _ = select.select([fd], [], [], min(0.1, rem))
        if not ready:
            if proc.poll() is not None:
                raise AssertionError(f"start exited {proc.returncode} before requested line")
            continue
        chunk = os.read(fd, 4096)
        if not chunk:
            if proc.poll() is not None:
                raise AssertionError(f"start exited {proc.returncode} before requested line")
            harness.time.sleep(0.01)
            continue
        buf += chunk
        while b"\n" in buf:
            raw_line, buf = buf.split(b"\n", 1)
            stripped = raw_line.decode("utf-8", errors="replace").strip()
            if stripped.startswith("{"):
                obj = json.loads(stripped)
                if "requested" in obj:
                    return obj
    raise AssertionError("timed out waiting for {requested:...} stdout line")


def test_same_genesis_from_tty_and_surface_marker(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()
    base_dir = tmp_path / "det_repo"
    req_id = "0196f3a0-0000-7000-8000-000000000001"
    origin = "card:s0"

    ctx1, env1 = _setup_det_cell(base_dir, "surface_test")
    rc1, _ = _run_in_pty(
        binary,
        ["start", "--composition", harness.DEFAULT_COMPOSITION, "--request-id", req_id, "--origin", origin],
        ctx1.path,
        env1,
    )
    assert rc1 == 0
    common1 = ctx1.common
    run_dirs1 = list((common1 / "agent-flow" / "runs").iterdir())
    assert len(run_dirs1) == 1
    run_dir1 = run_dirs1[0]
    run_ledger_bytes_1 = (run_dir1 / "ledger.jsonl").read_bytes()
    ctl_ledger_bytes_1 = (common1 / "agent-flow" / "control.jsonl").read_bytes()

    records1 = [json.loads(line) for line in run_ledger_bytes_1.decode("utf-8").splitlines() if line.strip()]
    leader_observed = next(r for r in records1 if r.get("type") == "leader.observed")
    assert "host" not in leader_observed["actor"]
    run_created = next(r for r in records1 if r.get("type") == "run.created")
    assert run_created["payload"]["host_compat"]["observed"] is None

    shutil.rmtree(base_dir)

    ctx2, env2 = _setup_det_cell(base_dir, "surface_test")
    env2["AF_HUMAN_SURFACE"] = "1"
    res2 = subprocess.run(
        [str(binary), "start", "--composition", harness.DEFAULT_COMPOSITION, "--request-id", req_id, "--origin", origin],
        cwd=ctx2.path,
        env=env2,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )
    assert res2.returncode == 0, res2.stdout + res2.stderr
    common2 = ctx2.common
    run_dirs2 = list((common2 / "agent-flow" / "runs").iterdir())
    assert len(run_dirs2) == 1
    run_dir2 = run_dirs2[0]
    run_ledger_bytes_2 = (run_dir2 / "ledger.jsonl").read_bytes()
    ctl_ledger_bytes_2 = (common2 / "agent-flow" / "control.jsonl").read_bytes()

    assert run_ledger_bytes_1 == run_ledger_bytes_2
    assert ctl_ledger_bytes_1 == ctl_ledger_bytes_2

    shutil.rmtree(base_dir)

    ctx3, env3 = _setup_det_cell(base_dir, "surface_test")
    env3["AF_HUMAN_SURFACE"] = "1"
    env3["AF_TEST_DISABLE"] = "surface_neutral"
    res3 = subprocess.run(
        [str(binary), "start", "--composition", harness.DEFAULT_COMPOSITION, "--request-id", req_id, "--origin", origin],
        cwd=ctx3.path,
        env=env3,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )
    assert res3.returncode == 0, res3.stdout + res3.stderr
    run_dirs3 = list((ctx3.common / "agent-flow" / "runs").iterdir())
    assert len(run_dirs3) == 1
    run_ledger_bytes_3 = (run_dirs3[0] / "ledger.jsonl").read_bytes()
    assert run_ledger_bytes_1 != run_ledger_bytes_3


def test_by_has_no_surface(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()

    case_a = tmp_path / "case_a"
    ctx_a, env_a = _setup_det_cell(case_a, "by_a")
    res_a = subprocess.run(
        [str(binary), "start", "--composition", harness.DEFAULT_COMPOSITION, "--origin", "card:a"],
        cwd=ctx_a.path,
        env=env_a,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )
    assert res_a.returncode == 0, res_a.stdout + res_a.stderr
    run_a = sh.report(res_a)["run"]
    rc_abort_a, _ = _run_in_pty(binary, ["abort", "--run", run_a], ctx_a.path, env_a)
    assert rc_abort_a in (0, 4)
    intent_a = json.loads((ctx_a.common / "agent-flow" / "runs" / run_a / "abort.intent").read_text(encoding="utf-8"))
    assert intent_a["by"] == "human"
    assert "host" not in intent_a and "surface" not in intent_a

    case_b = tmp_path / "case_b"
    ctx_b, env_b = _setup_det_cell(case_b, "by_b")
    res_b = subprocess.run(
        [str(binary), "start", "--composition", harness.DEFAULT_COMPOSITION, "--origin", "card:b"],
        cwd=ctx_b.path,
        env=env_b,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )
    assert res_b.returncode == 0, res_b.stdout + res_b.stderr
    run_b = sh.report(res_b)["run"]
    env_b["AF_HUMAN_SURFACE"] = "1"
    res_abort_b = subprocess.run(
        [str(binary), "abort", "--run", run_b],
        cwd=ctx_b.path,
        env=env_b,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )
    assert res_abort_b.returncode in (0, 4), res_abort_b.stdout + res_abort_b.stderr
    intent_b = json.loads((ctx_b.common / "agent-flow" / "runs" / run_b / "abort.intent").read_text(encoding="utf-8"))
    assert intent_b["by"] == "human"
    assert "host" not in intent_b and "surface" not in intent_b
    assert intent_a["by"] == intent_b["by"]

    req_id_a = str(uuid.uuid4())
    fault_log_a = case_a / "fault.log"
    env_hang_a = dict(env_a)
    env_hang_a["AF_TEST_FAULT"] = "start.requested:hang"
    env_hang_a["AF_TEST_FAULT_LOG"] = str(fault_log_a)
    master, slave = os.openpty()
    try:
        with os.fdopen(slave) as tty:
            p_a = subprocess.Popen(
                [str(binary), "start", "--composition", harness.DEFAULT_COMPOSITION, "--request-id", req_id_a, "--origin", "card:queued_a"],
                cwd=ctx_a.path,
                env=env_hang_a,
                stdin=tty,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
        try:
            _wait_requested_line(p_a)
            harness.wait_fault(fault_log_a, "start.requested", timeout=30.0)
            rc_cancel_a, _ = _run_in_pty(binary, ["abort", "--request", req_id_a], ctx_a.path, env_a)
            assert rc_cancel_a in (0, 4)
        finally:
            if p_a.poll() is None:
                os.kill(p_a.pid, signal.SIGCONT)
                p_a.wait(timeout=10.0)
    finally:
        os.close(master)

    ctl_records_a = [json.loads(line) for line in (ctx_a.common / "agent-flow" / "control.jsonl").read_text(encoding="utf-8").splitlines() if line.strip()]
    cancelled_a = next(r for r in ctl_records_a if r.get("type") == "start.cancelled" and r["payload"]["request_id"] == req_id_a)
    assert cancelled_a["payload"]["by"] == "human"
    assert "host" not in cancelled_a["payload"] and "surface" not in cancelled_a["payload"]

    req_id_b = str(uuid.uuid4())
    fault_log_b = case_b / "fault.log"
    env_hang_b = dict(env_b)
    env_hang_b["AF_TEST_FAULT"] = "start.requested:hang"
    env_hang_b["AF_TEST_FAULT_LOG"] = str(fault_log_b)
    p_b = subprocess.Popen(
        [str(binary), "start", "--composition", harness.DEFAULT_COMPOSITION, "--request-id", req_id_b, "--origin", "card:queued_b"],
        cwd=ctx_b.path,
        env=env_hang_b,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    try:
        _wait_requested_line(p_b)
        harness.wait_fault(fault_log_b, "start.requested", timeout=30.0)
        res_cancel_b = subprocess.run(
            [str(binary), "abort", "--request", req_id_b],
            cwd=ctx_b.path,
            env=env_b,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
        )
        assert res_cancel_b.returncode in (0, 4), res_cancel_b.stdout + res_cancel_b.stderr
    finally:
        if p_b.poll() is None:
            os.kill(p_b.pid, signal.SIGCONT)
            p_b.wait(timeout=10.0)

    ctl_records_b = [json.loads(line) for line in (ctx_b.common / "agent-flow" / "control.jsonl").read_text(encoding="utf-8").splitlines() if line.strip()]
    cancelled_b = next(r for r in ctl_records_b if r.get("type") == "start.cancelled" and r["payload"]["request_id"] == req_id_b)
    assert cancelled_b["payload"]["by"] == "human"
    assert "host" not in cancelled_b["payload"] and "surface" not in cancelled_b["payload"]
    assert cancelled_a["payload"]["by"] == cancelled_b["payload"]["by"]

    for records, request_id in ((ctl_records_a, req_id_a), (ctl_records_b, req_id_b)):
        requested = next(r["payload"] for r in records if r["type"] == "start.requested" and r["payload"]["request_id"] == request_id)
        assert requested["by"] == "human"
        assert "host" not in requested and "surface" not in requested


def test_surface_marker_ignored_in_scope(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()
    base_dir = tmp_path / "scope_refusal"
    ctx, env = _setup_det_cell(base_dir, "scope_test")
    with harness.scope_root_ctx(binary=binary, state_root=ctx.state_root, home=ctx.home, env=env, repo=ctx):
        res = subprocess.run(
            [str(binary), "start", "--composition", harness.DEFAULT_COMPOSITION, "--origin", "card:scope_refuse"],
            cwd=ctx.path,
            env=env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
        )
        assert res.returncode == 0, res.stdout + res.stderr
        run_id = sh.report(res)["run"]

        (ctx.path / "README.md").write_text("user edited leader\n", encoding="utf-8")
        env_human = dict(env)
        env_human["AF_HUMAN_SURFACE"] = "1"
        res_blocked = subprocess.run(
            [str(binary), "continue", "--run", run_id],
            cwd=ctx.path,
            env=env_human,
            capture_output=True,
            text=True,
        )
        assert res_blocked.returncode == 2, res_blocked.stdout + res_blocked.stderr
        m = re.search(r"approval_command:\s+af continue --worktree \S+ --approve ([0-9a-f]{64})", res_blocked.stdout)
        assert m, f"expected approval_command: {res_blocked.stdout}"
        real_token = m.group(1)

        exec_res = subprocess.run(
            [
                str(binary),
                "scope",
                "exec",
                "--run",
                run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                str(binary),
                "continue",
                "--run",
                run_id,
                "--approve",
                real_token,
            ],
            cwd=ctx.path,
            env=env_human,
            capture_output=True,
            text=True,
        )
        assert exec_res.returncode == 2, exec_res.stdout + exec_res.stderr
        assert "stale_attempt" not in exec_res.stderr
        assert "the approval token does not approve the current report or revision cap" in exec_res.stderr

        outside_approve = subprocess.run(
            [str(binary), "continue", "--run", run_id, "--approve", real_token],
            cwd=ctx.path,
            env=env_human,
            capture_output=True,
            text=True,
        )
        assert outside_approve.returncode == 0, outside_approve.stdout + outside_approve.stderr
        ledger_lines = [
            json.loads(line)
            for line in (ctx.common / "agent-flow" / "runs" / run_id / "ledger.jsonl").read_text(encoding="utf-8").splitlines()
            if line.strip()
        ]
        assert any(r.get("type") == "approval.leader_drift_ack" for r in ledger_lines)


def test_actions_argv_roundtrip(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()

    case_a = tmp_path / "act_a"
    ctx_a, env_a = _setup_det_cell(case_a, "act_a")
    res_a = subprocess.run(
        [str(binary), "start", "--composition", harness.DEFAULT_COMPOSITION, "--origin", "card:approve_act"],
        cwd=ctx_a.path,
        env=env_a,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )
    assert res_a.returncode == 0, res_a.stdout + res_a.stderr
    run_a = sh.report(res_a)["run"]
    (ctx_a.path / "README.md").write_text("drift from user\n", encoding="utf-8")
    cont_res = subprocess.run(
        [str(binary), "continue", "--run", run_a],
        cwd=ctx_a.path,
        env=env_a,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )
    assert cont_res.returncode == 2

    board_res_a = subprocess.run(
        [str(binary), "status", "--board"],
        cwd=ctx_a.path,
        env=env_a,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )
    assert board_res_a.returncode == 0
    board_a = json.loads(board_res_a.stdout.strip())
    run_row_a = next(r for r in board_a["runs"] if r["run"] == run_a)
    assert "worktree" in run_row_a and run_row_a["worktree"]
    worktree_a = run_row_a["worktree"]
    approve_act = next(a for a in run_row_a["actions"] if a["op"] == "approve")
    argv_a = approve_act["argv"]
    assert "--worktree" in argv_a
    wt_idx_a = argv_a.index("--worktree")
    assert argv_a[wt_idx_a + 1] == worktree_a

    ledger_path_a = ctx_a.common / "agent-flow" / "runs" / run_a / "ledger.jsonl"
    before_a = ledger_path_a.read_bytes()
    refused_a = subprocess.run(
        [str(binary), *argv_a],
        cwd=ctx_a.path,
        env=env_a,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )
    assert refused_a.returncode == 2, refused_a.stdout + refused_a.stderr
    assert "approval token" in refused_a.stderr
    assert ledger_path_a.read_bytes() == before_a

    env_a["AF_HUMAN_SURFACE"] = "1"
    run_act_a = subprocess.run(
        [str(binary), *argv_a],
        cwd=ctx_a.path,
        env=env_a,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )
    assert run_act_a.returncode == 0, run_act_a.stdout + run_act_a.stderr
    ledger_a = [
        json.loads(line)
        for line in (ctx_a.common / "agent-flow" / "runs" / run_a / "ledger.jsonl").read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    assert any(r.get("type") == "approval.leader_drift_ack" for r in ledger_a)

    case_b = tmp_path / "act_b"
    case_b.mkdir(parents=True, exist_ok=True)
    (case_b / "spec.md").write_text(SPEC_WITH_MANUAL, encoding="utf-8")
    clock_file = case_b / "clock"
    seed_file = case_b / "seed"
    clock_file.write_text("1735689600\n", encoding="utf-8")
    seed_file.write_text("det-seed-act-b\n", encoding="utf-8")
    state_root_b = case_b / "state"
    home_b = case_b / "home"
    env_b = {
        "AF_TEST_CLOCK": str(clock_file),
        "AF_TEST_ID_SEED": str(seed_file),
        "AF_TEST_IDENTITY": "path",
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "AGENT_FLOW_STATE_ROOT": str(state_root_b),
        "HOME": str(home_b),
    }
    ctx_b = harness.new_repo(
        case_b / "repo",
        files={"spec.md": SPEC_WITH_MANUAL, "gate.py": harness.PASS_GATE_SCRIPT},
        binary=binary,
        env=env_b,
        state_root=state_root_b,
        home=home_b,
        install_args=("--ci",),
    )
    res_b = subprocess.run(
        [str(binary), "start", "--composition", harness.DEFAULT_COMPOSITION, "--spec", str(case_b / "spec.md"), "--origin", "card:spec_act"],
        cwd=ctx_b.path,
        env=env_b,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )
    assert res_b.returncode == 0, res_b.stdout + res_b.stderr
    run_b = sh.report(res_b)["run"]

    def call_b(*args, cwd=ctx_b.path, human=False):
        return subprocess.run(
            [str(binary), *args],
            cwd=cwd,
            env={**env_b, "AF_HUMAN_SURFACE": "1"} if human else env_b,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
        )

    def board_row_b():
        result = call_b("status", "--board")
        assert result.returncode == 0, result.stdout + result.stderr
        return next(r for r in json.loads(result.stdout)["runs"] if r["run"] == run_b)

    worktree_b = board_row_b()["worktree"]
    assert worktree_b
    ledger_path_b = ctx_b.common / "agent-flow" / "runs" / run_b / "ledger.jsonl"

    def run_spec_action(argv):
        before = ledger_path_b.read_bytes()
        unmarked = call_b(*argv)
        assert unmarked.returncode == 2, unmarked.stdout + unmarked.stderr
        assert "principal is ci" in unmarked.stderr
        assert ledger_path_b.read_bytes() == before
        run_idx = argv.index("--run")
        without_run = argv[:run_idx] + argv[run_idx + 2:]
        missing_run = call_b(*without_run, human=True)
        assert missing_run.returncode == 2, missing_run.stdout + missing_run.stderr
        assert "inside the run's integration workspace" in missing_run.stderr
        assert ledger_path_b.read_bytes() == before
        result = call_b(*argv, human=True)
        assert result.returncode == 0, result.stdout + result.stderr
        return result

    artifact = Path(worktree_b) / sh.SPEC_PATH
    updated_spec = SPEC_WITH_MANUAL + "- --S2: second manual check (verify: manual)\n"
    artifact.write_text(
        updated_spec + "".join(f"- S{i}: item {i} (verify: manual)\n" for i in range(3, 201)),
        encoding="utf-8",
    )
    observed = call_b("continue", "--run", run_b)
    assert observed.returncode == 0, observed.stdout + observed.stderr
    assert sh.report(observed)["decision"] == {"decision": "wait", "on": "spec_delta_pending"}
    assert all(a["op"] != "spec_confirm" for a in board_row_b()["actions"])

    artifact.write_text(updated_spec, encoding="utf-8")
    observed = call_b("continue", "--run", run_b)
    assert observed.returncode == 0, observed.stdout + observed.stderr
    assert sh.report(observed)["decision"] == {"decision": "wait", "on": "spec_delta_pending"}
    confirm_act = next(a for a in board_row_b()["actions"] if a["op"] == "spec_confirm")
    argv_b = confirm_act["argv"]
    assert argv_b[argv_b.index("--worktree") + 1] == worktree_b
    assert argv_b[argv_b.index("--run") + 1] == run_b
    confirmed = run_spec_action(argv_b)
    assert sh.report(confirmed)["result"] == "confirmed"

    for spec_id in ("-S2", "--S2"):
        spec_act = next(a for a in board_row_b()["actions"] if a["op"] == "spec_approve" and a["spec_id"] == spec_id)
        argv_b = spec_act["argv"]
        assert argv_b[argv_b.index("--worktree") + 1] == worktree_b
        assert argv_b[argv_b.index("--run") + 1] == run_b
        assert argv_b[-2:] == ["--", spec_id]
        assert spec_act["delta"] == confirm_act["delta"]
        run_spec_action(argv_b)
    ledger_b = [
        json.loads(line)
        for line in (ctx_b.common / "agent-flow" / "runs" / run_b / "ledger.jsonl").read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    assert [r["payload"]["spec_id"] for r in ledger_b if r["type"] == "approval.spec_item"] == ["-S2", "--S2"]
    [delta_b] = [r["payload"] for r in ledger_b if r["type"] == "spec.delta_confirmed"]
    assert delta_b["rev"] == 2 and delta_b["delta_digest"] == confirm_act["delta"]

    case_c = tmp_path / "act_c"
    rp_c = sh.setup(binary, case_c)
    body_c, _ = sh.ok_start(rp_c, "--spec", str(sh.spec_file(rp_c)), "--harness")
    run_c, ws_c = body_c["run"], sh.ws_of(body_c)
    sh.to_work(rp_c, run_c, ws=ws_c)
    (ws_c / "a.txt").write_text("x\n", encoding="utf-8")
    rp_c.git("add", "-A", "-f", "--", "a.txt", cwd=ws_c)
    rp_c.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "--allow-empty", "-m", "a.txt", cwd=ws_c)
    scratch_c = ws_c / ".agent-flow-scratch"
    scratch_c.mkdir(exist_ok=True)
    decision_nonblocking = {**DECISION_1, "id": "d3", "blocking": False}
    doc_c = sh.handoff_doc(rp_c, run_c, ws_c, "the work", open_decisions=[DECISION_1, DECISION_FREE, decision_nonblocking])
    (scratch_c / "handoff.json").write_text(json.dumps(doc_c), encoding="utf-8")
    cont_c = sh.cont(rp_c, run_c)
    assert cont_c.returncode == 0

    env_c = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": str(rp_c.home), "LC_ALL": "C"}
    board_res_c = subprocess.run(
        [str(binary), "status", "--board"],
        cwd=rp_c.leader,
        env=env_c,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )
    assert board_res_c.returncode == 0
    board_c = json.loads(board_res_c.stdout.strip())
    run_row_c = next(r for r in board_c["runs"] if r["run"] == run_c)
    assert "worktree" in run_row_c and run_row_c["worktree"]
    worktree_c = run_row_c["worktree"]
    decide_act = next(a for a in run_row_c["actions"] if a["op"] == "decide" and a["decision"] == "d1")
    choice = decide_act["choices"][0]
    argv_c = choice["argv"]
    choice_prefix = ["decision", "answer", "--worktree", worktree_c, "--run", run_c, "--option"]
    assert decide_act["choices"] == [
        {"label": "yes", "argv": [*choice_prefix, "1", "--if-unanswered", "--", "d1"]},
        {"label": "no", "argv": [*choice_prefix, "2", "--if-unanswered", "--", "d1"]},
    ]
    assert "--worktree" in argv_c
    assert "--run" in argv_c
    wt_idx_c = argv_c.index("--worktree")
    run_idx_c = argv_c.index("--run")
    assert argv_c[wt_idx_c + 1] == worktree_c
    assert argv_c[run_idx_c + 1] == run_c

    env_c_act = dict(env_c)
    env_c_act["AF_HUMAN_SURFACE"] = "1"
    run_act_c = subprocess.run(
        [str(binary), *argv_c],
        cwd=rp_c.leader,
        env=env_c_act,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )
    assert run_act_c.returncode == 0, run_act_c.stdout + run_act_c.stderr
    answer_c = json.loads(run_act_c.stdout)
    assert (answer_c["run"], answer_c["result"], answer_c["decision"]) == (run_c, "answered", "d1")
    assert len(answer_c["appended"]) == 1

    decide_free = next(a for a in run_row_c["actions"] if a["op"] == "decide" and a["decision"] == "d2")
    assert decide_free["choices"] == []
    assert decide_free["input"] == "text"
    free_argv = decide_free["argv"]
    assert free_argv == [
        "decision", "answer", "--worktree", worktree_c, "--run", run_c, "--id", "d2", "--text-stdin",
    ]
    nonblocking = next(a for a in run_row_c["actions"] if a["op"] == "decide" and a["decision"] == "d3")
    choice = nonblocking["choices"][0]
    run_act_nonblocking = subprocess.run(
        [str(binary), *choice["argv"]],
        cwd=rp_c.leader,
        env=env_c_act,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )
    assert run_act_nonblocking.returncode == 0, run_act_nonblocking.stdout + run_act_nonblocking.stderr
    ledger_path_c = sh.ledger_path(rp_c, run_c)
    manual_choice = sh.af(rp_c, *choice_prefix, "2", "--", "d1", extra_env=env_c_act)
    assert manual_choice.returncode == 0, manual_choice.stdout + manual_choice.stderr
    before_answer = ledger_path_c.read_bytes()
    stale_choice = "af: action_unavailable: decision already answered"
    for argv, env in ((argv_c, env_c), (decide_act["choices"][1]["argv"], env_c_act)):
        stale = subprocess.run(
            [str(binary), *argv], cwd=rp_c.leader, env=env,
            stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=10,
        )
        assert stale.returncode == 2 and stale.stdout == ""
        assert stale.stderr.splitlines()[0] == stale_choice
        assert ledger_path_c.read_bytes() == before_answer
    invalid_choice = sh.af(rp_c, *choice_prefix, "3", "--if-unanswered", "--", "d1", extra_env=env_c_act)
    assert invalid_choice.returncode == 2 and "--option 3 is not one of them" in invalid_choice.stderr
    assert ledger_path_c.read_bytes() == before_answer
    fault_log = case_c / "answer.fault"
    env_c_act["AF_TEST_FAULT_LOG"] = str(fault_log)

    def answer_stdin(argv: list[str], answer: bytes) -> subprocess.CompletedProcess[bytes]:
        return subprocess.run(
            [str(binary), *argv], cwd=rp_c.leader, env=env_c_act,
            input=answer, capture_output=True, timeout=10,
        )

    for invalid, reason in (
        (b"", b"1..=512 bytes"),
        (b"private invalid input\xff", b"UTF-8"),
        (b"private oversized input " * 30, b"1..=512 bytes"),
        (b"ghp_abcdefghijklmnopqrstuvwxyz0123456789", b"secret-shaped"),
    ):
        refused = answer_stdin(free_argv, invalid)
        assert refused.returncode == 2 and reason in refused.stderr
        if invalid:
            logged = fault_log.read_bytes() if fault_log.exists() else b""
            assert invalid not in refused.stdout + refused.stderr + logged
        assert ledger_path_c.read_bytes() == before_answer

    refused = answer_stdin([*free_argv[:-2], "d1", "--text-stdin"], b"private choice input")
    assert refused.returncode == 2 and b"requires a decision without options" in refused.stderr
    assert ledger_path_c.read_bytes() == before_answer

    prefix = "  --literal answer\r\n한글".encode()
    free_text = prefix + b" " * (511 - len(prefix)) + b"\n"
    run_act_d = answer_stdin(free_argv, free_text)
    assert run_act_d.returncode == 0, run_act_d.stdout + run_act_d.stderr
    assert prefix not in run_act_d.stdout + run_act_d.stderr + fault_log.read_bytes()

    after_answer = ledger_path_c.read_bytes()
    duplicate = answer_stdin(free_argv, b"stale retry")
    assert duplicate.returncode == 2
    assert re.split(rb"\r?\n", duplicate.stderr, maxsplit=1)[0] == b"af: action_unavailable: decision already answered"
    assert ledger_path_c.read_bytes() == after_answer

    mismatched = sh.af(rp_c, *argv_c[:-1], "d2", extra_env=env_c_act)
    assert mismatched.returncode == 2 and "--option 1 is not one of them" in mismatched.stderr
    assert ledger_path_c.read_bytes() == after_answer

    manual = sh.af(rp_c, *free_argv[:-1], "--text", "--text-stdin", extra_env=env_c_act)
    assert manual.returncode == 0, manual.stdout + manual.stderr

    ledger_c = [
        json.loads(line)
        for line in (rp_c.common / "agent-flow" / "runs" / run_c / "ledger.jsonl").read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    assert any(
        r.get("type") == "approval.user_decision"
        and r.get("payload", {}).get("decision_id") == "d1"
        and r.get("payload", {}).get("option") == 1
        for r in ledger_c
    )
    assert [
        r["payload"]["option"]
        for r in ledger_c
        if r["type"] == "approval.user_decision" and r["payload"]["decision_id"] == "d1"
    ] == [1, 2]
    assert any(
        r.get("type") == "approval.user_decision"
        and r.get("payload", {}).get("decision_id") == "d3"
        and r.get("payload", {}).get("option") == 1
        for r in ledger_c
    )
    assert [
        r["payload"]["text"]
        for r in ledger_c
        if r["type"] == "approval.user_decision" and r["payload"]["decision_id"] == "d2"
    ] == [free_text.decode(), "--text-stdin"]

    rp_c.git("worktree", "move", str(ws_c), str(case_c / "moved-worktree"))
    after_move = sh.af(rp_c, "status", "--board", extra_env=env_c)
    assert after_move.returncode == 0, after_move.stdout + after_move.stderr
    released = next(r for r in json.loads(after_move.stdout)["runs"] if r["run"] == run_c)
    assert released["worktree"] is None
    assert released["actions"] == []
    assert released["next_command"] is None


def _invalidate_worktree(rp, worktree: Path, change: str) -> None:
    if change == "delete":
        rp.git("worktree", "remove", "--force", str(worktree))
    else:
        rp.git("worktree", "move", str(worktree), str(rp.tmp / "moved-worktree"))
        if change == "replace":
            rp.git("worktree", "add", "--detach", str(worktree))


def _board_run(rp, run: str, *, human: bool = False) -> dict:
    env = {"AF_HUMAN_SURFACE": "1"} if human else None
    result = ih.run(rp.binary, "status", "--board", "--run", run, cwd=rp.leader, home=rp.home, stdin="", extra_env=env)
    assert result.returncode == 0, result.stdout + result.stderr
    [row] = sh.report(result)["runs"]
    assert row["run"] == run
    return row


def test_ci_pin_does_not_project_human_actions(tmp_path: Path) -> None:
    rp = sh.setup(harness.seam_af_bin(), tmp_path)
    body, _ = sh.ok_start(rp, "--no-approval", "--spec", str(sh.spec_file(rp)), extra_env={"CI": "1"})
    row = _board_run(rp, body["run"])
    assert row["worktree"] == str(sh.ws_of(body))
    assert row["actions"] == []


@pytest.mark.parametrize("change", ["move", "delete", "replace"])
def test_budget_abort_stays_visible_without_current_worktree(tmp_path: Path, change: str) -> None:
    rp, body = budget_run(harness.seam_af_bin(), tmp_path, total=0.99)
    run, worktree = body["run"], sh.ws_of(body)
    result = vh.cont(rp, body)
    assert vh.decision(result) == {"decision": "blocked", "reason": "budget"}
    row = _board_run(rp, run)
    assert row["worktree"] == str(worktree)
    assert row["next_command"] == ["abort", "--run", run]

    _invalidate_worktree(rp, worktree, change)
    row = _board_run(rp, run)
    assert row["worktree"] is None
    assert row["actions"] == []
    recovery = row["next_command"]
    assert recovery == ["abort", "--run", run]

    stopped = sh.af(rp, *recovery, cwd=rp.leader)
    assert stopped.returncode in (0, 4), stopped.stdout + stopped.stderr
    assert sh.records(rp, run)[-1]["type"] == "run.aborted"
    assert _board_run(rp, run)["next_command"] is None
    assert worktree.exists() == (change == "replace")
    assert (rp.tmp / "moved-worktree").exists() == (change != "delete")


@pytest.mark.parametrize("change", ["move", "delete", "replace"])
def test_cached_recorders_refuse_invalid_worktree(tmp_path: Path, change: str) -> None:
    rp = sh.setup(harness.seam_af_bin(), tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, worktree = body["run"], sh.ws_of(body)
    sh.to_work(rp, run, ws=worktree)
    vh.work(rp, body, {"a.txt": "work\n"}, attest=False)
    vh.attest_handoff(rp, body, open_decisions=[DECISION_1])
    opened = sh.cont(rp, run)
    assert opened.returncode == 0, opened.stdout + opened.stderr
    decision = next(action for action in _board_run(rp, run, human=True)["actions"] if action["op"] == "decide")
    decision_argv = decision["choices"][0]["argv"]

    artifact = worktree / sh.SPEC_PATH
    updated_spec = sh.SPEC + "- S3: another check (verify: manual)\n"
    artifact.write_text(updated_spec, encoding="utf-8")
    observed = sh.cont(rp, run)
    assert observed.returncode == 0, observed.stdout + observed.stderr
    actions = _board_run(rp, run, human=True)["actions"]
    confirm = next(action["argv"] for action in actions if action["op"] == "spec_confirm")
    approve = next(action["argv"] for action in actions if action["op"] == "spec_approve")
    ledger = sh.ledger_path(rp, run)
    before = ledger.read_bytes()
    unmarked = ih.run(rp.binary, *decision_argv, cwd=rp.leader, home=rp.home, stdin="")
    assert unmarked.returncode == 2, unmarked.stdout + unmarked.stderr
    assert "principal is ci" in unmarked.stderr
    assert ledger.read_bytes() == before

    _invalidate_worktree(rp, worktree, change)
    if change == "replace":
        artifact.parent.mkdir(parents=True, exist_ok=True)
        artifact.write_text(updated_spec, encoding="utf-8")
        os.utime(artifact, ns=(1_000_000_000, artifact.stat().st_mtime_ns))
        unread_atime = artifact.stat().st_atime_ns

    calls = [(confirm, rp.leader), (approve, rp.leader), (decision_argv, rp.leader)]
    if change == "replace":
        calls.extend([(confirm, worktree), (approve, worktree)])
    for argv, cwd in calls:
        refused = sh.af(rp, *argv, cwd=cwd, extra_env={"AF_HUMAN_SURFACE": "1"})
        assert refused.returncode == 2, refused.stdout + refused.stderr
        assert "integration workspace" in refused.stderr
        assert ledger.read_bytes() == before
    if change == "replace":
        assert artifact.stat().st_atime_ns == unread_atime


def test_cached_next_command_refuses_reused_worktree(tmp_path: Path) -> None:
    rp = sh.setup(harness.seam_af_bin(), tmp_path)
    worktree = ih.linked_worktree(rp.leader, tmp_path / "shared-worktree")
    spec = sh.spec_file(rp)
    old, _ = sh.ok_start(rp, "--reuse-existing-worktree", "--spec", str(spec), cwd=worktree)
    old_run = old["run"]
    row = _board_run(rp, old_run, human=True)
    assert row["worktree"] == str(worktree)
    continue_argv = row["next_command"]
    spec_argv = next(action["argv"] for action in row["actions"] if action["op"] == "spec_approve")

    readme = rp.leader / "README.md"
    original = readme.read_bytes()
    readme.write_bytes(original + b"local edit\n")
    blocked = sh.cont(rp, old_run)
    assert sh.report(blocked)["decision"] == {"decision": "blocked", "reason": "leader_status_drift"}
    status_argv = _board_run(rp, old_run)["next_command"]
    readme.write_bytes(original)

    ended = sh.af(rp, "abort", "--run", old_run)
    assert ended.returncode in (0, 4), ended.stdout + ended.stderr
    assert sh.records(rp, old_run)[-1]["type"] == "run.aborted"
    new, _ = sh.ok_start(rp, "--reuse-existing-worktree", "--spec", str(spec), cwd=worktree)
    assert sh.ws_of(new) == worktree
    new_ledger = sh.ledger_path(rp, new["run"])
    before = new_ledger.read_bytes()
    for argv in (continue_argv, status_argv, spec_argv):
        refused = sh.af(rp, *argv, cwd=worktree, extra_env={"AF_HUMAN_SURFACE": "1"})
        assert refused.returncode == 2, refused.stdout + refused.stderr
        assert f"run {old_run} has ended" in refused.stderr
        assert new_ledger.read_bytes() == before
    assert continue_argv == ["continue", "--worktree", str(worktree), "--run", old_run]
    assert status_argv == ["status", "--worktree", str(worktree), "--run", old_run]


def test_recorders_refuse_cross_run_worker_leaf(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()
    rp = sh.setup(binary, tmp_path)
    state_root = tmp_path / "state"
    env = {"AGENT_FLOW_STATE_ROOT": str(state_root), "AF_HUMAN_SURFACE": "1"}
    ctx = harness.RepoContext(rp.leader, rp.common, rp.home, state_root, rp.binary)
    with harness.scope_root_ctx(binary=binary, env=env, repo=ctx, home=rp.home):
        owner, _ = sh.ok_start(rp, extra_env=env)
        spec = sh.write(tmp_path / "target.md", SPEC_WITH_MANUAL)
        target, _ = sh.ok_start(rp, "--spec", str(spec), extra_env=env)
        run, ws = target["run"], sh.ws_of(target)
        sh.to_work(rp, run, plan=sh.plan_body(("S1", "-S2")), ws=ws, extra_env=env)
        vh.work(rp, target, {"a.txt": "work\n"}, attest=False)
        vh.attest_handoff(rp, target, open_decisions=[DECISION_1])
        opened = sh.cont(rp, run, extra_env=env)
        assert opened.returncode == 0, opened.stdout + opened.stderr
        assert [r["payload"]["id"] for r in sh.of_type(rp, run, "decision.opened")] == ["d1"]

        (ws / sh.SPEC_PATH).write_text(SPEC_WITH_MANUAL + "- S3: added check (verify: manual)\n", encoding="utf-8")
        observed = sh.cont(rp, run, extra_env=env)
        assert observed.returncode == 0, observed.stdout + observed.stderr
        delta = sh.of_type(rp, run, "spec.observed")[-1]["payload"]["delta_digest"]
        selection = ["--worktree", target["ws"]["name"], "--run", run]
        decision = ["decision", "answer", "d1", *selection, "--option", "1"]
        approve = ["spec", "approve", *selection, "--spec-rev", "1", "--", "-S2"]
        confirm = ["spec", "confirm", *selection, "--spec-rev", "1", "--delta", delta]
        ledger = sh.ledger_path(rp, run)
        before = ledger.read_bytes()
        for args in (decision, approve, confirm):
            result = sh.af(
                rp, "scope", "exec", "--run", owner["run"], "--role", "worker",
                "--attempt", "1", "--stdio", "pipe", "--", str(rp.binary), *args,
                extra_env=env,
            )
            assert result.returncode == 2, result.stdout + result.stderr
            assert "forbidden_in_leaf:" in result.stderr, result.stderr
            assert ledger.read_bytes() == before

        answered = sh.af(rp, *decision, extra_env=env)
        assert answered.returncode == 0, answered.stdout + answered.stderr
        [answer] = sh.of_type(rp, run, "approval.user_decision")
        assert answer["payload"]["decision_id"] == "d1"


def test_actions_hidden_in_scope(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()
    base_dir = tmp_path / "hide_scope"
    ctx, env = _setup_det_cell(base_dir, "hide_scope")
    with harness.scope_root_ctx(binary=binary, state_root=ctx.state_root, home=ctx.home, env=env, repo=ctx):
        res = subprocess.run(
            [str(binary), "start", "--composition", harness.DEFAULT_COMPOSITION, "--origin", "card:hide_actions"],
            cwd=ctx.path,
            env=env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
        )
        assert res.returncode == 0, res.stdout + res.stderr
        run_id = sh.report(res)["run"]

        (ctx.path / "README.md").write_text("drift\n", encoding="utf-8")
        _ = subprocess.run(
            [str(binary), "continue", "--run", run_id],
            cwd=ctx.path,
            env=env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
        )

        env_human = dict(env)
        env_human["AF_HUMAN_SURFACE"] = "1"
        out_board_res = subprocess.run(
            [str(binary), "status", "--board"],
            cwd=ctx.path,
            env=env_human,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
        )
        assert out_board_res.returncode == 0
        out_board = json.loads(out_board_res.stdout.strip())
        out_row = next(r for r in out_board["runs"] if r["run"] == run_id)
        assert len(out_row.get("actions", [])) > 0

        in_scope_res = subprocess.run(
            [
                str(binary),
                "scope",
                "exec",
                "--run",
                run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                str(binary),
                "status",
                "--board",
            ],
            cwd=ctx.path,
            env=env_human,
            capture_output=True,
            text=True,
        )
        assert in_scope_res.returncode == 0, in_scope_res.stdout + in_scope_res.stderr
        in_board = json.loads(in_scope_res.stdout.strip())
        in_row = next(r for r in in_board["runs"] if r["run"] == run_id)
        assert in_row.get("actions") == []


def test_originless_run_is_a_card(tmp_path: Path) -> None:
    binary = harness.seam_af_bin()
    base_dir = tmp_path / "originless"
    ctx, env = _setup_det_cell(base_dir, "originless")
    res = subprocess.run(
        [str(binary), "start", "--composition", harness.DEFAULT_COMPOSITION],
        cwd=ctx.path,
        env=env,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )
    assert res.returncode == 0, res.stdout + res.stderr
    run_id = sh.report(res)["run"]

    env_board = dict(env)
    env_board["AF_HUMAN_SURFACE"] = "1"
    board_res = subprocess.run(
        [str(binary), "status", "--board"],
        cwd=ctx.path,
        env=env_board,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )
    assert board_res.returncode == 0
    board = json.loads(board_res.stdout.strip())
    cards = board.get("cards", [])
    originless_card = next((c for c in cards if c.get("key") == f"run:{run_id}"), None)
    assert originless_card is not None
    assert originless_card["origin"] is None
    assert originless_card["run"] == run_id
    run_row = next(r for r in board["runs"] if r["run"] == run_id)
    assert originless_card["card_state"] == "IDLE"
    assert originless_card["card_state"] == run_row["card_state"]
