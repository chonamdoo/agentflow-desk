"""Read-only factory ledger analyzer (`af retro [--run <id>] [--json]`)."""
from __future__ import annotations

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
    for args in [("--json",), ("--run", run1, "--json")]:
        res = gh.af(af_bin, repo, "retro", *args)
        assert res.returncode == 2 and res.stdout == ""
        assert "ledger" in res.stderr.lower()
    assert ledger.read_bytes() == before
