"""Profile gate mappings: phase values and the seven gate keys (#130·#132·#325, design §9)."""

from __future__ import annotations

from pathlib import Path

import pytest

import decl_helpers as dh

PHASES = ["pre-commit", "pre-push", "post-merge"]


def _profile_with_gate(gate_lines: str) -> str:
    return "id: probe\ngates:\n  - id: verify\n    command: [pytest, -q]\n" + gate_lines


def _gates(af_bin: Path, tmp_path: Path, gate_lines: str) -> list[dict]:
    path = dh.write(tmp_path / "probe.yaml", _profile_with_gate(gate_lines))
    return dh.ok(dh.check(af_bin, "profile", path))["value"]["gates"]


@pytest.mark.parametrize("phase", PHASES)
def test_declared_gate_phase_survives_parsing(af_bin, tmp_path: Path, phase):
    """원장 #132 — 유지(선언한 phase는 파싱되어 그대로 남는다)."""
    assert _gates(af_bin, tmp_path, f"    phase: {phase}\n")[0]["phase"] == phase


@pytest.mark.parametrize("lines", ["", "    phase: null\n", "    phase: ''\n", "    phase: '   '\n"],
                         ids=["absent", "null", "empty", "blank"])
def test_missing_gate_phase_defaults_to_pre_commit(af_bin, tmp_path: Path, lines):
    """원장 #132 — 유지(phase 생략은 `pre-commit`; v1 `test_missing_phase_defaults_to_pre_commit`과 같은 입력)."""
    assert _gates(af_bin, tmp_path, lines)[0]["phase"] == "pre-commit"


@pytest.mark.parametrize("value", ["prepush", "pre_push", "PRE-COMMIT", "3", "true", "[pre-commit]"])
def test_unknown_gate_phase_is_rejected(af_bin, tmp_path: Path, value):
    """원장 #130 — 유지(미지 phase 값은 거부; #132 같은 계약. QA green은 `--phase all`만이라는 나머지 절은 PR 10 verify).

    Strings that are not one of the three phases, and non-strings, are
    refused with the file, line and gate.
    """
    path = dh.write(tmp_path / "probe.yaml", _profile_with_gate(f"    phase: {value}\n"))
    message = dh.refused(dh.check(af_bin, "profile", path))
    assert message.startswith(f"{path}:5: gates[0] (probe:verify).phase: ")
    assert "must be one of pre-commit, pre-push, post-merge" in message


def test_gate_execution_and_ci_check_are_closed(af_bin, tmp_path: Path):
    """원장 #130 — 유지(gate 선언 값 검사: `execution ∈ {local, ci}`, ci gate는 `ci_check` 필수, local은 금지)."""
    cases = {
        "    execution: remote\n": "execution: must be one of local, ci",
        "    execution: ci\n": "ci_check: required when execution is ci",
        "    ci_check: pytest\n": "ci_check: only allowed when execution is ci",
    }
    for lines, expected in cases.items():
        path = dh.write(tmp_path / "probe.yaml", _profile_with_gate(lines))
        assert expected in dh.refused(dh.check(af_bin, "profile", path)), lines


@pytest.mark.parametrize("source", ["installed", "override", "variant"])
@pytest.mark.parametrize(("extra", "keys"), [
    ({"time_out_s": "1800", "phas": "pre-push"}, "phas, time_out_s"),
    ({"metadata": "{owner: qa}"}, "metadata"),
], ids=["typos", "metadata"])
def test_gate_mapping_rejects_unknown_keys(af_bin, tmp_path: Path, source, extra, keys):
    """원장 #325 — 유지(지원 7개 키 밖은 profile·gate·정렬된 키 목록(+ override·variant 파일 경로)을 담은 오류).

    The installed profile, its ``.local.yaml`` override and a
    ``gate_variants[i]`` entry follow the same rule.
    """
    root = dh.checkout(af_bin, tmp_path)
    profiles = root / ".agent-flow" / "profiles"
    gate = "".join(f"    {k}: {v}\n" for k, v in extra.items())
    one = "  - id: verify\n    command: [pytest, -q]\n" + gate
    if source == "installed":
        broken = dh.write(profiles / "probe.yaml", "id: probe\ngates:\n" + one)
        where = "gates[0]"
    elif source == "override":
        dh.write(profiles / "probe.yaml", dh.PROFILE)
        broken = dh.write(profiles / "probe.local.yaml", "gates:\n" + one)
        where = "gates[0]"
    else:
        broken = dh.write(profiles / "probe.yaml", "id: probe\ngate_variants:\n  - tool: probe\n    gates:\n"
                          + "".join("  " + line + "\n" for line in one.splitlines()))
        where = "gate_variants[0].gates[0]"
    message = dh.refused(dh.af(af_bin, "decl", "profile", "probe", cwd=root))
    assert message.startswith(f"{broken}:")
    assert f"{where} (probe:verify): unknown keys: " in message
    assert message.endswith(f": {keys}")


