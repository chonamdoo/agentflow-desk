"""Helpers for the declaration-file guards (design §6 G-P15, §7.1, §20.2 PR 6).

They drive the read-only diagnostic verbs ``af decl check|profile|stacks``
and never import the implementation.
"""

from __future__ import annotations

import atexit
import json
import shutil
import subprocess
import tempfile
from pathlib import Path

import install_helpers as ih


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


_INSTALLED: dict[Path, Path] = {}


def _installed_root(start: Path) -> Path | None:
    """The enclosing checkout of ``start`` when that checkout has an installation."""
    for candidate in (start, *start.parents):
        if (candidate / ".git").exists():
            return candidate if (ih.kit_dir(candidate) / "kit.json").is_file() else None
    return None


def installed_cwd(af_bin: Path) -> Path:
    """A shared installed repository to run relayed verbs from when the file
    under test lives outside any checkout (design §14.1 v2.10.4: commands other
    than the self-handled and recovery verbs need an installation; fixture prep
    only — ``decl check`` reads the file named by its argument)."""
    if af_bin not in _INSTALLED:
        base = Path(tempfile.mkdtemp(prefix="af-decl-"))
        atexit.register(shutil.rmtree, base, True)
        _INSTALLED[af_bin] = ih.install_repo(af_bin, base / "repo")
    return _INSTALLED[af_bin]


def check(af_bin: Path, kind: str, path: Path) -> subprocess.CompletedProcess[str]:
    # The file is passed by path; the cwd only has to be inside an installed
    # repository (its own checkout when it lives in one).
    cwd = path.parent if _installed_root(path.parent) else installed_cwd(af_bin)
    return af(af_bin, "decl", "check", kind, str(path), cwd=cwd)


def write(path: Path, text: str) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def checkout(af_bin: Path, tmp_path: Path) -> Path:
    """A git checkout (leader) with an installation.

    design §14.1 v2.10.4: ``decl`` is relayed to the installed binary, so the
    checkout needs an installation (fixture prep only). ``install --ci`` leaves
    ``.agent-flow/`` with the receipt-tracked project copies (``profiles/``,
    ``skills/``, ``templates/``, ``bin/``) and the runtime root ``.git/agent-flow/``.
    """
    return ih.install_repo(af_bin, tmp_path / "repo")


def staging_file(root: Path, kind: str) -> Path:
    return root / ".git" / "agent-flow" / f"{kind}-staging.json"


GATE = "  - id: test\n    command: [pytest, -q]\n"

PROFILE = (
    "id: probe\n"
    "branching:\n  strategy: trunk\n  base: main\n  integration: main\n"
    "gates:\n" + GATE +
    "pr:\n  target_branch: main\n  merge_strategy: squash\n"
)
