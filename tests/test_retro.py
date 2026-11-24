"""Read-only factory ledger analyzer (`af retro [--run <id>] [--json]`)."""
from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path

import pytest
import graph_helpers as gh
import ledger_fixture as lf


def _snapshot_tree(root: Path) -> dict[str, tuple]:
    snap: dict[str, tuple] = {}
    for dirpath, dirnames, filenames in os.walk(root, followlinks=False):
        dp = Path(dirpath)
        for name in sorted(dirnames):
            p = dp / name
            rel = str(p.relative_to(root))
            if p.is_symlink():
                snap[rel] = ("symlink", os.readlink(p))
            else:
                snap[rel] = ("dir",)
        for name in sorted(filenames):
            p = dp / name
            rel = str(p.relative_to(root))
            if p.is_symlink():
                snap[rel] = ("symlink", os.readlink(p))
            else:
                st = p.lstat()
                snap[rel] = ("file", st.st_mtime_ns, p.read_bytes())
    return snap


def _review(verdict: str, *, ungrounded: int = 0, coverage_state: str = "complete") -> dict:
    return lf.rec("evidence.review", {
        "sha": lf.SHA_A,
        "tree_hash": lf.SHA_A,
        "verdict": verdict,
        "reviewer": "codex",
        "angle": "generalist",
        "provenance": {
            "provider_path": "/bin/codex",
            "provider_version": "1.0",
            "provider_digest": lf.DIGEST,
            "template_digest": lf.DIGEST,
            "render_format": "1",
        },
        "coverage": {
            "total": 4,
            "reviewed": 4 if coverage_state == "complete" else 2,
            "skipped": 0 if coverage_state == "complete" else 2,
            "unmentioned": 0,
            "excluded": 0,
            "terminal_state": coverage_state,
            "require_full_coverage": True,
        },
        "grounding": {
            "findings_total": ungrounded + 1,
            "findings_grounded": 1,
            "findings_relocated": 0,
            "findings_ungrounded": ungrounded,
            "contradiction_overridden": False,
        },
    })


def _skill_read(
    skill: str,
    file: str,
    *,
    line: int,
    attempt: int = 1,
    offset: int = 1,
    limit: int = 40,
    coverage: str = "partial",
) -> dict:
    return lf.rec("skill.read", {
        "invocation": "i3",
        "attempt": attempt,
        "skill": skill,
        "file": file,
        "sha256": lf.DIGEST,
        "offset": offset,
        "limit": limit,
        "coverage": coverage,
        "line": line,
    })


def _troubled_records() -> list[dict]:
    v1 = lf.evidence_verify(lf.SHA_A, "fail")
    v1["payload"]["flaky"] = True
    v1["payload"]["observed"] = [{"gate": "cargo-test", "outcome": "fail", "flaky": True}]
    v2 = lf.evidence_verify(lf.SHA_A, "fail")
    v2["payload"]["observed"] = [{"gate": "cargo-test", "outcome": "fail", "flaky": False}]

    c1 = lf.cost_call("w1", status="observed", node_invocation="i3")
    c1["payload"].update(
        usd=0.35,
        format=2,
        effort="high",
        effort_origin="explicit",
        effort_observed="low",
        model_origin="explicit",
    )
    c2 = lf.cost_call("r1", kind="reviewer", status="unobserved", node_invocation="i3")
    c2["payload"].update(usd=None)

    ren = lf.render_emitted("i3", attempt=2)
    ren["payload"]["skills"] = [
        {"name": "security-audit", "sha256": lf.DIGEST, "bytes": 1024, "cause": "attach"}
    ]
    ren["payload"]["budget"] = {"per_node_max": 512, "used": 1024, "over": True}
    ren["payload"]["truncated"] = ["references/ATTACK-CLASSES.md"]
    ren["payload"]["rework_reasons"] = {
        "reviews": [10],
        "verify": [8],
        "withheld_lines": 0,
        "truncated": False,
    }

    return lf.base_run() + [
        v1,
        v2,
        c1,
        c2,
        _review("request-changes", ungrounded=2, coverage_state="partial"),
        _review("request-changes"),
        ren,
        _skill_read("security-audit", "SKILL.md", line=1, attempt=1, offset=1),
        _skill_read("security-audit", "SKILL.md", line=2, attempt=1, offset=1),
        _skill_read("security-audit", "SKILL.md", line=3, attempt=1, offset=1),
        _skill_read("security-audit", "SKILL.md", line=4, attempt=1, offset=41),
        lf.rec("run.done", {"sha": lf.SHA_A}),
    ]


