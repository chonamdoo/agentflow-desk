"""Shared fixtures for the black-box guards.

The guards drive the real ``af`` binary. It is located through ``AF_BIN``
(an absolute path) or, when unset, through the cargo build outputs of this
checkout. The guards never build the binary themselves and never skip when it
is missing: a missing binary is a failure.
"""

from __future__ import annotations

import os
import subprocess
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parent.parent

BUILD_OUTPUTS = (
    REPO / "target" / "x86_64-unknown-linux-musl" / "release" / "af",
    REPO / "target" / "release" / "af",
)


def _locate_af() -> Path:
    configured = os.environ.get("AF_BIN", "")
    if configured:
        path = Path(configured)
        if not path.is_absolute():
            pytest.fail(f"AF_BIN must be an absolute path, got {configured!r}")
        if not (path.is_file() and os.access(path, os.X_OK)):
            pytest.fail(f"AF_BIN does not name an executable file: {path}")
        return path
    for candidate in BUILD_OUTPUTS:
        if candidate.is_file() and os.access(candidate, os.X_OK):
            return candidate
    pytest.fail(
        "af binary not found: set AF_BIN or run "
        "`cargo build --release --target x86_64-unknown-linux-musl`"
    )


@pytest.fixture(scope="session")
def repo() -> Path:
    return REPO


@pytest.fixture(scope="session")
def af_bin() -> Path:
    return _locate_af()


@pytest.fixture
def run_af(af_bin: Path, tmp_path: Path):
    """Run ``af`` with a minimal environment from an empty directory."""

    def run(*args: str, cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
        env = {"PATH": "/usr/bin:/bin", "HOME": str(tmp_path), "LC_ALL": "C"}
        return subprocess.run(
            [str(af_bin), *args],
            cwd=cwd or tmp_path,
            env=env,
            capture_output=True,
            text=True,
            timeout=30,
            check=False,
        )

    return run
