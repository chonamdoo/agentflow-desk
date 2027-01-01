"""Read-only cost reports (§16.2), independent ledger fixtures; 원장 #260 유지."""
from __future__ import annotations

import json
from pathlib import Path

import pytest
import graph_helpers as gh
import ledger_fixture as lf


def call(name, usd=None, *, status="observed", invocation="i-work", task="t1", attempt=1):
    r = lf.cost_call(name, status=status, task=task, attempt=attempt, node_invocation=invocation)
    r["payload"].update(usd=usd, input_tokens=10, cache_creation_input_tokens=10,
                         cache_read_input_tokens=20, output_tokens=5)
    return r


def fixture(af_bin, tmp_path, calls):
    repo = gh.repo(af_bin, tmp_path)
    records = lf.base_run() + [lf.node_entered("i-work", "implement/work", "agent_step", task="t1")] + calls
    path = lf.write_run(repo / ".git", lf.run_id(1), records)
    return repo, path


def report(af_bin, repo, *args):
    out = gh.af(af_bin, repo, "cost", *args)
    assert out.returncode == 0, out.stderr
    return json.loads(out.stdout)


def test_cost_deduplicates_lifecycle_records_and_never_counts_unknown_as_zero(af_bin, tmp_path):
    repo, path = fixture(af_bin, tmp_path, [call("a", status="incomplete"), call("a", 0.25),
                                          call("b", status="unobserved")])
    before = path.read_bytes()
    tree = {str(p.relative_to(repo)): (p.stat().st_mtime_ns, p.read_bytes())
            for p in repo.rglob("*") if p.is_file()}
    body = report(af_bin, repo, "--run", lf.run_id(1))
    assert body["summary"]["calls"] == 2
    assert body["summary"]["usd"] is None
    assert body["summary"]["known_usd"] == 0.25
    assert body["summary"]["usd_missing"] == 1
    assert body["summary"]["usd_null_ratio"] == 0.5
    assert body["summary"]["input_tokens"] is None
    assert [c["call_id"] for c in body["calls"]] == ["a", "b"]
    assert body["calls"][1]["usd"] is None
    assert path.read_bytes() == before
    assert tree == {str(p.relative_to(repo)): (p.stat().st_mtime_ns, p.read_bytes())
                    for p in repo.rglob("*") if p.is_file()}


def test_cost_attributes_calls_to_their_recorded_invocation_and_keeps_unknown_groups(af_bin, tmp_path):
    repo, _ = fixture(af_bin, tmp_path, [call("a", 0.25), call("b", 0.5, invocation="missing", task=None)])
    body = report(af_bin, repo, "--run", lf.run_id(1), "--by", "path")
    groups = {r["key"]: r for r in body["groups"]}
    assert groups["implement/work"]["calls"] == 1
    assert groups[None]["calls"] == 1
    assert body["summary"]["node_attribution_ratio"] == 0.5
    assert body["summary"]["task_attribution_ratio"] == 0.5
    assert body["summary"]["usd"] == 0.75
    assert body["calls"][0]["cache_hit_ratio"] == 0.5


def test_cost_since_keeps_identical_call_ids_in_different_runs_separate(af_bin, tmp_path):
    repo, _ = fixture(af_bin, tmp_path, [call("same", 0.25)])
    lf.write_run(repo / ".git", lf.run_id(2), lf.base_run() + [call("same", 0.5)])
    body = report(af_bin, repo, "--since", "2020-01-01T00:00:00Z", "--by", "run")
    assert body["summary"]["calls"] == 2 and body["summary"]["usd"] == 0.75
    assert len(body["runs"]) == 2 and len(body["groups"]) == 2
    empty = report(af_bin, repo, "--since", "2099-01-01T00:00:00Z")
    assert empty["summary"]["calls"] == 0
    assert empty["summary"]["usd_null_ratio"] is None


