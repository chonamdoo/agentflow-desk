"""K20 acceptance tests (r2): af status --board, card_state, afx, af tools resolve, af publish, relay & doctor.

Covers all 15 required tests from SPEC/M0.md §4 K20 (including Design Change #62 and 7th-edition
test_abort_and_reconcile_work_without_kit) and CONTRACTS.md §3.7, §3.8, §3.10, §6.3, §6.6, §8, §11, §14,
exercising real K3 `af scope exec` / `af work` / `af reconcile` end-to-end.
Zero skip/xfail; P6 pure (no direct writes to ledger, intent, or cgroup files).
"""

from __future__ import annotations

import hashlib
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

TESTS_ROOT = Path(__file__).resolve().parent.parent
if str(TESTS_ROOT) not in sys.path:
    sys.path.insert(0, str(TESTS_ROOT))

from afdesk import harness, session_driver  # noqa: E402

REPO_ROOT = TESTS_ROOT.parent


def _req_id() -> str:
    return str(uuid.uuid4())


def _with_outer_disable(env: dict | None = None) -> dict:
    out = dict(env or {})
    if "AF_TEST_DISABLE" not in out and os.environ.get("AF_TEST_DISABLE"):
        out["AF_TEST_DISABLE"] = os.environ["AF_TEST_DISABLE"]
    return out


def _spec_file(base: Path) -> Path:
    p = base / "spec.md"
    if not p.exists():
        p.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    return p


def _new_done_capable_repo(
    repo_dir: Path,
    *,
    binary: Path,
    state_root: Path,
    home: Path,
) -> harness.RepoContext:
    fixtures = harness.write_fixture_reviewers(repo_dir.parent / "fixture-bin", {})
    files = {
        "gate.py": harness.PASS_GATE_SCRIPT,
        ".agent-flow/profiles/fixture.yaml": harness.FIXTURE_PROFILE_YAML,
    }
    install_args = (
        "--ci",
        "--toolchain",
        f"claude={fixtures['claude']}",
        "--toolchain",
        f"codex={fixtures['codex']}",
    )
    return harness.new_repo(
        repo_dir,
        files=files,
        binary=binary,
        state_root=state_root,
        home=home,
        install_args=install_args,
    )


def _sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _first_stderr_line(stderr: str) -> str:
    for line in stderr.splitlines():
        if line.strip():
            return line.strip()
    return ""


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
                raise AssertionError(f"start exited {proc.returncode} before requested line")
            continue
        chunk = os.read(fd, 4096)
        if not chunk:
            if proc.poll() is not None:
                raise AssertionError(f"start exited {proc.returncode} before requested line")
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


def _wait_proc_state(pid: int, states: tuple[str, ...], timeout: float = 10.0) -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            stat = Path(f"/proc/{pid}/stat").read_text(encoding="utf-8")
            close = stat.rfind(")")
            st = stat[close + 1 :].lstrip().split()[0]
            if st in states:
                return
        except OSError:
            return
        time.sleep(0.02)
    raise AssertionError(f"pid {pid} did not reach state in {states}")


def _wait_board_condition(
    repo: harness.RepoContext,
    predicate,
    *,
    run_id: str | None = None,
    binary: Path | None = None,
    state_root: Path | None = None,
    home: Path | None = None,
    timeout: float = 15.0,
) -> dict:
    deadline = time.monotonic() + timeout
    last = None
    while time.monotonic() < deadline:
        last = _board(
            repo,
            run_id=run_id,
            binary=binary,
            state_root=state_root,
            home=home,
        )
        if predicate(last):
            return last
        time.sleep(0.05)
    raise AssertionError(f"board condition not met within {timeout}s; last={last}")


def _board(
    repo: harness.RepoContext,
    *,
    run_id: str | None = None,
    binary: Path | None = None,
    state_root: Path | None = None,
    home: Path | None = None,
    env: dict | None = None,
) -> dict:
    args = ["status", "--board"]
    if run_id is not None:
        args.extend(["--run", run_id])
    res = harness.run_af_env(
        args,
        env=env,
        cwd=repo.path,
        binary=binary or repo.binary,
        state_root=state_root or repo.state_root,
        home=home or repo.home,
    )
    assert res.returncode == 0, f"status --board rc={res.returncode}: {res.stdout}{res.stderr}"
    lines = [ln for ln in res.stdout.splitlines() if ln.strip()]
    assert len(lines) == 1, f"expected single JSON line on stdout, got {len(lines)}: {res.stdout!r}"
    return json.loads(lines[0])


def _control_records(common: Path) -> list[dict]:
    path = common / "agent-flow" / "control.jsonl"
    if not path.is_file():
        return []
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


def _spawn_scoped_worker(
    repo: harness.RepoContext,
    run_id: str,
    worker_args: list[str],
    *,
    binary: Path,
    state_root: Path,
    home: Path,
    env: dict | None = None,
) -> subprocess.Popen[str]:
    worker_script = TESTS_ROOT / "afdesk" / "fake_worker.py"
    return harness.popen_af_env(
        [
            "scope",
            "exec",
            "--run",
            run_id,
            "--role",
            "worker",
            "--task",
            "t1",
            "--attempt",
            "1",
            "--stdio",
            "pipe",
            "--",
            sys.executable,
            str(worker_script),
            *worker_args,
        ],
        env=env,
        cwd=repo.path,
        binary=binary,
        state_root=state_root,
        home=home,
    )


