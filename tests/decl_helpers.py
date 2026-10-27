"""Helpers for the declaration-file guards (design §6 G-P15, §7.1, §20.2 PR 6).

They drive the read-only diagnostic verbs ``af decl check|profile|stacks``
and never import the implementation.
"""

from __future__ import annotations

import json
import subprocess
from pathlib import Path

import ledger_fixture as lf


def af(af_bin: Path, *args: str, cwd: Path) -> subprocess.CompletedProcess[str]:
    env = {"PATH": "/usr/bin:/bin", "HOME": str(cwd), "LC_ALL": "C"}
    return subprocess.run(
        [str(af_bin), *args], cwd=cwd, env=env, capture_output=True, text=True,
        timeout=30, check=False,
    )


def ok(result: subprocess.CompletedProcess[str]) -> dict:
    assert result.returncode == 0, result.stderr
    assert result.stderr == ""
    return json.loads(result.stdout)


def refused(result: subprocess.CompletedProcess[str]) -> str:
    """The single diagnostic line of a refused declaration (rc 2, stdout empty)."""
    assert result.returncode == 2, (result.stdout, result.stderr)
    assert result.stdout == ""
    lines = result.stderr.splitlines()
    assert len(lines) == 1, result.stderr
    assert lines[0].startswith("af: ")
    return lines[0][len("af: "):]


def check(af_bin: Path, kind: str, path: Path) -> subprocess.CompletedProcess[str]:
    return af(af_bin, "decl", "check", kind, str(path), cwd=path.parent)


def write(path: Path, text: str) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def checkout(tmp_path: Path) -> Path:
    """A git checkout (leader) with an empty ``.agent-flow/``."""
    root = lf.make_repo(tmp_path / "repo")
    (root / ".agent-flow").mkdir()
    return root


def staging_file(root: Path, kind: str) -> Path:
    return root / ".git" / "agent-flow" / f"{kind}-staging.json"


GATE = "  - id: test\n    command: [pytest, -q]\n"

PROFILE = (
    "id: probe\n"
    "branching:\n  strategy: trunk\n  base: main\n  integration: main\n"
    "gates:\n" + GATE +
    "pr:\n  target_branch: main\n  merge_strategy: squash\n"
)
