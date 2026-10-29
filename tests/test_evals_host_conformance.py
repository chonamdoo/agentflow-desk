"""The host conformance probe (design §32.x `feat/1b-host-conformance`, L-H
part): not shipped, and the kit CI never lets it call a model."""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent


def _probe(tmp_path: Path, *args: str, env: dict | None = None) -> subprocess.CompletedProcess[str]:
    base = {"PATH": str(tmp_path / "empty-bin"), "HOME": str(tmp_path), "LC_ALL": "C.UTF-8"}
    (tmp_path / "empty-bin").mkdir(exist_ok=True)
    return subprocess.run([sys.executable, "-m", "evals.host_conformance", "probe", *args], cwd=REPO,
                          env={**base, **(env or {})}, capture_output=True, text=True, timeout=60, check=False)


def test_model_calling_probe_refuses_without_a_budget(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x 측정·§16.1: 모델을 부르는 probe(C20)는 `--budget-usd`와 `AF_JOB_BUDGET_USD`(상한) 없이는 rc 2이고 아무것도 부르지 않는다."""
    fake = tmp_path / "claude"
    marker = tmp_path / "called"
    fake.write_text(f"#!/bin/sh\necho called > {marker}\n")
    fake.chmod(0o755)
    base = ("--af", str(af_bin), "--host", "claude", "--check", "C20", "--bin", str(fake), "--n", "1")
    assert _probe(tmp_path, *base).returncode == 2
    assert _probe(tmp_path, *base, "--budget-usd", "1").returncode == 2
    assert _probe(tmp_path, *base, "--budget-usd", "2", env={"AF_JOB_BUDGET_USD": "1"}).returncode == 2
    assert not marker.exists()


def test_codex_c20_runs_only_against_the_local_stand_in(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-codex-omp-adapters` 측정: Codex C20은 로컬 Responses 대역(`--mock-provider`, 모델 호출 0)으로만 돈다 — 대역 없이(예산이 있어도)·CLI가 없으면 rc 2이고 아무것도 부르지 않는다; OMP·Pi C20은 이 kit에서 측정 불가 rc 2."""
    fake = tmp_path / "codex"
    marker = tmp_path / "called"
    fake.write_text(f"#!/bin/sh\necho called > {marker}\n")
    fake.chmod(0o755)
    base = ("--af", str(af_bin), "--host", "codex", "--check", "C20", "--n", "1")
    assert _probe(tmp_path, *base, "--bin", str(fake), "--budget-usd", "1",
                  env={"AF_JOB_BUDGET_USD": "1"}).returncode == 2
    assert _probe(tmp_path, *base, "--mock-provider").returncode == 2  # no codex on PATH
    for host in ("omp", "pi"):
        assert _probe(tmp_path, "--af", str(af_bin), "--host", host, "--check", "C20", "--budget-usd", "1",
                      env={"AF_JOB_BUDGET_USD": "1"}).returncode == 2
    assert _probe(tmp_path, "--af", str(af_bin), "--host", "claude", "--check", "C20", "--mock-provider",
                  "--budget-usd", "1", env={"AF_JOB_BUDGET_USD": "1"}).returncode == 2
    assert not marker.exists()


def test_free_probe_records_an_absent_cli_as_not_installed(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x: 무료 probe는 모델을 부르지 않고, 설치되지 않은 host는 추측 없이 `installed: false`·버전 `null`로 적는다."""
    for host in ("omp", "pi", "codex", "claude"):
        result = _probe(tmp_path, "--af", str(af_bin), "--host", host, "--check", "probe")
        assert result.returncode == 0, result.stderr
        m = json.loads(result.stdout)["measurement"]
        assert m["check"] == "probe" and m["calls"] == 0 and m["cost_usd"] == 0
        assert m["observed"] == {"installed": False} and m["host_version"] is None and m["binary_sha256"] is None


def test_c11_runs_only_for_codex_against_the_local_stand_in(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-hooks-3` 측정: stop-gate C11 probe는 Codex + 로컬 Responses 대역(`--mock-provider`, 모델 호출 0)으로만 돈다 — 다른 host·대역 없음·CLI 없음은 rc 2이고 아무것도 부르지 않는다."""
    fake = tmp_path / "codex"
    marker = tmp_path / "called"
    fake.write_text(f"#!/bin/sh\necho called > {marker}\n")
    fake.chmod(0o755)
    base = ("--af", str(af_bin), "--check", "C11", "--n", "1")
    assert _probe(tmp_path, *base, "--host", "codex", "--bin", str(fake)).returncode == 2
    assert _probe(tmp_path, *base, "--host", "codex", "--mock-provider").returncode == 2  # no codex on PATH
    for host in ("claude", "omp", "pi"):
        assert _probe(tmp_path, *base, "--host", host, "--mock-provider", "--budget-usd", "1",
                      env={"AF_JOB_BUDGET_USD": "1"}).returncode == 2
    assert not marker.exists()
