from __future__ import annotations

import json
from pathlib import Path

import pytest

from release_helpers import workspace_version


def test_version_reports_the_cargo_workspace_version(repo: Path, run_af):
    """원장 해당 없음 — packaging r1 §3.4: 버전 정본은 `Cargo.toml` workspace version."""
    result = run_af("--version")
    assert result.returncode == 0, result.stderr
    assert result.stdout == f"af {workspace_version(repo)}\n"
    assert result.stderr == ""


def test_boundary_constants_dump_names_the_narrow_exemption_set(run_af):
    """원장 해당 없음 — packaging r1 §6.2: `af boundary --dump-constants`로 경계 상수를 black-box 열람(쓰기 없음)."""
    result = run_af("boundary", "--dump-constants")
    assert result.returncode == 0, result.stderr
    constants = json.loads(result.stdout)
    assert constants["lifecycle_exempt"] == ["continue", "run", "start", "status"]
    assert constants["launcher_names"] == ["af", "agent-flow"]
    assert constants["own_abort"] == "abort"
    assert constants["pre_block_rules"] == ["destructive_command_reach", "protected_path_literal"]


@pytest.mark.parametrize(
    "args",
    (
        [],
        ["install"],
        ["status"],
        ["kit"],
        ["kit", "assets"],
        ["kit", "assets", "--list", "extra"],
        ["boundary"],
        ["--versio"],
        ["boundary", "--dump"],
    ),
)
def test_unknown_or_unimplemented_commands_are_usage_errors(run_af, tmp_path: Path, args):
    """원장 해당 없음 — PR1 범위: 스텁 3개 밖의 명령은 rc 2, stdout 없음, 축약 인정 없음, 쓰기 0."""
    result = run_af(*args)
    assert result.returncode == 2
    assert result.stdout == ""
    assert result.stderr != ""
    assert list(tmp_path.iterdir()) == []
