"""Stage P driver rules (design §17 C-skill): the plan comes from meta.json,
the arm order is a seeded per-task shuffle, the pointer arm is S2 only, and
in-flight reservations keep parallel runs under the stop rule."""

from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import stage_p  # noqa: E402
from harness import budget, corpus  # noqa: E402


def test_the_schedule_is_seeded_complete_and_pointer_only_on_s2():
    first, again = stage_p.schedule("s"), stage_p.schedule("s")
    assert first == again
    for task, stratum in corpus.plan():
        arms = [a for t, s, a in first if (t, s) == (task, stratum)]
        assert sorted(arms) == sorted(["on", "native", "off"] + (["pointer"] if stratum == "S2" else []))


def test_in_flight_runs_reserve_their_cap():
    gate = stage_p.Reserving(budget.Accountant(job_cap_usd=40, run_cap_usd=8))
    launched = [gate.try_launch() for _ in range(6)]
    assert launched == [True, True, True, True, True, False]  # 4 in flight = 32 < 36 (90 %), 32 + 8 fits
    gate.settle(None)  # a null run is charged the cap
    assert gate.acc.total == 8 and not gate.try_launch()