def test_cost_refuses_a_corrupt_ledger_instead_of_reporting_a_valid_prefix(af_bin, tmp_path):
    repo, path = fixture(af_bin, tmp_path, [call("a", 0.25)])
    path.write_bytes(path.read_bytes() + b'{torn')
    before = path.read_bytes()
    for args in [("--run", lf.run_id(1)), ("--since", "2020-01-01T00:00:00Z")]:
        out = gh.af(af_bin, repo, "cost", *args)
        assert out.returncode != 0 and out.stdout == ""
        assert "ledger" in out.stderr.lower()
    assert path.read_bytes() == before


@pytest.mark.parametrize("args", [[], ["--since", "2026-02-30T00:00:00Z"],
    ["--since", "2026-01-01T24:00:00Z"], ["--since", "yesterday"],
    ["--run", lf.run_id(1), "--since", "2020-01-01T00:00:00Z"],
    ["--run", lf.run_id(1), "--by", "guess"], ["--run", lf.run_id(1), "--run", lf.run_id(1)]])
def test_cost_rejects_ambiguous_or_invalid_arguments(af_bin, tmp_path, args):
    repo = gh.repo(af_bin, tmp_path)
    out = gh.af(af_bin, repo, "cost", *args)
    assert out.returncode == 2 and out.stdout == ""


def test_cost_retains_requested_and_observed_models_and_does_not_invent_strata(af_bin, tmp_path):
    c = call("alias", 0.0)
    c["payload"].update(model_requested="requested-model", model_observed="observed-model")
    repo, _ = fixture(af_bin, tmp_path, [c])
    body = report(af_bin, repo, "--run", lf.run_id(1), "--by", "model")
    assert body["groups"][0]["key"] == "observed-model"
    assert body["calls"][0]["model_requested"] == "requested-model"
    assert body["summary"]["usd"] == 0.0 and body["summary"]["usd_missing"] == 0
    strata = report(af_bin, repo, "--run", lf.run_id(1), "--by", "strata")
    assert strata["groups"][0]["key"] is None


def test_cost_incomplete_calls_are_visible_but_not_measured(af_bin, tmp_path):
    repo, _ = fixture(af_bin, tmp_path, [call("pending", 999.0, status="incomplete")])
    body = report(af_bin, repo, "--run", lf.run_id(1))
    assert body["summary"]["calls"] == 1
    assert body["calls"][0]["status"] == "incomplete"
    assert body["summary"]["usd"] is None and body["summary"]["known_usd"] == 0.0
    assert body["summary"]["input_tokens"] is None


def test_cost_attempt_groups_do_not_merge_the_same_attempt_number_across_runs(af_bin, tmp_path):
    repo, _ = fixture(af_bin, tmp_path, [call("a", 1.0)])
    lf.write_run(repo / ".git", lf.run_id(2), lf.base_run() + [call("a", 2.0)])
    body = report(af_bin, repo, "--since", "2020-01-01T00:00:00Z", "--by", "attempt")
    assert {tuple(sorted(g["key"].items())) for g in body["groups"]} == {
        tuple(sorted({"run": lf.run_id(n), "attempt": 1}.items())) for n in (1, 2)}


def test_cost_never_follows_a_replaced_run_directory(af_bin, tmp_path):
    repo, path = fixture(af_bin, tmp_path, [call("a", 1.0)])
    old = path.parent
    moved = old.with_name("outside-run")
    old.rename(moved)
    old.symlink_to(moved, target_is_directory=True)
    for args in [("--run", lf.run_id(1)), ("--since", "2020-01-01T00:00:00Z")]:
        out = gh.af(af_bin, repo, "cost", *args)
        assert out.returncode != 0 and out.stdout == ""
    assert (moved / "ledger.jsonl").read_bytes() == path.read_bytes()


