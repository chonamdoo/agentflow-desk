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


# --- §32.x `feat/1b-multi` 5: the L-H runner, `--capture` and `host-canary` -----------------------


def _harness(tmp_path: Path, *args: str, env: dict | None = None) -> subprocess.CompletedProcess[str]:
    base = {"PATH": str(tmp_path / "empty-bin"), "HOME": str(tmp_path), "LC_ALL": "C.UTF-8"}
    (tmp_path / "empty-bin").mkdir(exist_ok=True)
    return subprocess.run([sys.executable, "-m", "evals.host_conformance", *args], cwd=REPO,
                          env={**base, **(env or {})}, capture_output=True, text=True, timeout=60, check=False)


def _fake(tmp_path: Path, name: str, version: str) -> tuple[Path, Path]:
    marker = tmp_path / f"{name}-called"
    fake = tmp_path / name
    fake.write_text(f"#!/bin/sh\nif [ \"$1\" = --version ]; then echo '{version}'; exit 0; fi\n"
                    f"echo called >> {marker}\n")
    fake.chmod(0o755)
    return fake, marker


def test_lh_runner_refuses_without_a_budget_and_calls_nothing(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-multi` 5·§16.1: 카탈로그 L-H(`lh`)는 모델을 부르므로 `--budget-usd` ≤ `AF_JOB_BUDGET_USD` 없이는 rc 2·호출 0; 모르는 check·L-H 대상이 아닌 check·실모델 Codex(`--real-model`)도 같은 규약; OMP·Pi는 측정 불가 rc 2."""
    claude, marker = _fake(tmp_path, "claude", "2.1.312 (Claude Code)")
    codex, codex_marker = _fake(tmp_path, "codex", "codex-cli 0.165.0")
    base = ("lh", "--af", str(af_bin), "--n", "1")
    cases = [
        (*base, "--host", "claude", "--bin", str(claude), "--checks", "C03"),
        (*base, "--host", "claude", "--bin", str(claude), "--checks", "C03", "--budget-usd", "1"),
        (*base, "--host", "codex", "--bin", str(codex), "--checks", "C21", "--real-model"),
    ]
    for args in cases:
        assert _harness(tmp_path, *args).returncode == 2, args
    job = {"AF_JOB_BUDGET_USD": "1"}
    for checks in ("C99", "C01", "C03,C03"):
        assert _harness(tmp_path, *base, "--host", "claude", "--bin", str(claude), "--checks", checks,
                        "--budget-usd", "1", env=job).returncode == 2, checks
    assert _harness(tmp_path, *base, "--host", "claude", "--bin", str(claude), "--checks", "C03",
                    "--budget-usd", "2", env=job).returncode == 2
    for host in ("omp", "pi"):
        assert _harness(tmp_path, *base, "--host", host, "--checks", "C03", "--budget-usd", "1",
                        env=job).returncode == 2
    assert not marker.exists() and not codex_marker.exists()


def test_capture_redacts_paths_ids_and_models_into_fixture_shape(tmp_path: Path):
    """원장 #195 — 유지(실제 payload fixture) — 설계 §32.x `feat/1b-multi` 5 `--capture`: 실 host가 hook에 넘긴 payload를 L-D fixture 모양으로 바꿀 때 절대 경로·세션 id·transcript 경로·모델 필드는 자리표시자로 치환되고 원문 값은 출력 어디에도 남지 않는다."""
    leader = tmp_path / "work" / "leader"
    ws = tmp_path / "state" / "worktrees" / "repo" / "int-0193"
    raw = {"session_id": "3f2b9a64-real-session", "transcript_path": f"{tmp_path}/home/.claude/projects/x/3f2b.jsonl",
           "cwd": str(ws), "hook_event_name": "PostToolUse", "tool_name": "Bash", "model": "some-model-id",
           "tool_input": {"command": f"cd {ws} && echo af-conformance-probe"},
           "prompt_id": "5200-real-prompt",
           "tool_response": {"stdout": "status_json: run 0193-run in int-0193-run\n", "stderr": "",
                             "interrupted": False}}
    src = tmp_path / "raw.json"
    src.write_text(json.dumps(raw))
    result = _harness(tmp_path, "redact", "--raw", str(src), "--leader", str(leader), "--ws", str(ws),
                      "--session", "3f2b9a64-real-session", "--home", str(tmp_path / "home"), "--run", "0193-run")
    assert result.returncode == 0, result.stderr
    out = json.loads(result.stdout)
    text = json.dumps(out)
    for secret in (str(tmp_path), "3f2b9a64-real-session", "some-model-id", "0193-run", "5200-real-prompt"):
        assert secret not in text
    payload = out["payload"]
    assert payload["cwd"] == "${CWD}" and payload["session_id"] == "${SESSION}"
    assert payload["tool_input"]["command"] == "cd ${WS_PATH} && echo af-conformance-probe"
    assert payload["transcript_path"] == "${HOME}/.claude/projects/conformance/3f2b.jsonl"
    assert payload["model"] == "${MODEL}" and payload["prompt_id"] == "${PROMPT_ID}"
    assert payload["tool_response"]["stdout"] == "status_json: run ${RUN} in ${WS}\n"
    assert out["event"] == "PostToolUse"


def test_host_canary_compares_the_installed_cli_with_the_last_measurement(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-multi` 5·multi r1 K8 (a): `canary`는 모델을 부르지 않고 설치된 host CLI의 버전·바이너리 sha256을 `conformance.json`의 마지막 비-probe 측정과 비교한다 — 다른 바이너리 = `binary`, 다른 버전 = `version`, 없는 CLI = `not_installed`; drift가 있으면 rc 1과 재측정 명령."""
    same_version, marker = _fake(tmp_path, "claude", "2.1.312 (Claude Code)")
    newer, newer_marker = _fake(tmp_path, "claude-new", "2.2.0 (Claude Code)")
    result = _harness(tmp_path, "canary", "--af", str(af_bin), "--host", "claude", "--bin", str(same_version),
                      "--host", "omp")
    assert result.returncode == 1, result.stdout + result.stderr
    body = json.loads(result.stdout)
    assert body["canary"] == 1
    rows = {r["host"]: r for r in body["hosts"]}
    assert rows["claude"]["drift"] == "binary" and rows["claude"]["host_version"] == "2.1.312"
    assert rows["claude"]["last_verified_version"] == "2.1.312" and "--check C20" in rows["claude"]["action"]
    assert rows["omp"]["drift"] == "not_installed" and rows["omp"]["installed"] is False
    again = json.loads(_harness(tmp_path, "canary", "--af", str(af_bin), "--host", "claude",
                                "--bin", str(newer)).stdout)
    assert again["hosts"][0]["drift"] == "version"
    assert _harness(tmp_path, "canary", "--af", str(af_bin), "--host", "claude", "--bin", str(newer),
                    "--with-c20").returncode == 2  # a model call needs the budget
    assert not marker.exists() and not newer_marker.exists()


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
