"""K8 acceptance tests for the test harness, fault seams, and deterministic execution."""

from __future__ import annotations

import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import time

TESTS_ROOT = Path(__file__).resolve().parent.parent
if str(TESTS_ROOT) not in sys.path:
    sys.path.insert(0, str(TESTS_ROOT))

from afdesk import harness  # noqa: E402


def _setup_fixture_repo(
    repo_dir: Path,
    *,
    binary: Path,
    state_root: Path,
    home: Path,
    env: dict | None = None,
):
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
        env=env,
        binary=binary,
        state_root=state_root,
        home=home,
        install_args=install_args,
    )


def test_default_build_ignores_new_seams(tmp_path: Path):
    ok_p6, why_p6 = harness.p6_harness_no_direct_writes()
    assert ok_p6, why_p6
    # Verify AST P6 checker catches multi-line writes, os.replace, Path.replace, and indirect os.open flags.
    for snippet in (
        'p = run_dir / "ledger.jsonl"\np.write_text("x")\n',
        'p = run_dir / "ledger.jsonl"\nos.replace(tmp_file, p)\n',
        'p = run_dir / "ledger.jsonl"\nPath(tmp_file).replace(p)\n',
        'flags = os.O_WRONLY | os.O_CREAT\np = run_dir / "abort.intent"\nos.open(p, flags)\n',
        'p = sroot / "run-123"\np.rmdir()\n',
        'p = sroot / "run-123"\np.mkdir()\n',
        'p = run_dir / "ledger.jsonl"\np.chmod(0o600)\n',
        'p = run_dir / "ledger.jsonl"\nos.makedirs(p)\n',
        'p = run_dir / "ledger.jsonl"\nwith open(file=p, mode="w") as f:\n    f.write("x")\n',
        'p = run_dir / "leader_ff.pending"\np.write_text("{}")\n',
        'p = run_dir / "ledger.jsonl"\nwith io.open(p, "w") as f:\n    f.write("x")\n',
        'p = run_dir / "ledger.jsonl"\nos.truncate(p, 0)\n',
    ):
        bad_ok, _ = harness.check_p6_source(snippet, "synthetic_p6_test.py")
        assert not bad_ok, f"P6 AST checker must fail on forbidden write snippet: {snippet!r}"

    default_af = harness.default_af_bin()
    state_root = tmp_path / "state"
    home = tmp_path / "home"
    repo = _setup_fixture_repo(tmp_path / "repo", binary=default_af, state_root=state_root, home=home)
    res = harness.run_af_env(
        ["doctor"],
        env={"AF_TEST_FAULT": "seams.selftest:kill"},
        cwd=repo.path,
        binary=default_af,
        state_root=state_root,
        home=home,
    )
    assert res.returncode == 0, f"default build must ignore AF_TEST_FAULT: {res.stdout}{res.stderr}"
    assert "doctor" in harness.parse_report(res)

    selftest = harness.run_af_env(
        ["doctor", "--seam-selftest"],
        cwd=repo.path,
        binary=default_af,
        state_root=state_root,
        home=home,
    )
    assert selftest.returncode != 0, "default build must NOT accept --seam-selftest"