def test_retro_is_strictly_read_only_deterministic_and_emits_structured_recommendations(af_bin, tmp_path):
    repo = gh.repo(af_bin, tmp_path)
    run1 = lf.run_id(1)
    run2 = lf.run_id(2)
    p1 = lf.write_run(repo / ".git", run1, _troubled_records())
    c_ok = lf.cost_call("ok1", status="observed", node_invocation="i3")
    c_ok["payload"].update(
        usd=0.10,
        format=2,
        effort="high",
        effort_origin="explicit",
        effort_observed="high",
        model_origin="explicit",
    )
    lf.write_run(
        repo / ".git",
        run2,
        lf.base_run() + [lf.evidence_verify(lf.SHA_A, "green"), c_ok, lf.rec("run.done", {"sha": lf.SHA_A})],
    )

    before_ledger = p1.read_bytes()
    before_tree = _snapshot_tree(tmp_path)

    out_all = gh.af(af_bin, repo, "retro", "--json")
    assert out_all.returncode == 0, out_all.stderr
    out_all_again = gh.af(af_bin, repo, "retro", "--json")
    assert out_all_again.returncode == 0, out_all_again.stderr
    assert out_all.stdout == out_all_again.stdout

    body = json.loads(out_all.stdout)
    assert body["format"] == "af-retro/1"
    assert body["read_only"] is True
    assert body["run"] is None
    assert body["runs_analyzed"] == 2
    assert body["outcomes"]["done"] == 2
    assert body["verify"]["failed"] == 2
    assert body["verify"]["error"] == 0
    assert body["verify"]["unavailable"] == 0
    assert body["verify"]["flaky"] == 1
    assert body["verify"]["failing_gates"]["cargo-test"] == 2
    assert body["cost"]["calls"] == 3
    assert body["cost"]["usd"] is None
    assert body["cost"]["usd_missing"] == 1
    assert body["cost"]["effort_drift_calls"] == 1
    assert body["review"]["request_changes"] == 2
    assert body["review"]["ungrounded_findings"] == 2
    assert body["review"]["partial_or_failed_coverage"] == 1
    assert body["skills"]["budget_over_renders"] == 1
    assert body["skills"]["truncated_renders"] == 1
    assert body["skills"]["skill_reads"] == 4
    assert body["skills"]["duplicate_reads"] == 2
    rec_codes = {r["code"] for r in body["recommendations"]}
    assert {
        "repeated_verify_failures",
        "flaky_verify_gates",
        "effort_drift_detected",
        "missing_cost_observations",
        "high_review_rework",
        "review_quality_gaps",
        "skill_budget_or_truncation",
        "repeated_skill_read_overhead",
    }.issubset(rec_codes)

    out_clean = gh.af(af_bin, repo, "retro", "--run", run2, "--json")
    assert out_clean.returncode == 0, out_clean.stderr
    clean_body = json.loads(out_clean.stdout)
    assert clean_body["runs_analyzed"] == 1
    assert clean_body["cost"]["usd"] == pytest.approx(0.10)
    assert clean_body["recommendations"] == []

    out_text = gh.af(af_bin, repo, "retro", "--run", run1)
    assert out_text.returncode == 0, out_text.stderr
    assert "af retro (runs: 1, done: 1" in out_text.stdout
    assert "repeated_verify_failures" in out_text.stdout
    assert "effort_drift: 1" in out_text.stdout

    for help_args in [("retro", "--help"), ("help", "retro")]:
        help_res = gh.af(af_bin, repo, *help_args)
        assert help_res.returncode == 0, (help_args, help_res.stderr)
        assert "usage: af retro" in help_res.stdout

    assert p1.read_bytes() == before_ledger
    assert _snapshot_tree(tmp_path) == before_tree


