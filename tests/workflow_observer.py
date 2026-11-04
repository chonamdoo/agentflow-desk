"""Independent ledger/receipt workflow observer; no product imports."""
from __future__ import annotations

import hashlib
import json
from pathlib import Path

def records(path: Path) -> list[dict]:
    rows = [json.loads(line) for line in path.read_text().splitlines()]
    previous = "0" * 64
    for seq, row in enumerate(rows, 1):
        assert row["seq"] == seq and row["prev_hash"] == previous
        unhashed = dict(row)
        recorded = unhashed.pop("hash")
        actual = hashlib.sha256(json.dumps(unhashed, sort_keys=True, separators=(",", ":"),
                                          ensure_ascii=False).encode()).hexdigest()
        assert recorded == actual
        previous = recorded
    assert len({row["run"] for row in rows}) == 1
    return rows


def facts(rows, kind):
    return [row for row in rows if row["type"] == kind]


def receipt_bytes(data: bytes, record: dict) -> None:
    expected = record["payload"]["receipt"]
    assert len(data) == expected["bytes"]
    assert hashlib.sha256(data).hexdigest() == expected["sha256"]
    receipt = json.loads(data)
    assert receipt["sha"] == record["payload"]["sha"]
    assert receipt["result"] == record["payload"]["result"]


def workflow(rows, confirmed: bool) -> dict:
    assert len(facts(rows, "run.created")) == 1
    assert not facts(rows, "run.aborted")
    changes = [r for r in facts(rows, "evidence.review") if r["payload"]["verdict"] == "request-changes"]
    assert changes
    baselines = [r["payload"]["rev"] for r in facts(rows, "spec.baselined")]
    if confirmed:
        assert baselines == [1, 2]
        assert len(facts(rows, "run.done")) == 1
        assert any(r["payload"]["rev"] == 2 for r in facts(rows, "spec.delta_confirmed"))
        verify = [r for r in facts(rows, "evidence.verify") if r["payload"]["result"] == "green"]
        assert verify
        current_sha = verify[-1]["payload"]["sha"]
        assert current_sha != changes[0]["payload"]["sha"]
        approvals = [r for r in facts(rows, "evidence.review")
                     if r["payload"]["sha"] == current_sha and r["payload"]["verdict"] == "approve"]
        assert len({r["payload"]["reviewer"] for r in approvals}) >= 2
        assert len({r["payload"]["provenance"]["provider_digest"] for r in approvals}) >= 2
    else:
        assert baselines == [1]
        assert not facts(rows, "spec.delta_confirmed")
        assert not facts(rows, "run.done")
        assert len(facts(rows, "evidence.review")) == 2
    return {"records": len(rows), "run": rows[0]["run"], "done": len(facts(rows, "run.done")),
            "aborted": 0, "baseline_revs": baselines}

