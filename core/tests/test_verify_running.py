"""A verify owned by another process is still running (design §33.14).

Read here: the stdout of ``af continue`` / ``af status`` (the ``status_json:``
line), the ledger bytes, the exit code and the stop-gate hook's text. The
live owner is a real ``af continue`` running a slow gate; the stale owner is
that process killed. Nothing here imports the implementation. Model calls: 0.
"""

from __future__ import annotations

import json
import os
import re
import signal
import subprocess
import time
from pathlib import Path

import boundary_helpers as bh
import install_helpers as ih
import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh

OWNER = "sess-owner"
SLOW = vh.gate_script("""
import pathlib, time
time.sleep(45)
ok = pathlib.Path('flag.txt').exists()
junit([('test_flag', 'passed' if ok else 'failed')])
raise SystemExit(0 if ok else 1)
""")


def _spawn(rp, body) -> subprocess.Popen:
    env = ih.env(rp.home, None, path="/usr/bin:/bin")
    return subprocess.Popen([str(rp.binary), "continue", "--run", body["run"]], cwd=rp.leader, env=env,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True, text=True)


def _owned(rp) -> list[Path]:
    return sorted((sh.state_root(rp) / "verify").glob("*/*/*/ctl/owner"))


def _incomplete(rp, body) -> list[dict]:
    return [r for r in vh.of_type(rp, body, "evidence.verify") if r["payload"]["result"] == "incomplete"]


def _running(af_bin: Path, tmp_path: Path):
    """A run whose work commit is being verified by another process (a 45 s gate)."""
    rp, body, _ = rh.setup(af_bin, tmp_path, extra_files={"gate.py": SLOW})
    vh.work(rp, body, {"flag.txt": "x\n"})
    first = _spawn(rp, body)
    deadline = time.time() + 60
    while time.time() < deadline and not (_owned(rp) and _incomplete(rp, body)):
        time.sleep(0.05)
    assert _owned(rp) and _incomplete(rp, body), "the verify never started"
    return rp, body, first


