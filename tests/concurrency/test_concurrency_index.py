"""The T1–T12 index is complete and names real guards (design §19, §32.x PR 15)."""

from __future__ import annotations

import concurrency_index as ci
import guard_index


def test_concurrency_index_names_t1_to_t12_with_existing_guards():
    """원장 해당 없음 — 설계 §19 동시성 층·§20.2 1a 종료 조건 (1)·§32.x PR 15: T1–T12가 빠짐없이 색인되고, 1a 행은 실제로 있는 guard 함수를 하나 이상 가리키며(이름이 바뀌거나 지워지면 RED), T11(두 supervisor)만 3단계로 guard가 없다."""
    assert list(ci.T_GUARDS) == [f"T{n}" for n in range(1, 13)]
    for tid, entry in ci.T_GUARDS.items():
        if entry["stage"] == "1a":
            assert entry["guards"], tid
            assert guard_index.missing(entry["guards"]) == [], tid
        else:
            assert tid == "T11" and entry["stage"] == "3" and entry["guards"] == []