def test_retro_separates_verify_errors_from_failures_and_reports_aborted_active_runs(af_bin, tmp_path):
    repo = gh.repo(af_bin, tmp_path)
    run_err = lf.run_id(10)
    run_aborted = lf.run_id(11)

    v_err = lf.evidence_verify(lf.SHA_A, "error")
    v_err["payload"]["observed"] = [{"gate": "cargo-test", "outcome": "error", "flaky": False}]
    v_unavail = lf.evidence_verify(lf.SHA_A, "unavailable")
    v_unavail["payload"]["observed"] = [{"gate": "cargo-test", "outcome": "unavailable", "flaky": False}]
    lf.write_run(repo / ".git", run_err, lf.base_run() + [v_err, v_unavail])

    lf.write_run(
        repo / ".git",
        run_aborted,
        lf.base_run()
        + [
            lf.rec(
                "evidence.contract",
                {
                    "task": "t1",
                    "node_invocation": "i3",
                    "closure_digest": lf.DIGEST,
                    "base": {"sha": lf.SHA_A, "verify_seq": 1},
                    "head": {"sha": lf.SHA_A, "verify_seq": 2},
                    "base_cases": 3,
                    "cases_lost": 1,
                    "broken": ["head_not_green"],
                },
            ),
            lf.rec(
                "provider.error",
                {
                    "call_id": "c1",
                    "kind": "reviewer",
                    "category": "rate_limit",
                    "observed_from": "result",
                    "observed_at": "2026-11-24T00:00:00Z",
                },
            ),
            lf.rec("run.aborted", {"authorized_by": lf.AUTHORIZED, "recorded_by": lf.RECORDED}),
        ],
    )

    res = gh.af(af_bin, repo, "retro", "--json")
    assert res.returncode == 0, res.stderr
    body = json.loads(res.stdout)
    assert body["runs_analyzed"] == 2
    assert body["outcomes"]["active"] == 1
    assert body["outcomes"]["aborted"] == 1
    assert body["outcomes"]["provider_errors"] == 1
    assert body["verify"]["failed"] == 0
    assert body["verify"]["error"] == 1
    assert body["verify"]["unavailable"] == 1
    assert body["verify"]["failing_gates"] == {}
    rec_codes = {r["code"] for r in body["recommendations"]}
    assert "repeated_verify_failures" not in rec_codes
    assert "contract_regressions" in rec_codes
    assert "provider_or_task_failures" in rec_codes


def test_retro_handles_empty_repo_and_fails_closed_on_corrupt_ledger_or_bad_args(af_bin, tmp_path):
    repo = gh.repo(af_bin, tmp_path)
    empty = gh.af(af_bin, repo, "retro", "--json")
    assert empty.returncode == 0, empty.stderr
    assert json.loads(empty.stdout)["runs_analyzed"] == 0

    for bad_args in [
        ["--run"],
        ["--run", "not-a-uuid"],
        ["--run", lf.run_id(99)],
        ["--unknown"],
        ["--json", "--json"],
    ]:
        bad = gh.af(af_bin, repo, "retro", *bad_args)
        assert bad.returncode == 2 and bad.stdout == "", (bad_args, bad.returncode, bad.stdout, bad.stderr)

    run1 = lf.run_id(1)
    ledger = lf.write_run(repo / ".git", run1, lf.base_run())
    ledger.write_bytes(ledger.read_bytes() + b"{torn")
    before = ledger.read_bytes()
    res_single = gh.af(af_bin, repo, "retro", "--run", run1, "--json")
    assert res_single.returncode == 2 and res_single.stdout == ""
    assert "ledger" in res_single.stderr.lower()
    res_all = gh.af(af_bin, repo, "retro", "--json")
    assert res_all.returncode == 0, res_all.stderr
    all_body = json.loads(res_all.stdout)
    assert all_body["runs_analyzed"] == 0
    assert all_body["outcomes"]["unreadable"] == 1
    assert all_body["observations"]["confirmed_started_runs"] == 0
    assert all_body["observations"]["unreadable_runs"] == 1
    assert all_body["observations"]["completion"]["missing"] == 1
    assert len(all_body["observations"]["unreadable_entries"]) == 1
    assert all_body["observations"]["unreadable_entries"][0]["run"] == run1
    assert all_body["observations"]["unreadable_entries"][0]["exclusion_reason"] == "unreadable_ledger"
    assert ledger.read_bytes() == before