# ---------------------------------------------------------------------------
# 1. test_board_is_one_json_object
# ---------------------------------------------------------------------------
def test_board_is_one_json_object(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    spec = _spec_file(tmp_path)

    r1 = harness.start_run(repo, request_id=_req_id(), origin="card:b1", spec=spec, binary=af, state_root=state, home=home)
    r2 = harness.start_run(repo, request_id=_req_id(), origin="card:b2", spec=spec, binary=af, state_root=state, home=home)
    ab2 = harness.run_af_env(["abort", "--run", r2.run_id], cwd=repo.path, binary=af, state_root=state, home=home)
    assert ab2.returncode == 0, ab2.stdout + ab2.stderr

    full = _board(repo)
    assert full["schema"] == "af-board/1"
    for key in ("runs", "requests", "prs", "scope", "self"):
        assert key in full, f"missing top-level key {key}: {full}"
    assert len(full["runs"]) == 2
    assert isinstance(full["self"]["exe"], str) and full["self"]["exe"]
    assert len(full["self"]["sha256"]) == 64
    assert isinstance(full["self"]["version"], str) and full["self"]["version"]

    # --run <id> returns exactly 1 run in `runs[]`, while preserving sibling card state in `cards[]`!
    one = _board(repo, run_id=r1.run_id)
    assert one["schema"] == "af-board/1"
    assert len(one["runs"]) == 1
    assert one["runs"][0]["run"] == r1.run_id
    card_b2 = next(c for c in one["cards"] if c["origin"] == "card:b2")
    assert card_b2["card_state"] == "CANCELLED", f"sibling card state corrupted by --run filter: {card_b2}"
    for field in (
        "run",
        "desired",
        "intent_pending",
        "origin",
        "request_id",
        "attempt",
        "waiting_on",
        "scope",
        "cleanup",
        "lock",
        "card_state",
    ):
        assert field in one["runs"][0], f"missing run field {field}: {one['runs'][0]}"
    assert one["runs"][0]["lock"]["held"] is False

    # Strictly read-only: guard lock must not be created, and removing repo-id must not recreate it.
    assert not (repo.common / "agent-flow" / "requests.guard.lock").exists()
    repo_id_file = repo.common / "agent-flow" / "repo-id"
    if repo_id_file.exists():
        repo_id_file.unlink()
    _ = _board(repo)
    assert not repo_id_file.exists(), "status --board must NEVER recreate repo-id (repoid::read only)!"

    # Must NEVER create a non-existent AGENT_FLOW_STATE_ROOT when invoked directly.
    never_state = tmp_path / "never-created-state"
    assert not never_state.exists()
    raw_env = dict(os.environ)
    raw_env["AGENT_FLOW_STATE_ROOT"] = str(never_state)
    raw_env["HOME"] = str(home)
    ro_res = subprocess.run(
        [str(af), "status", "--board"],
        cwd=str(repo.path),
        env=raw_env,
        capture_output=True,
        text=True,
    )
    assert ro_res.returncode == 0, ro_res.stdout + ro_res.stderr
    assert not never_state.exists(), "status --board must NEVER create AGENT_FLOW_STATE_ROOT!"


# ---------------------------------------------------------------------------
# 2. test_old_status_unchanged
# ---------------------------------------------------------------------------
def test_old_status_unchanged(tmp_path: Path):
    new_af = harness.default_af_bin()
    old_af = harness.old_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=old_af, state_root=state, home=home)
    run = harness.start_run(repo, binary=old_af, state_root=state, home=home)

    # Remove kit so BOTH old_af and new_af execute their own `status` code directly against the
    # exact same live run ledger without reinstalling (same generation, zero mutation).
    # Align to the start of a wall-clock second so both ~20ms calls execute in the exact same
    # wall second and produce 100% verbatim byte-for-byte identical output with ZERO normalization.
    shutil.rmtree(repo.common / "agent-flow" / "kit")
    now = time.time()
    time.sleep(max(0.0, 1.02 - (now % 1.0)))

    raw_env = dict(os.environ)
    raw_env["AGENT_FLOW_STATE_ROOT"] = str(state)
    raw_env["HOME"] = str(home)
    old_st = subprocess.run(
        [str(old_af), "status", "--run", run.run_id],
        cwd=str(repo.path),
        env=raw_env,
        capture_output=True,
    )
    new_st = subprocess.run(
        [str(new_af), "status", "--run", run.run_id],
        cwd=str(repo.path),
        env=raw_env,
        capture_output=True,
    )
    assert old_st.returncode == 0, old_st.stdout + old_st.stderr
    assert new_st.returncode == 0, new_st.stdout + new_st.stderr
    assert new_st.stdout == old_st.stdout, (
        f"af status (without --board) raw bytes changed!\nOLD:\n{old_st.stdout!r}\nNEW:\n{new_st.stdout!r}"
    )


