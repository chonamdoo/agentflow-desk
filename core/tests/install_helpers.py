"""Helpers for the install guards (packaging r1 §4–§5, design §6·§15, §20.2 PR 4).

They drive the real ``af`` binary as the *origin* (the binary a user runs
from ``agent-flow-kit`` or a release tarball) and read what it leaves in a
git repository. Paths follow packaging r1 §4.1:

    <leader>/.agent-flow/{bin,profiles,skills,templates,...}
    <common>/agent-flow/kit/{bin/af, kit.json, kit-assets.json, install.journal.json}
    <common>/agent-flow/{install.lock, gitconfig, runs/<id>/ledger.jsonl}

Nothing here imports or calls the implementation.
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
from pathlib import Path

import ledger_fixture as lf

git = lf.git


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def make_repo(path: Path) -> Path:
    return lf.make_repo(path)


def install_repo(af_bin: Path, path: Path, *args: str) -> Path:
    """A fixture repository with an installation (design §14.1 v2.10.4: commands
    other than the self-handled and recovery verbs need one). ``--ci`` registers
    no host, so the checkout only gains ``.agent-flow/`` and the runtime root."""
    repo = path if (path / ".git").exists() else make_repo(path)
    result = subprocess.run([str(af_bin), "install", "--ci", *args], cwd=repo,
                            env={"PATH": "/usr/bin:/bin", "HOME": str(repo.parent), "LC_ALL": "C"},
                            capture_output=True, text=True, timeout=60, check=False)
    assert result.returncode == 0, result.stdout + result.stderr
    return repo


def common(leader: Path) -> Path:
    return leader / ".git"


def runtime_root(leader: Path) -> Path:
    return common(leader) / "agent-flow"


def kit_dir(leader: Path) -> Path:
    return runtime_root(leader) / "kit"


def kit_json(leader: Path) -> dict:
    return json.loads((kit_dir(leader) / "kit.json").read_text("utf-8"))


def receipt(leader: Path) -> dict:
    return json.loads((kit_dir(leader) / "kit-assets.json").read_text("utf-8"))


def installed_binary(leader: Path) -> Path:
    return kit_dir(leader) / "bin" / "af"


def env(home: Path, extra: dict | None = None, *, path: str = "/usr/bin:/bin") -> dict:
    out = {"PATH": path, "HOME": str(home), "LC_ALL": "C"}
    out.update(extra or {})
    return out


def run(binary: Path, *args: str, cwd: Path, home: Path, extra_env: dict | None = None,
        stdin: str | None = None, path: str = "/usr/bin:/bin", argv0: str | None = None,
        timeout: int = 60) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [argv0 or str(binary), *args],
        executable=str(binary),
        cwd=cwd,
        env=env(home, extra_env, path=path),
        input=stdin,
        capture_output=True,
        text=True,
        # A slow host (an emulated VM guest) may scale every command bound;
        # the default is the bound as written.
        timeout=timeout * float(os.environ.get("AF_TEST_TIMEOUT_SCALE", "1")),
        check=False,
    )


def install(af_bin: Path, leader: Path, home: Path, *args: str, cwd: Path | None = None,
            **kw) -> subprocess.CompletedProcess[str]:
    return run(af_bin, "install", *args, cwd=cwd or leader, home=home, **kw)


def ok_install(af_bin: Path, leader: Path, home: Path, *args: str, **kw) -> subprocess.CompletedProcess[str]:
    result = install(af_bin, leader, home, *args, **kw)
    assert result.returncode == 0, result.stdout + result.stderr
    return result


def tree_state(root: Path, *, skip: tuple[str, ...] = ()) -> dict[str, tuple[int, bytes | str | None]]:
    """Every entry below ``root`` (mode, bytes or link target); ``skip`` names relative prefixes.

    A skipped prefix is pruned before it is listed, so a writer that is still
    creating or renaming files inside it (the detached §37 diagnostics writer)
    cannot make the snapshot of the rest fail.
    """
    state: dict[str, tuple[int, bytes | str | None]] = {}
    if not root.exists():
        return state

    def skipped(rel: str) -> bool:
        return any(rel == s or rel.startswith(s + "/") for s in skip)

    for top, dirnames, filenames in os.walk(root):
        here = Path(top).relative_to(root)
        dirnames[:] = sorted(d for d in dirnames if not skipped((here / d).as_posix()))
        for name in sorted(dirnames + filenames):
            rel = (here / name).as_posix()
            if skipped(rel):
                continue
            path = root / rel
            st = path.lstat()
            if path.is_symlink():
                data: bytes | str | None = os.readlink(path)
            elif path.is_file():
                data = path.read_bytes()
            else:
                data = None
            state[rel] = (st.st_mode, data)
    return state


def linked_worktree(leader: Path, path: Path, branch: str = "wt") -> Path:
    git(leader, "worktree", "add", "-q", "-b", branch, str(path))
    return path


def claude_settings(leader: Path) -> dict:
    return json.loads((leader / ".claude" / "settings.local.json").read_text("utf-8"))


def managed_commands(settings: dict) -> list[tuple[str, str]]:
    """(event, command) for every command hook in a Claude settings object."""
    out = []
    for event, blocks in (settings.get("hooks") or {}).items():
        for block in blocks:
            for hook in block.get("hooks", []):
                out.append((event, hook.get("command", "")))
    return out


def exclude_lines(leader: Path) -> list[str]:
    path = common(leader) / "info" / "exclude"
    return path.read_text("utf-8").splitlines() if path.exists() else []


def copy_binary(af_bin: Path, dest: Path) -> Path:
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(af_bin, dest)
    dest.chmod(0o755)
    return dest
