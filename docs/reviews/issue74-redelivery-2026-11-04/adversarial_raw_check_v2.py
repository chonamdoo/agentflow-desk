#!/usr/bin/env python3
"""Stronger independent takeover-artifact checker, including nonce binding.

No af/harness imports. Mutations affect in-memory copies only. This verifies
selected evidence, not the proposed durable command/ActionRef implementation.
"""
import argparse
import copy
import hashlib
import json
from pathlib import Path


def digest(record):
    value = {k: v for k, v in record.items() if k != "hash"}
    return hashlib.sha256(json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()).hexdigest()


def read(path):
    return [json.loads(line) for line in path.read_text().splitlines()]


def reseal(rows):
    previous = "0" * 64
    for index, row in enumerate(rows, 1):
        row["seq"] = index
        row["prev_hash"] = previous
        row["hash"] = digest(row)
        previous = row["hash"]
    return rows


def check(before, after, response):
    assert after[:len(before)] == before, "append_prefix"
    run = before[0]["run"]
    previous = "0" * 64
    for index, row in enumerate(after, 1):
        assert row["run"] == run, "ledger_run"
        assert row["seq"] == index and row["prev_hash"] == previous, "sequence_or_chain"
        assert digest(row) == row["hash"], "record_hash"
        previous = row["hash"]
    assert not any(row["type"] == "run.done" for row in after), "false_done"
    effects = [r for r in after[len(before):] if r["type"] == "attempt.reserved"]
    assert len(effects) == 1, "effect_count"
    effect = effects[0]
    previous_attempt = next(r for r in reversed(before) if r["type"] == "attempt.reserved")
    payload = effect["payload"]
    assert payload["cause"] == "takeover", "effect_kind"
    assert effect["task"] == payload["task"] == previous_attempt["payload"]["task"], "task_binding"
    assert payload["supersedes_attempt"] == previous_attempt["payload"]["attempt"], "supersedes_binding"
    assert effect["attempt"] == payload["attempt"] == payload["supersedes_attempt"] + 1, "attempt_binding"
    lines = response.splitlines()
    body = json.loads(lines[0])
    assert body["run"] == run, "response_run"
    assert effect["seq"] in body["appended"], "response_effect_binding"
    binding_lines = [line for line in lines if line.startswith("binding_takeover: ")]
    assert len(binding_lines) == 1, "one_binding_line"
    attempt, nonce_digest = binding_lines[0].split(": ", 1)[1].split(":", 1)
    assert int(attempt) == payload["attempt"], "response_attempt_binding"
    assert nonce_digest == hashlib.sha256(payload["nonce"].encode()).hexdigest(), "response_nonce_binding"
    return True


def mutations(before, after, response):
    effects = [i for i, r in enumerate(after) if i >= len(before) and r["type"] == "attempt.reserved"]
    index = effects[0]
    duplicate = copy.deepcopy(after)
    extra = copy.deepcopy(after[index])
    extra["attempt"] += 1
    extra["payload"]["attempt"] += 1
    extra["payload"]["supersedes_attempt"] += 1
    duplicate.append(extra)
    yield "duplicate_valid_hash_effect", reseal(duplicate), response
    yield "always_noop", copy.deepcopy(before), response
    done = copy.deepcopy(after)
    extra = copy.deepcopy(after[-1])
    extra.update(type="run.done", payload={"sha": "0" * 40})
    done.append(extra)
    yield "false_done_valid_hash", reseal(done), response
    forged = copy.deepcopy(after)
    forged[-1]["hash"] = "0" * 64
    yield "forged_hash", forged, response
    for label, field, value in (("stale_response_no_current_effect", "appended", [7]), ("wrong_run_response", "run", "wrong-run")):
        lines = response.splitlines()
        body = json.loads(lines[0])
        body[field] = value
        lines[0] = json.dumps(body)
        yield label, after, "\n".join(lines)
    nonce = copy.deepcopy(after)
    nonce[index]["payload"]["nonce"] = "synthetic-different-nonce"
    yield "valid_hash_nonce_changed_original_response_kept", reseal(nonce), response
    wrong_run = copy.deepcopy(after)
    wrong_run[index]["run"] = "wrong-run"
    yield "valid_hash_effect_wrong_run", reseal(wrong_run), response


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--evidence-root", type=Path, default=Path(__file__).resolve().parent)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    root = args.evidence_root
    cases = [("local_astra", root / "astra-independent-run/takeover-normal"),
             ("actual_temporal", root / "temporal/case-normal"),
             ("local_fable", root / "fable-independent-run/takeover-normal")]
    results = []
    for name, case in cases:
        before = read(case / "snapshots/before/ledger.jsonl")
        after = read(case / "snapshots/final/ledger.jsonl")
        response = (json.loads((case / "temporal-artifacts/attempt-1.json").read_text())["stdout"] if name == "actual_temporal"
                    else next((case / "commands").glob("*-delivery-1.stdout")).read_text())
        assert check(before, after, response)
        caught = []
        for label, mutated, output in mutations(before, after, response):
            try:
                check(before, mutated, output)
            except (AssertionError, KeyError, ValueError, StopIteration) as error:
                caught.append({"mutation": label, "rejected": True, "reason": str(error)})
            else:
                raise AssertionError(f"surviving mutation: {name}/{label}")
        results.append({"source": name, "normal_accepted": True, "mutations": caught})
    result = {"scope": __doc__, "normal_traces": len(cases), "mutants_total": sum(len(r["mutations"]) for r in results),
              "mutants_rejected": sum(len(r["mutations"]) for r in results), "results": results,
              "limits": ["selected artifact mutations only; no product source mutation coverage",
                         "nonce/task/run binding is not a durable logical-command receipt"]}
    args.out.write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps({k: result[k] for k in ("normal_traces", "mutants_total", "mutants_rejected")}))


if __name__ == "__main__":
    main()
