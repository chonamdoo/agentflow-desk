"""Helpers shared by the release and installer guards."""

from __future__ import annotations

import hashlib
import subprocess
import tomllib
from pathlib import Path

TARGET = "x86_64-unknown-linux-musl"


def workspace_version(repo: Path) -> str:
    cargo = tomllib.loads((repo / "Cargo.toml").read_text("utf-8"))
    return cargo["workspace"]["package"]["version"]


def tarball_name(version: str) -> str:
    return f"af-{version}-{TARGET}.tar.gz"


def build_release(
    repo: Path, af_bin: Path, out: Path, path_prefix: Path | None = None
) -> subprocess.CompletedProcess[str]:
    """Run the release dry-run script against an already built binary."""
    path = "/usr/bin:/bin" if path_prefix is None else f"{path_prefix}:/usr/bin:/bin"
    return subprocess.run(
        ["sh", str(repo / "tools" / "release-dry-run.sh"), "--bin", str(af_bin), "--out", str(out)],
        cwd=repo,
        env={"PATH": path, "LC_ALL": "C", "SOURCE_DATE_EPOCH": "0"},
        capture_output=True,
        text=True,
        timeout=120,
        check=False,
    )


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def read_sums(path: Path) -> dict[str, str]:
    sums = {}
    for line in path.read_text("utf-8").splitlines():
        digest, name = line.split("  ", 1)
        sums[name] = digest
    return sums