def test_cost_missing_final_invocation_keeps_the_call_start_attribution(af_bin, tmp_path):
    pre = call("a", status="incomplete", invocation="i-work")
    final = call("a", 0.25, invocation=None)
    records = [pre, lf.node_entered("i-review", "verify/review", "review"), final]
    repo, _ = fixture(af_bin, tmp_path, records)
    body = report(af_bin, repo, "--run", lf.run_id(1))
    assert body["calls"][0]["path"] == "implement/work"
    assert body["calls"][0]["node_invocation"] == "i-work"


def test_cost_rejects_a_reused_call_id_with_conflicting_owner_metadata(af_bin, tmp_path):
    pre, final = call("a", status="incomplete"), call("a", 0.25)
    final["payload"]["kind"] = "reviewer"
    repo, _ = fixture(af_bin, tmp_path, [pre, final])
    out = gh.af(af_bin, repo, "cost", "--run", lf.run_id(1))
    assert out.returncode == 2 and out.stdout == ""
    assert "conflicting" in out.stderr.lower()


def test_cost_since_uses_inclusive_creation_boundary_and_keeps_whole_runs(af_bin, tmp_path):
    repo, path = fixture(af_bin, tmp_path, [call("a", 0.25)])
    records = lf.base_run() + [call("b", 0.5)]
    records[0]["ts"] = "2027-02-01T00:00:00Z"
    lf.write_run(repo / ".git", lf.run_id(2), records)
    body = report(af_bin, repo, "--since", "2027-02-01T00:00:00Z")
    assert body["runs"] == [lf.run_id(2)]
    assert body["summary"]["usd"] == 0.5
    assert path.exists()


@pytest.mark.parametrize("bad", ["negative_usd", "token_sum_overflow"])
def test_cost_rejects_invalid_or_overflowing_amounts(af_bin, tmp_path, bad):
    a, b = call("a", 0.25), call("b", 0.5)
    if bad == "negative_usd":
        a["payload"]["usd"] = -1.0
    else:
        a["payload"]["input_tokens"] = (1 << 64) - 1
        b["payload"]["input_tokens"] = 1
    repo, _ = fixture(af_bin, tmp_path, [a, b])
    out = gh.af(af_bin, repo, "cost", "--run", lf.run_id(1))
    assert out.returncode == 2 and out.stdout == ""


def test_cost_does_not_backfill_an_unknown_start_owner_from_a_later_node(af_bin, tmp_path):
    repo = gh.repo(af_bin, tmp_path)
    pre = call("a", status="incomplete", invocation=None, task=None, attempt=None)
    final = call("a", 0.25, invocation=None, task=None, attempt=None)
    lf.write_run(repo / ".git", lf.run_id(1), lf.base_run() + [pre,
        lf.node_entered("later", "later/work", "agent_step"), final])
    body = report(af_bin, repo, "--run", lf.run_id(1))
    assert body["calls"][0]["path"] is None
    assert body["calls"][0]["node_invocation"] is None
    assert body["summary"]["node_attribution_ratio"] == 0.0


def test_cost_tracks_real_spec_plan_work_edge_entries_without_node_entered_copies(af_bin, tmp_path):
    import start_helpers as sh
    rp = sh.setup(af_bin, tmp_path)
    started, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = started["run"], sh.ws_of(started)
    sh.to_work(rp, run, ws=ws)
    records = sh.records(rp, run)
    work_edge = next(r for r in reversed(records) if r["type"] == "edge.taken" and r["payload"]["to_path"] == "work")
    inv = work_edge["payload"]["to_invocation"]
    assert not any(r["type"] == "node.entered" and r["payload"]["invocation"] == inv for r in records)
    host = next(r for r in reversed(records) if r["type"] == "cost.call" and r["payload"]["kind"] == "host")
    before = (rp.common / "agent-flow/runs" / run / "ledger.jsonl").read_bytes()
    result = sh.af(rp, "cost", "--run", run, "--by", "path")
    assert result.returncode == 0, result.stderr
    row = next(c for c in json.loads(result.stdout)["calls"] if c["call_id"] == host["payload"]["call_id"])
    assert host["payload"].get("node_invocation") is None
    assert {r["payload"]["invocation"] for r in records if r["type"] == "render.emitted"} >= {"i2", inv}
    # The initial host attempt spans plan and work; its missing node owner
    # must not be invented from either the start-active SPEC or latest work.
    assert row["node_invocation"] is None
    assert row["path"] is None
    assert row["stage"] is None
    assert (rp.common / "agent-flow/runs" / run / "ledger.jsonl").read_bytes() == before


