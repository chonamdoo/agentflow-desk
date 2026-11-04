#!/usr/bin/env python3
"""Fable's proposed follow-up: real af approval replay, disposable fixture only.

CLAUDECODE is a synthetic local host-session marker, matching the existing
approval guards. This is not OAuth/SSO authentication or real host integration.
"""
import argparse
import json
from pathlib import Path
import shlex

from harness import Case, dump, read_ledger

HOST = {"CLAUDECODE": "1"}


def run(out, interleave_plan=False, fresh_resume=False, forged_token=False):
    assert not fresh_resume or interleave_plan
    assert not forged_token or (interleave_plan and not fresh_resume)
    name = "approve-forged-token" if forged_token else "approve-fresh-resume" if fresh_resume else "approve-delayed-plan" if interleave_plan else "approve-ack-loss"
    c = Case(out / name).setup(spec=interleave_plan)
    (c.leader / "README.md").write_text("the user edits the leader\n")
    blocked = c.execute("drift-observe", c.continue_args, HOST)
    assert blocked.returncode == 2, blocked.stdout + blocked.stderr
    status = json.loads(next(l for l in blocked.stdout.splitlines() if l.startswith("status_json: ")).split(": ", 1)[1])
    assert status["approval_command"], status
    argv = shlex.split(status["approval_command"])[1:]
    c.snapshot("before-approve")
    c.event("dispatch", logical_command="approve-001", delivery=1)
    one = c.execute("approve-delivery-1", argv, HOST)
    first_view = c.snapshot("after-first")
    c.event("ack_missing", logical_command="approve-001", reason="response discarded after af exit")
    if interleave_plan:
        plan = c.root / "plan.json"
        dump(plan, {"schema": 1, "spec_rev": 1, "tasks": [{"task_id": "t1", "title": "the work", "criteria": ["S1"], "write_scope": ["**"]}]})
        submitted = c.execute("independent-plan-submit", ["plan", "submit", str(plan), "--run", c.run], HOST)
        assert submitted.returncode == 0, submitted.stdout + submitted.stderr
        c.snapshot("after-plan-submit")
    retry_argv = argv[:3] if fresh_resume else list(argv)
    if forged_token:
        retry_argv[retry_argv.index("--approve") + 1] = "not-a-valid-approval-token"
    c.event("dispatch", logical_command="forged-002" if forged_token else "resume-002" if fresh_resume else "approve-001", delivery=1 if fresh_resume or forged_token else 2)
    two = c.execute("forged-approval" if forged_token else "fresh-resume" if fresh_resume else "approve-delivery-2", retry_argv, HOST)
    c.snapshot("after-retry")
    final = c.finish()
    acks = [r for r in read_ledger(c.ledger) if r["type"] == "approval.leader_drift_ack"]
    result = {"exit": [one.returncode, two.returncode], "ack_count": len(acks),
              "same_stdout": one.stdout == two.stdout, "delivery_2_stderr": two.stderr,
              "delivery_2_has_continue_receipt": "continue_receipt:" in two.stdout,
              "edges_after_first": len(first_view["edges"]), "edges_after": len(final["edges"]),
              "edge_targets": [e["to_path"] for e in final["edges"]],
              "run_done": final["run_done"], "interleaved_plan": interleave_plan, "fresh_resume": fresh_resume, "forged_token": forged_token,
              "test_double": "CLAUDECODE=1 local host marker; no provider CLI or real AuthN", "source_sha": "76653a015ca33abbc706f0d6d2e417d46ed17531"}
    dump(c.root / "result.json", result)
    assert result["exit"] == [0, 0 if fresh_resume else 2], result
    assert result["ack_count"] == 1, result
    assert not result["same_stdout"] and result["delivery_2_has_continue_receipt"] == fresh_resume, result
    assert result["edges_after"] == result["edges_after_first"] + int(interleave_plan), result
    print(json.dumps(result, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--interleave-plan", action="store_true")
    p.add_argument("--fresh-resume", action="store_true")
    p.add_argument("--forged-token", action="store_true")
    args = p.parse_args()
    run(args.out, args.interleave_plan, args.fresh_resume, args.forged_token)
