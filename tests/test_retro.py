"""Read-only factory ledger analyzer (`af retro [--run <id>] [--json]`)."""
from __future__ import annotations

import json

import pytest
import graph_helpers as gh
import ledger_fixture as lf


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


def _skill_read(skill: str, file: str, *, line: int, coverage: str = "partial") -> dict:
    return lf.rec("skill.read", {
        "invocation": "i3",
        "attempt": 1,
        "skill": skill,
        "file": file,
        "sha256": lf.DIGEST,
        "offset": 1,
        "limit": 40,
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
        _skill_read("security-audit", "SKILL.md", line=1),
        _skill_read("security-audit", "SKILL.md", line=2),
        _skill_read("security-audit", "SKILL.md", line=3),
        lf.rec("run.done", {"sha": lf.SHA_A}),
    ]


def test_retro_is_strictly_read_only_and_emits_structured_recommendations(af_bin, tmp_path):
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
    before_tree = {
        str(p.relative_to(repo)): (p.stat().st_mtime_ns, p.read_bytes())
        for p in repo.rglob("*")
        if p.is_file()
    }

    out_all = gh.af(af_bin, repo, "retro", "--json")
    assert out_all.returncode == 0, out_all.stderr
    body = json.loads(out_all.stdout)
    assert body["format"] == "af-retro/1"
    assert body["read_only"] is True
    assert body["run"] is None
    assert body["runs_analyzed"] == 2
    assert body["outcomes"]["done"] == 2
    assert body["verify"]["failed"] == 2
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

    assert p1.read_bytes() == before_ledger
    assert before_tree == {
        str(p.relative_to(repo)): (p.stat().st_mtime_ns, p.read_bytes())
        for p in repo.rglob("*")
        if p.is_file()
    }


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