def _receipt_bytes(gates: list[dict]) -> tuple[bytes, dict]:
    raw = json.dumps(
        {
            "result": "fail",
            "gates": gates,
        },
        separators=(",", ":"),
        sort_keys=True,
    ).encode("utf-8")
    return raw, {"sha256": hashlib.sha256(raw).hexdigest(), "bytes": len(raw)}


def test_retro_emits_drift_missing_model_thrash_and_same_model_with_2x_idempotency(af_bin, tmp_path):
    repo = gh.repo(af_bin, tmp_path)
    run_thrash = lf.run_id(20)
    run_rerun_pairs = lf.run_id(21)
    run_distinct_gates = lf.run_id(22)

    base_len = len(lf.base_run())
    thrash_verifies = []
    thrash_receipts: list[tuple[int, bytes]] = []
    for idx in range(3):
        raw, ref = _receipt_bytes([{"id": "unit", "outcome": "fail", "required": True}])
        v = lf.evidence_verify(lf.SHA_A, "fail")
        v["payload"]["stack_id"] = "rust"
        v["payload"]["receipt"] = ref
        thrash_verifies.append(v)
        thrash_receipts.append((base_len + idx + 1, raw))

    w_drift = lf.cost_call("w-drift", kind="worker", status="observed", node_invocation="i3", model_requested="claude-opus-5-5")
    w_drift["payload"].update(model_observed="claude-sonnet-5-5", usd=0.25, format=2, effort="high", effort_origin="explicit", effort_observed="high", model_origin="explicit")
    r_same = lf.cost_call("r-same", kind="reviewer", status="observed", node_invocation="i3", model_requested="claude-sonnet-5-5")
    r_same["payload"].update(model_observed="claude-sonnet-5-5", usd=0.15, format=2, effort="high", effort_origin="explicit", effort_observed="high", model_origin="explicit")
    r_null = lf.cost_call("r-null", kind="reviewer", status="observed", node_invocation="i3", model_requested="gpt-5.3-codex")
    r_null["payload"].update(model_observed=None, usd=0.05, format=2, effort="medium", effort_origin="explicit", effort_observed="medium", model_origin="explicit")

    p_thrash = lf.write_run(
        repo / ".git",
        run_thrash,
        lf.base_run() + thrash_verifies + [w_drift, r_same, r_null, lf.rec("run.done", {"sha": lf.SHA_A})],
    )
    verify_dir_thrash = p_thrash.parent / "verify"
    verify_dir_thrash.mkdir(parents=True, exist_ok=True)
    for seq, raw in thrash_receipts:
        (verify_dir_thrash / f"{seq}.json").write_bytes(raw)

    rerun_verifies = []
    rerun_receipts: list[tuple[int, bytes]] = []
    for pair in range(2):
        first_seq = base_len + pair * 2 + 1
        raw1, ref1 = _receipt_bytes([{"id": "lint", "outcome": "fail", "required": True}])
        v1 = lf.evidence_verify(lf.SHA_A, "fail")
        v1["payload"]["stack_id"] = "rust"
        v1["payload"]["receipt"] = ref1
        rerun_verifies.append(v1)
        rerun_receipts.append((first_seq, raw1))
        raw2, ref2 = _receipt_bytes([{"id": "lint", "outcome": "fail", "required": True}])
        v2 = lf.evidence_verify(lf.SHA_A, "fail")
        v2["payload"]["stack_id"] = "rust"
        v2["payload"]["rerun_seq"] = first_seq
        v2["payload"]["receipt"] = ref2
        rerun_verifies.append(v2)
        rerun_receipts.append((first_seq + 1, raw2))
    wa = lf.cost_call("wa", kind="host", status="observed", node_invocation="i3", model_requested="claude-opus-5-5")
    wa["payload"].update(model_observed="claude-opus-5-5", usd=0.10, format=2, effort="high", effort_origin="explicit", effort_observed="high", model_origin="explicit")
    ra = lf.cost_call("ra", kind="reviewer", status="observed", node_invocation="i3", model_requested="gpt-5.3-codex")
    ra["payload"].update(model_observed="gpt-5.3-codex", usd=0.10, format=2, effort="high", effort_origin="explicit", effort_observed="high", model_origin="explicit")
    p_rerun = lf.write_run(repo / ".git", run_rerun_pairs, lf.base_run() + rerun_verifies + [wa, ra, lf.rec("run.done", {"sha": lf.SHA_A})])
    verify_dir_rerun = p_rerun.parent / "verify"
    verify_dir_rerun.mkdir(parents=True, exist_ok=True)
    for seq, raw in rerun_receipts:
        (verify_dir_rerun / f"{seq}.json").write_bytes(raw)

    distinct_verifies = []
    distinct_receipts: list[tuple[int, bytes]] = []
    for idx, gate_name in enumerate(("fmt", "clippy", "cargo-test")):
        raw, ref = _receipt_bytes([
            {"id": gate_name, "outcome": "fail", "required": True},
            {"id": "e2e-observe", "outcome": "fail", "required": False, "mode": "observe"},
            {"id": "opt-lint", "outcome": "fail", "required": False},
        ])
        v = lf.evidence_verify(lf.SHA_A, "fail")
        v["payload"]["stack_id"] = "rust"
        v["payload"]["receipt"] = ref
        v["payload"]["observed"] = [{"gate": "e2e-observe", "outcome": "fail", "flaky": False}]
        distinct_verifies.append(v)
        distinct_receipts.append((base_len + idx + 1, raw))
    wb = lf.cost_call("wb", kind="worker", status="observed", node_invocation="i3", model_requested="gpt-5.3-codex")
    wb["payload"].update(model_observed="gpt-5.3-codex", usd=0.10, format=2, effort="high", effort_origin="explicit", effort_observed="high", model_origin="explicit")
    rb = lf.cost_call("rb", kind="reviewer", status="observed", node_invocation="i3", model_requested="claude-opus-5-5")
    rb["payload"].update(model_observed="claude-opus-5-5", usd=0.10, format=2, effort="high", effort_origin="explicit", effort_observed="high", model_origin="explicit")
    p_distinct = lf.write_run(repo / ".git", run_distinct_gates, lf.base_run() + distinct_verifies + [wb, rb, lf.rec("run.done", {"sha": lf.SHA_A})])
    verify_dir_distinct = p_distinct.parent / "verify"
    verify_dir_distinct.mkdir(parents=True, exist_ok=True)
    for seq, raw in distinct_receipts:
        (verify_dir_distinct / f"{seq}.json").write_bytes(raw)

    before_tree = _snapshot_tree(tmp_path)

    j1 = gh.af(af_bin, repo, "retro", "--json")
    j2 = gh.af(af_bin, repo, "retro", "--json")
    assert j1.returncode == 0 and j2.returncode == 0, j1.stderr + j2.stderr
    assert j1.stdout.encode("utf-8") == j2.stdout.encode("utf-8")

    t1 = gh.af(af_bin, repo, "retro")
    t2 = gh.af(af_bin, repo, "retro")
    assert t1.returncode == 0 and t2.returncode == 0, t1.stderr + t2.stderr
    assert t1.stdout.encode("utf-8") == t2.stdout.encode("utf-8")
    assert "retry_thrash_runs: 1" in t1.stdout

    body = json.loads(j1.stdout)
    assert body["verify"]["retry_thrash_runs"] == 1
    assert body["verify"]["max_same_gate_failures_per_run"] == 3
    assert body["cost"]["model_drift_calls"] == 1
    assert body["cost"]["model_missing"] == 1
    assert body["review"]["worker_reviewer_same_model_runs"] == 1

    recs = {r["code"]: r for r in body["recommendations"]}
    assert "model_drift_detected" in recs
    assert "missing_model_observations" in recs
    assert "retry_thrash_detected" in recs
    assert recs["retry_thrash_detected"]["severity"] == "high"
    assert recs["retry_thrash_detected"]["category"] == "verify"
    assert "unit (3x/run)" in recs["retry_thrash_detected"]["evidence"]
    assert "worker_reviewer_same_model" in recs
    assert "claude/claude-sonnet-5-5" in recs["worker_reviewer_same_model"]["evidence"]

    neg_rerun = gh.af(af_bin, repo, "retro", "--run", run_rerun_pairs, "--json")
    neg_distinct = gh.af(af_bin, repo, "retro", "--run", run_distinct_gates, "--json")
    assert neg_rerun.returncode == 0 and neg_distinct.returncode == 0
    assert json.loads(neg_rerun.stdout)["verify"]["max_same_gate_failures_per_run"] == 2
    assert json.loads(neg_distinct.stdout)["verify"]["max_same_gate_failures_per_run"] == 1
    for neg_out in (neg_rerun, neg_distinct):
        neg_codes = {r["code"] for r in json.loads(neg_out.stdout)["recommendations"]}
        assert "retry_thrash_detected" not in neg_codes
        assert "model_drift_detected" not in neg_codes
        assert "missing_model_observations" not in neg_codes
        assert "worker_reviewer_same_model" not in neg_codes

    assert _snapshot_tree(tmp_path) == before_tree


