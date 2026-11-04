#!/usr/bin/env python3
"""Classify retained approval traces without importing af or the fixture harness.

Exit zero means the recorded characterization was reproduced, NOT that the
current product satisfies the proposed retry contract. Inspect violations.
"""
import argparse
import copy
import hashlib
import json
from pathlib import Path


def sha(data):
    return hashlib.sha256(data).hexdigest()


def read_rows(path):
    return [json.loads(line) for line in path.read_text().splitlines()]


def check(before, after, body, exit_code, receipt, expected_progress):
    assert after[:len(before)] == before, "append_prefix"
    run = before[0]["run"]
    previous = "0" * 64
    for seq, row in enumerate(after, 1):
        value = {key: val for key, val in row.items() if key != "hash"}
        assert row["run"] == run, "ledger_run"
        assert row["seq"] == seq and row["prev_hash"] == previous, "chain"
        assert row["hash"] == sha(json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()), "record_hash"
        previous = row["hash"]
    delta = after[len(before):]
    assert body["run"] == run, "response_run"
    assert body["appended"] == [row["seq"] for row in delta], "response_append_binding"
    assert sum(row["type"] == "approval.leader_drift_ack" for row in after) == 1, "ack_count"
    assert not any(row["type"] == "run.done" for row in after), "false_done"
    edges = [row["payload"]["to_path"] for row in delta if row["type"] == "edge.taken"]
    assert edges == (["work"] if expected_progress else []), "progress_control"
    assert receipt == (exit_code == 0), "receipt_exit_binding"
    return {"exit": exit_code, "new_records": len(delta), "new_edge_targets": edges,
            "ack_count": 1, "refused_but_advanced": exit_code != 0 and bool(edges),
            "receipt_present": receipt}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--evidence-root", type=Path, default=Path(__file__).resolve().parent)
    p.add_argument("--out", type=Path, required=True)
    args = p.parse_args()
    results = []
    rejected = 0
    for group in ("fable-approval-probe", "fable-approval-independent"):
        for case in sorted((args.evidence_root / group).iterdir()):
            if not (case / "result.json").exists():
                continue
            immediate = case.name == "approve-ack-loss"
            fresh = case.name == "approve-fresh-resume"
            label = "fresh-resume" if fresh else "forged-approval" if case.name == "approve-forged-token" else "approve-delivery-2"
            cmd, = (case / "commands").glob(f"*-{label}.json")
            meta = json.loads(cmd.read_text())
            stdout = cmd.with_suffix(".stdout").read_bytes()
            stderr = cmd.with_suffix(".stderr").read_bytes()
            assert sha(stdout) == meta["stdout_sha256"] and sha(stderr) == meta["stderr_sha256"], "output_hashes"
            assert meta["reaped"] and meta["exit"] == (0 if fresh else 2), "process_exit"
            body = json.loads(stdout.decode().splitlines()[0])
            receipt = any(line.startswith("continue_receipt: ") for line in stdout.decode().splitlines())
            before = read_rows(case / "snapshots" / ("after-first" if immediate else "after-plan-submit") / "ledger.jsonl")
            after = read_rows(case / "snapshots/after-retry/ledger.jsonl")
            result = check(before, after, body, meta["exit"], receipt, not immediate)
            result.update(case=f"{group}/{case.name}", stderr_claims_nothing_recorded=b"nothing recorded" in stderr)
            result["violations"] = ["refusal_must_not_advance"] if result["refused_but_advanced"] else []
            if not fresh and case.name != "approve-forged-token":
                result["violations"].append("redelivery_does_not_return_original_success")
            mutations = []
            bad_hash = copy.deepcopy(after)
            bad_hash[-1]["hash"] = "0" * 64
            wrong_run = dict(body, run="wrong-run")
            wrong_appended = dict(body, appended=[999] if immediate else [])
            for name, records, output in (("corrupt_hash", bad_hash, body), ("wrong_response_run", after, wrong_run), ("hide_or_invent_appends", after, wrong_appended)):
                try:
                    check(before, records, output, meta["exit"], receipt, not immediate)
                except AssertionError as error:
                    rejected += 1
                    mutations.append({"name": name, "rejected_by": str(error)})
                else:
                    raise AssertionError(f"surviving artifact mutation: {name}")
            result["artifact_mutations"] = mutations
            results.append(result)
    result = {"scope": __doc__, "traces": len(results), "refused_but_advanced": sum(r["refused_but_advanced"] for r in results),
              "fresh_progress_controls": sum(r["case"].endswith("approve-fresh-resume") for r in results),
              "artifact_mutations_rejected": rejected, "results": results,
              "limits": ["selected sequential fixtures; no product-source mutation coverage", "original-result identity remains unimplemented", "synthetic local host marker, not real AuthN"]}
    args.out.write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps({k: result[k] for k in ("traces", "refused_but_advanced", "fresh_progress_controls", "artifact_mutations_rejected")}))


if __name__ == "__main__":
    main()
