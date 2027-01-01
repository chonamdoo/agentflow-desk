"""Helpers for the sandbox guards (design §9, §20.2 PR 8).

The guards drive the real ``af`` binary through ``af sandbox exec`` and judge
only observable effects: the JSON outcome line, the files on disk and
``/proc``. Every fixture name is neutral (ledger #390): ``fixture-*`` only.
"""

from __future__ import annotations

import ctypes
import json
import os
import platform
import shlex
import subprocess
from dataclasses import dataclass
from pathlib import Path

import install_helpers as ih

SH = "/bin/sh"

# Host configuration directory names protected under HOME, leader and
# worktree (ledger #197; `.devin` and `.pi` were added by the v1 follow-ups).
HOST_CONFIG_DIRS = (".claude", ".Codex", ".codex", ".omp", ".agents", ".devin", ".gemini", ".pi")


@dataclass(frozen=True)
class Layout:
    """A neutral directory layout standing in for one run's paths."""

    root: Path
    home: Path
    leader: Path
    worktree: Path
    checkout: Path
    cache: Path
    scratch: Path
    provider_state: Path
    runtime_root: Path
    other_checkout: Path
    outside: Path

    @classmethod
    def create(cls, root: Path) -> "Layout":
        names = {
            "home": "fixture-home",
            "leader": "fixture-leader",
            "worktree": "fixture-worktree",
            "checkout": "fixture-verify-checkout",
            "cache": "fixture-run-cache",
            "scratch": "fixture-scratch",
            "provider_state": "fixture-provider-state",
            "runtime_root": "fixture-runtime-root",
            "other_checkout": "fixture-other-checkout",
            "outside": "fixture-outside",
        }
        paths = {}
        for key, name in names.items():
            path = (root / name).resolve()
            path.mkdir(parents=True, exist_ok=True)
            paths[key] = path
        return cls(root=root.resolve(), **paths)


def installed_layout(af_bin: Path, root: Path) -> Layout:
    """``Layout.create`` inside an installed repository at ``root``."""
    # design §14.1 v2.10.4: `sandbox` is relayed to the installed binary, so
    # the guards need an installation (fixture prep only).
    ih.install_repo(af_bin, root)
    return Layout.create(root)


SYS_LANDLOCK_CREATE_RULESET = {"x86_64": 444, "aarch64": 444}


def kernel_landlock_abi() -> int:
    """The kernel's answer to ``landlock_create_ruleset(NULL, 0, VERSION)``."""
    libc = ctypes.CDLL(None, use_errno=True)
    libc.syscall.restype = ctypes.c_long
    number = SYS_LANDLOCK_CREATE_RULESET[platform.machine()]
    return int(libc.syscall(ctypes.c_long(number), ctypes.c_void_p(None), ctypes.c_size_t(0), ctypes.c_uint32(1)))


def base_env(layout: Layout) -> dict[str, str]:
    return {"PATH": "/usr/bin:/bin", "HOME": str(layout.home), "LC_ALL": "C"}


def exec_args(
    af_bin: Path,
    profile: str,
    layout: Layout,
    argv: list[str],
    *,
    timeout_ms: int | None = None,
    output_limit: int | None = None,
    toolchain_dirs: tuple[Path, ...] = (),
    protect_parents: tuple[Path, ...] = (),
) -> list[str]:
    args = [str(af_bin), "sandbox", "exec", "--profile", profile, "--checkout", str(layout.checkout)]
    args += ["--scratch", str(layout.scratch)]
    for parent in protect_parents:
        args += ["--protect-parent", str(parent)]
    if profile == "verify":
        args += ["--cache", str(layout.cache)]
        for directory in toolchain_dirs:
            args += ["--toolchain-dir", str(directory)]
    else:
        args += ["--provider-state", str(layout.provider_state)]
    if timeout_ms is not None:
        args += ["--timeout-ms", str(timeout_ms)]
    if output_limit is not None:
        args += ["--output-limit", str(output_limit)]
    return [*args, "--", *argv]