def test_retro_issue_181_cohorts_denominator_missing_cost_and_pending_abort_readonly(af_bin, tmp_path):
    repo = gh.repo(af_bin, tmp_path)

    def make_base(treatment_digest: str, *, host: str = "claude", kit_version: str = "2.10.0", base_sha: str = lf.SHA_A) -> list[dict]:
        rows = lf.base_run()
        for row in rows:
            if row["type"] == "run.created":
                row["payload"]["host_compat"]["host"] = host
                row["payload"]["kit_version"] = kit_version
                row["payload"]["integration_base_oid"] = base_sha
            elif row["type"] == "bundle.pinned":
                row["payload"]["graph"]["treatment_digest"] = treatment_digest
        return rows

    td_a = "1" * 64
    td_b = "2" * 64
    run_done_a = lf.run_id(30)
    run_active_a = lf.run_id(31)
    run_done_b = lf.run_id(32)
    run_done_a_diff_env = lf.run_id(33)
    run_aborted_hold = lf.run_id(34)

    c_obs = lf.cost_call("ca1", kind="worker", status="observed", node_invocation="i3", model_requested="claude-opus-5-5")
    c_obs["payload"].update(model_observed="claude-opus-5-5", usd=0.20, format=2, effort="high", effort_origin="explicit", effort_observed="high", model_origin="explicit")
    c_miss_cost = lf.cost_call("ca2", kind="worker", status="observed", node_invocation="i3", model_requested="claude-opus-5-5")
    c_miss_cost["payload"].update(model_observed="claude-opus-5-5", usd=None, format=2, effort="high", effort_origin="explicit", effort_observed="high", model_origin="explicit")
    c_miss_model = lf.cost_call("cb1", kind="worker", status="observed", node_invocation="i3", model_requested="gpt-5.3-codex")
    c_miss_model["payload"].update(model_observed=None, usd=0.30, format=2, effort="high", effort_origin="explicit", effort_observed="high", model_origin="explicit")

    lf.write_run(repo / ".git", run_done_a, make_base(td_a) + [lf.evidence_verify(lf.SHA_A, "green"), c_obs, lf.rec("run.done", {"sha": lf.SHA_A})])
    p_active = lf.write_run(repo / ".git", run_active_a, make_base(td_a) + [c_miss_cost])
    lf.write_run(repo / ".git", run_done_b, make_base(td_b) + [lf.evidence_verify(lf.SHA_A, "green"), c_miss_model, lf.rec("run.done", {"sha": lf.SHA_A})])
    lf.write_run(repo / ".git", run_done_a_diff_env, make_base(td_a, host="codex", kit_version="2.11.0", base_sha=lf.SHA_B) + [lf.evidence_verify(lf.SHA_B, "green"), c_obs, lf.rec("run.done", {"sha": lf.SHA_B})])
    lf.write_run(
        repo / ".git",
        run_aborted_hold,
        make_base(td_b) + [lf.rec("run.aborted", {"authorized_by": lf.AUTHORIZED, "recorded_by": lf.RECORDED, "cause": "hold"})],
    )

    abort_intent = p_active.parent / "abort.intent"
    abort_intent.write_text('{"schema":1,"cause":"user"}\n', encoding="utf-8")

    before_tree = _snapshot_tree(tmp_path)
    out1 = gh.af(af_bin, repo, "retro", "--json")
    out2 = gh.af(af_bin, repo, "retro", "--json")
    assert out1.returncode == 0 and out2.returncode == 0, out1.stderr + out2.stderr
    assert out1.stdout.encode("utf-8") == out2.stdout.encode("utf-8")

    body = json.loads(out1.stdout)
    obs = body["observations"]
    assert obs["confirmed_started_runs"] == 5
    assert obs["completion"]["numerator"] == 3
    assert obs["completion"]["denominator"] == 5
    assert obs["completion"]["rate"] == pytest.approx(0.6)
    assert obs["aborted_by_cause"]["hold"] == 1
    assert obs["cost"]["usd"] is None
    assert obs["cost"]["usd_missing"] == 2
    assert obs["cost"]["runs_without_cost"] == 1
    assert obs["cost"]["observed_calls"] == 3
    assert obs["cost"]["known_usd"] == pytest.approx(0.70)
    assert obs["verdicts_vs_claims"]["ground_truth_available"] is False
    assert obs["verdicts_vs_claims"]["true_success_rate"] is None
    assert obs["comparability"]["status"] == "withheld"
    assert obs["comparability"]["causal_claim"] == "not_declared"

    cohorts = obs["cohorts"]
    assert len(cohorts) == 3
    td_a_cohorts = [c for c in cohorts if c["treatment_digest"] == td_a]
    td_b_cohorts = [c for c in cohorts if c["treatment_digest"] == td_b]
    assert len(td_a_cohorts) == 2
    assert len(td_b_cohorts) == 1
    assert td_b_cohorts[0]["environment"]["models_observed"] == ["unknown"]
    assert td_b_cohorts[0]["runs_started"] == 2
    assert td_b_cohorts[0]["done"] == 1
    assert td_b_cohorts[0]["aborted"] == 1
    assert td_b_cohorts[0]["aborted_by_cause"] == {"hold": 1}
    assert td_b_cohorts[0]["cost"]["usd"] is None
    assert td_b_cohorts[0]["cost"]["usd_missing"] == 1
    assert td_b_cohorts[0]["cost"]["runs_without_cost"] == 1
    claude_a = [c for c in td_a_cohorts if c["environment"]["host"] == "claude"][0]
    codex_a = [c for c in td_a_cohorts if c["environment"]["host"] == "codex"][0]
    assert claude_a["runs_started"] == 2
    assert claude_a["done"] == 1
    assert claude_a["active"] == 1
    assert claude_a["completion"]["denominator"] == 2
    assert claude_a["completion"]["rate"] == pytest.approx(0.5)
    assert claude_a["cost"]["usd"] is None
    assert claude_a["cost"]["usd_missing"] == 1
    assert codex_a["runs_started"] == 1
    assert codex_a["environment"]["af_build"] == "2.11.0"
    assert codex_a["environment"]["base_sha"] == lf.SHA_B

    td_b_runs = [r for r in body["runs"] if r["treatment_digest"] == td_b]
    assert any(r["models_observed"] == ["unknown"] for r in td_b_runs)
    assert any(r["summary_reused"] is True for r in body["runs"])
    assert not (p_active.parent / "lock").exists()
    assert _snapshot_tree(tmp_path) == before_tree

    ctl_path = repo / ".git" / "agent-flow" / "control.jsonl"
    ctl_path.write_bytes(b"{corrupt-control\n")
    ctl_before = ctl_path.read_bytes()
    corrupt_res = gh.af(af_bin, repo, "retro", "--json")
    assert corrupt_res.returncode == 2 and corrupt_res.stdout == ""
    assert "control" in corrupt_res.stderr.lower()
    assert ctl_path.read_bytes() == ctl_before


