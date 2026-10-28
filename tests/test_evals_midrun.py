"""C-mid skeleton guards (R11 midrun r1 §6.2·§6.4, design §20.2 PR 14).

``evals/midrun/`` is the kit repository's scenario harness (not shipped,
outside the digest root). The kit CI runs only its ``selfcheck`` — the
catalog validates and the judge/drive rules hold on scripted cases; a real
``run`` is a manual, budgeted job.
"""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent


def _harness(*args: str, env: dict | None = None) -> subprocess.CompletedProcess[str]:
    base = {"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8"}
    return subprocess.run([sys.executable, "-m", "evals.midrun", *args], cwd=REPO, env={**base, **(env or {})},
                          capture_output=True, text=True, timeout=60, check=False)


def test_c_mid_catalog_and_judge_selfcheck_pass():
    """원장 해당 없음 — R11 §6.2.2·§6.2.4: 카탈로그(1a strata 전부 + S12′)가 검증되고, 판정기가 자기 신고 확정·누락 fact·oracle 실패·`inconclusive`를 기계적으로 가른다(LLM judge 없음)."""
    result = _harness("selfcheck")
    assert result.returncode == 0, result.stdout + result.stderr
    body = json.loads(result.stdout)
    assert body["failures"] == [] and body["scenarios"] >= 21
    catalog = (REPO / "evals" / "midrun" / "catalog.yaml").read_text(encoding="utf-8")
    for sid in ("S01", "S02a", "S03", "S12", "S12p", "S13", "S15", "S16", "S19"):
        assert f"id: {sid}," in catalog


def test_c_mid_run_refuses_without_a_budget_and_never_reports_a_pass_without_a_driver():
    """원장 해당 없음 — R11 §6.4·§16.1: 모델 호출 측정은 수동 job + `AF_JOB_BUDGET_USD` 상한; host 턴 구동기(1b smoke) 전에는 모든 시나리오가 `inconclusive`(통과로 세지 않음)."""
    catalog = str(REPO / "evals" / "midrun" / "catalog.yaml")
    args = ("run", "--catalog", catalog, "--stage", "A", "--host", "claude", "--budget-usd", "5")
    assert _harness(*args).returncode == 2
    ok = _harness(*args, env={"AF_JOB_BUDGET_USD": "10"})
    assert ok.returncode == 0, ok.stderr
    rows = json.loads(ok.stdout)["rows"]
    assert rows and {r["outcome"] for r in rows} == {"inconclusive"}