@pytest.mark.parametrize("key", ["1", "~", "[metadata]"])
def test_gate_mapping_rejects_non_string_keys(af_bin, tmp_path: Path, key):
    """원장 #325 — 유지(문자열이 아닌 gate 키도 타입 오류가 아니라 위치 진단으로 거부)."""
    path = dh.write(tmp_path / "probe.yaml", _profile_with_gate(f"    {key}: unexpected\n"))
    assert dh.refused(dh.check(af_bin, "profile", path)) == (
        f"{path}:5: YAML mapping keys must be strings; merges are unsupported"
    )


@pytest.mark.parametrize("source", ["installed", "override"])
def test_gate_mappings_preserve_supported_fields(af_bin, tmp_path: Path, source):
    """원장 #325 — 유지(지원 7개 키의 값은 그대로 반영)."""
    root = dh.checkout(af_bin, tmp_path)
    profiles = root / ".agent-flow" / "profiles"
    gate = ("gates:\n  - id: verify\n    command: [pytest, -q]\n    required: false\n    phase: pre-push\n"
            "    timeout_s: 1800\n    execution: ci\n    ci_check: pytest\n")
    if source == "installed":
        dh.write(profiles / "probe.yaml", "id: probe\n" + gate)
    else:
        dh.write(profiles / "probe.yaml", dh.PROFILE)
        dh.write(profiles / "probe.local.yaml", gate)
    out = dh.ok(dh.af(af_bin, "decl", "profile", "probe", cwd=root))
    assert out["profile"]["gates"] == [{
        "id": "verify", "command": ["pytest", "-q"], "required": False, "phase": "pre-push",
        "timeout_s": 1800, "execution": "ci", "ci_check": "pytest",
    }]


def test_gate_ids_are_unique_and_commands_are_non_empty_argv(af_bin, tmp_path: Path):
    """원장 #325 — 유지(gate mapping 값 검사: 같은 id 두 번·빈 argv·문자열 명령은 거부 — 조용히 덮지 않는다)."""
    bodies = {
        "id: probe\ngates:\n  - {id: a, command: [x]}\n  - {id: a, command: [y]}\n": "duplicate gate id 'a'",
        "id: probe\ngates:\n  - {id: a, command: []}\n": "command: must be a non-empty list",
        "id: probe\ngates:\n  - {id: a, command: 'pytest -q'}\n": "command: expected a list",
    }
    for body, expected in bodies.items():
        path = dh.write(tmp_path / "probe.yaml", body)
        assert expected in dh.refused(dh.check(af_bin, "profile", path)), body


def test_unused_gate_variant_with_unknown_keys_is_rejected_even_when_local_gates_replace_it(af_bin, tmp_path: Path):
    """원장 #325 — 변경(G-P15 일반화, 설계 §32.7: v1은 local `gates`가 덮는 미사용 variant를 새로 검사하지 않았지만 v2는 선언 파일 전체가 strict — 미사용 variant의 오타도 거부)."""
    root = dh.checkout(af_bin, tmp_path)
    profiles = root / ".agent-flow" / "profiles"
    broken = dh.write(profiles / "probe.yaml", "id: probe\ngate_variants:\n  - tool: probe\n    gates:\n"
                      "      - {id: unused, command: ['false'], phas: pre-push}\n")
    dh.write(profiles / "probe.local.yaml", "gates:\n  - id: build\n    command: [./checks, custom]\n")
    message = dh.refused(dh.af(af_bin, "decl", "profile", "probe", cwd=root))
    assert message == f"{broken}:5: gate_variants[0].gates[0] (probe:unused): unknown keys: phas"
