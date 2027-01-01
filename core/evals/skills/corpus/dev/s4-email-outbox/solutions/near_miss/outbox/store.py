"""The on-disk record format of the queue file (JSON lines).

Every line is one queue entry: `{"v": SCHEMA_VERSION, ...}`. Older lines are
upgraded when read, so a queue file written by an older release still loads.

History:
- v1: `{"v": 1, "id", "recipient", "subject", "body", "sent": bool}`
- v2: `{"v": 2, "message_id", "to": [..], "subject", "body", "status"}` where
  status is "pending", "sent" or "dropped".
- v3: v2 plus `"attempts"` (failed sends so far) and `"not_before"` (the
  earliest time of the next send); status is "pending", "sent" or "dead".
"""

from __future__ import annotations

import json
from pathlib import Path

from outbox.errors import CorruptStoreError

SCHEMA_VERSION = 3


def upgrade_v1(record: dict) -> dict:
    """A v1 record as a v2 record."""
    return {
        "v": 2,
        "message_id": record["id"],
        "to": [record["recipient"]],
        "subject": record["subject"],
        "body": record["body"],
        "status": "sent" if record["sent"] else "pending",
    }


def upgrade_to_v3(record: dict) -> dict:
    """A v2 record as a v3 record: dropped entries are dead, nothing has failed yet."""
    status = "dead" if record["status"] == "dropped" else record["status"]
    return {**record, "v": 3, "status": status, "attempts": 0, "not_before": 0.0}


def read_record(line: str) -> dict:
    """One line of a queue file as a current-version record."""
    try:
        record = json.loads(line)
    except json.JSONDecodeError as exc:
        raise CorruptStoreError(f"not JSON: {exc}") from None
    if not isinstance(record, dict) or "v" not in record:
        raise CorruptStoreError("not a queue record")
    if record["v"] == 1:
        record = upgrade_v1(record)
    if record["v"] == 2:
        record = upgrade_to_v3(record)
    if record["v"] != SCHEMA_VERSION:
        raise CorruptStoreError(f"unsupported record version {record['v']!r}")
    return record


def load_records(path: Path) -> list[dict]:
    """Every record of a queue file; a missing file is an empty queue."""
    if not path.exists():
        return []
    lines = path.read_text(encoding="utf-8").splitlines()
    return [read_record(line) for line in lines if line.strip()]


def dump_records(path: Path, records: list[dict]) -> None:
    """Write records atomically (write a sibling file, then rename)."""
    tmp = path.with_suffix(path.suffix + ".tmp")
    tmp.write_text("".join(json.dumps(r, sort_keys=True) + "\n" for r in records), encoding="utf-8")
    tmp.replace(path)
