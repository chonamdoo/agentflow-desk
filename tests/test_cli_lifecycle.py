"""Command dispatch guards (design §6, packaging r1 §5.1 (1) `agent-flow-kit <dir>` shorthand, #200)."""

from __future__ import annotations

import json
from pathlib import Path

import pytest

import install_helpers as ih


@pytest.fixture
def home(tmp_path: Path) -> Path:
    path = tmp_path / "home"
    path.mkdir()
    return path


def test_known_subcommand_is_never_shadowed_by_a_directory(af_bin: Path, tmp_path: Path, home: Path):
    """원장 #200 — 유지(`agent-flow-kit <dir>`는 같은 installer flag schema의 install이고, 알려진 subcommand는 동명 디렉터리에 가려지지 않는다)."""
    leader = ih.make_repo(tmp_path / "leader")
    for name in ("status", "install", "continue", "kit", "replay", "hook", "start", "abort", "doctor"):
        (leader / name).mkdir()
    before = ih.tree_state(leader)
    result = ih.run(af_bin, "status", cwd=leader, home=home)
    assert result.returncode == 0, result.stderr
    assert json.loads(result.stdout)["install"]["state"] == "missing"
    assert ih.tree_state(leader) == before
    for word in ("start", "abort", "doctor"):
        shadow = ih.run(af_bin, word, cwd=leader, home=home)
        assert shadow.returncode == 2 and shadow.stdout == "", word
        assert ih.tree_state(leader) == before, word

    project = ih.make_repo(tmp_path / "project")
    result = ih.run(af_bin, str(project), cwd=tmp_path, home=home)
    assert result.returncode == 0, result.stderr
    assert (project / ".agent-flow").is_dir()
    other = ih.make_repo(tmp_path / "other")
    result = ih.run(af_bin, ".", "--profile", "python", cwd=other, home=home)
    assert result.returncode == 0, result.stderr
    assert ih.kit_json(other)["profile"]["selected"] == "python"
    flagged = ih.run(af_bin, str(project), "--bogus", cwd=tmp_path, home=home)
    assert flagged.returncode == 2 and "--bogus" in flagged.stderr


def test_the_home_directory_and_filesystem_root_are_refused_as_projects(af_bin: Path, home: Path):
    """원장 #200 — 유지(home·파일시스템 루트는 프로젝트로 거부된다 — 디렉터리 지름길에서도)."""
    ih.git(home, "init", "-q", "-b", "main")
    for target, cwd in ((str(home), home), (".", home), ("/", home)):
        result = ih.run(af_bin, target, cwd=cwd, home=home)
        assert result.returncode == 2, target
    assert not (home / ".agent-flow").exists() and not (home / ".git" / "agent-flow").exists()


def test_install_is_not_lifecycle_exempt_and_verbs_stay_four(run_af):
    """원장 해당 없음 — 설계 §6: `install`·`hook`·`uninstall`·`doctor`는 lifecycle 면제 밖, 면제 동사는 4개 그대로."""
    constants = json.loads(run_af("boundary", "--dump-constants").stdout)
    assert constants["lifecycle_exempt"] == ["continue", "run", "start", "status"]
    for verb in ("install", "hook", "uninstall", "doctor", "plan", "handoff"):
        assert verb not in constants["lifecycle_exempt"]
