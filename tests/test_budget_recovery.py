"""Budget review follow-up: actual processes, retained observations, and stale snapshots."""
import base64
import json
import os
import signal
import subprocess
import time
from pathlib import Path

import pytest

import install_helpers as ih
import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh
from test_budget_admission import real_run, reviewer_costs


@pytest.fixture(scope="session")
def af_seam_bin() -> Path:
    configured = os.environ.get("AF_SEAM_BIN", "")
    assert configured, (
        "AF_SEAM_BIN is required for AF_TEST_BUDGET_PAUSE tests: "
        "build with `--features af-cli/test-seams` and set AF_SEAM_BIN"
    )
    path = Path(configured)
    assert path.is_absolute() and path.is_file() and os.access(path, os.X_OK), (
        f"AF_SEAM_BIN must be an executable absolute path: {configured!r}"
    )
    return path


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
    assert any(c.get("usd") == 0.7 and c["status"] == "observed" for c in calls)
    out = vh.cont(rp, body, extra_env=env)
    assert vh.decision(out) == {"decision": "blocked", "reason": "budget"}, (out.stdout, out.stderr)
    assert len(rh.launches(rp)) == 2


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
        assert any(c.get("usd") == 0.9 and c["status"] == "observed" for c in calls)
        assert rh.reviews(rp, body) == []
        out = vh.cont(rp, body)
        assert vh.decision(out) == {"decision": "blocked", "reason": "budget"}, (out.stdout, out.stderr)
    finally:
        stop(proc)


def test_finished_batch_is_rechecked_before_a_stale_controller_launches(af_seam_bin, tmp_path):
    rp, body = real_run(af_seam_bin, tmp_path, total=3.0)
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


def test_budget_enforcement_limits_are_explicit_and_absent_by_default(af_bin, tmp_path):
    rp, body = real_run(af_bin, tmp_path, total=0.99)
    out = vh.cont(rp, body)
    limits = sh.report(out)["observed"]["controller_launch_admission"]
    assert limits == {"coverage": "controller_spawned_only", "billing_hard_cap": False,
                      "provider_cap_support": {"claude": "advisory_flag", "codex": "none"}}
    rp = sh.setup(af_bin, tmp_path / "off")
    body, out = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    assert "controller_launch_admission" not in out.stdout


@pytest.mark.parametrize("exit_command", ["continue", "abort"])
def test_unconfirmed_survivor_preserves_pid_receipts_for_supported_recovery(af_bin, tmp_path, exit_command):
    rp, body = real_run(af_bin, tmp_path)
    proc = spawn(rp, body, rh.config(tmp_path, {"*": {"sleep": 60}}))
    survivor = None
    try:
        assert until(lambda: bool(rh.launches(rp)))
        survivor = rh.launches(rp)[0]["pid"]
        proc.kill()
        proc.communicate(timeout=15)
        receipts = list(sh.state_root(rp).rglob("reviewer-claude"))
        assert receipts
        original = [(p, p.read_bytes()) for p in receipts]
        out = sh.af(rp, exit_command, "--run", body["run"], extra_env={"AF_TEST_BUDGET_STOP_FAIL": "1"})
        if exit_command == "abort":
            assert out.returncode == 4, (out.stdout, out.stderr)
            abort_body = json.loads(out.stdout.splitlines()[0])
            assert abort_body["accepted"] is True and abort_body["run"] == body["run"], abort_body
            assert abort_body["pending"], abort_body
        else:
            assert out.returncode == 2 and "PID receipts preserved" in out.stderr
        assert alive(survivor)
        assert all(p.read_bytes() == b for p, b in original)
        assert len(reviewer_costs(rp, body)) == 2
        out = sh.af(rp, exit_command, "--run", body["run"])
        if exit_command == "continue":
            assert vh.decision(out) == {"decision": "blocked", "reason": "budget"}
        else:
            assert out.returncode == 0, (out.stdout, out.stderr)
        assert not alive(survivor)
    finally:
        stop(proc)
        if survivor and alive(survivor):
            os.kill(survivor, signal.SIGKILL)


