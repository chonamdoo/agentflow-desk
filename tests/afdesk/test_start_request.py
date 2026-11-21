"""K7 acceptance tests: start --request-id/--origin, pre-genesis cancel, repo control ledger.

Covers all 18 required tests from SPEC/M0.md §4 K7 (including Design Change #62) and
CONTRACTS.md §2, §3.4, §3.5, §4.6, §5.3, §6.5, §6.6, §11.
"""

from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import select
import shutil
import signal
import subprocess
import sys
import time
import uuid

TESTS_ROOT = Path(__file__).resolve().parent.parent
if str(TESTS_ROOT) not in sys.path:
    sys.path.insert(0, str(TESTS_ROOT))

from afdesk import harness  # noqa: E402

FAKE_SECRET_TOKEN = "ghp_abcdefghijklmnopqrstuvwxyz0123456789"


def _req_id() -> str:
    return str(uuid.uuid4())


def _with_outer_disable(env: dict | None = None) -> dict:
    out = dict(env or {})
    if "AF_TEST_DISABLE" not in out and os.environ.get("AF_TEST_DISABLE"):
        out["AF_TEST_DISABLE"] = os.environ["AF_TEST_DISABLE"]
    return out


def _control_records(common: Path) -> list[dict]:
    path = common / "agent-flow" / "control.jsonl"
    if not path.is_file():
        return []
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


def _run_dirs(common: Path) -> list[str]:
    runs = common / "agent-flow" / "runs"
    if not runs.is_dir():
        return []
    return sorted(p.name for p in runs.iterdir() if p.is_dir() and (p / "ledger.jsonl").is_file())


def _journal_path(common: Path, run_id: str) -> Path:
    return common / "agent-flow" / "starts" / f"{run_id}.json"


def _spec_file(base: Path) -> Path:
    p = base / "spec.md"
    if not p.exists():
        p.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    return p


def _drain_stderr_nonblocking(proc: subprocess.Popen[str], timeout: float = 0.5) -> str:
    if proc.stderr is None:
        return ""
    efd = proc.stderr.fileno()
    chunks: list[bytes] = []
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        rem = max(0.0, end - time.monotonic())
        ready, _, _ = select.select([efd], [], [], min(0.05, rem))
        if not ready:
            break
        data = os.read(efd, 4096)
        if not data:
            break
        chunks.append(data)
    return b"".join(chunks).decode("utf-8", errors="replace")


def _wait_requested_line(proc: subprocess.Popen[str], timeout: float = 30.0) -> dict:
    assert proc.stdout is not None
    fd = proc.stdout.fileno()
    buf = b""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        rem = max(0.0, deadline - time.monotonic())
        ready, _, _ = select.select([fd], [], [], min(0.1, rem))
        if not ready:
            if proc.poll() is not None:
                err = _drain_stderr_nonblocking(proc)
                raise AssertionError(
                    f"start exited {proc.returncode} before emitting requested line: {err}"
                )
            continue
        chunk = os.read(fd, 4096)
        if not chunk:
            if proc.poll() is not None:
                err = _drain_stderr_nonblocking(proc)
                raise AssertionError(
                    f"start exited {proc.returncode} before emitting requested line: {err}"
                )
            time.sleep(0.01)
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


def _kill_pid(pid: int | None) -> None:
    if pid is None or pid <= 1:
        return
    try:
        os.kill(pid, signal.SIGCONT)
    except OSError:
        pass
    try:
        os.kill(pid, signal.SIGKILL)
    except OSError:
        pass


def _first_stderr_line(stderr: str) -> str:
    for line in stderr.splitlines():
        if line.strip():
            return line.strip()
    return ""


def _cleanup_proc(proc: subprocess.Popen[str]) -> None:
    if proc.poll() is None:
        try:
            os.kill(proc.pid, signal.SIGCONT)
        except OSError:
            pass
        try:
            os.kill(proc.pid, signal.SIGKILL)
        except OSError:
            pass
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            pass


def _write_hook_git_wrapper(wrapper_path: Path, real_git: str) -> Path:
    """Test git wrapper that delegates to real git and runs repo post-checkout on `worktree add`."""
    wrapper_path.parent.mkdir(parents=True, exist_ok=True)
    wrapper_path.write_text(
        f"""#!/bin/sh
"{real_git}" "$@"
rc=$?
if [ "$rc" -eq 0 ]; then
  is_wt_add=0
  prev=""
  ws_dir=""
  for a in "$@"; do
    if [ "$prev" = "worktree" ] && [ "$a" = "add" ]; then
      is_wt_add=1
    elif [ "$is_wt_add" -eq 1 ]; then
      case "$a" in
        -b|--no-track) ;;
        *)
          if [ -d "$a" ]; then
            ws_dir="$a"
          fi
          ;;
      esac
    fi
    prev="$a"
  done
  if [ "$is_wt_add" -eq 1 ] && [ -n "$ws_dir" ]; then
    hook_file="$(pwd)/.git/hooks/post-checkout"
    if [ -x "$hook_file" ]; then
      "$hook_file" "$ws_dir"
    fi
  fi
fi
exit "$rc"
""",
        encoding="utf-8",
    )
    os.chmod(wrapper_path, 0o755)
    return wrapper_path


