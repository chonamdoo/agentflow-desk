"""Black-box E2E tests for `af continue --wait-max` (Design D10)."""

from __future__ import annotations

import ctypes
import fcntl
import json
import os
import signal
import struct
import subprocess
import sys
import threading
import time
from pathlib import Path

import install_helpers as ih
import ledger_fixture as lf
import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh


def _start_time_of(pid: int) -> int:
    if sys.platform == "darwin":
        libc = ctypes.CDLL("/usr/lib/libSystem.B.dylib")
        libc.proc_pidinfo.argtypes = [
            ctypes.c_int,
            ctypes.c_int,
            ctypes.c_uint64,
            ctypes.c_void_p,
            ctypes.c_int,
        ]
        libc.proc_pidinfo.restype = ctypes.c_int
        buf = ctypes.create_string_buffer(136)
        n = libc.proc_pidinfo(pid, 3, 0, buf, 136)
        assert n == 136, f"proc_pidinfo failed for {pid}: {n}"
        sec, usec = struct.unpack_from("<QQ", buf.raw, 120)
        return sec * 1_000_000 + usec
    raw = Path(f"/proc/{pid}/stat").read_text()
    after = raw.rsplit(")", 1)[1].split()
    return int(after[19])


def _status_line(result) -> dict:
    lines = [ln for ln in result.stdout.splitlines() if ln.startswith("status_json: ")]
    assert len(lines) == 1, result.stdout + result.stderr
    return json.loads(lines[0][len("status_json: "):])


def _ledger_path(rp, body) -> Path:
    return vh.run_dir(rp, body) / "ledger.jsonl"


def _ledger_bytes(rp, body) -> bytes:
    return _ledger_path(rp, body).read_bytes()


def _append_sealed(rp, body, extra: list[dict]) -> list[dict]:
    path = _ledger_path(rp, body)
    run = body["run"]
    records = lf.read_records(path)
    base = [
        {k: v for k, v in r.items() if k not in ("seq", "prev_hash", "hash", "run")}
        for r in records
    ]
    sealed = lf.seal(run, base + extra)
    tmp = path.with_name("waiter-test.tmp")
    tmp.write_bytes(lf.ledger_bytes(sealed))
    os.chmod(tmp, 0o600)
    tmp.replace(path)
    return sealed


def _verify_root(rp, body) -> Path:
    records = vh.records(rp, body)
    repo_id = next(
        (r["payload"].get("repo_id") for r in records if r["type"] == "run.created"),
        None,
    ) or "unknown"
    root = sh.state_root(rp) / "verify" / repo_id / body["run"]
    root.mkdir(parents=True, exist_ok=True)
    for part in [sh.state_root(rp), sh.state_root(rp) / "verify", sh.state_root(rp) / "verify" / repo_id, root]:
        os.chmod(part, 0o700)
    return root


def _git_oid(cwd: Path, rev: str) -> str:
    return subprocess.check_output(["git", "rev-parse", rev], cwd=cwd, text=True).strip()


def _base_oid(rp, body) -> str:
    records = vh.records(rp, body)
    return next(
        r["payload"]["integration_base_oid"]
        for r in records
        if r["type"] == "run.created"
    )


def _setup_live_verify(af_bin: Path, tmp_path: Path):
    rp, body, _ = rh.setup(af_bin, tmp_path)
    vh.work(rp, body, {"flag.txt": "x\n"})
    ws = sh.ws_of(body)
    sha = _git_oid(ws, "HEAD")
    tree_hash = _git_oid(ws, "HEAD^{tree}")
    base = _base_oid(rp, body)
    sealed = _append_sealed(
        rp,
        body,
        [
            lf.rec(
                "evidence.tree",
                {
                    "sha": sha,
                    "clean": True,
                    "diff": {"base_oid": base, "target_oid": sha},
                    "changed_paths": ["flag.txt"],
                    "changed_paths_digest": "a" * 64,
                    "changed_paths_truncated": False,
                    "tree_hash": tree_hash,
                },
            ),
            lf.rec(
                "node.entered",
                {
                    "invocation": "inv-verify-wait",
                    "path": "verify",
                    "kind": "verify",
                    "scope": "run",
                    "cause": "start",
                    "inputs": {},
                },
            ),
            lf.rec(
                "evidence.verify",
                {
                    "sha": sha,
                    "tree_hash": tree_hash,
                    "stack_id": "default",
                    "result": "incomplete",
                    "flaky": False,
                },
            ),
        ],
    )
    inc_seq = sealed[-1]["seq"]
    owner = subprocess.Popen(["sleep", "60"])
    ctl = _verify_root(rp, body) / str(inc_seq) / "ctl"
    ctl.mkdir(parents=True, exist_ok=True)
    os.chmod(ctl.parent, 0o700)
    os.chmod(ctl, 0o700)
    (ctl / "owner").write_text(f"{owner.pid}:{_start_time_of(owner.pid)}\n")
    return rp, body, owner, sha, tree_hash


