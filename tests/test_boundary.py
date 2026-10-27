"""Launcher judgement guards (design §6 `_launcher_as_bare`, packaging r1 §4.2 bare 판정, #372·#371).

The host write boundary judge itself arrives with ``feat/1-boundary-hooks``.
This stage fixes the one rule it builds on: a command word naming the
installed launcher counts as the bare ``agent-flow`` name — never stricter —
when its realpath is the recorded installed binary and the binary's bytes
still match the record. ``af boundary --launcher-as-bare <word>`` exposes
the judgement read-only.
"""

from __future__ import annotations

import json
import os
from pathlib import Path

import pytest

import install_helpers as ih


@pytest.fixture
def home(tmp_path: Path) -> Path:
    path = tmp_path / "home"
    path.mkdir()
    return path


@pytest.fixture
def installed(af_bin: Path, tmp_path: Path, home: Path) -> Path:
    leader = ih.make_repo(tmp_path / "leader")
    ih.ok_install(af_bin, leader, home)
    return leader


def _bare(af_bin: Path, cwd: Path, home: Path, word: str) -> bool:
    result = ih.run(af_bin, "boundary", "--launcher-as-bare", word, cwd=cwd, home=home)
    assert result.returncode == 0, result.stderr
    body = json.loads(result.stdout)
    assert body["word"] == word
    return body["bare"]


def test_installed_launcher_is_never_judged_stricter_than_the_bare_name(af_bin: Path, installed: Path,
                                                                        home: Path, tmp_path: Path):
    """원장 #372 — 유지(설치 launcher는 기록과 일치하면 bare `agent-flow`보다 좁게 판정되지 않는다; `~`·cwd 없는 상대 낱말·다른 inode는 불인정)."""
    leader = installed
    binary = ih.kit_json(leader)["binary"]["path"]
    alias_root = tmp_path / "alias"
    alias_root.symlink_to(leader, target_is_directory=True)
    sub = leader / "src"
    sub.mkdir()
    accepted = {
        leader: ["agent-flow", "af", ".agent-flow/bin/agent-flow", ".agent-flow/bin/af", "./.agent-flow/bin/af",
                 str(leader / ".agent-flow" / "bin" / "agent-flow"), binary,
                 str(alias_root / ".agent-flow" / "bin" / "af")],
        sub: ["../.agent-flow/bin/af", "agent-flow"],
    }
    for cwd, words in accepted.items():
        for word in words:
            assert _bare(af_bin, cwd, home, word), (cwd, word)

    copy = ih.copy_binary(af_bin, tmp_path / "copy" / "af")
    hard = tmp_path / "hard-af"
    os.link(ih.installed_binary(leader), hard)
    rejected = ["~/.agent-flow/bin/af", "~", str(copy), "/usr/bin/git", "bin/af", "agent-flow-kit",
                ".agent-flow/bin/missing", str(hard)]
    for word in rejected:
        assert not _bare(af_bin, leader, home, word), word

    for name in ("af", "agent-flow"):
        link = leader / ".agent-flow" / "bin" / name
        link.unlink()
        link.write_bytes(ih.installed_binary(leader).read_bytes())
        link.chmod(0o755)
    assert not _bare(af_bin, leader, home, ".agent-flow/bin/af")
    assert _bare(af_bin, leader, home, binary)
    ih.installed_binary(leader).write_bytes(b"#!/bin/sh\nexit 0\n")
    assert not _bare(af_bin, leader, home, binary)
    assert _bare(af_bin, leader, home, "agent-flow")


def test_launcher_judgement_without_an_installation_accepts_only_the_bare_names(af_bin: Path, tmp_path: Path,
                                                                                home: Path):
    """원장 #372 — 유지(설치본이 없으면 경로형 낱말은 launcher가 아니다; bare 이름 {agent-flow, af}만 — 판정은 쓰기 0)."""
    plain = tmp_path / "plain"
    plain.mkdir()
    repo = ih.make_repo(tmp_path / "repo")
    for cwd in (plain, repo):
        before = ih.tree_state(cwd)
        assert _bare(af_bin, cwd, home, "agent-flow") and _bare(af_bin, cwd, home, "af")
        assert not _bare(af_bin, cwd, home, ".agent-flow/bin/af")
        assert ih.tree_state(cwd) == before
    assert ih.run(af_bin, "boundary", "--launcher-as-bare", cwd=plain, home=home).returncode == 2
