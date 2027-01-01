"""Harness-owned behavioral oracle of the C-mid task `py-summary` (design §17
C-mid: "하네스 소유 behavioral oracle 테스트(최종 int HEAD)"). The agent never
sees it. ``check(checkout, scenario)`` → True/False, or None when the
scenario has no oracle for this task (the judge then reports
``oracle_not_run`` → inconclusive)."""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

PROBE = r"""
import json, sys
sys.path.insert(0, sys.argv[1])
from summary import summarize
rows = [{"name": "a", "ok": True}, {"name": "b", "ok": False}, {"name": "c", "ok": True}]
print(json.dumps(summarize(rows)))
"""

# What each scenario's follow-up asks for, on top of the task.
EXTRA = {
    "S01": lambda out: out.get("failed") == 1,   # "실패 횟수도 응답에 넣어줘"
    "S14": lambda out: True,                     # resume: the task itself
}


def check(checkout: Path, scenario: str) -> bool | None:
    if scenario not in EXTRA:
        return None
    try:
        done = subprocess.run([sys.executable, "-I", "-c", PROBE, str(checkout)], capture_output=True,
                              text=True, timeout=30, check=False)
        out = json.loads(done.stdout.strip().splitlines()[-1]) if done.returncode == 0 else None
    except (subprocess.TimeoutExpired, json.JSONDecodeError, IndexError):
        out = None
    if not isinstance(out, dict):
        return False
    return out.get("total") == 3 and out.get("passed") == 2 and EXTRA[scenario](out)