def _setup_live_review(af_bin: Path, tmp_path: Path):
    rp, body, _ = rh.setup(af_bin, tmp_path)
    vh.work(rp, body, {"flag.txt": "x\n"})
    ws = sh.ws_of(body)
    sha = _git_oid(ws, "HEAD")
    tree_hash = _git_oid(ws, "HEAD^{tree}")
    base = _base_oid(rp, body)
    _append_sealed(
        rp,
        body,
        [
            lf.rec(
                "evidence.tree",
                {
                    "sha": sha,
                    "clean": True,
                    "diff": {"base_oid": base, "target_oid": sha},
                    "changed_paths": ["flag.txt"],
                    "changed_paths_digest": "a" * 64,
                    "changed_paths_truncated": False,
                    "tree_hash": tree_hash,
                },
            ),
            lf.rec(
                "evidence.verify",
                {
                    "sha": sha,
                    "tree_hash": tree_hash,
                    "stack_id": "default",
                    "result": "green",
                    "flaky": False,
                },
            ),
            lf.rec(
                "evidence.integrity",
                {
                    "sha": sha,
                    "tree_hash": tree_hash,
                    "ok": True,
                    "flags": {},
                },
            ),
            lf.rec(
                "node.entered",
                {
                    "invocation": "inv-review-wait",
                    "path": "review",
                    "kind": "review",
                    "scope": "run",
                    "cause": "start",
                    "inputs": {},
                },
            ),
        ],
    )
    owner = subprocess.Popen(["sleep", "60"])
    ctl = _verify_root(rp, body) / "review-job" / "ctl"
    ctl.mkdir(parents=True, exist_ok=True)
    os.chmod(ctl.parent, 0o700)
    os.chmod(ctl, 0o700)
    (ctl / "owner").write_text(f"{owner.pid}:{_start_time_of(owner.pid)}\n")
    return rp, body, owner


def _stop_proc(proc: subprocess.Popen) -> None:
    if proc.poll() is None:
        proc.kill()
    proc.wait()


def test_wait_max_flag_and_env_validation(af_bin: Path, tmp_path: Path):
    rp, body, _ = rh.setup(af_bin, tmp_path)
    before = _ledger_bytes(rp, body)
    run = body["run"]

    for bad_args in [
        ["--wait-max", "-1"],
        ["--wait-max", "1.5"],
        ["--wait-max", "86401"],
        ["--wait-max", "abc"],
        ["--command", "echo hi", "--wait-max", "2"],
        ["--inspect-action", "approve", "--wait-max", "2"],
    ]:
        res = vh.cont(rp, body, *bad_args)
        assert res.returncode == 2, (bad_args, res.stdout, res.stderr)
        assert _ledger_bytes(rp, body) == before

    for bad_env in ["abc", "-5", "86401"]:
        env = ih.env(rp.home, {"AF_CONTINUE_WAIT_MAX": bad_env}, path="/usr/bin:/bin")
        res = subprocess.run(
            [str(rp.binary), "continue", "--run", run],
            cwd=rp.leader,
            env=env,
            capture_output=True,
            text=True,
        )
        assert res.returncode == 2, (bad_env, res.stdout, res.stderr)
        assert "AF_CONTINUE_WAIT_MAX" in res.stderr, res.stderr
        assert _ledger_bytes(rp, body) == before


