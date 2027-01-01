"""Helpers shared by the release and installer guards."""

from __future__ import annotations

import hashlib
import shutil
import subprocess
import tomllib
from pathlib import Path

import pytest

TARGET = "x86_64-unknown-linux-musl"
ARM64_TARGET = "aarch64-unknown-linux-musl"
DARWIN_TARGET = "aarch64-apple-darwin"
RELEASE_TARGETS = (TARGET, ARM64_TARGET, DARWIN_TARGET)


def workspace_version(repo: Path) -> str:
    cargo = tomllib.loads((repo / "Cargo.toml").read_text("utf-8"))
    return cargo["workspace"]["package"]["version"]


def tarball_name(version: str, target: str = TARGET) -> str:
    return f"af-{version}-{target}.tar.gz"


def build_release(
    repo: Path, af_bin: Path, out: Path, path_prefix: Path | None = None, extra: tuple[str, ...] = ()
) -> subprocess.CompletedProcess[str]:
    """Run the release dry-run script against an already built binary."""
    path = "/usr/bin:/bin" if path_prefix is None else f"{path_prefix}:/usr/bin:/bin"
    return subprocess.run(
        ["sh", str(repo / "tools" / "release-dry-run.sh"), "--bin", str(af_bin), *extra, "--out", str(out)],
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


def fake_cross_binary(target: str, version: str) -> bytes:
    """Bytes with the executable header of ``target`` and the version string.

    The release and npm dry runs judge a binary they cannot run by its header
    and the version it carries; this is not a working program.
    """
    if target == ARM64_TARGET:
        header = b"\x7fELF\x02\x01\x01" + bytes(11) + b"\xb7\x00"
    elif target == DARWIN_TARGET:
        header = b"\xcf\xfa\xed\xfe\x0c\x00\x00\x01"
    else:
        raise ValueError(target)
    return header + bytes(64) + f"af {version}".encode() + bytes(64)


def node_bin_dir() -> Path:
    """The directory holding ``node`` and ``npm`` (the npm guards need both)."""
    node = shutil.which("node")
    if node is None or not (Path(node).parent / "npm").exists():
        pytest.fail("node and npm (side by side) must be on PATH for the npm packaging guards (Node >= 18)")
    return Path(node).parent
