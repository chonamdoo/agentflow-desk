"""§6 / #98 B1: a real same-run SPEC revision after request-changes.

Provider reviewers and the test gate are explicit fixtures. These guards do
not claim model quality, dynamic bundle repinning, or managed-worker execution.
"""
from __future__ import annotations

import hashlib
import json
from pathlib import Path

import pytest
from workflow_observer import records, receipt_bytes, workflow

def write_json(path: Path, value) -> None:
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n")


def run_case(binary: Path, out: Path, confirm: bool) -> dict:
    import review_helpers as rh
    import start_helpers as sh
    import verify_helpers as vh

    folder = out / ("confirmed" if confirm else "confirmation-withheld")
    folder.mkdir(parents=True)
    rp, body, _ = rh.setup(binary, folder / "fixture")
    run = body["run"]
    ws = sh.ws_of(body)
    trace = []
    last_ledger = b""

    def capture(label, completed):
        nonlocal last_ledger
        (folder / f"{label}.stdout").write_text(completed.stdout)
        (folder / f"{label}.stderr").write_text(completed.stderr)
        trace.append({"step": label, "returncode": completed.returncode})
        current = sh.ledger_path(rp, run).read_bytes()
        assert current.startswith(last_ledger), "ledger rewrote its prefix"
        last_ledger = current
        ledger_copy = folder / f"{label}.ledger.jsonl"
        ledger_copy.write_bytes(current)
        records(ledger_copy)
        return completed

    first_sha, rejection = rh.to_review(rp, body, rh.config(folder, {
        "claude": {"stdout": "OK\n\nverdict: approve\n"},
        "codex": {"stdout": "F1 must-fix .agent-flow/spec.md:3 — clarify the accepted flag behavior\n\nverdict: request-changes\n"},
    }, "request-changes.json"))
    capture("review-request-changes", rejection)
    assert rh.decision(rejection) == {"decision": "render"}, rejection.stdout
    assert any(r["payload"]["verdict"] == "request-changes" for r in rh.reviews(rp, body))
    assert not sh.of_type(rp, run, "run.done")
    spec = ws / sh.SPEC_PATH
    before = spec.read_text()
    after = before.replace("adds a flag", "adds a flag with the clarified accepted behavior")
    assert before != after
    (folder / "spec-before.md").write_text(before)
    (folder / "spec-after.md").write_text(after)
    spec.write_text(after)
    host = {"CLAUDECODE": "1"}
    capture("observe-delta", vh.cont(rp, body, extra_env=host))
    observed = sh.of_type(rp, run, "spec.observed")[-1]["payload"]
    digest = observed["delta_digest"]
    assert digest
    if confirm:
        result = capture("confirm-delta", sh.af(rp, "spec", "confirm", "--worktree", body["ws"]["name"],
                         "--spec-rev", "1", "--delta", digest, cwd=ws, extra_env=host))
        assert result.returncode == 0, result.stdout + result.stderr
        capture("revision-to-plan", vh.cont(rp, body, extra_env=host))
        submitted = capture("replan", sh.submit_plan(rp, run, sh.plan_body(spec_rev=2),
                                                    extra_env=host, name="revision-plan.json"))
        assert submitted.returncode == 0, submitted.stdout + submitted.stderr
        capture("reenter-work", vh.cont(rp, body, extra_env=host))
        sh.commit_spec(rp, ws)
    new_sha = vh.work(rp, body, {"flag.txt": "clarified implementation\n"})
    assert new_sha != first_sha
    final = capture("final-continue", vh.cont(rp, body, extra_env={**host, **rh.config(folder, {
        "*": {"stdout": "OK\n\nverdict: approve\n"}}, "approved.json")}))
    final_records = records(folder / "final-continue.ledger.jsonl")
    workflow(final_records, confirm)
    types = [r["type"] for r in final_records]
    receipts = folder / "raw-receipts"
    receipts.mkdir()
    for record in vh.results(rp, body):
        raw = (vh.run_dir(rp, body) / "verify" / f"{record['seq']}.json").read_bytes()
        (receipts / f"verify-{record['seq']}.json").write_bytes(raw)
        assert hashlib.sha256(raw).hexdigest() == record["payload"]["receipt"]["sha256"]
        assert len(raw) == record["payload"]["receipt"]["bytes"]
        receipt_bytes(raw, record)
    for path in (vh.run_dir(rp, body) / "review").glob("*.txt"):
        assert path.is_file() and not path.is_symlink()
        (receipts / f"review-{path.name}").write_bytes(path.read_bytes())
    assert "run.aborted" not in types
    if confirm:
        assert rh.decision(final) == {"decision": "done"}, final.stdout + final.stderr
        assert types.count("run.done") == 1
        assert any(r["payload"].get("rev") == 2 for r in sh.of_type(rp, run, "spec.baselined"))
        approvals = [r for r in rh.reviews(rp, body) if r["payload"]["sha"] == new_sha]
        assert len(approvals) >= 2 and all(r["payload"]["verdict"] == "approve" for r in approvals)
        assert any(r["payload"]["sha"] == new_sha and r["payload"]["result"] == "green"
                   for r in vh.results(rp, body))
    else:
        assert not sh.of_type(rp, run, "spec.delta_confirmed")
        assert not sh.of_type(rp, run, "run.done")
        assert rh.decision(final).get("decision") != "done"
        assert len(rh.reviews(rp, body)) == 2
    result = {"case": folder.name, "run": run, "first_sha": first_sha, "final_sha": new_sha,
              "delta_confirmed": confirm, "final_decision": rh.decision(final),
              "run_done_count": types.count("run.done"), "run_aborted_count": types.count("run.aborted"),
              "spec_baseline_revs": [r["payload"]["rev"] for r in sh.of_type(rp, run, "spec.baselined")],
              "review_count": len(rh.reviews(rp, body))}
    write_json(folder / "trace.json", trace)
    write_json(folder / "result.json", result)
    return result


@pytest.mark.parametrize("confirm", [True, False], ids=["confirmed", "withheld"])
def test_spec_revision_after_request_changes_needs_confirmation_and_keeps_the_run(af_bin: Path, tmp_path: Path, confirm: bool):
    run_case(af_bin, tmp_path, confirm)
