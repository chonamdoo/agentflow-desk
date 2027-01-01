"""Controller launch admission (§16.3), independent ledger accounting fixtures.

This does not claim host-session spend control or provider billing caps.
"""
from pathlib import Path

import pytest
import graph_helpers as gh
import ledger_fixture as lf
import start_helpers as sh


def cost(name, *, usd=None, reserved=None, status="observed", kind="reviewer", invocation="i5"):
    r = lf.cost_call(name, kind=kind, status=status, task=None, attempt=None, node_invocation=invocation)
    r["payload"]["usd"] = usd
    if reserved is not None:
        r["payload"]["reserved_usd"] = reserved
    return r


def at_review(af_bin, tmp_path, calls=(), *, total=1.0, each=0.4):
    repo = gh.repo(af_bin, tmp_path)
    rows = lf.base_run(**({"controller_budget": {"run_usd": total, "call_usd": each}} if total is not None else {}))
    rows += [gh.tree(lf.SHA_B), lf.edge_taken("i3", "exited", "verify", "i4"), gh.verify(lf.SHA_B),
             lf.edge_taken("i4", "green", "review", "i5"), *calls]
    return gh.Run(af_bin, repo, 1, rows)


def final(run):
    _, body = run.replay()
    return body["final"]


def test_budget_reserves_the_whole_review_batch_before_any_new_call(af_bin, tmp_path):
    run = at_review(af_bin, tmp_path, total=0.79)
    assert final(run) == {"decision": "blocked", "reason": "budget"}


def test_budget_charges_unknown_terminal_calls_their_full_reservation(af_bin, tmp_path):
    run = at_review(af_bin, tmp_path, [cost("old", reserved=0.4, status="incomplete", invocation="earlier"),
        cost("old", status="unobserved", invocation="earlier")])
    assert final(run) == {"decision": "blocked", "reason": "budget"}


def test_budget_deduplicates_terminal_observations_and_releases_unused_reservation(af_bin, tmp_path):
    run = at_review(af_bin, tmp_path, [cost("old", reserved=0.4, status="incomplete", invocation="earlier"),
        cost("old", usd=0.1, invocation="earlier"), cost("old", usd=0.1, invocation="earlier")])
    assert final(run) == {"decision": "review"}


def test_budget_preserves_actual_overruns_and_counts_all_distinct_retry_calls(af_bin, tmp_path):
    run = at_review(af_bin, tmp_path, [cost("retry-1", reserved=0.1, usd=0.3, invocation="earlier"),
        cost("retry-2", reserved=0.1, usd=0.1, invocation="earlier")])
    assert final(run) == {"decision": "blocked", "reason": "budget"}


def test_budget_never_treats_an_unreserved_unknown_controller_call_as_free(af_bin, tmp_path):
    run = at_review(af_bin, tmp_path, [cost("unknown", status="unobserved", invocation="earlier")])
    assert final(run) == {"decision": "blocked", "reason": "budget_unknown"}
    run.add(cost("unknown", usd=0.0, invocation="earlier"))  # actual later observation, not a budget reset
    assert final(run) == {"decision": "review"}


def test_budget_excludes_host_observations_without_hiding_them_from_cost_reports(af_bin, tmp_path):
    run = at_review(af_bin, tmp_path, [cost("host-observed", usd=99.0, kind="host", invocation=None),
        cost("host-unknown", status="unobserved", kind="host", invocation=None)])
    assert final(run) == {"decision": "review"}


def test_budget_does_not_request_a_second_reservation_for_an_inflight_review_batch(af_bin, tmp_path):
    run = at_review(af_bin, tmp_path, [cost("live-a", reserved=0.4, status="incomplete"),
        cost("live-b", reserved=0.4, status="incomplete")], total=0.8)
    assert final(run) == {"decision": "review"}