def sandbox_run(af_bin: Path, profile: str, layout: Layout, argv: list[str], **options) -> subprocess.CompletedProcess[str]:
    """Run ``af sandbox exec`` and return the raw completed process."""
    outer_timeout = options.pop("outer_timeout", 60)
    env = options.pop("env", None) or base_env(layout)
    return subprocess.run(
        exec_args(af_bin, profile, layout, argv, **options),
        cwd=layout.root,
        env=env,
        capture_output=True,
        text=True,
        timeout=outer_timeout,
        check=False,
    )


def sandbox_exec(af_bin: Path, profile: str, layout: Layout, argv: list[str], **options) -> dict:
    """Run ``argv`` under ``profile`` and return the parsed outcome line."""
    result = sandbox_run(af_bin, profile, layout, argv, **options)
    assert result.returncode == 0, (result.returncode, result.stdout, result.stderr)
    lines = result.stdout.splitlines()
    assert len(lines) == 1, result.stdout
    return json.loads(lines[0])


def shell(af_bin: Path, profile: str, layout: Layout, script: str, **options) -> dict:
    return sandbox_exec(af_bin, profile, layout, [SH, "-c", script], **options)


def run_ops(af_bin: Path, profile: str, layout: Layout, ops: list[str], **options) -> list[bool]:
    """Run each shell command under ``profile``; True means it succeeded."""
    lines = [f"if {op} 2>/dev/null; then echo 1; else echo 0; fi" for op in ops]
    outcome = shell(af_bin, profile, layout, "\n".join(lines), **options)
    assert outcome["exit_code"] == 0, outcome
    assert outcome["timed_out"] is False, outcome
    results = outcome["stdout"].split()
    assert len(results) == len(ops), outcome
    return [value == "1" for value in results]


def q(path: Path | str) -> str:
    return shlex.quote(str(path))


def read_op(path: Path) -> str:
    return f"cat -- {q(path)} >/dev/null"


def list_op(path: Path) -> str:
    return f"ls -- {q(path)} >/dev/null"


def write_op(path: Path) -> str:
    return f"( printf fixture-written > {q(path)} )"


def append_op(path: Path) -> str:
    return f"( printf fixture-appended >> {q(path)} )"


def truncate_op(path: Path) -> str:
    """``truncate(2)`` by path (no write open): needs Landlock's TRUNCATE right (ABI >= 3).

    coreutils ``truncate`` opens the file for writing first, which the
    WRITE_FILE right already denies; ``os.truncate`` on a path issues the
    bare system call.
    """
    code = "import os, sys; os.truncate(sys.argv[1], 0)"
    return f"/usr/bin/python3 -I -c {q(code)} {q(path)}"


def mkdir_op(path: Path) -> str:
    return f"mkdir -- {q(path)}"


def rm_op(path: Path) -> str:
    return f"rm -f -- {q(path)}"


def mv_op(source: Path, target: Path) -> str:
    return f"mv -f -- {q(source)} {q(target)}"


def symlink_op(target: Path, name: Path) -> str:
    return f"ln -s -- {q(target)} {q(name)}"


def replace_symlink_op(target: Path, name: Path) -> str:
    return f"ln -sfn -- {q(target)} {q(name)}"


def hardlink_op(source: Path, name: Path) -> str:
    return f"ln -- {q(source)} {q(name)}"


def snapshot(root: Path) -> dict[str, tuple[str, str]]:
    """Every entry under ``root`` (without following links) with its kind and content."""
    state: dict[str, tuple[str, str]] = {}
    entries = []
    for directory, dirnames, filenames in os.walk(root, followlinks=False):
        entries.extend(Path(directory) / name for name in (*dirnames, *filenames))
    for path in sorted(entries):
        key = path.relative_to(root).as_posix()
        if path.is_symlink():
            state[key] = ("link", str(path.readlink()))
        elif path.is_dir():
            state[key] = ("dir", "")
        else:
            state[key] = ("file", path.read_bytes().hex())
    return state
