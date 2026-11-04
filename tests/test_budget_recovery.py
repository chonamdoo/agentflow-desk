"""Budget review follow-up: actual processes, retained observations, and stale snapshots."""
import base64
import json
import os
import signal
import subprocess
import time

import install_helpers as ih
import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh
from test_budget_admission import real_run, reviewer_costs


def alive(pid):
    try:
        stat = open(f"/proc/{pid}/stat").read().rsplit(") ", 1)[1].split()[0]
        return stat != "Z"
    except FileNotFoundError:
        return False


def until(predicate):
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        if predicate():
            return True
        time.sleep(0.02)
    return False


def spawn(rp, body, env):
    return subprocess.Popen([str(rp.binary), "continue", "--run", body["run"]], cwd=rp.leader,
                            env=ih.env(rp.home, env, path="/usr/bin:/bin"), stdout=subprocess.PIPE,
                            stderr=subprocess.PIPE, text=True)


def stop(proc):
    if proc.poll() is None:
        os.kill(proc.pid, signal.SIGCONT)
        proc.kill()
    proc.communicate(timeout=15)


def stopped(proc):
    pid, status = os.waitpid(proc.pid, os.WUNTRACED)
    assert pid == proc.pid and os.WIFSTOPPED(status), status


def test_budget_off_cost_report_does_not_invent_a_null_reservation(af_bin, tmp_path):
    import test_cost_report as cr
    repo, _ = cr.fixture(af_bin, tmp_path, [cr.call("a", status="incomplete"), cr.call("a", 0.1)])
    body = cr.report(af_bin, repo, "--run", __import__("ledger_fixture").run_id(1))
    assert "reserved_usd" not in body["calls"][0]


def test_resultless_error_envelope_preserves_observed_overrun(af_bin, tmp_path):
    rp, body = real_run(af_bin, tmp_path, total=2.1)
    raw = json.dumps({"type": "result", "subtype": "error_max_budget_usd", "is_error": True,
                      "total_cost_usd": 0.7}).encode()
    env = rh.config(tmp_path, {"claude": {"stdout_b64": base64.b64encode(raw).decode(), "plain": True}})
    vh.cont(rp, body, extra_env=env)
    calls = reviewer_costs(rp, body)
    assert any(c["usd"] == 0.7 and c["status"] == "observed" for c in calls)
    out = vh.cont(rp, body, extra_env=env)
    assert vh.decision(out) == {"decision": "blocked", "reason": "budget"}, (out.stdout, out.stderr)
    assert len(rh.launches(rp)) == 2


import pytest


@pytest.mark.parametrize("exit_command", ["continue", "abort"])
def test_dead_owner_reviewers_are_ended_even_when_budget_cannot_launch(af_bin, tmp_path, exit_command):
    rp, body = real_run(af_bin, tmp_path)
    proc = spawn(rp, body, rh.config(tmp_path, {"*": {"sleep": 60}}))
    survivor = None
    try:
        assert until(lambda: bool(rh.launches(rp)))
        survivor = rh.launches(rp)[0]["pid"]
        proc.kill()
        proc.communicate(timeout=15)
        assert alive(survivor)
        out = sh.af(rp, exit_command, "--run", body["run"])
        if exit_command == "continue":
            assert vh.decision(out) == {"decision": "blocked", "reason": "budget"}, (out.stdout, out.stderr)
        else:
            assert out.returncode == 0, (out.stdout, out.stderr)
        assert not alive(survivor)
        assert len(reviewer_costs(rp, body)) <= 4
    finally:
        stop(proc)
        if survivor and alive(survivor):
            os.kill(survivor, signal.SIGKILL)


def test_interrupt_preserves_already_observed_cost_without_adopting_reviews(af_bin, tmp_path):
    rp, body = real_run(af_bin, tmp_path, total=2.1)
    proc = spawn(rp, body, rh.config(tmp_path, {"claude": {"usd": 0.9}, "codex": {"sleep": 60}}))
    try:
        assert until(lambda: bool(rh.launches(rp, "codex")))
        proc.send_signal(signal.SIGINT)
        out, err = proc.communicate(timeout=20)
        assert proc.returncode == 130, (out, err)
        calls = reviewer_costs(rp, body)
        assert any(c["usd"] == 0.9 and c["status"] == "observed" for c in calls)
        assert rh.reviews(rp, body) == []
        out = vh.cont(rp, body)
        assert vh.decision(out) == {"decision": "blocked", "reason": "budget"}, (out.stdout, out.stderr)
    finally:
        stop(proc)


def test_finished_batch_is_rechecked_before_a_stale_controller_launches(af_bin, tmp_path):
    rp, body = real_run(af_bin, tmp_path, total=3.0)
    first = spawn(rp, body, {**rh.config(tmp_path, {"*": {"sleep": 3}}),
                            "AF_TEST_BUDGET_PAUSE": "after_review_return"})
    second = None
    try:
        assert until(lambda: bool(rh.launches(rp)))
        second = spawn(rp, body, {"AF_TEST_BUDGET_PAUSE": "before_review_lock"})
        stopped(second)
        stopped(first)  # results committed, owner dropped, outer advance still paused
        os.kill(second.pid, signal.SIGCONT)
        out, err = second.communicate(timeout=30)
        assert second.returncode == 0, (out, err)
        assert len(rh.launches(rp)) == 2
        assert len(reviewer_costs(rp, body)) == 4
    finally:
        if second is not None:
            stop(second)
        stop(first)


def test_budget_off_pin_keeps_integer_policy_bytes(af_bin, tmp_path):
    rp = sh.setup(af_bin, tmp_path)
    sh.team(rp, "schema: 1\nprofile: generic\npolicy_envelope:\n  attempt:\n    max_turns: 60\n    budget_usd: 5\n")
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    assert type(sh.one(rp, body["run"], "policy.pinned")["attempt"]["budget_usd"]) is int