def test_clock_only_on_ts(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    base = tmp_path / "det"

    def run_once(status_calls: int) -> bytes:
        shutil.rmtree(base, ignore_errors=True)
        base.mkdir(parents=True, exist_ok=True)
        repo_dir = base / "repo"
        home = base / "home"
        state_root = base / "state"
        clock_file = base / "clock"
        seed_file = base / "seed"
        clock_file.write_text("1700000000\n", encoding="utf-8")
        seed_file.write_text("k8-clock-seed", encoding="utf-8")
        env = {
            "AF_TEST_CLOCK": str(clock_file),
            "AF_TEST_ID_SEED": str(seed_file),
            "AF_TEST_IDENTITY": "path",
        }
        repo = harness.new_repo(repo_dir, env=env, binary=seam_af, state_root=state_root, home=home)
        before_status_clock = int(clock_file.read_text(encoding="utf-8").strip())
        for _ in range(status_calls):
            st = harness.run_af_env(["status"], env=env, cwd=repo_dir, binary=seam_af, state_root=state_root, home=home)
            assert st.returncode == 0, st.stdout + st.stderr
        assert int(clock_file.read_text(encoding="utf-8").strip()) == before_status_clock, (
            "af status before start must not advance AF_TEST_CLOCK"
        )
        started = harness.start_run(repo, env=env, binary=seam_af, state_root=state_root, home=home)
        after_start_clock = int(clock_file.read_text(encoding="utf-8").strip())
        assert after_start_clock > before_status_clock, "af start must advance AF_TEST_CLOCK for ledger ts"
        for _ in range(status_calls):
            st = harness.run_af_env(
                ["status", "--run", started.run_id],
                env=env,
                cwd=repo_dir,
                binary=seam_af,
                state_root=state_root,
                home=home,
            )
            assert st.returncode == 0, st.stdout + st.stderr
        assert int(clock_file.read_text(encoding="utf-8").strip()) == after_start_clock, (
            "af status after start must not advance AF_TEST_CLOCK"
        )
        ledger = repo.common / "agent-flow" / "runs" / started.run_id / "ledger.jsonl"
        return ledger.read_bytes()

    ledger_without_status = run_once(0)
    ledger_with_status = run_once(10)
    assert ledger_without_status == ledger_with_status

    # Disable verification: without AF_TEST_CLOCK, ledgers created >1s apart must differ on ts.
    def run_unclocked() -> bytes:
        shutil.rmtree(base, ignore_errors=True)
        base.mkdir(parents=True, exist_ok=True)
        repo_dir = base / "repo"
        home = base / "home"
        state_root = base / "state"
        seed_file = base / "seed"
        seed_file.write_text("k8-clock-seed", encoding="utf-8")
        env = {"AF_TEST_ID_SEED": str(seed_file), "AF_TEST_IDENTITY": "path"}
        repo = harness.new_repo(repo_dir, env=env, binary=seam_af, state_root=state_root, home=home)
        started = harness.start_run(repo, env=env, binary=seam_af, state_root=state_root, home=home)
        return (repo.common / "agent-flow" / "runs" / started.run_id / "ledger.jsonl").read_bytes()

    first_real = run_unclocked()
    time.sleep(1.1)
    second_real = run_unclocked()
    assert first_real != second_real, "without AF_TEST_CLOCK, distinct real-time starts must differ"


def test_seed_covers_run_id(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    seed_file = tmp_path / "seed"
    seed_file.write_text("k8-run-id-seed", encoding="utf-8")

    def run_seeded(name: str) -> tuple[str, dict]:
        slot = tmp_path / name
        env = {"AF_TEST_ID_SEED": str(seed_file)}
        repo = harness.new_repo(
            slot / "repo",
            env=env,
            binary=seam_af,
            state_root=slot / "state",
            home=slot / "home",
        )
        started = harness.start_run(repo, env=env, binary=seam_af, state_root=slot / "state", home=slot / "home")
        recs = harness.ledger_records(repo.common, started.run_id)
        return started.run_id, {
            "repo_id": next(r["payload"]["repo_id"] for r in recs if r["type"] == "run.created"),
            "nonce": next(r["payload"]["nonce"] for r in recs if r["type"] == "attempt.reserved"),
        }

    id1, meta1 = run_seeded("a")
    time.sleep(0.05)  # Even after 50ms, UUIDv7 timestamp bits must still come from the seed.
    id2, meta2 = run_seeded("b")
    assert id1 == id2
    assert meta1 == meta2

    # Sequential runs sharing the same state root must still advance counter and differ.
    shared = tmp_path / "shared"
    shared_repo = harness.new_repo(
        shared / "repo",
        env={"AF_TEST_ID_SEED": str(seed_file)},
        binary=seam_af,
        state_root=shared / "state",
        home=shared / "home",
    )
    seq1 = harness.start_run(
        shared_repo,
        env={"AF_TEST_ID_SEED": str(seed_file)},
        binary=seam_af,
        state_root=shared / "state",
        home=shared / "home",
    )
    assert seq1.run_id == id1
    seq2 = harness.start_run(
        shared_repo,
        env={"AF_TEST_ID_SEED": str(seed_file)},
        binary=seam_af,
        state_root=shared / "state",
        home=shared / "home",
    )
    assert seq2.run_id != seq1.run_id

    # Disable verification: without AF_TEST_ID_SEED, two starts produce distinct run ids.
    unseeded_slot = tmp_path / "unseeded"
    unseeded_repo = harness.new_repo(
        unseeded_slot / "repo",
        binary=seam_af,
        state_root=unseeded_slot / "state",
        home=unseeded_slot / "home",
    )
    u1 = harness.start_run(unseeded_repo, binary=seam_af, state_root=unseeded_slot / "state", home=unseeded_slot / "home")
    u2 = harness.start_run(unseeded_repo, binary=seam_af, state_root=unseeded_slot / "state", home=unseeded_slot / "home")
    assert u1.run_id != u2.run_id


def test_wait_fault_barrier(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    fault_log = tmp_path / "fault.log"
    proc = harness.popen_af_env(
        ["doctor", "--seam-selftest"],
        env={
            "AF_TEST_FAULT": "seams.selftest:hang",
            "AF_TEST_FAULT_LOG": str(fault_log),
        },
        cwd=tmp_path,
        binary=seam_af,
        state_root=tmp_path / "state",
        home=tmp_path / "home",
    )
    try:
        t0 = time.monotonic()
        hit = harness.wait_fault(fault_log, "seams.selftest", timeout=1.0)
        elapsed = time.monotonic() - t0
        assert elapsed < 1.0
        assert hit.point == "seams.selftest"
        assert hit.pid == proc.pid
        assert hit.monotonic_ns > 0

        harness.wait_until(
            lambda: (
                harness._proc_state(proc.pid) == "T",
                f"expected SIGSTOP state T, got {harness._proc_state(proc.pid)}",
            ),
            timeout_s=1.0,
            interval_s=0.01,
        )
        os.kill(proc.pid, signal.SIGCONT)
        out, err = proc.communicate(timeout=5)
        assert proc.returncode == 0, out + err
        report = json.loads(out.splitlines()[0])
        assert report.get("selftest") == "ok", report
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=5)


def test_identity_seam(tmp_path: Path):
    seam_af = harness.seam_af_bin()
    base = tmp_path / "same-root"

    def run_and_extract_ws_allocated(use_identity_seam: bool, *, hold_dummy: Path | None = None) -> bytes:
        shutil.rmtree(base, ignore_errors=True)
        base.mkdir(parents=True, exist_ok=True)
        if hold_dummy is not None:
            hold_dummy.mkdir(parents=True, exist_ok=True)
        repo_dir = base / "repo"
        home = base / "home"
        state_root = base / "state"
        clock_file = base / "clock"
        seed_file = base / "seed"
        clock_file.write_text("1700000000\n", encoding="utf-8")
        seed_file.write_text("k8-identity-seed", encoding="utf-8")
        env: dict[str, str] = {
            "AF_TEST_CLOCK": str(clock_file),
            "AF_TEST_ID_SEED": str(seed_file),
        }
        if use_identity_seam:
            env["AF_TEST_IDENTITY"] = "path"
        repo = harness.new_repo(repo_dir, env=env, binary=seam_af, state_root=state_root, home=home)
        started = harness.start_run(repo, env=env, binary=seam_af, state_root=state_root, home=home)
        if use_identity_seam:
            # Exercise the read/compare path (`af status` & `af continue`) under AF_TEST_IDENTITY=path.
            st = harness.run_af_env(
                ["status", "--run", started.run_id],
                env=env,
                cwd=repo_dir,
                binary=seam_af,
                state_root=state_root,
                home=home,
            )
            assert st.returncode == 0, st.stdout + st.stderr
            row = harness.parse_report(st)["runs"][0]
            assert row["ws"]["live"] is True and row["ws"]["present"] is True, row
            cont = harness.run_af_env(
                ["continue", "--run", started.run_id],
                env=env,
                cwd=started.ws_path,
                binary=seam_af,
                state_root=state_root,
                home=home,
            )
            assert cont.returncode == 0, cont.stdout + cont.stderr
            assert harness.parse_report(cont).get("observed", {}).get("ws") == "present", cont.stdout
        ledger = repo.common / "agent-flow" / "runs" / started.run_id / "ledger.jsonl"
        for raw_line in ledger.read_bytes().splitlines():
            rec = json.loads(raw_line)
            if rec.get("type") == "ws.allocated":
                return raw_line
        raise AssertionError("ws.allocated record missing from ledger")

    with_seam_1 = run_and_extract_ws_allocated(True)
    with_seam_2 = run_and_extract_ws_allocated(True)
    assert with_seam_1 == with_seam_2

    # Disable verification: without AF_TEST_IDENTITY=path, real inode/btime differ.
    no_seam_1 = run_and_extract_ws_allocated(False)
    time.sleep(0.01)
    no_seam_2 = run_and_extract_ws_allocated(False, hold_dummy=tmp_path / "inode-shift-pin")
    assert no_seam_1 != no_seam_2


def test_session_driver_reaches_done(tmp_path: Path):
    default_af = harness.default_af_bin()
    repo_dir = tmp_path / "repo"
    state_root = tmp_path / "state"
    home = tmp_path / "home"
    repo = _setup_fixture_repo(repo_dir, binary=default_af, state_root=state_root, home=home)
    started = harness.start_run(
        repo,
        composition="core-stage1",
        profile="fixture",
        spec_text=harness.DEFAULT_SPEC,
        binary=default_af,
        state_root=state_root,
        home=home,
    )

    driver_env = {
        "PATH": "/usr/bin:/bin",
        "HOME": str(home),
        "AGENT_FLOW_STATE_ROOT": str(state_root),
        "AF_BIN": str(default_af),
        "LC_ALL": "C",
    }
    driver_path = Path(__file__).resolve().parent / "session_driver.py"
    proc = subprocess.run(
        [sys.executable, str(driver_path), "--repo", str(repo.path), "--run", started.run_id, "--mode", "done"],
        cwd=str(repo.path),
        env=driver_env,
        capture_output=True,
        text=True,
        timeout=120,
        check=False,
    )
    assert proc.returncode == 0, proc.stdout + proc.stderr

    vd = harness.run_af_env(
        ["verify-done", "--run", started.run_id],
        cwd=repo.path,
        binary=default_af,
        state_root=state_root,
        home=home,
    )
    assert vd.returncode == 0, vd.stdout + vd.stderr
    assert harness.parse_report(vd)["verdict"] == "done"

    recs = harness.ledger_records(repo.common, started.run_id)
    types = [r["type"] for r in recs]
    assert "run.done" in types, types
    assert not any(
        t.startswith("managed.") or t in ("worker.spawned", "task.published", "task.failed")
        for t in types
    ), f"session driver must not touch run-tasks/managed path: {types}"

    # Full S0-style determinism & fake_worker -> session_driver env forwarding check (M0.md §7):
    seam_af = harness.seam_af_bin()
    det_base = tmp_path / "det-s0"
    fw_path = Path(__file__).resolve().parent / "fake_worker.py"

    def run_det_done() -> bytes:
        shutil.rmtree(det_base, ignore_errors=True)
        det_base.mkdir(parents=True, exist_ok=True)
        d_repo_dir = det_base / "repo"
        d_home = det_base / "home"
        d_state = det_base / "state"
        clock_file = det_base / "clock"
        seed_file = det_base / "seed"
        clock_file.write_text("1700000000\n", encoding="utf-8")
        seed_file.write_text("k8-s0-seed", encoding="utf-8")
        seam_env = {
            "AF_TEST_CLOCK": str(clock_file),
            "AF_TEST_ID_SEED": str(seed_file),
            "AF_TEST_IDENTITY": "path",
        }
        d_repo = _setup_fixture_repo(d_repo_dir, binary=seam_af, state_root=d_state, home=d_home, env=seam_env)
        d_run = harness.start_run(
            d_repo,
            composition="core-stage1",
            profile="fixture",
            spec_text=harness.DEFAULT_SPEC,
            env=seam_env,
            binary=seam_af,
            state_root=d_state,
            home=d_home,
        )
        fw_env = {
            "PATH": "/usr/bin:/bin",
            "HOME": str(d_home),
            "AGENT_FLOW_STATE_ROOT": str(d_state),
            "AF_BIN": str(seam_af),
            "AF_RUN": d_run.run_id,
            "LC_ALL": "C",
            **seam_env,
        }
        fw_res = subprocess.run(
            [sys.executable, str(fw_path), "--drive", "done"],
            cwd=str(d_run.ws_path),
            env=fw_env,
            capture_output=True,
            text=True,
            timeout=120,
            check=False,
        )
        assert fw_res.returncode == 0, fw_res.stdout + fw_res.stderr
        return (d_repo.common / "agent-flow" / "runs" / d_run.run_id / "ledger.jsonl").read_bytes()

    det_ledger_1 = run_det_done()
    time.sleep(1.1)
    det_ledger_2 = run_det_done()
    assert det_ledger_1 == det_ledger_2, "full deterministic session run ledger must be byte-identical across runs"