def test_waiter_hits_deadline_without_holding_run_lock(af_bin: Path, tmp_path: Path):
    rp, body, owner, sha, _ = _setup_live_verify(af_bin, tmp_path)
    try:
        before = _ledger_bytes(rp, body)
        ws = f"int-{body['run']}"
        env = ih.env(rp.home, None, path="/usr/bin:/bin")
        started = time.monotonic()
        waiter = subprocess.Popen(
            [str(rp.binary), "continue", "--worktree", ws, "--wait-max", "2"],
            cwd=rp.leader,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        try:
            time.sleep(0.5)
            assert waiter.poll() is None, waiter.communicate()
            lock_path = vh.run_dir(rp, body) / "ledger.lock"
            with open(lock_path, "r+b") as handle:
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
                fcntl.flock(handle, fcntl.LOCK_UN)
            out, err = waiter.communicate(timeout=20)
        finally:
            _stop_proc(waiter)
        elapsed = time.monotonic() - started
        assert waiter.returncode == 0, out + err
        assert elapsed >= 1.8 and elapsed < 12.0, elapsed
        result = subprocess.CompletedProcess([], waiter.returncode, out, err)
        report = sh.report(result)
        status = _status_line(result)
        assert report["appended"] == [], report
        assert report["decision"] == {"decision": "verify", "sha": sha, "stacks": ["default"]}, report
        assert report["observed"]["wait_result"] == "deadline", report
        assert status["reason"] == "verify_running", status
        assert _ledger_bytes(rp, body) == before
    finally:
        _stop_proc(owner)


def test_waiter_returns_read_only_settled_when_verify_finishes(af_bin: Path, tmp_path: Path):
    rp, body, owner, sha, tree_hash = _setup_live_verify(af_bin, tmp_path)
    try:
        written: list[bytes] = []

        def finish_verify():
            time.sleep(0.6)
            _append_sealed(
                rp,
                body,
                [
                    lf.rec(
                        "evidence.verify",
                        {
                            "sha": sha,
                            "tree_hash": tree_hash,
                            "stack_id": "default",
                            "result": "green",
                            "flaky": False,
                        },
                    ),
                ],
            )
            written.append(_ledger_bytes(rp, body))

        t = threading.Thread(target=finish_verify)
        t.start()
        started = time.monotonic()
        res = vh.cont(rp, body, "--worktree", f"int-{body['run']}", "--wait-max", "20")
        elapsed = time.monotonic() - started
        t.join(timeout=10)
        assert res.returncode == 0, res.stdout + res.stderr
        assert elapsed < 10.0, elapsed
        report = sh.report(res)
        status = _status_line(res)
        assert report["appended"] == [], report
        assert report["observed"]["wait_result"] == "settled", report
        assert report["observed"]["deferred"] == "continue", report
        assert report["observed"]["deferred_reason"] == "result_arrived", report
        assert status["reason"] == "result_arrived", status
        assert _ledger_bytes(rp, body) == written[0]
    finally:
        _stop_proc(owner)


def test_waiter_stops_on_owner_gone_without_starting_new_job(af_bin: Path, tmp_path: Path):
    rp, body, owner, _, _ = _setup_live_verify(af_bin, tmp_path)
    try:
        before = _ledger_bytes(rp, body)
        ws = f"int-{body['run']}"
        env = ih.env(rp.home, None, path="/usr/bin:/bin")
        started = time.monotonic()
        waiter = subprocess.Popen(
            [str(rp.binary), "continue", "--worktree", ws, "--wait-max", "30"],
            cwd=rp.leader,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        try:
            time.sleep(0.5)
            assert waiter.poll() is None, waiter.communicate()
            owner.send_signal(signal.SIGKILL)
            owner.wait()
            out, err = waiter.communicate(timeout=15)
        finally:
            _stop_proc(waiter)
        elapsed = time.monotonic() - started
        assert waiter.returncode == 0, out + err
        assert elapsed < 10.0, elapsed
        result = subprocess.CompletedProcess([], waiter.returncode, out, err)
        report = sh.report(result)
        status = _status_line(result)
        assert report["appended"] == [], report
        assert report["observed"]["wait_result"] == "owner_gone", report
        assert report["observed"]["deferred"] == "verify", report
        assert report["observed"]["deferred_reason"] == "owner_gone", report
        assert status["reason"] == "verify_owner_gone", status
        assert _ledger_bytes(rp, body) == before
    finally:
        _stop_proc(owner)


def test_waiter_returns_lock_held_via_env_wait_max(af_bin: Path, tmp_path: Path):
    rp, body, _ = rh.setup(af_bin, tmp_path)
    before = _ledger_bytes(rp, body)
    lock_path = vh.run_dir(rp, body) / "ledger.lock"
    with open(lock_path, "r+b") as handle:
        fcntl.flock(handle, fcntl.LOCK_EX)
        started = time.monotonic()
        res = vh.cont(
            rp,
            body,
            "--worktree",
            f"int-{body['run']}",
            extra_env={"AF_CONTINUE_WAIT_MAX": "1"},
        )
        elapsed = time.monotonic() - started
        fcntl.flock(handle, fcntl.LOCK_UN)
    assert res.returncode == 0, res.stdout + res.stderr
    assert elapsed >= 0.8 and elapsed < 10.0, elapsed
    report = sh.report(res)
    status = _status_line(res)
    assert report["appended"] == [], report
    assert report["observed"]["lock"] == "held_by_another_process", report
    assert status["reason"] == "lock_held", status
    assert _ledger_bytes(rp, body) == before


def test_waiter_waits_for_live_review_and_hits_deadline(af_bin: Path, tmp_path: Path):
    rp, body, owner = _setup_live_review(af_bin, tmp_path)
    try:
        before = _ledger_bytes(rp, body)
        started = time.monotonic()
        res = vh.cont(rp, body, "--worktree", f"int-{body['run']}", "--wait-max", "2")
        elapsed = time.monotonic() - started
        assert res.returncode == 0, res.stdout + res.stderr
        assert elapsed >= 1.8 and elapsed < 12.0, elapsed
        report = sh.report(res)
        status = _status_line(res)
        assert report["appended"] == [], report
        assert report["decision"] == {"decision": "review"}, report
        assert report["observed"]["wait_result"] == "deadline", report
        assert status["reason"] == "review_running", status
        assert _ledger_bytes(rp, body) == before
    finally:
        _stop_proc(owner)


def test_recovery_clear_stale_lock_tolerates_malformed_wait_max_env(af_bin: Path, tmp_path: Path):
    rp, body, _ = rh.setup(af_bin, tmp_path)
    run = body["run"]
    ws = sh.ws_of(body)
    env = ih.env(rp.home, {"AF_CONTINUE_WAIT_MAX": "not-a-number"}, path="/usr/bin:/bin")
    res = subprocess.run(
        [str(rp.binary), "continue", "--run", run, "--clear-stale-lock"],
        cwd=ws,
        env=env,
        capture_output=True,
        text=True,
    )
    assert "AF_CONTINUE_WAIT_MAX" not in res.stderr, res.stderr
    assert res.returncode != 2 or "AF_CONTINUE_WAIT_MAX" not in res.stderr, res.stderr


def test_waiter_stops_promptly_on_sigint_without_mutating_ledger(af_bin: Path, tmp_path: Path):
    rp, body, owner, _, _ = _setup_live_verify(af_bin, tmp_path)
    try:
        before = _ledger_bytes(rp, body)
        ws = f"int-{body['run']}"
        env = ih.env(rp.home, None, path="/usr/bin:/bin")
        started = time.monotonic()
        waiter = subprocess.Popen(
            [str(rp.binary), "continue", "--worktree", ws, "--wait-max", "30"],
            cwd=rp.leader,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        try:
            time.sleep(0.5)
            assert waiter.poll() is None, waiter.communicate()
            waiter.send_signal(signal.SIGINT)
            waiter.communicate(timeout=5)
        finally:
            _stop_proc(waiter)
        elapsed = time.monotonic() - started
        assert elapsed < 5.0, elapsed
        assert waiter.returncode in (130, -signal.SIGINT), waiter.returncode
        assert _ledger_bytes(rp, body) == before
    finally:
        _stop_proc(owner)