# ---------------------------------------------------------------------------
# 3. test_card_state_table
# ---------------------------------------------------------------------------
def test_card_state_table(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = _new_done_capable_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)
    spec = _spec_file(tmp_path)

    with harness.scope_root_ctx(binary=seam_af, state_root=state, home=home, repo=repo):
        # 1. IDLE (started live run with no active worker leaf).
        r1 = harness.start_run(
            repo,
            profile="fixture",
            request_id=_req_id(),
            origin="card:cs1",
            spec=spec,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        b_idle = _board(repo, run_id=r1.run_id)
        assert b_idle["runs"][0]["card_state"] == "IDLE", b_idle["runs"][0]

        # 2. WORKING (real K3 scoped worker running in leaf; disable sup_watch so ABORTING stays observable).
        wproc = _spawn_scoped_worker(
            repo,
            r1.run_id,
            ["--silent", "--exit-after", "30"],
            binary=seam_af,
            state_root=state,
            home=home,
            env={"AF_TEST_DISABLE": "sup_watch"},
        )
        try:
            b_work = _wait_board_condition(
                repo,
                lambda b: b["runs"][0]["card_state"] == "WORKING",
                run_id=r1.run_id,
                binary=seam_af,
                state_root=state,
                home=home,
            )
            assert b_work["runs"][0]["card_state"] == "WORKING"

            # 3. ABORTING (abort.intent published, not converged yet — strict assertion).
            ab_kill = harness.run_af_env(
                ["abort", "--run", r1.run_id],
                env={"AF_TEST_FAULT": "abort.intent_written:kill", "AF_TEST_DISABLE": "guard,timer"},
                cwd=repo.path,
                binary=seam_af,
                state_root=state,
                home=home,
            )
            assert ab_kill.returncode != 0
            b_ab = _board(repo, run_id=r1.run_id, binary=seam_af, state_root=state, home=home)
            assert b_ab["runs"][0]["card_state"] == "ABORTING", b_ab["runs"][0]
        finally:
            _cleanup_proc(wproc)

        ab_fin = harness.run_af_env(
            ["abort", "--run", r1.run_id],
            cwd=repo.path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        assert ab_fin.returncode == 0, ab_fin.stdout + ab_fin.stderr
        b_canc = _board(repo, run_id=r1.run_id, binary=seam_af, state_root=state, home=home)
        assert b_canc["runs"][0]["card_state"] == "CANCELLED", b_canc["runs"][0]

        # 4. QUEUED (pre-genesis request hung right after start.requested).
        req_q = _req_id()
        flog = tmp_path / "q.log"
        pq = harness.popen_af_env(
            [
                "start",
                "--composition",
                harness.DEFAULT_COMPOSITION,
                "--profile",
                "fixture",
                "--spec",
                str(spec),
                "--request-id",
                req_q,
                "--origin",
                "card:cs-queued",
            ],
            env={"AF_TEST_FAULT": "start.requested:hang", "AF_TEST_FAULT_LOG": str(flog)},
            cwd=repo.path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        try:
            _wait_requested_line(pq)
            harness.wait_fault(flog, "start.requested", timeout=30.0)
            bq = _board(repo, binary=seam_af, state_root=state, home=home)
            q_row = next(r for r in bq["requests"] if r["request_id"] == req_q)
            assert q_row["card_state"] == "QUEUED", q_row
        finally:
            _cleanup_proc(pq)
        harness.run_af_env(["abort", "--request", req_q], cwd=repo.path, binary=seam_af, state_root=state, home=home)

        # 5. READY_TO_MERGE (real run.done via session_driver).
        r2 = harness.start_run(
            repo,
            profile="fixture",
            request_id=_req_id(),
            origin="card:cs2",
            spec=spec,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        session_driver.drive_session(
            repo.path,
            run_id=r2.run_id,
            af_bin=seam_af,
            mode="done",
            state_root=state,
            home=home,
        )
        b_done = _board(repo, run_id=r2.run_id, binary=seam_af, state_root=state, home=home)
        assert b_done["runs"][0]["desired"] == "done"
        assert b_done["runs"][0]["card_state"] == "READY_TO_MERGE", b_done["runs"][0]

        # 6. NEEDS_YOU (real leader drift observed by `af continue` -> waiting_on=human_approval)
        #    and 7. BLOCKED (unreadable run ledger -> desired=unknown -> card_state=BLOCKED).
        r3 = harness.start_run(
            repo,
            profile="fixture",
            request_id=_req_id(),
            origin="card:cs3",
            spec=spec,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        (repo.path / "README.md").write_text("user edited leader while run is live\n", encoding="utf-8")
        cont_ny = harness.run_af_env(
            ["continue", "--run", r3.run_id],
            env={"CLAUDECODE": "1"},
            cwd=r3.ws_path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        assert cont_ny.returncode == 2, cont_ny.stdout + cont_ny.stderr
        b_ny = _board(repo, run_id=r3.run_id, binary=seam_af, state_root=state, home=home)
        assert b_ny["runs"][0]["waiting_on"] == "human_approval", b_ny["runs"][0]
        assert b_ny["runs"][0]["card_state"] == "NEEDS_YOU", b_ny["runs"][0]

        harness.run_af_env(["abort", "--run", r3.run_id], cwd=repo.path, binary=seam_af, state_root=state, home=home)
        harness.run_git(repo.path, "checkout", "--", "README.md")

        # 7. BLOCKED (real abort-only `attempt_cap` via 5 semantically rejected `af plan submit` calls).
        r4 = harness.start_run(
            repo,
            profile="fixture",
            request_id=_req_id(),
            origin="card:cs4",
            spec=spec,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        # Single `af continue` advances to the `plan` node without completing the run.
        c_plan = harness.run_af_env(
            ["continue", "--run", r4.run_id],
            env={"CLAUDECODE": "1"},
            cwd=r4.ws_path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        assert c_plan.returncode == 0, c_plan.stdout + c_plan.stderr
        bad_plan = tmp_path / "bad-plan.json"
        bad_plan.write_text(
            json.dumps(
                {
                    "schema": 1,
                    "spec_rev": 99,
                    "tasks": [
                        {
                            "task_id": "t1",
                            "title": "stale spec rev",
                            "criteria": ["C1"],
                            "write_scope": ["README.md"],
                        }
                    ],
                }
            ),
            encoding="utf-8",
        )
        for _ in range(5):
            sub_res = harness.run_af_env(
                ["plan", "submit", str(bad_plan), "--run", r4.run_id],
                cwd=r4.ws_path,
                binary=seam_af,
                state_root=state,
                home=home,
            )
            assert sub_res.returncode == 2, sub_res.stdout + sub_res.stderr
            assert json.loads(sub_res.stdout)["reason"] == "stale_spec_rev", sub_res.stdout
        b_blk = _board(repo, run_id=r4.run_id, binary=seam_af, state_root=state, home=home)
        assert b_blk["runs"][0]["desired"] == "live", b_blk["runs"][0]
        assert b_blk["runs"][0]["card_state"] == "BLOCKED", b_blk["runs"][0]
        harness.run_af_env(["abort", "--run", r4.run_id], cwd=repo.path, binary=seam_af, state_root=state, home=home)


# ---------------------------------------------------------------------------
# 4. test_card_state_has_no_clock
# ---------------------------------------------------------------------------
def test_card_state_has_no_clock(tmp_path: Path):
    board_rs = REPO_ROOT / "crates" / "af-cli" / "src" / "board.rs"
    assert board_rs.is_file()
    src = board_rs.read_text(encoding="utf-8")
    for forbidden in ("now_secs", "SystemTime", "Instant"):
        assert forbidden not in src, f"board.rs must not reference {forbidden} (CONTRACTS.md §8)"

    # Behavioral check: silent worker running in real K3 scope stays WORKING even after +10min clock jump.
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    clock_file = tmp_path / "clock.txt"
    clock_file.write_text("1700000000\n", encoding="utf-8")
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)
    spec = _spec_file(tmp_path)

    with harness.scope_root_ctx(binary=seam_af, state_root=state, home=home):
        run = harness.start_run(
            repo,
            request_id=_req_id(),
            origin="card:noclk",
            spec=spec,
            env={"AF_TEST_CLOCK": str(clock_file)},
            binary=seam_af,
            state_root=state,
            home=home,
        )
        wproc = _spawn_scoped_worker(
            repo,
            run.run_id,
            ["--silent", "--exit-after", "30"],
            binary=seam_af,
            state_root=state,
            home=home,
            env={"AF_TEST_CLOCK": str(clock_file)},
        )
        try:
            b1 = _wait_board_condition(
                repo,
                lambda b: b["runs"][0]["card_state"] == "WORKING",
                run_id=run.run_id,
                binary=seam_af,
                state_root=state,
                home=home,
            )
            assert b1["runs"][0]["card_state"] == "WORKING"

            # Jump clock forward by +10 minutes (600s); silent worker must remain WORKING (no timeout heuristic!).
            clock_file.write_text("1700000600\n", encoding="utf-8")
            b2 = _board(
                repo,
                run_id=run.run_id,
                binary=seam_af,
                state_root=state,
                home=home,
                env={"AF_TEST_CLOCK": str(clock_file)},
            )
            assert b2["runs"][0]["card_state"] == "WORKING", b2["runs"][0]
        finally:
            harness.run_af_env(["abort", "--run", run.run_id], cwd=repo.path, binary=seam_af, state_root=state, home=home)
            _cleanup_proc(wproc)


# ---------------------------------------------------------------------------
# 5. test_ready_only_after_done
# ---------------------------------------------------------------------------
def test_ready_only_after_done(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = _new_done_capable_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    spec = _spec_file(tmp_path)

    with harness.scope_root_ctx(binary=af, state_root=state, home=home, repo=repo):
        run = harness.start_run(
            repo,
            profile="fixture",
            request_id=_req_id(),
            origin="card:ready1",
            spec=spec,
            binary=af,
            state_root=state,
            home=home,
        )

        # Fake worker inside REAL K3 scope exec prints "done" to stdout + writes report and exits 0 -> NEVER completion.
        report_file = tmp_path / "worker-report.txt"
        w = harness.popen_af_env(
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
                f"echo done; printf 'done\n' > '{report_file}'",
            ],
            cwd=repo.path,
            binary=af,
            state_root=state,
            home=home,
        )
        out, err = w.communicate(timeout=30)
        assert w.returncode == 0, out + err
        assert "done" in out and report_file.is_file()

        b_before = _board(repo, run_id=run.run_id, binary=af, state_root=state, home=home)
        assert b_before["runs"][0]["desired"] != "done"
        assert b_before["runs"][0]["card_state"] != "READY_TO_MERGE", b_before["runs"][0]

        # Drive via controller to actual run.done -> READY_TO_MERGE.
        session_driver.drive_session(
            repo.path,
            run_id=run.run_id,
            af_bin=af,
            mode="done",
            state_root=state,
            home=home,
        )
        b_after = _board(repo, run_id=run.run_id, binary=af, state_root=state, home=home)
        assert b_after["runs"][0]["desired"] == "done"
        assert b_after["runs"][0]["card_state"] == "READY_TO_MERGE", b_after["runs"][0]


# ---------------------------------------------------------------------------
# 6. test_scope_leaves_in_board
# ---------------------------------------------------------------------------
def test_scope_leaves_in_board(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    spec = _spec_file(tmp_path)

    with harness.scope_root_ctx(binary=af, state_root=state, home=home) as scope_root:
        run = harness.start_run(
            repo,
            request_id=_req_id(),
            origin="card:scopeleaf",
            spec=spec,
            binary=af,
            state_root=state,
            home=home,
        )
        # Worker + 2 setsid children = 3 members in worker leaf, with live supervisor!
        wproc = _spawn_scoped_worker(
            repo,
            run.run_id,
            ["--setsid-children", "2", "--exit-after", "30"],
            binary=af,
            state_root=state,
            home=home,
        )
        try:
            b = _wait_board_condition(
                repo,
                lambda d: (
                    len(d["runs"][0]["scope"]["leaves"]) >= 1
                    and d["runs"][0]["scope"]["leaves"][0]["members"] == 3
                ),
                run_id=run.run_id,
                binary=af,
                state_root=state,
                home=home,
                timeout=15.0,
            )
            assert b["scope"] == {"grade": "A", "root": str(scope_root)}
            run_scope = b["runs"][0]["scope"]
            assert run_scope["frozen"] is False
            leaf = run_scope["leaves"][0]
            assert leaf["members"] == 3, leaf
            assert leaf["supervisor_alive"] is True, leaf
            assert b["runs"][0]["card_state"] == "WORKING"

            # SIGSTOP on supervisor (wproc) -> supervisor_alive MUST become False (T/t exclusion §6.6)!
            os.kill(wproc.pid, signal.SIGSTOP)
            _wait_proc_state(wproc.pid, ("T", "t"))
            b_stopped = _board(repo, run_id=run.run_id, binary=af, state_root=state, home=home)
            assert b_stopped["runs"][0]["scope"]["leaves"][0]["supervisor_alive"] is False, (
                f"stopped supervisor must NOT count as alive: {b_stopped['runs'][0]['scope']}"
            )
        finally:
            try:
                os.kill(wproc.pid, signal.SIGCONT)
            except OSError:
                pass
            harness.run_af_env(["abort", "--run", run.run_id], cwd=repo.path, binary=af, state_root=state, home=home)
            _cleanup_proc(wproc)


# ---------------------------------------------------------------------------
# 7. test_aborting_until_converged
# ---------------------------------------------------------------------------
def test_aborting_until_converged(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)
    spec = _spec_file(tmp_path)

    with harness.scope_root_ctx(binary=seam_af, state_root=state, home=home):
        run = harness.start_run(
            repo,
            request_id=_req_id(),
            origin="card:aborting-run",
            spec=spec,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        # Start a worker with `sup_watch` disabled so the supervisor does not race to promote
        # `abort.intent` before we observe `ABORTING` on the board!
        wproc = _spawn_scoped_worker(
            repo,
            run.run_id,
            ["--silent", "--exit-after", "60"],
            binary=seam_af,
            state_root=state,
            home=home,
            env={"AF_TEST_DISABLE": "sup_watch"},
        )
        try:
            _wait_board_condition(
                repo,
                lambda d: d["runs"][0]["card_state"] == "WORKING",
                run_id=run.run_id,
                binary=seam_af,
                state_root=state,
                home=home,
            )
            # Kill `af abort` right after `abort.intent` is written -> desired==aborted, pending non-empty!
            ab_kill = harness.run_af_env(
                ["abort", "--run", run.run_id],
                env={"AF_TEST_FAULT": "abort.intent_written:kill", "AF_TEST_DISABLE": "guard,timer"},
                cwd=repo.path,
                binary=seam_af,
                state_root=state,
                home=home,
            )
            assert ab_kill.returncode != 0

            b_aborting = _board(repo, run_id=run.run_id, binary=seam_af, state_root=state, home=home)
            row = b_aborting["runs"][0]
            assert row["desired"] == "aborted", row
            assert row["intent_pending"] is True, row
            assert "promote" in row["cleanup"]["pending"], row
            assert row["card_state"] == "ABORTING", row

            # Converge cleanly via REAL `af reconcile --run <id>` (ZERO manual deletion!).
            rec = harness.run_af_env(
                ["reconcile", "--run", run.run_id],
                cwd=repo.path,
                binary=seam_af,
                state_root=state,
                home=home,
            )
            assert rec.returncode == 0, rec.stdout + rec.stderr
            rec_obj = json.loads(rec.stdout)
            assert rec_obj["converged"] is True and rec_obj["pending"] == [], rec_obj
        finally:
            _cleanup_proc(wproc)

        b_canc = _board(repo, run_id=run.run_id, binary=seam_af, state_root=state, home=home)
        assert b_canc["runs"][0]["desired"] == "aborted", b_canc["runs"][0]
        assert b_canc["runs"][0]["cleanup"]["pending"] == [], b_canc["runs"][0]
        assert b_canc["runs"][0]["card_state"] == "CANCELLED", b_canc["runs"][0]


# ---------------------------------------------------------------------------
# 8. test_afx_is_af
# ---------------------------------------------------------------------------
def test_afx_is_af(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    spec = _spec_file(tmp_path)
    harness.start_run(repo, request_id=_req_id(), origin="card:afx1", spec=spec, binary=af, state_root=state, home=home)

    afx_leader = repo.path / ".agent-flow" / "bin" / "afx"
    afx_kit = repo.common / "agent-flow" / "kit" / "bin" / "afx"
    assert afx_leader.is_symlink(), f"expected {afx_leader} symlink"
    assert afx_kit.is_symlink(), f"expected {afx_kit} symlink"

    out_af = harness.run_af_env(["status", "--board"], cwd=repo.path, binary=af, state_root=state, home=home)
    out_afx = harness.run_af_env(["status", "--board"], cwd=repo.path, binary=afx_leader, state_root=state, home=home)
    assert out_af.returncode == 0, out_af.stdout + out_af.stderr
    assert out_afx.returncode == 0, out_afx.stdout + out_afx.stderr
    assert json.loads(out_afx.stdout) == json.loads(out_af.stdout)

    # Verify `af doctor` checks `afx` link integrity (removing afx triggers kit.links warning).
    afx_leader.unlink()
    doc = harness.parse_report(
        harness.run_af_env(["doctor"], cwd=repo.path, binary=af, state_root=state, home=home)
    )["doctor"]
    assert any(c["id"] == "kit.links" and "afx" in c["subject"] for c in doc["checks"]), doc["checks"]


# ---------------------------------------------------------------------------
# 9. test_tools_resolve_and_work_default
# ---------------------------------------------------------------------------
def test_tools_resolve_and_work_default(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    spec = _spec_file(tmp_path)

    with harness.scope_root_ctx(binary=af, state_root=state, home=home, repo=repo):
        run = harness.start_run(
            repo,
            request_id=_req_id(),
            origin="card:tools1",
            spec=spec,
            binary=af,
            state_root=state,
            home=home,
        )

        # Without tools.lock.json, `af work --run <id>` MUST fail with exit 78 (never search PATH).
        no_lock = harness.run_af_env(
            ["work", "--run", run.run_id],
            cwd=repo.path,
            binary=af,
            state_root=state,
            home=home,
        )
        assert no_lock.returncode == 78, f"expected 78 without tools.lock.json, got {no_lock.returncode}: {no_lock.stdout}{no_lock.stderr}"

        # Create fake claude & codex executables; claude writes its AF_SCOPE_LEAF & /proc/self/cgroup.
        marker = tmp_path / "claude-ran.txt"
        fake_claude = tmp_path / "fake-claude"
        fake_claude.write_text(
            f'#!/bin/sh\nprintf "%s\\n" "$AF_SCOPE_LEAF" > "{marker}"\ncat /proc/self/cgroup >> "{marker}"\nexit 0\n',
            encoding="utf-8",
        )
        fake_claude.chmod(0o755)
        # Pin a real ELF binary (`/bin/true` copy) for codex to verify ELF execution
        # via `/proc/self/fd/<fd>` with FD_CLOEXEC kept intact alongside `#!` fake-claude!
        true_bin = Path(shutil.which("true") or "/usr/bin/true")
        fake_codex = tmp_path / "fake-codex-elf"
        shutil.copy2(true_bin, fake_codex)
        fake_codex.chmod(0o755)

        # Missing tool -> writes partial tools.lock.json and exits 2 (isolated HOME/SHELL so login shell PATH never leaks).
        empty_home = tmp_path / "empty-home"
        empty_home.mkdir()
        partial_res = harness.run_af_env(
            ["tools", "resolve", "--af", str(af), "--claude", str(fake_claude)],
            env={"PATH": "/nonexistent-dir-k20", "SHELL": "/bin/false"},
            cwd=repo.path,
            binary=af,
            state_root=state,
            home=empty_home,
        )
        assert partial_res.returncode == 2, partial_res.stdout + partial_res.stderr
        lock_file = state / "tools.lock.json"
        assert lock_file.is_file()
        partial = json.loads(lock_file.read_text(encoding="utf-8"))
        assert partial["schema"] == 1
        assert partial["af"]["path"] == str(af.resolve())
        assert partial["providers"]["claude"]["path"] == str(fake_claude.resolve())
        assert partial["providers"].get("codex") is None

        # All 3 resolved -> exits 0, records exact paths & sha256.
        ok_res = harness.run_af_env(
            ["tools", "resolve", "--af", str(af), "--claude", str(fake_claude), "--codex", str(fake_codex)],
            cwd=repo.path,
            binary=af,
            state_root=state,
            home=home,
        )
        assert ok_res.returncode == 0, ok_res.stdout + ok_res.stderr
        lock_doc = json.loads(lock_file.read_text(encoding="utf-8"))
        assert lock_doc["af"]["sha256"] == _sha256_file(af)
        assert lock_doc["providers"]["claude"]["sha256"] == _sha256_file(fake_claude)
        assert lock_doc["providers"]["codex"]["sha256"] == _sha256_file(fake_codex)

        # Now no-arg `af work --run <id>` launches resolved claude INSIDE the run's Grade A cgroup scope!
        w_res = harness.run_af_env(
            ["work", "--run", run.run_id],
            cwd=repo.path,
            binary=af,
            state_root=state,
            home=home,
        )
        assert w_res.returncode == 0, w_res.stdout + w_res.stderr
        assert marker.is_file()
        lines = marker.read_text(encoding="utf-8").splitlines()
        assert lines[0].startswith("worker-"), f"expected worker-* leaf, got {lines}"
        assert any(f"run-{run.run_id}/worker-" in ln for ln in lines[1:]), f"not inside run cgroup: {lines}"

        # Tampering the resolved binary after `tools resolve` -> sha256 mismatch refused with exit 78!
        fake_claude.write_text("#!/bin/sh\necho tampered\nexit 0\n", encoding="utf-8")
        fake_claude.chmod(0o755)
        tamp = harness.run_af_env(
            ["work", "--run", run.run_id],
            cwd=repo.path,
            binary=af,
            state_root=state,
            home=home,
        )
        assert tamp.returncode == 78, f"expected 78 on sha256 mismatch, got {tamp.returncode}: {tamp.stdout}{tamp.stderr}"


# ---------------------------------------------------------------------------
# 10. test_publish_requires_done
# ---------------------------------------------------------------------------
def test_publish_requires_done(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = _new_done_capable_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    spec = _spec_file(tmp_path)

    bare = tmp_path / "origin.git"
    subprocess.run(["git", "init", "--bare", str(bare)], check=True, capture_output=True)
    harness.run_git(repo.path, "remote", "add", "origin", str(bare))
    harness.run_git(repo.path, "push", "-u", "origin", "main")

    run = harness.start_run(
        repo,
        profile="fixture",
        request_id=_req_id(),
        origin="card:pub1",
        spec=spec,
        binary=af,
        state_root=state,
        home=home,
    )

    # Before run.done -> exit 2, no pr.opened in control.jsonl.
    pre = harness.run_af_env(["publish", "--run", run.run_id], cwd=repo.path, binary=af, state_root=state, home=home)
    assert pre.returncode == 2, f"expected 2 before done, got {pre.returncode}: {pre.stdout}{pre.stderr}"
    assert not any(r["type"] == "pr.opened" for r in _control_records(repo.common))

    # Drive run to real run.done.
    session_driver.drive_session(repo.path, run_id=run.run_id, af_bin=af, mode="done", state_root=state, home=home)
    sum_res = harness.run_af_env(["status", "--run", run.run_id, "--summary"], cwd=repo.path, binary=af, state_root=state, home=home)
    assert sum_res.returncode == 0, sum_res.stdout + sum_res.stderr
    expected_sha = json.loads(sum_res.stdout)["summary"]["sha"]
    assert expected_sha and len(expected_sha) == 40

    # Deterministic missing `gh` (empty PATH with only `git`) -> exit 1 BEFORE pushing branch.
    git_only_bin = tmp_path / "git-only-bin"
    git_only_bin.mkdir()
    git_real = shutil.which("git")
    assert git_real is not None
    (git_only_bin / "git").symlink_to(git_real)
    no_gh = harness.run_af_env(
        ["publish", "--run", run.run_id],
        env={"PATH": str(git_only_bin)},
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert no_gh.returncode == 1, no_gh.stdout + no_gh.stderr
    assert not any(r["type"] == "pr.opened" for r in _control_records(repo.common))
    branch_check = subprocess.run(
        ["git", "--git-dir", str(bare), "rev-parse", "--verify", f"refs/heads/af/{run.run_id}"],
        capture_output=True,
        text=True,
    )
    assert branch_check.returncode != 0, "branch must NOT be pushed when gh is missing!"

    # Failing `gh auth status` -> exit 1 BEFORE pushing branch, record NOTHING in control.jsonl.
    fail_bin = tmp_path / "fail-bin"
    fail_bin.mkdir()
    bad_gh = fail_bin / "gh"
    bad_gh.write_text("#!/bin/sh\necho 'not logged in' >&2\nexit 1\n", encoding="utf-8")
    bad_gh.chmod(0o755)
    fail_pub = harness.run_af_env(
        ["publish", "--run", run.run_id],
        env={"PATH": f"{fail_bin}:{os.environ.get('PATH', '/usr/bin:/bin')}"},
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert fail_pub.returncode == 1, fail_pub.stdout + fail_pub.stderr
    assert not any(r["type"] == "pr.opened" for r in _control_records(repo.common))
    branch_check2 = subprocess.run(
        ["git", "--git-dir", str(bare), "rev-parse", "--verify", f"refs/heads/af/{run.run_id}"],
        capture_output=True,
        text=True,
    )
    assert branch_check2.returncode != 0, "branch must NOT be pushed when gh auth status fails!"

    # Fake gh that passes `auth status`, logs `pr create` invocations, and returns a PR URL.
    gh_bin = tmp_path / "gh-bin"
    gh_bin.mkdir()
    gh_log = tmp_path / "gh-calls.log"
    fake_gh = gh_bin / "gh"
    fake_gh.write_text(
        f'#!/bin/sh\n'
        f'echo "$*" >> "{gh_log}"\n'
        f'if [ "$1" = "auth" ] && [ "$2" = "status" ]; then exit 0; fi\n'
        f'echo "https://github.com/example/repo/pull/42"\n'
        f'exit 0\n',
        encoding="utf-8",
    )
    fake_gh.chmod(0o755)
    env_gh = {"PATH": f"{gh_bin}:{os.environ.get('PATH', '/usr/bin:/bin')}"}

    pub1 = harness.run_af_env(
        ["publish", "--run", run.run_id, "--base", "main", "--draft"],
        env=env_gh,
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert pub1.returncode == 0, pub1.stdout + pub1.stderr
    gh_lines = gh_log.read_text(encoding="utf-8").splitlines()
    assert len(gh_lines) == 2 and gh_lines[0] == "auth status", gh_lines
    assert f"af/{run.run_id}" in gh_lines[1] and "--draft" in gh_lines[1] and "--base main" in gh_lines[1]

    # Verify pushed branch `af/<run>` (full 36-char UUID) on bare remote points to `.summary.sha`.
    pushed = subprocess.run(
        ["git", "--git-dir", str(bare), "rev-parse", f"refs/heads/af/{run.run_id}"],
        capture_output=True,
        text=True,
        check=True,
    ).stdout.strip()
    assert pushed == expected_sha

    # Verify exact §2.2 pr.opened schema and PR_OPEN in status --board.
    pr_recs = [r for r in _control_records(repo.common) if r["type"] == "pr.opened"]
    assert len(pr_recs) == 1
    assert pr_recs[0]["payload"] == {
        "run": run.run_id,
        "sha": expected_sha,
        "url": "https://github.com/example/repo/pull/42",
        "number": 42,
    }
    b = _board(repo, run_id=run.run_id)
    assert b["runs"][0]["card_state"] == "PR_OPEN", b["runs"][0]
    assert any(pr["run"] == run.run_id and pr["sha"] == expected_sha and pr["merged"] is False for pr in b["prs"])

    # Second publish returns 0 WITHOUT calling gh again!
    pub2 = harness.run_af_env(
        ["publish", "--run", run.run_id],
        env=env_gh,
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert pub2.returncode == 0, pub2.stdout + pub2.stderr
    assert len(gh_log.read_text(encoding="utf-8").splitlines()) == 2

    # Retry recovery when PR already exists on remote before control.jsonl recorded it (#148 M5).
    run2 = harness.start_run(
        repo,
        profile="fixture",
        request_id=_req_id(),
        origin="card:pub2",
        spec=spec,
        binary=af,
        state_root=state,
        home=home,
    )
    session_driver.drive_session(repo.path, run_id=run2.run_id, af_bin=af, mode="done", state_root=state, home=home)
    sum2_res = harness.run_af_env(["status", "--run", run2.run_id, "--summary"], cwd=repo.path, binary=af, state_root=state, home=home)
    assert sum2_res.returncode == 0, sum2_res.stdout + sum2_res.stderr
    expected_sha2 = json.loads(sum2_res.stdout)["summary"]["sha"]
    adopt_bin = tmp_path / "adopt-gh-bin"
    adopt_bin.mkdir()
    adopt_gh = adopt_bin / "gh"
    adopt_json = json.dumps(
        [
            {
                "url": "https://github.com/example/repo/pull/99",
                "number": 99,
                "headRefName": f"af/{run2.run_id}",
                "baseRefName": "main",
                "headRefOid": expected_sha2,
            }
        ]
    )
    adopt_gh.write_text(
        "#!/bin/sh\n"
        "if [ \"$1\" = \"auth\" ] && [ \"$2\" = \"status\" ]; then exit 0; fi\n"
        "if [ \"$1\" = \"pr\" ] && [ \"$2\" = \"create\" ]; then\n"
        "  echo \"a pull request for branch already exists\" >&2\n"
        "  exit 1\n"
        "fi\n"
        "if [ \"$1\" = \"pr\" ] && [ \"$2\" = \"list\" ]; then\n"
        f"  printf '%s\n' '{adopt_json}'\n"
        "  exit 0\n"
        "fi\n"
        "exit 1\n",
        encoding="utf-8",
    )
    adopt_gh.chmod(0o755)
    pub_adopt = harness.run_af_env(
        ["publish", "--run", run2.run_id],
        env={"PATH": f"{adopt_bin}:{os.environ.get('PATH', '/usr/bin:/bin')}"},
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert pub_adopt.returncode == 0, pub_adopt.stdout + pub_adopt.stderr
    assert json.loads(pub_adopt.stdout)["number"] == 99
    assert _board(repo, run_id=run2.run_id)["runs"][0]["card_state"] == "PR_OPEN"


# ---------------------------------------------------------------------------
# 11. test_no_relay_for_stop_path
# ---------------------------------------------------------------------------
def test_no_relay_for_stop_path(tmp_path: Path):
    new_af = harness.seam_af_bin() if os.environ.get("AF_TEST_DISABLE") else harness.default_af_bin()
    old_af = harness.old_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=old_af, state_root=state, home=home)
    run = harness.start_run(repo, binary=old_af, state_root=state, home=home)

    # Repo kit installed by baseline AF_OLD_BIN (NO `afdesk/1` capability).
    kit_json = json.loads((repo.common / "agent-flow" / "kit" / "kit.json").read_text(encoding="utf-8"))
    assert "afdesk/1" not in kit_json.get("kit", {}).get("capabilities", [])

    # Relayable verbs (`continue`, `status --board`) MUST fail with 78 (kit_too_old).
    cont = harness.run_af_env(
        ["continue", "--run", run.run_id],
        env=_with_outer_disable(),
        cwd=repo.path,
        binary=new_af,
        state_root=state,
        home=home,
    )
    assert cont.returncode == 78, f"expected 78 kit_too_old, got {cont.returncode}: {cont.stdout}{cont.stderr}"
    assert _first_stderr_line(cont.stderr).startswith("af: kit_too_old:"), cont.stderr

    sb_old = harness.run_af_env(
        ["status", "--board"],
        env=_with_outer_disable(),
        cwd=repo.path,
        binary=new_af,
        state_root=state,
        home=home,
    )
    assert sb_old.returncode == 78, f"expected 78 for status --board on old kit, got {sb_old.returncode}: {sb_old.stdout}{sb_old.stderr}"

    # Machine-layer verbs (`scope`, `abort`, `reconcile`) NEVER relay!
    # `scope exec` runs directly in new_af (returning 78 no_scope since run started without scope, NOT kit_too_old!).
    se = harness.run_af_env(
        ["scope", "exec", "--run", run.run_id, "--role", "worker", "--task", "t1", "--attempt", "1", "--", "true"],
        env=_with_outer_disable(),
        cwd=repo.path,
        binary=new_af,
        state_root=state,
        home=home,
    )
    assert se.returncode == 78 and _first_stderr_line(se.stderr).startswith("af: no_scope:"), se.stderr

    ab = harness.run_af_env(
        ["abort", "--run", run.run_id],
        env=_with_outer_disable(),
        cwd=repo.path,
        binary=new_af,
        state_root=state,
        home=home,
    )
    assert ab.returncode == 0, ab.stdout + ab.stderr
    rec = harness.run_af_env(
        ["reconcile", "--all"],
        env=_with_outer_disable(),
        cwd=repo.path,
        binary=new_af,
        state_root=state,
        home=home,
    )
    assert rec.returncode == 0, rec.stdout + rec.stderr

    # After upgrading kit with `af install`, kit.json has `afdesk/1` and relay actually execs the kit binary!
    other_af = harness.seam_af_bin() if new_af == harness.default_af_bin() else harness.default_af_bin()
    up = harness.run_af_env(
        ["install", "--ci", "--force-managed"],
        cwd=repo.path,
        binary=other_af,
        state_root=state,
        home=home,
    )
    assert up.returncode == 0, up.stdout + up.stderr
    kit_json2 = json.loads((repo.common / "agent-flow" / "kit" / "kit.json").read_text(encoding="utf-8"))
    assert "afdesk/1" in kit_json2["kit"]["capabilities"]
    b = _board(repo, run_id=run.run_id, binary=new_af, state_root=state, home=home)
    assert b["schema"] == "af-board/1"
    assert b["self"]["sha256"] == _sha256_file(other_af), "post-upgrade call must relay to installed kit!"


# ---------------------------------------------------------------------------
# 12. test_self_reports_handler
# ---------------------------------------------------------------------------
def test_self_reports_handler(tmp_path: Path):
    default_af = harness.default_af_bin()
    seam_af = harness.seam_af_bin()
    assert _sha256_file(default_af) != _sha256_file(seam_af)

    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)
    b = _board(repo, binary=default_af, state_root=state, home=home)
    assert b["self"]["sha256"] == _sha256_file(seam_af), (
        f"self.sha256 must be relay target ({_sha256_file(seam_af)}), got {b['self']}"
    )


# ---------------------------------------------------------------------------
# 13. test_requests_in_board
# ---------------------------------------------------------------------------
def test_requests_in_board(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    with harness.scope_root_ctx(binary=seam_af, state_root=state, home=home):
        _test_requests_in_board_body(tmp_path, seam_af, state, home)


def _test_requests_in_board_body(tmp_path: Path, seam_af: Path, state: Path, home: Path):
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)
    spec = _spec_file(tmp_path)

    req_live = _req_id()
    r_live = harness.start_run(
        repo,
        request_id=req_live,
        origin="card:req-live",
        spec=spec,
        binary=seam_af,
        state_root=state,
        home=home,
    )

    req_q = _req_id()
    flog_q = tmp_path / "q.log"
    pq = harness.popen_af_env(
        [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--spec",
            str(spec),
            "--request-id",
            req_q,
            "--origin",
            "card:req-q",
        ],
        env={"AF_TEST_FAULT": "start.requested:hang", "AF_TEST_FAULT_LOG": str(flog_q)},
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    try:
        _wait_requested_line(pq)
        harness.wait_fault(flog_q, "start.requested", timeout=30.0)
        b1 = _board(repo)
        run_row = next(r for r in b1["runs"] if r["run"] == r_live.run_id)
        assert run_row["origin"] == "card:req-live"
        assert run_row["request_id"] == req_live
        q_row = next(r for r in b1["requests"] if r["request_id"] == req_q)
        assert q_row["state"] == "queued"
        assert q_row["origin"] == "card:req-q"
    finally:
        _cleanup_proc(pq)

    req_c = _req_id()
    flog_c = tmp_path / "c.log"
    pc = harness.popen_af_env(
        [
            "start",
            "--composition",
            harness.DEFAULT_COMPOSITION,
            "--spec",
            str(spec),
            "--request-id",
            req_c,
            "--origin",
            "card:req-c",
        ],
        env={"AF_TEST_FAULT": "start.worktree:hang", "AF_TEST_FAULT_LOG": str(flog_c)},
        cwd=repo.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    try:
        _wait_requested_line(pc)
        harness.wait_fault(flog_c, "start.worktree", timeout=30.0)
        ab_k = harness.run_af_env(
            ["abort", "--request", req_c],
            env={"AF_TEST_FAULT": "abort.tombstoned:kill"},
            cwd=repo.path,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        assert ab_k.returncode != 0
    finally:
        _cleanup_proc(pc)

    try:
        b2 = _board(repo, binary=seam_af, state_root=state, home=home)
        c_row = next(r for r in b2["requests"] if r["request_id"] == req_c)
        assert c_row["state"] == "cancelled"
        assert "start_journal" in c_row["cleanup"]["pending"], c_row
        assert "start_scope" in c_row["cleanup"]["pending"], c_row
    finally:
        harness.cleanup_repo_scopes(repo, binary=seam_af, state_root=state, home=home)


# ---------------------------------------------------------------------------
# 14. test_board_recovery_and_doctor_pending
# ---------------------------------------------------------------------------
def test_board_recovery_and_doctor_pending(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=seam_af, state_root=state, home=home)
    spec = _spec_file(tmp_path)

    with harness.scope_root_ctx(binary=seam_af, state_root=state, home=home):
        # Post-genesis run with live K3 supervisor and un-converged abort.intent!
        run = harness.start_run(
            repo,
            request_id=_req_id(),
            origin="card:doc-run",
            spec=spec,
            binary=seam_af,
            state_root=state,
            home=home,
        )
        wproc = _spawn_scoped_worker(
            repo,
            run.run_id,
            ["--silent", "--exit-after", "60"],
            binary=seam_af,
            state_root=state,
            home=home,
            env={"AF_TEST_DISABLE": "sup_watch"},
        )
        try:
            _wait_board_condition(
                repo,
                lambda d: d["runs"][0]["card_state"] == "WORKING",
                run_id=run.run_id,
                binary=seam_af,
                state_root=state,
                home=home,
            )
            ab_k = harness.run_af_env(
                ["abort", "--run", run.run_id],
                env={
                    "AF_TEST_FAULT": "abort.intent_written:kill",
                    "AF_TEST_DISABLE": ",".join(
                        p for p in ("guard", "timer", os.environ.get("AF_TEST_DISABLE", "")) if p
                    ),
                },
                cwd=repo.path,
                binary=seam_af,
                state_root=state,
                home=home,
            )
            assert ab_k.returncode != 0

            # Live non-stopped supervisor -> `cleanup.recovery` includes `"supervisor"`!
            b_live_sup = _board(repo, run_id=run.run_id, binary=seam_af, state_root=state, home=home)
            row = b_live_sup["runs"][0]
            assert "promote" in row["cleanup"]["pending"], row
            assert "supervisor" in row["cleanup"]["recovery"], row

            # `af doctor` reports this run in `pending_cleanup` AND all §3.10 fields!
            doc_res = harness.run_af_env(["doctor"], cwd=repo.path, binary=seam_af, state_root=state, home=home)
            doc = harness.parse_report(doc_res)["doctor"]
            assert any(item.get("run") == run.run_id for item in doc["pending_cleanup"]), doc["pending_cleanup"]
            for key in ("scope", "recovery", "self", "limits"):
                assert key in doc, f"missing doctor §3.10 field {key}: {doc}"
            assert isinstance(doc["recovery"]["timer"], bool)
            assert doc["self"]["sha256"] == _sha256_file(seam_af)
            assert isinstance(doc["limits"], list) and len(doc["limits"]) >= 1

            # Stopping supervisor (SIGSTOP) -> `"supervisor"` drops out of `cleanup.recovery`!
            os.kill(wproc.pid, signal.SIGSTOP)
            _wait_proc_state(wproc.pid, ("T", "t"))
            b_stop_sup = _board(repo, run_id=run.run_id, binary=seam_af, state_root=state, home=home)
            assert "supervisor" not in b_stop_sup["runs"][0]["cleanup"]["recovery"], b_stop_sup["runs"][0]

            # Kill all recovery actors -> cleanup.recovery == [] while af doctor STILL reports pending_cleanup!
            _cleanup_proc(wproc)
            b_dead = _board(repo, run_id=run.run_id, binary=seam_af, state_root=state, home=home)
            assert b_dead["runs"][0]["cleanup"]["recovery"] == [], b_dead["runs"][0]
            assert len(b_dead["runs"][0]["cleanup"]["pending"]) > 0, b_dead["runs"][0]
            doc_dead = harness.parse_report(
                harness.run_af_env(["doctor"], cwd=repo.path, binary=seam_af, state_root=state, home=home)
            )["doctor"]
            assert any(item.get("run") == run.run_id for item in doc_dead["pending_cleanup"]), doc_dead["pending_cleanup"]
        finally:
            try:
                os.kill(wproc.pid, signal.SIGCONT)
            except OSError:
                pass
            harness.run_af_env(["reconcile", "--run", run.run_id], cwd=repo.path, binary=seam_af, state_root=state, home=home)
            _cleanup_proc(wproc)

        # Once converged, run disappears from doctor.pending_cleanup!
        doc_after = harness.parse_report(
            harness.run_af_env(["doctor"], cwd=repo.path, binary=seam_af, state_root=state, home=home)
        )["doctor"]
        assert not any(item.get("run") == run.run_id for item in doc_after["pending_cleanup"]), doc_after["pending_cleanup"]


# ---------------------------------------------------------------------------
# 15. test_abort_and_reconcile_work_without_kit
# ---------------------------------------------------------------------------
def test_abort_and_reconcile_work_without_kit(tmp_path: Path):
    new_af = harness.default_af_bin()
    seam_af = harness.seam_af_bin()
    old_af = harness.old_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"

    # (a) Repo installed with baseline AF_OLD_BIN (no afdesk/1 capability).
    repo_old = harness.new_repo(tmp_path / "repo-old", binary=old_af, state_root=state, home=home)
    run_old = harness.start_run(repo_old, binary=old_af, state_root=state, home=home)
    run_old_promo = harness.start_run(repo_old, binary=old_af, state_root=state, home=home)
    cont_old = harness.run_af_env(["continue", "--run", run_old.run_id], cwd=repo_old.path, binary=new_af, state_root=state, home=home)
    assert cont_old.returncode == 78 and _first_stderr_line(cont_old.stderr).startswith("af: kit_too_old:"), cont_old.stderr
    # Normal abort on baseline kit.
    ab_old = harness.run_af_env(["abort", "--run", run_old.run_id], cwd=repo_old.path, binary=new_af, state_root=state, home=home)
    assert ab_old.returncode == 0, ab_old.stdout + ab_old.stderr
    # Real abort.intent promotion on baseline kit (`promote_intent_locked` -> `<common>/agent-flow/kit/kit.json`).
    ab_promo_k = harness.run_af_env(
        ["abort", "--run", run_old_promo.run_id],
        env={"AF_TEST_FAULT": "abort.intent_written:kill"},
        cwd=repo_old.path,
        binary=seam_af,
        state_root=state,
        home=home,
    )
    assert ab_promo_k.returncode != 0
    rec_old = harness.run_af_env(["reconcile", "--all"], cwd=repo_old.path, binary=new_af, state_root=state, home=home)
    assert rec_old.returncode == 0, rec_old.stdout + rec_old.stderr
    rec_old_obj = json.loads(rec_old.stdout)
    assert {"desired", "done", "pending", "converged"}.issubset(rec_old_obj.keys()), rec_old_obj
    assert rec_old_obj["converged"] is True and rec_old_obj["pending"] == [], rec_old_obj
    # Baseline old_af MUST read BOTH normal-aborted AND promoted ledgers cleanly (#168 M1, #167 M4).
    for rid in (run_old.run_id, run_old_promo.run_id):
        old_st_after = harness.run_af_env(["status", "--run", rid], cwd=repo_old.path, binary=old_af, state_root=state, home=home)
        assert old_st_after.returncode == 0, f"old_af failed reading {rid}: {old_st_after.stdout}{old_st_after.stderr}"

    # (b) Repo with `.git/agent-flow/kit` completely removed + real scoped workers running!
    state2 = tmp_path / "state2"
    with harness.scope_root_ctx(binary=seam_af, state_root=state2, home=home):
        repo_nk = harness.new_repo(tmp_path / "repo-nokit", binary=seam_af, state_root=state2, home=home)
        run_nk1 = harness.start_run(repo_nk, binary=seam_af, state_root=state2, home=home)
        run_nk2 = harness.start_run(repo_nk, binary=seam_af, state_root=state2, home=home)
        wproc1 = _spawn_scoped_worker(
            repo_nk,
            run_nk1.run_id,
            ["--silent", "--exit-after", "60"],
            binary=seam_af,
            state_root=state2,
            home=home,
            env={"AF_TEST_DISABLE": "sup_watch"},
        )
        wproc2 = _spawn_scoped_worker(
            repo_nk,
            run_nk2.run_id,
            ["--silent", "--exit-after", "60"],
            binary=seam_af,
            state_root=state2,
            home=home,
            env={"AF_TEST_DISABLE": "sup_watch"},
        )
        try:
            _wait_board_condition(
                repo_nk,
                lambda d: d["runs"][0]["card_state"] == "WORKING",
                run_id=run_nk1.run_id,
                binary=seam_af,
                state_root=state2,
                home=home,
            )
            _wait_board_condition(
                repo_nk,
                lambda d: d["runs"][0]["card_state"] == "WORKING",
                run_id=run_nk2.run_id,
                binary=seam_af,
                state_root=state2,
                home=home,
            )
            # Delete kit completely!
            shutil.rmtree(repo_nk.common / "agent-flow" / "kit")
            # Relayable `continue` MUST be refused (no kit).
            cont_nk = harness.run_af_env(["continue", "--run", run_nk1.run_id], cwd=repo_nk.path, binary=new_af, state_root=state2, home=home)
            assert cont_nk.returncode == 2, cont_nk.stdout + cont_nk.stderr

            # Independent `af abort --run <run_nk1>` with kit deleted: exits 0 and kills live worker WITHOUT reconcile!
            ab_nk1 = harness.run_af_env(["abort", "--run", run_nk1.run_id], cwd=repo_nk.path, binary=new_af, state_root=state2, home=home)
            assert ab_nk1.returncode == 0, ab_nk1.stdout + ab_nk1.stderr
            wproc1.wait(timeout=15)
            b_nk1 = _board(repo_nk, run_id=run_nk1.run_id, binary=new_af, state_root=state2, home=home)
            assert b_nk1["runs"][0]["card_state"] == "CANCELLED", b_nk1["runs"][0]

            # Separate crashed abort + `af reconcile --all` converges cleanly without kit!
            ab_k = harness.run_af_env(
                ["abort", "--run", run_nk2.run_id],
                env={"AF_TEST_FAULT": "abort.intent_written:kill"},
                cwd=repo_nk.path,
                binary=seam_af,
                state_root=state2,
                home=home,
            )
            assert ab_k.returncode != 0
            rec_nk = harness.run_af_env(["reconcile", "--all"], cwd=repo_nk.path, binary=new_af, state_root=state2, home=home)
            assert rec_nk.returncode == 0, rec_nk.stdout + rec_nk.stderr
            rec_obj = json.loads(rec_nk.stdout)
            assert {"desired", "done", "pending", "converged"}.issubset(rec_obj.keys()), rec_obj
            assert rec_obj["converged"] is True and rec_obj["pending"] == [], rec_obj
        finally:
            _cleanup_proc(wproc1)
            _cleanup_proc(wproc2)