def _kill(proc: subprocess.Popen) -> None:
    try:
        os.killpg(proc.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    proc.wait()


def _status_line(result) -> dict:
    lines = [ln for ln in result.stdout.splitlines() if ln.startswith("status_json: ")]
    assert len(lines) == 1, result.stdout + result.stderr
    return json.loads(lines[0][len("status_json: "):])


def _ledger(rp, body) -> bytes:
    return (vh.run_dir(rp, body) / "ledger.jsonl").read_bytes()


def test_a_busy_continue_says_the_verify_is_running_and_changes_nothing_else(af_bin: Path, tmp_path: Path):
    """설계 §33.14 (1)~(3): 필요한 stack이 모두 다른 프로세스의 살아 있는 verify에 속하면 `continue`의 `status_json.reason`은 `verify_running`, `detail`은 짧은 sha·stack·경과 초·"멈추지 않았다, 세션을 끝내지 말고 next_command를 다시 실행"이고, Decision·appended·종료 코드·원장은 그대로다."""
    rp, body, first = _running(af_bin, tmp_path)
    try:
        sha = _incomplete(rp, body)[-1]["payload"]["sha"]
        time.sleep(2)
        # The first busy call may record the integrity observation once (a
        # fact the starter has not appended yet); a repeat appends nothing.
        vh.cont(rp, body, "--worktree", f"int-{body['run']}", "--wait-max", "0")
        before = _ledger(rp, body)
        result = vh.cont(rp, body, "--worktree", f"int-{body['run']}", "--wait-max", "0")
        report = sh.report(result)
        status = _status_line(result)
        assert report["decision"] == {"decision": "verify", "sha": sha, "stacks": ["default"]}, report
        assert report["appended"] == [] and result.returncode == 0, result.stdout + result.stderr
        assert status["status"] == "running" and status["reason"] == "verify_running", status
        detail = status["detail"]
        assert detail and "\n" not in detail and sha[:12] in detail and "default" in detail, detail
        assert int(re.search(r"(\d+)s", detail).group(1)) >= 2, detail
        assert "not stuck" in detail and "do not end the session" in detail, detail
        assert status["next_command"] in detail and "30" in detail, detail
        assert _ledger(rp, body) == before
        again = sh.af(rp, "status", "--run", body["run"])
        assert _status_line(again)["reason"] == "verify_running", again.stdout
        assert _ledger(rp, body) == before
    finally:
        _kill(first)


def test_a_stale_owner_is_not_reported_as_running(af_bin: Path, tmp_path: Path):
    """설계 §33.14 (4): owner 프로세스가 죽었으면 `status`의 `reason`·`detail`은 지금처럼 `null`이고 원장은 그대로다."""
    rp, body, first = _running(af_bin, tmp_path)
    _kill(first)
    before = _ledger(rp, body)
    result = sh.af(rp, "status", "--run", body["run"])
    status = _status_line(result)
    assert status["status"] == "running" and status["reason"] is None and status["detail"] is None, status
    assert _ledger(rp, body) == before


def test_a_verify_root_others_can_write_is_not_read_for_the_note(af_bin: Path, tmp_path: Path):
    """설계 §33.14 · §5(중앙 root 검사): 표시 줄도 starter의 `run_root`와 같은 신뢰 경계를 쓴다 — verify 루트의 어느 구성요소가 group/other 쓰기 가능이면 owner 파일을 읽지 않으므로 `status`의 `reason`·`detail`은 `null`이고 원장은 그대로다."""
    rp, body, first = _running(af_bin, tmp_path)
    try:
        [verify_run] = sorted((sh.state_root(rp) / "verify").glob("*/*"))
        before = _ledger(rp, body)
        assert _status_line(sh.af(rp, "status", "--run", body["run"]))["reason"] == "verify_running"
        verify_run.chmod(0o775)
        status = _status_line(sh.af(rp, "status", "--run", body["run"]))
        assert status["status"] == "running" and status["reason"] is None and status["detail"] is None, status
        assert _ledger(rp, body) == before
    finally:
        _kill(first)


def test_the_stop_gate_says_the_verify_is_running_and_to_wait(af_bin: Path, tmp_path: Path):
    """설계 §33.14 (5): verify가 돌고 있는 동안 owner 세션의 Stop 문장은 "pending verify step"만이 아니라 verify가 돌고 있다는 것과 기다렸다 `af continue`를 다시 부르라는 것을 말하고, 쓰기는 0이다."""
    rp, body, _ = rh.setup(af_bin, tmp_path, extra_files={"gate.py": SLOW})
    run, ws = body["run"], sh.ws_of(body)
    first = sh.af(rp, "continue", "--worktree", f"int-{run}", cwd=ws)
    bh.hook(rp, "bind-host-worktree", bh.post_bash(f"af continue --worktree int-{run}", ws, OWNER,
                                                  stdout=first.stdout), cwd=ws)
    vh.work(rp, body, {"flag.txt": "x\n"})
    proc = _spawn(rp, body)
    try:
        deadline = time.time() + 60
        while time.time() < deadline and not (_owned(rp) and _incomplete(rp, body)):
            time.sleep(0.05)
        assert _owned(rp) and _incomplete(rp, body), "the verify never started"
        before = _ledger(rp, body)
        for active in (False, True):
            payload = {"hook_event_name": "Stop", "session_id": OWNER, "cwd": str(ws), "stop_hook_active": active}
            out = json.loads(bh.hook(rp, "stop-gate", payload, cwd=ws).stdout)
            text = out.get("reason") or out.get("systemMessage")
            assert "verify is running" in text and "wait" in text and f"af continue --worktree int-{run}" in text, out
            assert "pending verify step" not in text, out
        assert _ledger(rp, body) == before
    finally:
        _kill(proc)
