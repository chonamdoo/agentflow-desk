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
        ["kit"],
        ["kit", "assets"],
        ["kit", "assets", "--list", "extra"],
        ["boundary"],
        ["--versio"],
        ["boundary", "--dump"],
    ),
)
def test_unknown_or_unimplemented_commands_are_usage_errors(af_bin: Path, tmp_path: Path, args):
    """원장 해당 없음 — 잘못된 명령 형태(인자 누락·남는 인자·축약·미지 옵션)는 rc 2, stdout 없음, 축약 인정 없음, 쓰기 0.

    Run inside an installed repository (design §14.1 v2.10.4: without one,
    every non-recovery command is rc 2 before parsing), so the rc 2 here is
    the usage error of the installed binary.
    """
    import install_helpers as ih

    repo = ih.install_repo(af_bin, tmp_path / "repo")
    before = ih.tree_state(tmp_path)
    result = ih.run(af_bin, *args, cwd=repo, home=tmp_path)
    assert result.returncode == 2
    assert result.stdout == ""
    assert "unknown or unsupported command" in result.stderr
    assert ih.tree_state(tmp_path) == before


@pytest.mark.parametrize(
    "args",
    (
        ["sandbox"],
        ["sandbox", "probe", "extra"],
        ["sandbox", "exec"],
        ["sandbox", "exec", "--profile", "verify"],
        ["sandbox", "exec", "--profile", "none", "--", "/bin/true"],
    ),
)
def test_malformed_sandbox_commands_are_usage_errors(af_bin: Path, tmp_path: Path, args):
    """원장 해당 없음 — PR 8 `sandbox probe|exec`: 인자가 틀린 sandbox 명령은 rc 2, stdout 없음, 축약 인정 없음, 쓰기 0.

    ``sandbox`` is relayed like every non-self-handled command (design §14.1
    v2.10.4), so it runs inside an installed repository (fixture prep only)
    and the rc 2 here is the usage error of the installed binary.
    """
    import install_helpers as ih

    repo = ih.install_repo(af_bin, tmp_path / "repo")
    before = ih.tree_state(tmp_path)
    result = ih.run(af_bin, *args, cwd=repo, home=tmp_path)
    assert result.returncode == 2
    assert result.stdout == ""
    assert result.stderr != ""
    assert ih.tree_state(tmp_path) == before