def test_retro_reuses_summary_rounds_rework_isolates_corrupt_run_tracks_missing_cost_and_build_fingerprint(
    af_bin, tmp_path
):
    repo = gh.repo(af_bin, tmp_path)
    run_rework = lf.run_id(40)
    run_rebuild = lf.run_id(41)
    run_corrupt = lf.run_id(42)

    base_a = lf.base_run()
    for row in base_a:
        if row["type"] == "run.created":
            row["payload"]["kit_version"] = "2.11.0"
            row["payload"]["security_digest"] = "1" * 64
        elif row["type"] == "bundle.pinned":
            row["payload"]["graph"]["treatment_digest"] = "a" * 64

    base_b = lf.base_run()
    for row in base_b:
        if row["type"] == "run.created":
            row["payload"]["kit_version"] = "2.11.0"
            row["payload"]["security_digest"] = "2" * 64
        elif row["type"] == "bundle.pinned":
            row["payload"]["graph"]["treatment_digest"] = "a" * 64

    lf.write_run(
        repo / ".git",
        run_rework,
        base_a
        + [
            lf.edge_taken("i1", "verify_fail", "implement/work", "i2", cls="rework"),
            lf.edge_taken("i2", "verify_fail", "implement/work", "i3", cls="rework"),
            lf.evidence_verify(lf.SHA_A, "green"),
            lf.rec("run.done", {"sha": lf.SHA_A}),
        ],
    )
    c_obs = lf.cost_call("c-rebuild", kind="worker", status="observed", node_invocation="i3", model_requested="claude-opus-5-5")
    c_obs["payload"].update(
        model_observed="claude-opus-5-5",
        usd=0.25,
        format=2,
        effort="high",
        effort_origin="explicit",
        effort_observed="high",
        model_origin="explicit",
    )
    lf.write_run(
        repo / ".git",
        run_rebuild,
        base_b + [lf.evidence_verify(lf.SHA_A, "green"), c_obs, lf.rec("run.done", {"sha": lf.SHA_A})],
    )
    corrupt_ledger = lf.write_run(repo / ".git", run_corrupt, lf.base_run())
    corrupt_ledger.write_bytes(corrupt_ledger.read_bytes() + b"{torn")

    before_tree = _snapshot_tree(tmp_path)

    sum_res = gh.af(af_bin, repo, "status", "--run", run_rework, "--summary")
    assert sum_res.returncode == 0, sum_res.stderr
    sum_body = json.loads(sum_res.stdout)
    assert sum_body["summary"]["rounds"]["rework"] == 2

    single_rework = gh.af(af_bin, repo, "retro", "--run", run_rework, "--json")
    assert single_rework.returncode == 0, single_rework.stderr
    rework_body = json.loads(single_rework.stdout)
    assert rework_body["runs"][0]["summary_reused"] is True
    assert rework_body["runs"][0]["rework_edges"] == sum_body["summary"]["rounds"]["rework"]
    assert rework_body["observations"]["rework"]["total_edges"] == 2
    assert rework_body["cost"]["usd"] is None
    assert rework_body["cost"]["usd_missing"] == 1
    assert rework_body["observations"]["cost"]["usd"] is None
    assert rework_body["observations"]["cost"]["usd_missing"] == 1
    assert rework_body["observations"]["cost"]["runs_without_cost"] == 1
    assert rework_body["observations"]["cost"]["observed_calls"] == 0
    assert any(r["code"] == "missing_cost_observations" for r in rework_body["recommendations"])

    single_corrupt = gh.af(af_bin, repo, "retro", "--run", run_corrupt, "--json")
    assert single_corrupt.returncode == 2 and single_corrupt.stdout == ""

    repo_wide = gh.af(af_bin, repo, "retro", "--json")
    assert repo_wide.returncode == 0, repo_wide.stderr
    wide_body = json.loads(repo_wide.stdout)
    assert wide_body["runs_analyzed"] == 2
    assert wide_body["outcomes"]["done"] == 2
    assert wide_body["outcomes"]["unreadable"] == 1
    assert wide_body["observations"]["confirmed_started_runs"] == 2
    assert wide_body["observations"]["unreadable_runs"] == 1
    assert wide_body["observations"]["completion"]["missing"] == 1
    assert wide_body["observations"]["unreadable_entries"][0]["run"] == run_corrupt
    assert wide_body["observations"]["unreadable_entries"][0]["exclusion_reason"] == "unreadable_ledger"
    assert len(wide_body["observations"]["cohorts"]) == 2
    fps = {c["environment"]["af_build_fingerprint"] for c in wide_body["observations"]["cohorts"]}
    assert len(fps) == 2
    assert all(c["environment"]["af_build"] == "2.11.0" for c in wide_body["observations"]["cohorts"])

    assert _snapshot_tree(tmp_path) == before_tree
