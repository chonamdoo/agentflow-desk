"""Independent narrow delta/response checker and artifact mutation audit.

No imports from af or harness. Mutations alter copies in memory, never run data.
The checker validates this takeover fixture, not proposed ActionRef resolution.
"""
import copy
import hashlib
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parent


def digest(record):
    body = {key: value for key, value in record.items() if key != "hash"}
    return hashlib.sha256(json.dumps(body, sort_keys=True, separators=(",", ":"),
                                    ensure_ascii=False).encode()).hexdigest()


def read(path):
    return [json.loads(line) for line in path.read_text().splitlines()]


def check(before, after, response, expected_effects=1):
    assert after[:len(before)] == before, "append_prefix"
    previous = "0" * 64
    for index, row in enumerate(after, 1):
        assert row["seq"] == index and row["prev_hash"] == previous, "sequence_or_chain"
        assert digest(row) == row["hash"], "record_hash"
        previous = row["hash"]
    assert not any(row["type"] == "run.done" for row in after), "false_done"
    effects = [row for row in after[len(before):] if row["type"] == "attempt.reserved"]
    assert len(effects) == expected_effects, "effect_count"
    assert all(row["payload"]["cause"] == "takeover" for row in effects), "effect_kind"
    body = json.loads(response.splitlines()[0])
    assert body["run"] == before[0]["run"], "response_run"
    assert {row["seq"] for row in effects}.issubset(set(body["appended"])), "response_effect_binding"
    binding = next(line for line in response.splitlines() if line.startswith("binding_takeover: "))
    assert int(binding.split(": ", 1)[1].split(":", 1)[0]) == effects[-1]["payload"]["attempt"], "response_attempt_binding"
    return True


def append_sealed(rows, record):
    record["seq"] = len(rows) + 1
    record["prev_hash"] = rows[-1]["hash"]
    record["hash"] = digest(record)
    rows.append(record)


def run():
    local = ROOT / "astra-independent-run/takeover-normal"
    temporal = ROOT / "temporal/case-normal"
    fixtures = [
        ("local", local, next((local / "commands").glob("*-delivery-1.stdout")).read_text()),
        ("actual_temporal", temporal, json.loads((temporal / "temporal-artifacts/attempt-1.json").read_text())["stdout"]),
    ]
    results = []
    for source, case, response in fixtures:
        before = read(case / "snapshots/before/ledger.jsonl")
        after = read(case / "snapshots/final/ledger.jsonl")
        assert check(before, after, response)
        candidates = []
        duplicate = copy.deepcopy(after)
        effect = copy.deepcopy(next(row for row in reversed(after) if row["type"] == "attempt.reserved"))
        effect["attempt"] += 1
        effect["payload"]["attempt"] += 1
        effect["payload"]["supersedes_attempt"] += 1
        append_sealed(duplicate, effect)
        candidates.append(("duplicate_valid_hash_effect", duplicate, response))
        candidates.append(("always_noop", copy.deepcopy(before), response))
        done = copy.deepcopy(after)
        fake = copy.deepcopy(after[-1])
        fake.update(type="run.done", payload={"sha": "0" * 40})
        append_sealed(done, fake)
        candidates.append(("false_done_valid_hash", done, response))
        forged = copy.deepcopy(after)
        forged[-1]["hash"] = "0" * 64
        candidates.append(("forged_hash", forged, response))
        lines = response.splitlines()
        first = json.loads(lines[0]); first["appended"] = [7]
        lines[0] = json.dumps(first)
        candidates.append(("stale_response_no_current_effect", after, "\n".join(lines)))
        first = json.loads(response.splitlines()[0]); first["run"] = "wrong-run"
        candidates.append(("wrong_run_response", after, json.dumps(first) + "\n" + "\n".join(response.splitlines()[1:])))
        kills = []
        for name, rows, stdout in candidates:
            try:
                check(before, rows, stdout)
            except (AssertionError, KeyError, ValueError, StopIteration) as error:
                kills.append({"mutation": name, "rejected": True, "reason": str(error)})
            else:
                raise AssertionError(f"surviving mutation: {source}/{name}")
        results.append({"source": source, "normal_accepted": True, "mutations": kills})
    output = {"scope": __doc__, "normal_traces": 2, "mutants_killed": 12, "mutants_total": 12,
              "results": results, "limits": ["finite chosen mutations; no coverage estimate",
              "response/ledger consistency is not stable command receipt durability",
              "identity/payload conflict resolution only modeled, not implemented"]}
    (ROOT / "adversarial-raw-results.json").write_text(json.dumps(output, indent=2) + "\n")
    print(json.dumps(output, indent=2))


if __name__ == "__main__":
    run()
