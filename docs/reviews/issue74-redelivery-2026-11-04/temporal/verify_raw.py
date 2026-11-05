"""Independent artifact checker; no imports from harness or af implementation."""
import hashlib
import json
from pathlib import Path

BASE = Path(__file__).resolve().parent


def ledger(path):
    records = [json.loads(row) for row in path.read_bytes().splitlines()]
    previous = "0" * 64
    for index, record in enumerate(records, 1):
        assert record["seq"] == index
        assert record["prev_hash"] == previous
        body = {key: value for key, value in record.items() if key != "hash"}
        previous = hashlib.sha256(json.dumps(body, sort_keys=True, ensure_ascii=False,
                                             separators=(",", ":")).encode()).hexdigest()
        assert record["hash"] == previous
    return records


def verify(base=BASE):
    output = []
    for name, count in (("normal", 1), ("ack-lost", 2)):
        case = base / ("case-" + name)
        artifacts = case / "temporal-artifacts"
        attempts = [json.loads(path.read_text()) for path in sorted(artifacts.glob("attempt-?.json"))]
        assert len(attempts) == count
        first = attempts[0]
        assert [item["attempt"] for item in attempts] == list(range(1, count + 1))
        for attempt in attempts:
            assert attempt["returncode"] == 0
            for key in ("command", "logical_command_id", "activity_id", "workflow_id", "workflow_run_id"):
                assert attempt[key] == first[key], key
            a = ledger(artifacts / f"attempt-{attempt['attempt']}-before.jsonl")
            b = ledger(artifacts / f"attempt-{attempt['attempt']}-after.jsonl")
            assert b[:len(a)] == a
            effects = [r for r in b[len(a):] if r["type"] == "attempt.reserved"]
            assert len(effects) == 1
            assert effects[0]["payload"]["cause"] == "takeover"
            assert effects[0]["payload"]["attempt"] == attempt["attempt"] + 1
        history = json.loads((artifacts / "history.json").read_text())["events"]
        scheduled = [e for e in history if e["eventType"] == "EVENT_TYPE_ACTIVITY_TASK_SCHEDULED"]
        started = [e for e in history if e["eventType"] == "EVENT_TYPE_ACTIVITY_TASK_STARTED"]
        assert len(scheduled) == len(started) == 1
        assert started[0]["activityTaskStartedEventAttributes"]["attempt"] == count
        assert history[-1]["eventType"] == "EVENT_TYPE_WORKFLOW_EXECUTION_COMPLETED"
        before = ledger(case / "snapshots/before/ledger.jsonl")
        final = ledger(case / "snapshots/final/ledger.jsonl")
        assert final[:len(before)] == before
        assert not any(r["type"] == "run.done" for r in final)
        output.append({"case": name, "actual_activity_attempts": count,
                       "takeover_effects_for_one_logical_command": count,
                       "same_command_and_activity": True,
                       "history_workflow_completed": True,
                       "redelivery_safe": count == 1})
    return output


if __name__ == "__main__":
    result = verify()
    (BASE / "independent-verification.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result, indent=2))