def test_start_pins_explicit_controller_budget_and_only_lowers_it_for_cli_and_job_ceiling(af_bin, tmp_path):
    rp = sh.setup(af_bin, tmp_path)
    sh.team(rp, "schema: 1\nprofile: generic\npolicy_envelope:\n  controller_budget:\n    run_usd: 2.0\n    call_usd: 0.4\n")
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)), "--budget", "1.5",
                           extra_env={"AF_JOB_BUDGET_USD": "1.0"})
    budget = sh.one(rp, body["run"], "policy.pinned")["controller_budget"]
    assert budget["run_usd"] == 1.0 and budget["call_usd"] == 0.4
    assert budget["job_ceiling_usd"] == 1.0
    # A later environment value cannot raise the immutable pin or affect replay.
    out = sh.af(rp, "replay", "--run", body["run"], extra_env={"AF_JOB_BUDGET_USD": "999"})
    assert out.returncode == 0, out.stderr
    assert sh.one(rp, body["run"], "policy.pinned")["controller_budget"] == budget


def test_default_host_workflow_does_not_enable_a_controller_budget_from_job_env(af_bin, tmp_path):
    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)), extra_env={"AF_JOB_BUDGET_USD": "0"})
    assert "controller_budget" not in sh.one(rp, body["run"], "policy.pinned")
    assert all("reserved_usd" not in r["payload"] for r in sh.records(rp, body["run"]) if r["type"] == "cost.call")


def test_start_budget_cannot_silently_choose_a_call_ceiling(af_bin, tmp_path):
    rp = sh.setup(af_bin, tmp_path)
    before = sh.residue(rp)
    out = sh.start(rp, "--spec", str(sh.spec_file(rp)), "--budget", "1.0")
    assert out.returncode == 2 and "controller_budget" in out.stderr
    assert sh.residue(rp) == before


def real_run(af_bin, tmp_path, *, total=1.0, retry_backoff=None):
    import review_helpers as rh
    import verify_helpers as vh
    paths = rh.write_fixture(tmp_path)
    rp = sh.setup(af_bin, tmp_path, install_args=rh.install_args(paths))
    policy = "" if total is None else f"  controller_budget:\n    run_usd: {total}\n    call_usd: 0.5\n"
    if retry_backoff is not None:
        policy += f"  provider_retry:\n    max: 3\n    backoff_s: [{retry_backoff}]\n"
    sh.team(rp, "schema: 1\nprofile: generic\n" + ("policy_envelope:\n" + policy if policy else ""))
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    sh.to_work(rp, body["run"], ws=sh.ws_of(body))
    vh.work(rp, body, {"flag.txt": "budget test\n"})
    return rp, body


def reviewer_costs(rp, body):
    return [r["payload"] for r in sh.records(rp, body["run"])
            if r["type"] == "cost.call" and r["payload"]["kind"] == "reviewer"]


def test_real_continue_denies_whole_batch_without_any_provider_launch(af_bin, tmp_path):
    import review_helpers as rh
    import verify_helpers as vh
    rp, body = real_run(af_bin, tmp_path, total=0.99)
    out = vh.cont(rp, body)
    assert vh.decision(out) == {"decision": "blocked", "reason": "budget"}, (out.stdout, out.stderr)
    assert reviewer_costs(rp, body) == []
    assert rh.launches(rp) == []


@pytest.mark.parametrize("stage,count", [("before_reservation", 0), ("after_reservation", 2)])
def test_reservation_crash_cuts_never_spawn_and_preserve_durable_debits(af_bin, tmp_path, stage, count):
    import signal
    import review_helpers as rh
    import verify_helpers as vh
    rp, body = real_run(af_bin, tmp_path)
    out = vh.cont(rp, body, extra_env={"AF_TEST_BUDGET_KILL": stage})
    assert out.returncode == -signal.SIGKILL, (out.stdout, out.stderr)
    calls = reviewer_costs(rp, body)
    assert len(calls) == count
    assert all(c["reserved_usd"] == 0.5 and c["status"] == "incomplete" for c in calls)
    assert rh.launches(rp) == []
    if stage == "before_reservation":
        out = vh.cont(rp, body)
        assert len(rh.launches(rp)) == 2, (out.stdout, out.stderr)
        assert len(reviewer_costs(rp, body)) == 4
    if stage == "after_reservation":
        out = vh.cont(rp, body)
        assert vh.decision(out) == {"decision": "blocked", "reason": "budget"}, (out.stdout, out.stderr)
        calls = reviewer_costs(rp, body)
        assert len(calls) == 4  # two durable reservations, two orphan confirmations
        assert all(c["status"] == "unobserved" and c["usd"] is None for c in calls[2:])
        assert rh.launches(rp) == []