def test_owner_death_between_outer_snapshot_and_lock_is_settled_without_relaunch(af_seam_bin, tmp_path):
    rp, body = real_run(af_seam_bin, tmp_path)
    first = spawn(rp, body, rh.config(tmp_path, {"*": {"sleep": 60}}))
    second = None
    survivor = None
    try:
        assert until(lambda: bool(rh.launches(rp)))
        survivor = rh.launches(rp)[0]["pid"]
        second = spawn(rp, body, {"AF_TEST_BUDGET_PAUSE": "before_review_lock"})
        stopped(second)
        first.kill()
        first.communicate(timeout=15)
        os.kill(second.pid, signal.SIGCONT)
        out, err = second.communicate(timeout=20)
        assert second.returncode == 2, (out, err)
        report = json.loads(out.splitlines()[0])
        assert report["decision"] == {"decision": "blocked", "reason": "budget"}
        assert report["observed"]["review"] == "not_launched"
        assert len(reviewer_costs(rp, body)) == 4
        assert not alive(survivor)
    finally:
        if second:
            stop(second)
        stop(first)
        if survivor and alive(survivor):
            os.kill(survivor, signal.SIGKILL)


def test_resultless_unpriced_envelope_remains_unobserved_and_never_zero(af_bin, tmp_path):
    rp, body = real_run(af_bin, tmp_path, total=2.1)
    raw = json.dumps({"type": "result", "subtype": "error_max_budget_usd", "is_error": True}).encode()
    env = rh.config(tmp_path, {"claude": {"stdout_b64": base64.b64encode(raw).decode(), "plain": True}})
    vh.cont(rp, body, extra_env=env)
    calls = reviewer_costs(rp, body)
    claude = [c for c in calls if c["call_id"] == calls[0]["call_id"]]
    assert any(c["status"] == "unobserved" and c["usd"] is None for c in claude)
    report = sh.report(sh.af(rp, "cost", "--run", body["run"]))
    assert report["summary"]["usd"] is None


def test_interrupted_outage_cost_does_not_masquerade_as_provider_recovery(af_bin, tmp_path):
    rp, body = real_run(af_bin, tmp_path, total=10, retry_backoff=0)
    error = {"usd": 0, "exit": 1, "envelope": {"subtype": "error_during_execution",
             "is_error": True, "error_status": 429}}
    first = vh.cont(rp, body, extra_env=rh.config(tmp_path, {"claude": error}, "first-outage.json"))
    assert vh.decision(first)["reason"] == "provider_unavailable", (first.stdout, first.stderr)
    pids = {c["pid"] for c in rh.launches(rp, "codex")}
    proc = spawn(rp, body, rh.config(tmp_path, {"claude": error, "codex": {"sleep": 60}}, "next-outage.json"))
    try:
        assert until(lambda: any(c["pid"] not in pids for c in rh.launches(rp, "codex")))
        proc.send_signal(signal.SIGINT)
        out, err = proc.communicate(timeout=20)
        assert proc.returncode == 130, (out, err)
        errors = [r["payload"] for r in sh.records(rp, body["run"]) if r["type"] == "provider.error"]
        assert len(errors) == 2 and all(e["category"] == "rate_limit" for e in errors)
        replay = sh.report(sh.af(rp, "replay", "--run", body["run"]))
        assert replay["final"]["reason"] == "provider_unavailable"
        calls = reviewer_costs(rp, body)
        observed = {c["call_id"] for c in calls if c["status"] == "observed" and c["usd"] == 0}
        assert {e["call_id"] for e in errors} <= observed
    finally:
        stop(proc)


@pytest.mark.parametrize("response_failed", [False, True])
def test_cost_recovery_requires_the_same_call_to_have_no_provider_error(af_bin, tmp_path, response_failed):
    """Independent ledger oracle: USD zero alone is neither failure nor success."""
    import ledger_fixture as lf
    from test_budget_admission import at_review, cost, final
    calls = [cost("old", status="incomplete", reserved=0.5),
             lf.provider_error("old", "rate_limit", kind="reviewer", task=None, attempt=None),
             cost("old", usd=0), cost("new", status="incomplete", reserved=0.5)]
    if response_failed:
        calls.append(lf.provider_error("new", "rate_limit", kind="reviewer", task=None, attempt=None))
    calls.append(cost("new", usd=0))
    body = final(at_review(af_bin, tmp_path, calls, total=10, each=0.5))
    if response_failed:
        assert body["reason"] == "provider_unavailable"
    else:
        assert body == {"decision": "review"}


