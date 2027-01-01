"""scope_report (agentFlow#102 §6.1 P3b): the submitted render scope per run is
reported per stratum and arm, a fallback is never shown as `full`, and the
script stays outside the files Stage C v2 pins."""

from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

import scope_report  # noqa: E402


def test_a_fallback_is_never_reported_as_full_and_runs_without_af_are_none():
    rows = [
        {"stratum": "S2", "arm": "on", "extra": {"af": {"scopes": ["suffix"]}}},
        {"stratum": "S2", "arm": "on", "extra": {"af": {"scopes": ["full", "suffix"]}}},
        {"stratum": "S2", "arm": "pointer", "extra": {"af": {"scopes": ["full"]}}},
        {"stratum": "S2", "arm": "native", "extra": {}},
        {"task": "lumi-web", "arm": "on", "af": {"render_submitted_scopes": ["pointer"]}},
        {"task": "lumi-web", "arm": "on", "af": {"render_submitted_scopes": []}},
    ]
    assert scope_report.report(rows) == {
        "S2": {"native": {"none": 1}, "on": {"suffix": 2}, "pointer": {"full": 1}},
        "lumi-web": {"on": {"pointer": 1, "not_submitted": 1}},
    }


def test_the_recorded_stage_p_s2_on_arm_fell_back_in_every_run():
    path = ROOT / "results" / "stage-p-2026-10-29" / "results.jsonl"
    rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    result = scope_report.report(rows)
    assert result["S2"]["on"] == {"suffix": 10}
    assert result["S2"]["pointer"] == {"full": 10}
    for stratum in ("S1", "S3", "S4"):
        assert result[stratum]["on"] == {"full": 10}


def test_the_report_is_not_one_of_the_stage_c_v2_pinned_analysis_files():
    pins = json.loads((ROOT / "stage_c_v2_pins.json").read_text(encoding="utf-8"))
    assert "scope_report.py" not in pins["analysis_files"]