@pytest.mark.parametrize("outage", ["provider", "unavailable"])
def test_retry_outages_cannot_hide_a_budget_block_from_replay(af_bin, tmp_path, outage):
    calls = [cost("spent", usd=0.3, reserved=0.5)]
    if outage == "provider":
        calls.append(lf.provider_error("spent", kind="reviewer", task=None, attempt=None))
    else:
        calls += [gh.review(lf.SHA_B, "unavailable", "a"), gh.review(lf.SHA_B, "unavailable", "b")]
    run = at_review(af_bin, tmp_path, calls)
    assert final(run) == {"decision": "blocked", "reason": "budget"}


def test_admitted_reviewers_receive_reserved_calls_and_provider_cap_hint(af_bin, tmp_path):
    """Requires an actual supported sandbox; host ENOSYS is a failure, never a skip."""
    import review_helpers as rh
    import verify_helpers as vh
    rp, body = real_run(af_bin, tmp_path)
    out = vh.cont(rp, body, extra_env=rh.config(tmp_path, {"claude": {"usd": 0.1}}))
    launches = rh.launches(rp)
    assert len(launches) == 2, (out.stdout, out.stderr)
    calls = reviewer_costs(rp, body)
    assert len(calls) == 4 and all(c["reserved_usd"] == 0.5 for c in calls[:2])
    claude = rh.launches(rp, "claude")[0]["argv"]
    assert claude[claude.index("--max-budget-usd") + 1] == "0.500000"
    assert "--max-budget-usd" not in rh.launches(rp, "codex")[0]["argv"]
    assert len(rh.reviews(rp, body)) == 2
    report = sh.report(sh.af(rp, "cost", "--run", body["run"]))
    reviewers = [c for c in report["calls"] if c["kind"] == "reviewer"]
    assert len(reviewers) == 2 and all(c["reserved_usd"] == 0.5 for c in reviewers)
    assert any(c["usd"] is None for c in reviewers)  # reservation is not measured usage


def test_budget_status_is_read_only_and_exposes_the_supported_abort_exit(af_bin, tmp_path):
    import json
    import verify_helpers as vh
    rp, body = real_run(af_bin, tmp_path, total=0.99)
    out = vh.cont(rp, body)
    assert vh.decision(out) == {"decision": "blocked", "reason": "budget"}
    before = sh.records(rp, body["run"])
    status = sh.af(rp, "status", "--run", body["run"])
    line = next(x for x in status.stdout.splitlines() if x.startswith("status_json: "))
    projected = json.loads(line[len("status_json: "):])
    assert projected["reason"] == "budget"
    command = projected["next_command"]
    assert command == f"af abort --run {body['run']}"
    assert sh.lines(status)["next_command"] == command
    assert command in projected["detail"]
    assert "immutable" in projected["detail"]
    assert sh.records(rp, body["run"]) == before
    assert sh.af(rp, *command.split()[1:]).returncode == 0


def test_concurrent_continue_cannot_reserve_or_launch_a_second_batch(af_bin, tmp_path):
    import subprocess
    import time
    import install_helpers as ih
    import review_helpers as rh
    import verify_helpers as vh
    rp, body = real_run(af_bin, tmp_path)
    slow = rh.config(tmp_path, {"*": {"sleep": 5}})
    first = subprocess.Popen([str(rp.binary), "continue", "--run", body["run"]], cwd=rp.leader,
                             env=ih.env(rp.home, slow, path="/usr/bin:/bin"),
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        deadline = time.monotonic() + 20
        while not rh.launches(rp) and time.monotonic() < deadline and first.poll() is None:
            time.sleep(0.05)
        assert len(rh.launches(rp)) == 1
        before = reviewer_costs(rp, body)
        assert len(before) == 2 and all(c["reserved_usd"] == 0.5 for c in before)
        second = vh.cont(rp, body, "--wait-max", "0", extra_env=slow)
        assert sh.report(second)["observed"]["review"] == "in_progress", (second.stdout, second.stderr)
        assert reviewer_costs(rp, body) == before
        out, err = first.communicate(timeout=120)
        assert first.returncode == 0, (out, err)
        assert len(rh.launches(rp)) == 2
        assert len(reviewer_costs(rp, body)) == 4
    finally:
        if first.poll() is None:
            first.kill()
            first.communicate(timeout=10)