def test_start_idempotent_sequential(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    req = _req_id()

    r1 = harness.start_run(repo, request_id=req, origin="card:seq1", binary=af, state_root=state, home=home)
    r2 = harness.start_run(repo, request_id=req, origin="card:seq1", binary=af, state_root=state, home=home)

    assert r1.run_id and r2.run_id == r1.run_id
    assert _run_dirs(repo.common) == [r1.run_id]
    recs = harness.ledger_records(repo.common, r1.run_id)
    created = next(r for r in recs if r["type"] == "run.created")
    assert created["payload"].get("origin") == "card:seq1"
    assert created["payload"].get("request_id") == req
    crecs = _control_records(repo.common)
    reqs = [r for r in crecs if r["type"] == "start.requested"]
    assert len(reqs) == 1
    assert reqs[0]["payload"]["by"] in ("ci", "human", "harness")
    req_h = _req_id()
    rh = harness.start_run(
        repo,
        request_id=req_h,
        origin="card:seq-human",
        env={"CLAUDECODE": "1"},
        binary=af,
        state_root=state,
        home=home,
    )
    assert rh.run_id
    reqs_after = [r for r in _control_records(repo.common) if r["type"] == "start.requested" and r["payload"]["request_id"] == req_h]
    assert len(reqs_after) == 1 and reqs_after[0]["payload"]["by"] == "human"


def test_start_idempotent_concurrent(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)
    req = _req_id()
    spec = _spec_file(tmp_path)
    fault_log = tmp_path / "fault.log"

    with harness.scope_root_ctx(binary=seam_af, state_root=state, home=home, repo=repo):
        p1 = harness.popen_af_env(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(spec),
                "--request-id",
                req,
                "--origin",
                "card:conc1",
            ],
            env=_with_outer_disable({"AF_TEST_FAULT": "start.worktree:hang", "AF_TEST_FAULT_LOG": str(fault_log)}),
            cwd=repo.path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        try:
            req_line = _wait_requested_line(p1)
            harness.wait_fault(fault_log, "start.scope_joined", timeout=30.0)
            harness.wait_fault(fault_log, "start.worktree", timeout=30.0)

            p2 = harness.run_af_env(
                [
                    "start",
                    "--composition",
                    harness.DEFAULT_COMPOSITION,
                    "--spec",
                    str(spec),
                    "--request-id",
                    req,
                    "--origin",
                    "card:conc1",
                ],
                env=_with_outer_disable({"AF_TEST_LOCK_DEADLINE_S": "2"}),
                cwd=repo.path,
                binary=seam_af,
                state_root=state,
                home=home,
                timeout=30.0,
            )
            assert p2.returncode == 3, f"expected 3 (busy), got {p2.returncode}: {p2.stdout}{p2.stderr}"
            assert _first_stderr_line(p2.stderr).startswith("af: busy:"), p2.stderr

            os.kill(p1.pid, signal.SIGCONT)
            out1, err1 = p1.communicate(timeout=30.0)
            assert p1.returncode == 0, out1 + err1
            assert _run_dirs(repo.common) == [req_line["run"]]

            retry = harness.start_run(
                repo,
                request_id=req,
                origin="card:conc1",
                spec=spec,
                binary=seam_af,
                state_root=state,
                home=home,
            )
            assert retry.run_id == req_line["run"]
        finally:
            _cleanup_proc(p1)


def test_start_second_passes_step3_then_genesis_exists(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)
    req = _req_id()
    spec = _spec_file(tmp_path)
    fault_log = tmp_path / "fault.log"

    # Pause starter #2 after step 3/5 and right before acquiring worktree-create.lock.
    p2 = harness.popen_af_env(
        [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--spec",
            str(spec),
            "--request-id",
            req,
            "--origin",
            "card:step6",
        ],
        env={"AF_TEST_FAULT": "start.before_create_lock:hang", "AF_TEST_FAULT_LOG": str(fault_log)},
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    try:
        req_line = _wait_requested_line(p2)
        harness.wait_fault(fault_log, "start.before_create_lock", timeout=30.0)

        # Starter #1 runs to completion with the same request-id.
        r1 = harness.start_run(
            repo,
            request_id=req,
            origin="card:step6",
            spec=spec,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        assert r1.run_id == req_line["run"]
        assert r1.ws_path is not None and r1.ws_path.is_dir()
        mtime_before = r1.ws_path.stat().st_mtime_ns
        time.sleep(0.05)

        # Resume starter #2 -> acquires create lock, immediately sees genesis, returns same run untouched.
        os.kill(p2.pid, signal.SIGCONT)
        out2, err2 = p2.communicate(timeout=30.0)
        assert p2.returncode == 0, out2 + err2
        reports = [json.loads(line) for line in out2.splitlines() if line.strip().startswith("{")]
        assert any(obj.get("run") == r1.run_id for obj in reports), out2
        assert r1.ws_path.stat().st_mtime_ns == mtime_before, "starter #2 touched worktree after genesis!"
        assert _run_dirs(repo.common) == [r1.run_id]
    finally:
        _cleanup_proc(p2)


def test_cancel_before_run(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)
    req = _req_id()
    spec = _spec_file(tmp_path)
    fault_log = tmp_path / "fault.log"

    p = harness.popen_af_env(
        [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--spec",
            str(spec),
            "--request-id",
            req,
            "--origin",
            "card:cancel-pre",
        ],
        env={"AF_TEST_FAULT": "start.requested:hang", "AF_TEST_FAULT_LOG": str(fault_log)},
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    try:
        req_line = _wait_requested_line(p)
        harness.wait_fault(fault_log, "start.requested", timeout=30.0)

        ab = harness.run_af_env(
            ["abort", "--request", req],
            cwd=repo.path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        assert ab.returncode == 0, ab.stdout + ab.stderr

        os.kill(p.pid, signal.SIGCONT)
        out, err = p.communicate(timeout=30.0)
        assert p.returncode == 2, f"expected 2 (start_cancelled), got {p.returncode}: {out}{err}"
        assert "start_cancelled" in out, out + err
        assert _first_stderr_line(err).startswith("af: start_cancelled:"), err
        assert _run_dirs(repo.common) == []

        # Exercise `start.final_checked:hang` WITH concurrent racing `af abort --request` (#113 #2, #114 #12):
        # starter holds `control.lock` right before `write_genesis`; `abort --request` kills the stopped
        # lock holder via production 5s holder-kill (shortened via AF_TEST_LOCK_DEADLINE_S=1), tombstones
        # the request, rolls back journal/worktree, and prevents genesis from ever being written.
        req_fc = _req_id()
        fc_log = tmp_path / "fc.log"
        p_fc = harness.popen_af_env(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(spec),
                "--request-id",
                req_fc,
                "--origin",
                "card:fc1",
            ],
            env=_with_outer_disable({"AF_TEST_FAULT": "start.final_checked:hang", "AF_TEST_FAULT_LOG": str(fc_log)}),
            cwd=repo.path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        try:
            fc_line = _wait_requested_line(p_fc)
            harness.wait_fault(fc_log, "start.final_checked", timeout=30.0)
            ab_fc = harness.run_af_env(
                ["abort", "--request", req_fc],
                env=_with_outer_disable({"AF_TEST_LOCK_DEADLINE_S": "1"}),
                cwd=repo.path,
                binary=seam_af,
                state_root=state,
                home=home,
                timeout=30.0,
            )
            assert ab_fc.returncode == 0, ab_fc.stdout + ab_fc.stderr
            p_fc.wait(timeout=10.0)
            assert p_fc.returncode != 0, "stopped control.lock holder at start.final_checked should be killed"
            assert fc_line["run"] not in _run_dirs(repo.common), "genesis must NOT exist after racing abort at start.final_checked!"
            assert not _journal_path(repo.common, fc_line["run"]).exists()
        finally:
            _cleanup_proc(p_fc)
        wt_root = state / "worktrees"
        if wt_root.is_dir():
            assert not any(wt_root.rglob(f"int-{req_line['run']}"))
    finally:
        _cleanup_proc(p)


def test_cancel_after_starter_died(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)
    req = _req_id()
    spec = _spec_file(tmp_path)

    res = harness.run_af_env(
        [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--spec",
            str(spec),
            "--request-id",
            req,
            "--origin",
            "card:dead-cancel",
        ],
        env={"AF_TEST_FAULT": "start.worktree:kill"},
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    assert res.returncode != 0
    crecs = _control_records(repo.common)
    run_id = next(r["payload"]["run"] for r in crecs if r["type"] == "start.requested")
    assert _journal_path(repo.common, run_id).is_file()
    assert any((state / "worktrees").rglob(f"int-{run_id}"))

    ab = harness.run_af_env(
        ["abort", "--request", req],
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    assert ab.returncode == 0, ab.stdout + ab.stderr
    assert not _journal_path(repo.common, run_id).exists()
    assert not any((state / "worktrees").rglob(f"int-{run_id}"))
    assert _run_dirs(repo.common) == []


def test_restart_after_dead_starter(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)
    req = _req_id()
    spec = _spec_file(tmp_path)

    killed = harness.run_af_env(
        [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--spec",
            str(spec),
            "--request-id",
            req,
            "--origin",
            "card:dead-restart",
        ],
        env={"AF_TEST_FAULT": "start.worktree:kill"},
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    assert killed.returncode != 0
    crecs = _control_records(repo.common)
    run_id = next(r["payload"]["run"] for r in crecs if r["type"] == "start.requested")
    assert _journal_path(repo.common, run_id).is_file()

    retried = harness.start_run(
        repo,
        request_id=req,
        origin="card:dead-restart",
        spec=spec,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    assert retried.run_id == run_id
    assert not _journal_path(repo.common, run_id).exists()
    assert _run_dirs(repo.common) == [run_id]
    rep = harness.run_af_env(["replay", "--run", run_id], cwd=repo.path, binary=seam_af, state_root=state, home=home)
    assert rep.returncode == 0, rep.stdout + rep.stderr


def test_cancel_after_genesis(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)
    req = _req_id()
    spec = _spec_file(tmp_path)

    killed = harness.run_af_env(
        [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--spec",
            str(spec),
            "--request-id",
            req,
            "--origin",
            "card:gen-cancel",
        ],
        env={"AF_TEST_FAULT": "start.genesis:kill"},
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    assert killed.returncode != 0
    crecs = _control_records(repo.common)
    run_id = next(r["payload"]["run"] for r in crecs if r["type"] == "start.requested")
    assert _run_dirs(repo.common) == [run_id]

    ab = harness.run_af_env(
        ["abort", "--request", req],
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    assert ab.returncode == 0, ab.stdout + ab.stderr
    ok_p3, why_p3 = harness.p3_ledger_aborted(seam_af, repo.path, repo.common, run_id, state_root=state, home=home)
    assert ok_p3, why_p3


def test_restart_then_cancel_by_origin(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)
    spec = _spec_file(tmp_path)
    r1_req = _req_id()
    r2_req = _req_id()

    run1 = harness.start_run(
        repo,
        request_id=r1_req,
        origin="card:orig-x",
        spec=spec,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    ab1 = harness.run_af_env(["abort", "--run", run1.run_id], cwd=repo.path, binary=seam_af, state_root=state, home=home)
    assert ab1.returncode == 0, ab1.stdout + ab1.stderr
    ledger1 = repo.common / "agent-flow" / "runs" / run1.run_id / "ledger.jsonl"
    ledger1_before = ledger1.read_bytes()

    fault_log = tmp_path / "fault.log"
    p2 = harness.popen_af_env(
        [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--spec",
            str(spec),
            "--request-id",
            r2_req,
            "--origin",
            "card:orig-x",
        ],
        env={"AF_TEST_FAULT": "start.requested:hang", "AF_TEST_FAULT_LOG": str(fault_log)},
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    try:
        req2_line = _wait_requested_line(p2)
        assert req2_line["requested"] == r2_req
        harness.wait_fault(fault_log, "start.requested", timeout=30.0)

        ab2 = harness.run_af_env(
            ["abort", "--origin", "card:orig-x"],
            cwd=repo.path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        assert ab2.returncode == 0, ab2.stdout + ab2.stderr

        os.kill(p2.pid, signal.SIGCONT)
        out2, err2 = p2.communicate(timeout=30.0)
        assert p2.returncode == 2, out2 + err2

        crecs = _control_records(repo.common)
        assert any(
            r["type"] == "start.cancelled" and r["payload"]["request_id"] == r2_req
            for r in crecs
        ), crecs
        assert _run_dirs(repo.common) == [run1.run_id]
        assert ledger1.read_bytes() == ledger1_before, "run 1 ledger must not change"
    finally:
        _cleanup_proc(p2)


def test_second_start_same_origin_conflict(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)
    spec = _spec_file(tmp_path)
    r1_req = _req_id()
    r2_req = _req_id()
    fault_log = tmp_path / "fault.log"

    p1 = harness.popen_af_env(
        [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--spec",
            str(spec),
            "--request-id",
            r1_req,
            "--origin",
            "card:conf1",
        ],
        env={"AF_TEST_FAULT": "start.requested:hang", "AF_TEST_FAULT_LOG": str(fault_log)},
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    try:
        _wait_requested_line(p1)
        harness.wait_fault(fault_log, "start.requested", timeout=30.0)

        r2 = harness.run_af_env(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(spec),
                "--request-id",
                r2_req,
                "--origin",
                "card:conf1",
            ],
            cwd=repo.path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        assert r2.returncode == 2, f"expected 2 (conflict_state), got {r2.returncode}: {r2.stdout}{r2.stderr}"
        assert "conflict_state" in r2.stdout
        assert _first_stderr_line(r2.stderr).startswith("af: conflict_state:"), r2.stderr
    finally:
        _cleanup_proc(p1)


def test_old_ledger_still_reads(tmp_path: Path):
    new_af = harness.default_af_bin()
    old_af = harness.old_af_bin()

    # 1) New af without --origin/--request-id/--cause produces run.created AND run.aborted readable by baseline AF_OLD_BIN.
    s1 = tmp_path / "s1"
    h1 = tmp_path / "h1"
    repo1 = harness.new_repo(tmp_path / "repo1", binary=new_af, state_root=s1, home=h1)
    run1 = harness.start_run(repo1, binary=new_af, state_root=s1, home=h1)
    created = next(r for r in harness.ledger_records(repo1.common, run1.run_id) if r["type"] == "run.created")
    assert "origin" not in created["payload"] and "request_id" not in created["payload"]

    ab1 = harness.run_af_env(
        ["abort", "--run", run1.run_id],
        cwd=repo1.path,
        binary=new_af,
        state_root=s1,
        home=h1,
    )
    assert ab1.returncode == 0, ab1.stdout + ab1.stderr
    ab1_recs = [r for r in harness.ledger_records(repo1.common, run1.run_id) if r["type"] == "run.aborted"]
    assert len(ab1_recs) == 1
    assert "cause" not in ab1_recs[0]["payload"] and "via" not in ab1_recs[0]["payload"]

    # Use `export` + `replay --export` (never relays) to prove baseline 4543c89 truly parses new_af run.created + run.aborted.
    exp1 = tmp_path / "run1.export.tar.gz"
    ex1 = harness.run_af_env(
        ["export", "--run", run1.run_id, "--out", str(exp1)],
        cwd=repo1.path,
        binary=new_af,
        state_root=s1,
        home=h1,
    )
    assert ex1.returncode == 0, ex1.stdout + ex1.stderr
    old_replay = harness.run_af_env(
        ["replay", "--export", str(exp1)],
        cwd=tmp_path,
        binary=old_af,
        state_root=s1,
        home=h1,
    )
    assert old_replay.returncode == 0, old_replay.stdout + old_replay.stderr

    # 2) Ledger created by baseline AF_OLD_BIN is read by new af (replay --export + abort + desired).
    s2 = tmp_path / "s2"
    h2 = tmp_path / "h2"
    repo2 = harness.new_repo(tmp_path / "repo2", binary=old_af, state_root=s2, home=h2)
    run2 = harness.start_run(repo2, binary=old_af, state_root=s2, home=h2)

    exp2 = tmp_path / "run2.export.tar.gz"
    ex2 = harness.run_af_env(
        ["export", "--run", run2.run_id, "--out", str(exp2)],
        cwd=repo2.path,
        binary=old_af,
        state_root=s2,
        home=h2,
    )
    assert ex2.returncode == 0, ex2.stdout + ex2.stderr
    new_replay_exp = harness.run_af_env(
        ["replay", "--export", str(exp2)],
        cwd=tmp_path,
        binary=new_af,
        state_root=s2,
        home=h2,
    )
    assert new_replay_exp.returncode == 0, new_replay_exp.stdout + new_replay_exp.stderr

    # Abort run2 with baseline AF_OLD_BIN so run.aborted omits cause/via (bidirectional compat, #83 #15).
    ab2 = harness.run_af_env(
        ["abort", "--run", run2.run_id],
        cwd=repo2.path,
        binary=old_af,
        state_root=s2,
        home=h2,
    )
    assert ab2.returncode == 0, ab2.stdout + ab2.stderr
    ab_recs = [r for r in harness.ledger_records(repo2.common, run2.run_id) if r["type"] == "run.aborted"]
    assert len(ab_recs) == 1
    assert "cause" not in ab_recs[0]["payload"] and "via" not in ab_recs[0]["payload"]
    reinst = harness.run_af_env(
        ["install", "--ci", "--force-managed"],
        cwd=repo2.path,
        binary=new_af,
        state_root=s2,
        home=h2,
    )
    assert reinst.returncode == 0, reinst.stdout + reinst.stderr
    new_replay = harness.run_af_env(
        ["replay", "--run", run2.run_id],
        cwd=repo2.path,
        binary=new_af,
        state_root=s2,
        home=h2,
    )
    assert new_replay.returncode == 0, new_replay.stdout + new_replay.stderr
    board = harness.run_af_env(
        ["status", "--board", "--run", run2.run_id],
        cwd=repo2.path,
        binary=new_af,
        state_root=s2,
        home=h2,
    )
    assert board.returncode == 0, board.stdout + board.stderr
    board_obj = json.loads(board.stdout)
    assert board_obj["runs"][0]["desired"] == "aborted"


def test_control_ledger_chain(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)
    req = _req_id()
    harness.start_run(repo, request_id=req, origin="card:chain1", binary=seam_af, state_root=state, home=home)

    crecs = _control_records(repo.common)
    assert len(crecs) >= 2
    assert crecs[0]["seq"] == 1
    assert crecs[0]["type"] == "control.created"
    assert crecs[0]["payload"] == {"schema": 1, "scope": "repo"}
    assert crecs[0]["prev_hash"] == "0" * 64
    prev = "0" * 64
    for idx, rec in enumerate(crecs, 1):
        assert rec["seq"] == idx
        assert rec["prev_hash"] == prev
        assert isinstance(rec["hash"], str) and len(rec["hash"]) == 64
        body = {k: v for k, v in rec.items() if k != "hash"}
        canon = json.dumps(body, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
        assert hashlib.sha256(canon).hexdigest() == rec["hash"], f"hash mismatch on seq {idx}"
        prev = rec["hash"]

    ok_board = harness.run_af_env(
        ["status", "--board"],
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    assert ok_board.returncode == 0, ok_board.stdout + ok_board.stderr
    assert json.loads(ok_board.stdout)["schema"] == "af-board/1"

    corrupt_board = harness.run_af_env(
        ["status", "--board"],
        env={"AF_TEST_FAULT": "ledger.corrupt_on_read:fail"},
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    assert corrupt_board.returncode == 1, (
        f"expected 1 on corrupt control ledger, got {corrupt_board.returncode}: {corrupt_board.stdout}{corrupt_board.stderr}"
    )


def test_tombstoned_request_journal_swept(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)
    spec = _spec_file(tmp_path)

    with harness.scope_root_ctx(binary=seam_af, state_root=state, home=home, repo=repo):
        req = _req_id()
        fault_log = tmp_path / "fault.log"
        p = harness.popen_af_env(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(spec),
                "--request-id",
                req,
                "--origin",
                "card:sweep1",
            ],
            env=_with_outer_disable({"AF_TEST_FAULT": "start.worktree:hang", "AF_TEST_FAULT_LOG": str(fault_log)}),
            cwd=repo.path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        try:
            req_line = _wait_requested_line(p)
            run_id = req_line["run"]
            harness.wait_fault(fault_log, "start.worktree", timeout=30.0)

            ab = harness.run_af_env(
                ["abort", "--request", req],
                env={"AF_TEST_FAULT": "abort.tombstoned:kill"},
                cwd=repo.path,
                binary=seam_af,
                state_root=state,
                home=home,
            )
            assert ab.returncode != 0
            os.kill(p.pid, signal.SIGKILL)
            p.wait(timeout=10)
        finally:
            _cleanup_proc(p)

        assert _journal_path(repo.common, run_id).is_file()
        assert any((state / "worktrees").rglob(f"int-{run_id}"))

        doc = harness.run_af_env(["doctor"], cwd=repo.path, binary=seam_af, state_root=state, home=home)
        doc_body = harness.parse_report(doc)["doctor"]
        pending_ids = [item.get("request_id") for item in doc_body.get("pending_cleanup", [])]
        assert req in pending_ids, f"expected {req} in doctor pending_cleanup: {doc_body}"

        # Disable check: with AF_TEST_DISABLE=sweep_requests, another af verb does NOT sweep it.
        other_disabled = harness.start_run(
            repo,
            request_id=_req_id(),
            origin="card:sweep-other-disabled",
            spec=spec,
            env={"AF_TEST_DISABLE": "sweep_requests"},
            binary=seam_af,
            state_root=state,
            home=home,
        )
        assert other_disabled.run_id
        assert _journal_path(repo.common, run_id).is_file(), "sweep_requests disable should leave journal intact"

        # One normal out-of-scope lock-acquiring af verb sweeps the tombstoned request.
        other = harness.start_run(
            repo,
            request_id=_req_id(),
            origin="card:sweep-other",
            spec=spec,
            env=_with_outer_disable(),
            binary=seam_af,
            state_root=state,
            home=home,
        )
        assert other.run_id
        deadline = time.monotonic() + 30.0
        while time.monotonic() < deadline:
            if not _journal_path(repo.common, run_id).exists() and not any(
                (state / "worktrees").rglob(f"int-{run_id}")
            ):
                break
            time.sleep(0.1)
        assert not _journal_path(repo.common, run_id).exists(), "journal was not swept"
        assert not any((state / "worktrees").rglob(f"int-{run_id}")), "worktree was not swept"


def test_cancel_kills_stopped_starter_and_descendants(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    real_git = shutil.which("git") or "/usr/bin/git"
    wrapper = _write_hook_git_wrapper(tmp_path / "git-wrapper.sh", real_git)
    repo = harness.new_repo(
        tmp_path / "repo",
        binary=seam_af,
        state_root=state,
        home=home,
        install_args=("--ci", "--toolchain", f"git={wrapper}"),
    )
    spec = _spec_file(tmp_path)
    hook_pid_file = tmp_path / "hook-child.pid"
    hook = repo.common / "hooks" / "post-checkout"
    hook.parent.mkdir(parents=True, exist_ok=True)
    hook.write_text(
        f"""#!/usr/bin/env python3
import os, sys, time
ws_dir = sys.argv[1]
pid = os.fork()
if pid == 0:
    os.setsid()
    dn = os.open("/dev/null", os.O_RDWR)
    for fd in (0, 1, 2):
        os.dup2(dn, fd)
    if dn > 2:
        os.close(dn)
    with open({str(hook_pid_file)!r}, "w") as f:
        f.write(str(os.getpid()))
        f.flush()
    time.sleep(5.0)
    os.makedirs(ws_dir, exist_ok=True)
    with open(os.path.join(ws_dir, "recreated.txt"), "w") as f:
        f.write("ghost\\n")
    os._exit(0)
""",
        encoding="utf-8",
    )
    os.chmod(hook, 0o755)

    with harness.scope_root_ctx(binary=seam_af, state_root=state, home=home):
        req = _req_id()
        fault_log = tmp_path / "fault.log"
        p = harness.popen_af_env(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(spec),
                "--request-id",
                req,
                "--origin",
                "card:hook-kill",
            ],
            env=_with_outer_disable({"AF_TEST_FAULT": "start.worktree:hang", "AF_TEST_FAULT_LOG": str(fault_log)}),
            cwd=repo.path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        hook_pid: int | None = None
        try:
            req_line = _wait_requested_line(p)
            run_id = req_line["run"]
            if "start_scope" not in os.environ.get("AF_TEST_DISABLE", "").split(","):
                harness.wait_fault(fault_log, "start.scope_joined", timeout=30.0)
            harness.wait_fault(fault_log, "start.worktree", timeout=30.0)

            pid_deadline = time.monotonic() + 5.0
            while not hook_pid_file.is_file() or not hook_pid_file.read_text().strip():
                assert time.monotonic() < pid_deadline, "post-checkout hook child did not record pid"
                time.sleep(0.02)
            hook_pid = int(hook_pid_file.read_text().strip())
            assert harness._proc_state(hook_pid) not in (None, "Z"), f"hook child {hook_pid} not alive before abort"

            # Abort WITHOUT waking (SIGCONT) the stopped starter!
            ab = harness.run_af_env(
                ["abort", "--request", req],
                env=_with_outer_disable({"AF_TEST_LOCK_DEADLINE_S": "2"}),
                cwd=repo.path,
                binary=seam_af,
                state_root=state,
                home=home,
                timeout=30.0,
            )
            assert ab.returncode == 0, ab.stdout + ab.stderr
            p.wait(timeout=10)
            ok_p1a, why_p1a = harness.p1a_members_dead([p.pid, hook_pid])
            assert ok_p1a, why_p1a
            assert not _journal_path(repo.common, run_id).exists()
            assert not any((state / "worktrees").rglob(f"int-{run_id}"))
            branches = harness.run_git(repo.path, "branch", "--list", f"int-{run_id}").stdout.strip()
            assert not branches, f"branch still exists: {branches}"

            board = harness.run_af_env(["status", "--board"], cwd=repo.path, binary=seam_af, state_root=state, home=home)
            assert board.returncode == 0, board.stdout + board.stderr
            req_rows = [r for r in json.loads(board.stdout).get("requests", []) if r.get("request_id") == req]
            assert len(req_rows) == 1 and req_rows[0]["cleanup"]["pending"] == [], req_rows

            # Confirm worktree does NOT reappear for 60s (M0.md §4 K7).
            watch_end = time.monotonic() + 60.0
            while time.monotonic() < watch_end:
                assert not any((state / "worktrees").rglob(f"int-{run_id}")), "worktree reappeared!"
                time.sleep(1.0)
        finally:
            _kill_pid(hook_pid)
            _cleanup_proc(p)


def test_starter_does_not_self_rollback_on_tombstone(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)
    spec = _spec_file(tmp_path)

    with harness.scope_root_ctx(binary=seam_af, state_root=state, home=home, repo=repo):
        req = _req_id()
        fault_log = tmp_path / "fault.log"
        p = harness.popen_af_env(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(spec),
                "--request-id",
                req,
                "--origin",
                "card:noself",
            ],
            env=_with_outer_disable({"AF_TEST_FAULT": "start.worktree:hang", "AF_TEST_FAULT_LOG": str(fault_log)}),
            cwd=repo.path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        try:
            req_line = _wait_requested_line(p)
            run_id = req_line["run"]
            harness.wait_fault(fault_log, "start.worktree", timeout=30.0)

            ab = harness.run_af_env(
                ["abort", "--request", req],
                env={"AF_TEST_FAULT": "abort.tombstoned:kill"},
                cwd=repo.path,
                binary=seam_af,
                state_root=state,
                home=home,
            )
            assert ab.returncode != 0

            # Resume starter -> sees tombstone in step 7 -> exits 2 WITHOUT self-rollback!
            os.kill(p.pid, signal.SIGCONT)
            out, err = p.communicate(timeout=30.0)
            assert p.returncode == 2, f"expected 2, got {p.returncode}: {out}{err}"
            assert _journal_path(repo.common, run_id).is_file(), "starter must NOT self-rollback journal on tombstone!"
            assert any((state / "worktrees").rglob(f"int-{run_id}")), "starter must NOT self-rollback worktree on tombstone!"
        finally:
            _cleanup_proc(p)

        # Out-of-scope af verb cleans up both worktree and journal within 30s.
        other = harness.start_run(
            repo,
            request_id=_req_id(),
            origin="card:noself-sweep",
            spec=spec,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        assert other.run_id
        deadline = time.monotonic() + 30.0
        while time.monotonic() < deadline:
            if not _journal_path(repo.common, run_id).exists() and not any(
                (state / "worktrees").rglob(f"int-{run_id}")
            ):
                break
            time.sleep(0.1)
        assert not _journal_path(repo.common, run_id).exists()
        assert not any((state / "worktrees").rglob(f"int-{run_id}"))


def test_second_start_same_origin_while_run_live(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)
    spec = _spec_file(tmp_path)

    run1 = harness.start_run(
        repo,
        request_id=_req_id(),
        origin="card:live1",
        spec=spec,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    ctl_path = repo.common / "agent-flow" / "control.jsonl"
    ctl_before = ctl_path.read_bytes()

    dup = harness.run_af_env(
        [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--spec",
            str(spec),
            "--request-id",
            _req_id(),
            "--origin",
            "card:live1",
        ],
        env=_with_outer_disable(),
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    assert dup.returncode == 2, f"expected 2 (conflict_state), got {dup.returncode}: {dup.stdout}{dup.stderr}"
    assert "conflict_state" in dup.stdout
    assert _first_stderr_line(dup.stderr).startswith("af: conflict_state:"), dup.stderr
    assert ctl_path.read_bytes() == ctl_before, "control.jsonl must not change on conflict_state"

    board = harness.run_af_env(["status", "--board"], cwd=repo.path, binary=seam_af, state_root=state, home=home)
    assert board.returncode == 0, board.stdout + board.stderr
    cards = [c for c in json.loads(board.stdout).get("cards", []) if c.get("origin") == "card:live1"]
    assert len(cards) == 1, cards

    # Cancel live run via `af abort --origin` (not `--run`, #83 #15).
    ab = harness.run_af_env(
        ["abort", "--origin", "card:live1"],
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    assert ab.returncode == 0, ab.stdout + ab.stderr

    run2 = harness.start_run(
        repo,
        request_id=_req_id(),
        origin="card:live1",
        spec=spec,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    assert run2.run_id != run1.run_id

    # After second run starts for the same origin, cards[] must still contain exactly one card for it,
    # and read-only status --board MUST NOT create requests.guard.lock (#125 #8).
    guard_lock = repo.common / "agent-flow" / "requests.guard.lock"
    assert not guard_lock.exists()
    board2 = harness.run_af_env(["status", "--board"], cwd=repo.path, binary=seam_af, state_root=state, home=home)
    assert board2.returncode == 0, board2.stdout + board2.stderr
    assert not guard_lock.exists(), "read-only status --board must not create requests.guard.lock!"
    cards2 = [c for c in json.loads(board2.stdout).get("cards", []) if c.get("origin") == "card:live1"]
    assert len(cards2) == 1 and cards2[0]["run"] == run2.run_id, cards2

    # Abort run2, then start a legacy `--origin`-only run (no --request-id) for card:live1.
    # A subsequent `--request-id` start for card:live1 MUST still detect the live legacy run (#124 M1, #125 M5).
    ab2 = harness.run_af_env(["abort", "--origin", "card:live1"], cwd=repo.path, binary=seam_af, state_root=state, home=home)
    assert ab2.returncode == 0, ab2.stdout + ab2.stderr
    leg = harness.run_af_env(
        ["start", "--composition", harness.DEFAULT_COMPOSITION, "--spec", str(spec), "--origin", "card:live1"],
        env=_with_outer_disable(),
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    assert leg.returncode == 0, leg.stdout + leg.stderr
    dup_after_leg = harness.run_af_env(
        [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--spec",
            str(spec),
            "--request-id",
            _req_id(),
            "--origin",
            "card:live1",
        ],
        env=_with_outer_disable(),
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    assert dup_after_leg.returncode == 2 and "conflict_state" in dup_after_leg.stdout, (
        f"expected conflict_state against legacy --origin run, got rc={dup_after_leg.returncode}: {dup_after_leg.stdout}{dup_after_leg.stderr}"
    )


def test_secret_shaped_arg_is_not_recorded(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    spec = _spec_file(tmp_path)
    ctl_path = repo.common / "agent-flow" / "control.jsonl"

    # Seed one valid request so control.jsonl exists and we can verify byte-for-byte immutability.
    seed = harness.start_run(
        repo,
        request_id=_req_id(),
        origin="card:seed-ok",
        spec=spec,
        binary=af,
        state_root=state,
        home=home,
    )
    assert seed.run_id
    before = ctl_path.read_bytes()

    r_title = harness.run_af_env(
        [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--spec",
            str(spec),
            "--request-id",
            _req_id(),
            "--origin",
            "card:sec1",
            "--title",
            f"leak {FAKE_SECRET_TOKEN}",
        ],
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert r_title.returncode == 2, f"expected 2, got {r_title.returncode}: {r_title.stdout}{r_title.stderr}"
    assert _first_stderr_line(r_title.stderr).startswith("af: secret_shaped:"), r_title.stderr
    assert ctl_path.read_bytes() == before, "control.jsonl bytes changed on secret --title!"

    r_reason = harness.run_af_env(
        [
            "start",
            "--flow",
            "core-stage1@1",
            "--reason",
            f"token {FAKE_SECRET_TOKEN}",
            "--spec",
            str(spec),
            "--request-id",
            _req_id(),
            "--origin",
            "card:sec2",
        ],
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert r_reason.returncode == 2, f"expected 2, got {r_reason.returncode}: {r_reason.stdout}{r_reason.stderr}"
    assert _first_stderr_line(r_reason.stderr).startswith("af: secret_shaped:"), r_reason.stderr
    assert ctl_path.read_bytes() == before, "control.jsonl bytes changed on secret --reason!"

    # Step 0 must also reject bad --flow and empty --origin before touching control.jsonl (#83 #10, #85 #3).
    r_bad_flow = harness.run_af_env(
        [
            "start",
            "--flow",
            "nonexistent-flow@99",
            "--reason",
            "valid reason text",
            "--spec",
            str(spec),
            "--request-id",
            _req_id(),
            "--origin",
            "card:badflow",
        ],
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert r_bad_flow.returncode == 2, r_bad_flow.stdout + r_bad_flow.stderr
    assert ctl_path.read_bytes() == before, "control.jsonl bytes changed on invalid --flow!"

    r_empty_origin = harness.run_af_env(
        [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--spec",
            str(spec),
            "--request-id",
            _req_id(),
            "--origin",
            "",
        ],
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert r_empty_origin.returncode == 2, r_empty_origin.stdout + r_empty_origin.stderr
    assert _first_stderr_line(r_empty_origin.stderr).startswith("af: invalid_origin:"), r_empty_origin.stderr
    assert ctl_path.read_bytes() == before, "control.jsonl bytes changed on empty --origin!"

    route_file = tmp_path / "secret-route.json"
    route_file.write_text(
        json.dumps({
            "schema": 1,
            "choice": "core-stage1@1",
            "considered": [],
            "reason": f"leak {FAKE_SECRET_TOKEN}",
            "supersedes": None,
        }),
        encoding="utf-8",
    )
    r_route = harness.run_af_env(
        [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--route",
            str(route_file),
            "--spec",
            str(spec),
            "--request-id",
            _req_id(),
            "--origin",
            "card:sec-route",
        ],
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert r_route.returncode == 2, r_route.stdout + r_route.stderr
    assert _first_stderr_line(r_route.stderr).startswith("af: secret_shaped:"), r_route.stderr
    assert ctl_path.read_bytes() == before, "control.jsonl bytes changed on secret --route reason!"


def test_concurrent_request_scopes_isolated(tmp_path: Path):
    """Design Change #62 (M0.md §4 K7, Model 3 S6): two requests with identical 35-char prefix
    must get isolated start-<request_id> scopes; cancelling R2 must NOT kill R1 or its descendants.
    Fails when AF_TEST_DISABLE=start_scope_unique."""
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    real_git = shutil.which("git") or "/usr/bin/git"
    wrapper = _write_hook_git_wrapper(tmp_path / "git-wrapper.sh", real_git)
    repo = harness.new_repo(
        tmp_path / "repo",
        binary=seam_af,
        state_root=state,
        home=home,
        install_args=("--ci", "--toolchain", f"git={wrapper}"),
    )
    spec = _spec_file(tmp_path)

    hook_pid_file = tmp_path / "r1-hook.pid"
    hook_file = repo.common / "hooks" / "post-checkout"
    hook_file.parent.mkdir(parents=True, exist_ok=True)
    hook_file.write_text(
        f"""#!/bin/sh
setsid sh -c 'echo $$ > "{hook_pid_file}"; exec sleep 60' </dev/null >/dev/null 2>&1 &
exit 0
""",
        encoding="utf-8",
    )
    hook_file.chmod(0o755)

    # Identical first 35 chars (same 16ms UUIDv7 window), differing only in char 36!
    r1 = "0196f3a0-1111-7222-8333-444444444441"
    r2 = "0196f3a0-1111-7222-8333-444444444442"
    assert r1[:35] == r2[:35] and r1 != r2

    with harness.scope_root_ctx(binary=seam_af, state_root=state, home=home, repo=repo) as scope_root:
        flog1 = tmp_path / "r1.fault.log"
        flog2 = tmp_path / "r2.fault.log"
        p1 = harness.popen_af_env(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(spec),
                "--request-id",
                r1,
                "--origin",
                "card:iso1",
            ],
            env=_with_outer_disable({"AF_TEST_FAULT": "start.worktree:hang", "AF_TEST_FAULT_LOG": str(flog1)}),
            cwd=repo.path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        p2: subprocess.Popen[str] | None = None
        hook_pid: int | None = None
        try:
            req1_line = _wait_requested_line(p1)
            harness.wait_fault(flog1, "start.scope_joined", timeout=30.0)
            harness.wait_fault(flog1, "start.worktree", timeout=30.0)

            deadline = time.monotonic() + 10.0
            while time.monotonic() < deadline and not hook_pid_file.is_file():
                time.sleep(0.05)
            assert hook_pid_file.is_file(), "R1 post-checkout hook did not spawn setsid child"
            hook_pid = int(hook_pid_file.read_text(encoding="utf-8").strip())
            assert harness._proc_state(hook_pid) not in (None, "Z"), (
                f"R1 hook descendant {hook_pid} not alive before aborting R2"
            )

            if "start_scope_unique" not in os.environ.get("AF_TEST_DISABLE", "").split(","):
                assert (scope_root / f"start-{r1}").is_dir(), "expected full 36-char UUID start scope dir"

            # Register R2 concurrently and pause it before start scope join; then abort R2.
            p2 = harness.popen_af_env(
                [
                    "start",
                    "--composition",
                    harness.DEFAULT_COMPOSITION,
                    "--spec",
                    str(spec),
                    "--request-id",
                    r2,
                    "--origin",
                    "card:iso2",
                ],
                env=_with_outer_disable({"AF_TEST_FAULT": "start.requested:hang", "AF_TEST_FAULT_LOG": str(flog2)}),
                cwd=repo.path,
                binary=seam_af,
                state_root=state,
                home=home,
            )
            _wait_requested_line(p2)
            harness.wait_fault(flog2, "start.requested", timeout=30.0)

            ab2 = harness.run_af_env(
                ["abort", "--request", r2],
                env=_with_outer_disable(),
                cwd=repo.path,
                binary=seam_af,
                state_root=state,
                home=home,
                timeout=30.0,
            )
            assert ab2.returncode == 0, ab2.stdout + ab2.stderr

            # S6: aborting R2 MUST NOT kill R1's starter or its setsid hook descendant!
            time.sleep(0.3)
            assert p1.poll() is None, f"R1 starter was killed when aborting R2 (rc={p1.returncode})!"
            assert harness._proc_state(hook_pid) not in (None, "Z"), (
                f"R1 hook descendant {hook_pid} was killed or zombie after aborting R2 "
                f"(state={harness._proc_state(hook_pid)!r})!"
            )

            # Resume R1 -> commits cleanly; resume R2 -> sees tombstone (rc 2).
            os.kill(p1.pid, signal.SIGCONT)
            out1, err1 = p1.communicate(timeout=30.0)
            assert p1.returncode == 0, out1 + err1
            assert req1_line["run"] in _run_dirs(repo.common)

            os.kill(p2.pid, signal.SIGCONT)
            out2, err2 = p2.communicate(timeout=30.0)
            assert p2.returncode == 2, out2 + err2
            assert _first_stderr_line(err2).startswith("af: start_cancelled:"), err2
        finally:
            if hook_pid is not None and hook_pid > 1:
                try:
                    os.killpg(hook_pid, signal.SIGKILL)
                except OSError:
                    _kill_pid(hook_pid)
            _cleanup_proc(p1)
            if p2 is not None:
                _cleanup_proc(p2)


def test_request_id_requires_valid_uuid(tmp_path: Path):
    """Design Change #62 (CONTRACTS.md §3.4 step 0): non-RFC-9562 36-char UUIDs are rejected
    immediately with rc 2 and zero bytes written to control.jsonl."""
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    spec = _spec_file(tmp_path)
    ctl_path = repo.common / "agent-flow" / "control.jsonl"
    assert not ctl_path.exists()

    invalid_ids = [
        "0196f3a0-111",  # truncated 12-char prefix
        "not-a-uuid",
        "../escape-uuid",
        "0196f3a0-1111-7222-8333-44444444444",  # 35 chars
        "0196f3a0-1111-7222-8333-44444444444g",  # non-hex char
        "",  # empty
    ]
    for bad in invalid_ids:
        res = harness.run_af_env(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(spec),
                "--request-id",
                bad,
                "--origin",
                "card:baduuid",
            ],
            cwd=repo.path,
            binary=af,
            state_root=state,
            home=home,
        )
        assert res.returncode == 2, f"bad id {bad!r} got rc {res.returncode}: {res.stdout}{res.stderr}"
        assert _first_stderr_line(res.stderr).startswith("af: invalid_request_id:"), res.stderr
        assert not ctl_path.exists(), f"control.jsonl was created for invalid request_id {bad!r}"

    # Verify `holder.pidfd_opened:fail` aborts holder kill cleanly without killing the starter (#83 #15).
    seam_af = harness.seam_af_bin()
    state_s = tmp_path / "state-seam"
    home_s = tmp_path / "home-seam"
    repo_s = harness.new_repo(tmp_path / "repo-seam", binary=seam_af, state_root=state_s, home=home_s)
    req = _req_id()
    flog = tmp_path / "pidfd.log"
    p = harness.popen_af_env(
        [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--spec",
            str(spec),
            "--request-id",
            req,
            "--origin",
            "card:pidfd1",
        ],
        env={"AF_TEST_FAULT": "start.worktree:hang", "AF_TEST_FAULT_LOG": str(flog)},
        cwd=repo_s.path,
        binary=seam_af,
        state_root=state_s,
        home=home_s,
    )
    try:
        _wait_requested_line(p)
        harness.wait_fault(flog, "start.worktree", timeout=30.0)
        ab_fail = harness.run_af_env(
            ["abort", "--request", req, "--budget", "4"],
            env={
                "AF_TEST_LOCK_DEADLINE_S": "1",
                "AF_TEST_FAULT": "holder.pidfd_opened:fail",
                "AF_TEST_FAULT_LOG": str(flog),
                "AF_TEST_DISABLE": "guard,timer,sup_watch",
            },
            cwd=repo_s.path,
            binary=seam_af,
            state_root=state_s,
            home=home_s,
            timeout=20.0,
        )
        harness.wait_fault(flog, "holder.pidfd_opened", timeout=10.0)
        assert ab_fail.returncode == 4, (
            f"expected 4 when pidfd kill aborted, got {ab_fail.returncode}: {ab_fail.stdout}{ab_fail.stderr}"
        )
        assert p.poll() is None, "starter must NOT be killed when holder.pidfd_opened:fail triggers!"
    finally:
        _cleanup_proc(p)

    # Verify uppercase RFC 9562 UUID canonicalization to lowercase (#114 #9).
    req_upper = _req_id().upper()
    assert req_upper != req_upper.lower()
    r_up = harness.start_run(
        repo,
        request_id=req_upper,
        origin="card:upper-uuid",
        spec=spec,
        binary=af,
        state_root=state,
        home=home,
    )
    up_recs = [
        r for r in _control_records(repo.common)
        if r["type"] == "start.requested" and r["payload"]["run"] == r_up.run_id
    ]
    assert len(up_recs) == 1 and up_recs[0]["payload"]["request_id"] == req_upper.lower(), up_recs
    ab_up = harness.run_af_env(
        ["abort", "--request", req_upper],
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert ab_up.returncode == 0, ab_up.stdout + ab_up.stderr

    # Verify fail-closed on a REAL populated start-<id> (populated == 1 via setsid hook descendant
    # surviving -pgid fallback when AF_TEST_DISABLE=cgroup_kill per §13) AND pre-genesis abort --run S5
    # (#113 #3, #114 #1/#12, #124 #3).
    req_fc = _req_id()
    state_fc = tmp_path / "state-fc"
    real_git = shutil.which("git") or "/usr/bin/git"
    wrapper_fc = _write_hook_git_wrapper(tmp_path / "git-wrapper-fc.sh", real_git)
    repo_fc = harness.new_repo(
        tmp_path / "repo-fc",
        binary=seam_af,
        state_root=state_fc,
        home=home_s,
        install_args=("--ci", "--toolchain", f"git={wrapper_fc}"),
    )
    fc_hook_pid_file = tmp_path / "fc-hook.pid"
    fc_hook = repo_fc.common / "hooks" / "post-checkout"
    fc_hook.parent.mkdir(parents=True, exist_ok=True)
    fc_hook.write_text(
        f"""#!/bin/sh
setsid sh -c 'echo $$ > "{fc_hook_pid_file}"; exec sleep 60' </dev/null >/dev/null 2>&1 &
exit 0
""",
        encoding="utf-8",
    )
    fc_hook.chmod(0o755)
    flog_fc = tmp_path / "fc-populated.log"
    with harness.scope_root_ctx(binary=seam_af, state_root=state_fc, home=home_s) as fc_scope_root:
        p_fc = harness.popen_af_env(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--spec",
                str(spec),
                "--request-id",
                req_fc,
                "--origin",
                "card:fcscope",
            ],
            env={"AF_TEST_FAULT": "start.worktree:hang", "AF_TEST_FAULT_LOG": str(flog_fc)},
            cwd=repo_fc.path,
            binary=seam_af,
            state_root=state_fc,
            home=home_s,
        )
        fc_hook_pid: int | None = None
        try:
            fc_line = _wait_requested_line(p_fc)
            fc_run = fc_line["run"]
            harness.wait_fault(flog_fc, "start.scope_joined", timeout=30.0)
            harness.wait_fault(flog_fc, "start.worktree", timeout=30.0)
            dl_hk = time.monotonic() + 10.0
            while time.monotonic() < dl_hk and not fc_hook_pid_file.is_file():
                time.sleep(0.05)
            assert fc_hook_pid_file.is_file(), "fc post-checkout hook did not spawn setsid child"
            fc_hook_pid = int(fc_hook_pid_file.read_text(encoding="utf-8").strip())
            assert _journal_path(repo_fc.common, fc_run).is_file()
            start_cg = fc_scope_root / f"start-{req_fc}"
            assert start_cg.is_dir(), f"expected live start scope {start_cg}"
            assert "populated 1" in (start_cg / "cgroup.events").read_text(encoding="utf-8")

            # With cgroup_kill disabled (falls back to -pgid on starter only), setsid descendant stays
            # alive so start-<id> remains populated == 1 -> abort --request MUST fail closed (rc 4)
            # and MUST NOT roll back the start journal!
            ab_blocked = harness.run_af_env(
                ["abort", "--request", req_fc, "--budget", "3"],
                env={"AF_TEST_DISABLE": "cgroup_kill,guard,timer,sup_watch"},
                cwd=repo_fc.path,
                binary=seam_af,
                state_root=state_fc,
                home=home_s,
                timeout=20.0,
            )
            assert ab_blocked.returncode == 4, ab_blocked.stdout + ab_blocked.stderr
            body_blocked = json.loads(ab_blocked.stdout.strip())
            assert "start_scope" in body_blocked.get("pending", []), body_blocked
            assert _journal_path(repo_fc.common, fc_run).is_file(), (
                "rollback_request MUST NOT run while start-<id> has populated == 1!"
            )

            # Pre-genesis `abort --run <fc_run>` MUST delegate to `abort --request` and obey S5 too (#114 #1).
            ab_run_blocked = harness.run_af_env(
                ["abort", "--run", fc_run, "--budget", "3"],
                env={"AF_TEST_DISABLE": "cgroup_kill,guard,timer,sup_watch"},
                cwd=repo_fc.path,
                binary=seam_af,
                state_root=state_fc,
                home=home_s,
                timeout=20.0,
            )
            assert ab_run_blocked.returncode == 4, ab_run_blocked.stdout + ab_run_blocked.stderr
            assert _journal_path(repo_fc.common, fc_run).is_file(), (
                "pre-genesis abort --run MUST NOT bypass S5 start_scope check!"
            )

            # With cgroup_kill enabled, abort --request kills the entire start-<id> (incl. setsid child),
            # proves populated == 0, and cleans up!
            ab_ok = harness.run_af_env(
                ["abort", "--request", req_fc],
                cwd=repo_fc.path,
                binary=seam_af,
                state_root=state_fc,
                home=home_s,
                timeout=30.0,
            )
            assert ab_ok.returncode == 0, ab_ok.stdout + ab_ok.stderr
            p_fc.wait(timeout=10.0)
            assert not _journal_path(repo_fc.common, fc_run).exists()
        finally:
            if fc_hook_pid is not None and fc_hook_pid > 1:
                try:
                    os.killpg(fc_hook_pid, signal.SIGKILL)
                except OSError:
                    _kill_pid(fc_hook_pid)
            _cleanup_proc(p_fc)