@pytest.mark.parametrize("conflict", [None, "missing", "kind", "task", "attempt", "off"])
def test_late_outage_is_bound_to_its_explicit_call_not_the_current_invocation(af_bin, tmp_path, conflict):
    import ledger_fixture as lf
    from test_budget_admission import at_review, cost, final
    pre = cost("late", status="incomplete", reserved=None if conflict == "off" else 0.5)
    pre.update(task="owner-task", attempt=1)
    prefix = [pre, lf.node_entered("i6", "work", "agent_step", task="t1")]
    terminal = cost("late", usd=0.1)
    terminal.update(task="owner-task", attempt=1)
    baseline = final(at_review(af_bin, tmp_path / "baseline", [*prefix, terminal], total=None if conflict == "off" else 10))
    error = lf.provider_error("late", "rate_limit", kind="reviewer", task="owner-task", attempt=1)
    if conflict == "missing":
        error.update(task=None, attempt=None)
    elif conflict == "kind":
        error["payload"]["kind"] = "worker"
    elif conflict == "task":
        error["task"] = "different-task"
    elif conflict == "attempt":
        error["attempt"] = 2
    late = final(at_review(af_bin, tmp_path / "late", [*prefix, error, terminal], total=None if conflict == "off" else 10))
    if conflict in {"kind", "task", "attempt", "off"}:
        assert late["reason"] == "provider_unavailable"  # incompatible facts cannot lend an owner
    else:
        assert late == baseline  # old invocation's failure cannot block a new work invocation


def test_default_off_resultless_usage_keeps_legacy_unknown_and_outage(af_bin, tmp_path):
    rp, body = real_run(af_bin, tmp_path, total=None, retry_backoff=0)
    error = {"usd": 0, "exit": 1, "envelope": {"subtype": "error_during_execution", "is_error": True, "error_status": 429}}
    first = vh.cont(rp, body, extra_env=rh.config(tmp_path, {"claude": error, "codex": {"stderr": "no usage\n"}}, "off-first.json"))
    assert vh.decision(first)["reason"] == "provider_unavailable"
    raw = json.dumps({"type": "result", "subtype": "error_during_execution", "is_error": True, "total_cost_usd": 0.2}).encode()
    out = vh.cont(rp, body, extra_env=rh.config(tmp_path, {"claude": {"stdout_b64": base64.b64encode(raw).decode(), "plain": True},
                                                       "codex": {"stderr": "no usage\n"}}, "off-next.json"))
    calls = reviewer_costs(rp, body)
    pre = [c for c in calls if c["status"] == "incomplete"]
    assert len(pre) == 4
    result = next(c for c in reversed(calls) if c["call_id"] == pre[2]["call_id"])
    assert result["status"] == "unobserved" and result["usd"] is None
    assert result["model_observed"] is None and result["input_tokens"] is None
    assert vh.decision(out)["reason"] == "provider_unavailable", (out.stdout, out.stderr)


@pytest.mark.parametrize("backoff", [0, 60])
def test_fresh_outage_gate_honors_backoff_after_the_outer_snapshot(af_seam_bin, tmp_path, backoff):
    rp, body = real_run(af_seam_bin, tmp_path, total=10, retry_backoff=backoff)
    error = {"usd": 0, "exit": 1, "envelope": {"subtype": "error_during_execution", "is_error": True, "error_status": 429}}
    first = spawn(rp, body, {**rh.config(tmp_path, {"claude": error, "codex": {"sleep": 3}}),
                            "AF_TEST_BUDGET_PAUSE": "after_review_return"})
    second = None
    try:
        assert until(lambda: bool(rh.launches(rp)))
        second = spawn(rp, body, {"AF_TEST_BUDGET_PAUSE": "before_review_lock"})
        stopped(second)
        stopped(first)
        before = reviewer_costs(rp, body)
        os.kill(second.pid, signal.SIGCONT)
        out, err = second.communicate(timeout=30)
        report = json.loads(out.splitlines()[0])
        if backoff:
            assert reviewer_costs(rp, body) == before
            assert report["observed"]["review"] == "not_launched"
            assert report["decision"]["reason"] == "provider_unavailable"
        else:
            assert len(reviewer_costs(rp, body)) == len(before) + 4
            assert report["observed"]["review"] == "ran"
    finally:
        if second is not None:
            stop(second)
        stop(first)
