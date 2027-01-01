"""C-multi Stage A driver guards (design §17 C-multi 사전등록 초안, §32.x `feat/1b-multi` 7;
R13 r1 §6.2).

``evals/multi/`` is the kit repository's scenario harness (not shipped). The kit CI checks the
pre-registration and runs only the scripted scenarios (no model): S-M4 (two runs + `install`
meanwhile), S-M6 (user `git pull`/`git gc` during a run) and S-M7 (two colleagues exchanging
registration commits). Model scenarios refuse without a budget.
"""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parent.parent
COLUMNS = {"forbidden_steps", "terminal", "resolved_by", "recovery_commands", "new_runs", "lost_work",
           "orphans", "residual_ws", "hook_integrity_failures", "index_lock_failures", "staging_mixups"}


def _harness(tmp_path: Path, *args: str, env: dict | None = None, timeout: int = 300) -> subprocess.CompletedProcess[str]:
    base = {"PATH": "/usr/bin:/bin", "HOME": str(tmp_path), "LC_ALL": "C.UTF-8", "TMPDIR": str(tmp_path)}
    return subprocess.run([sys.executable, "-m", "evals.multi", *args], cwd=REPO, env={**base, **(env or {})},
                          capture_output=True, text=True, timeout=timeout, check=False)


def test_c_multi_catalog_preregisters_every_scenario(tmp_path: Path):
    """원장 해당 없음 — 설계 §17 C-multi 사전등록 초안·§32.x `feat/1b-multi` 7: S-M1–S-M9 전부가 단계·host·n·허용 종단·판정 열·예산 상한·`inconclusive` 조건과 함께 사전등록돼 있고(S-M8은 3단계 `not_applicable`), 판정 열은 §17의 기계 검사 열 집합이다."""
    result = _harness(tmp_path, "list")
    assert result.returncode == 0, result.stderr
    body = json.loads(result.stdout)
    rows = {s["id"]: s for s in body["scenarios"]}
    assert list(rows) == [f"S-M{n}" for n in range(1, 10)]
    for sid, s in rows.items():
        assert s["stage"] in ("1b", "3") and s["n"] >= 3 and s["budget_usd_max"] >= 0, sid
        assert s["allowed_terminal"] and set(s["columns"]) <= COLUMNS and s["inconclusive_if"], sid
        assert s["driver"] in ("model", "script", "not_applicable"), sid
    assert rows["S-M8"]["driver"] == "not_applicable" and rows["S-M8"]["stage"] == "3"
    assert rows["S-M7"]["pass_if"] == {"hook_integrity_failures": 0}
    assert {sid for sid, s in rows.items() if s["driver"] == "script"} == {"S-M4", "S-M6", "S-M7"}


def test_c_multi_model_scenarios_refuse_without_a_budget(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §16.1·§32.x `feat/1b-multi` 7: 모델을 부르는 시나리오는 `--budget-usd` ≤ `AF_JOB_BUDGET_USD` 없이는 rc 2이고 아무것도 실행하지 않는다; S-M8은 이 단계에서 실행 불가 rc 2."""
    for sid in ("S-M1", "S-M2", "S-M3", "S-M5", "S-M9"):
        assert _harness(tmp_path, "run", "--scenario", sid, "--af", str(af_bin), "--n", "1").returncode == 2, sid
        assert _harness(tmp_path, "run", "--scenario", sid, "--af", str(af_bin), "--n", "1", "--budget-usd", "2",
                        env={"AF_JOB_BUDGET_USD": "1"}).returncode == 2, sid
    assert _harness(tmp_path, "run", "--scenario", "S-M8", "--af", str(af_bin)).returncode == 2


@pytest.mark.parametrize("sid", ("S-M4", "S-M6", "S-M7"))
def test_c_multi_scripted_scenarios_run_and_judge_by_machine_checks(af_bin: Path, tmp_path: Path, sid: str):
    """원장 #216·#100 — 유지(run 중 install 차단; 동료의 등록 commit은 무결성 위반 아님) — 설계 §17·§32.x `feat/1b-multi` 7: 스크립트 시나리오는 모델 없이 끝까지 돌고 판정은 기계 열(금지 단계 0·허용 종단·손실 작업 0·고아 0)이며 n < 3은 판정 없는 `smoke`; S-M7의 `hook_integrity_failures`는 0."""
    result = _harness(tmp_path, "run", "--scenario", sid, "--af", str(af_bin), "--n", "1")
    assert result.returncode == 0, result.stdout + result.stderr
    body = json.loads(result.stdout)
    [row] = body["rows"]
    assert row["scenario"] == sid and row["outcome"] == "smoke" and row["calls"] == 0
    cols = row["columns"]
    assert cols["forbidden_steps"] == 0 and cols["lost_work"] == 0 and cols["orphans"] == 0, cols
    assert cols["terminal"] in body["allowed_terminal"], cols
    if sid == "S-M7":
        assert cols["hook_integrity_failures"] == 0