def test_cost_explicit_edge_invocation_resolves_path_without_inventing_kind(af_bin, tmp_path):
    repo = gh.repo(af_bin, tmp_path)
    records = lf.base_run() + [call("explicit-work", 0.25, invocation="i3")]
    assert not any(r["type"] == "node.entered" and r["payload"]["invocation"] == "i3" for r in records)
    lf.write_run(repo / ".git", lf.run_id(1), records)
    body = report(af_bin, repo, "--run", lf.run_id(1))
    assert body["calls"][0]["path"] == "work"
    assert body["calls"][0]["stage"] is None


def test_cost_explicit_terminal_owner_can_enrich_a_missing_owner(af_bin, tmp_path):
    pre = call("a", status="incomplete", invocation=None, task=None, attempt=None)
    final = call("a", 0.25, invocation="i-work", task="t1", attempt=1)
    repo, _ = fixture(af_bin, tmp_path, [pre, final])
    body = report(af_bin, repo, "--run", lf.run_id(1))
    row = body["calls"][0]
    assert row["node_invocation"] == "i-work" and row["path"] == "implement/work"
    assert row["task"] == "t1" and row["attempt"] == 1
    assert body["summary"]["usd"] == 0.25


@pytest.mark.parametrize("stage", ["before_index_open", "after_index_read"])
def test_cost_since_refuses_a_run_index_swapped_for_an_empty_external_directory(af_bin, tmp_path, stage):
    import os
    import signal
    import subprocess
    import time
    repo = gh.repo(af_bin, tmp_path)
    runs = repo / ".git/agent-flow/runs"
    runs.mkdir(exist_ok=True)
    if stage == "before_index_open":
        lf.write_run(repo / ".git", lf.run_id(1), lf.base_run() + [call("a", 1.0)])
    outside = tmp_path / "outside-empty"
    outside.mkdir()
    proc = subprocess.Popen([str(af_bin), "cost", "--since", "2020-01-01T00:00:00Z"],
        cwd=repo, env=gh.env(repo, {"AF_TEST_COST_PAUSE": stage}), stdout=subprocess.PIPE,
        stderr=subprocess.PIPE, text=True)
    try:
        deadline = time.monotonic() + 15
        while True:
            pid, status = os.waitpid(proc.pid, os.WUNTRACED | os.WNOHANG)
            if pid:
                if not os.WIFSTOPPED(status):
                    proc.returncode = os.waitstatus_to_exitcode(status)
                assert os.WIFSTOPPED(status), "cost did not reach its deterministic pause"
                break
            assert time.monotonic() < deadline, "cost pause timed out"
            time.sleep(0.01)
        runs.rename(runs.with_name("runs-original"))
        runs.symlink_to(outside, target_is_directory=True)
        os.kill(proc.pid, signal.SIGCONT)
        stdout, stderr = proc.communicate(timeout=30)
        assert proc.returncode == 2, (stdout, stderr)
        assert stdout == ""
        assert list(outside.iterdir()) == []
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.communicate()


def test_cost_empty_run_index_is_zero_without_creating_the_index(af_bin, tmp_path):
    repo = gh.repo(af_bin, tmp_path)
    runs = repo / ".git/agent-flow/runs"
    existed = runs.exists()
    body = report(af_bin, repo, "--since", "2020-01-01T00:00:00Z")
    assert body["runs"] == [] and body["calls"] == []
    assert body["summary"]["usd"] == 0 and body["summary"]["calls"] == 0
    assert runs.exists() == existed
