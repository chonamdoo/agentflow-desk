from __future__ import annotations

import os
import subprocess
from pathlib import Path

import pytest

from release_helpers import build_release, tarball_name, workspace_version


@pytest.fixture
def release_dir(repo: Path, af_bin: Path, tmp_path: Path) -> Path:
    out = tmp_path / "release"
    result = build_release(repo, af_bin, out)
    assert result.returncode == 0, result.stderr
    return out


def _install(
    repo: Path,
    tmp_path: Path,
    *args: str,
    path_prefix: Path | None = None,
) -> subprocess.CompletedProcess[str]:
    path = "/usr/bin:/bin"
    if path_prefix is not None:
        path = f"{path_prefix}:{path}"
    env = {"PATH": path, "HOME": str(tmp_path / "home"), "LC_ALL": "C"}
    (tmp_path / "home").mkdir(exist_ok=True)
    return subprocess.run(
        ["sh", str(repo / "installer" / "install.sh"), *args],
        cwd=tmp_path,
        env=env,
        capture_output=True,
        text=True,
        timeout=60,
        check=False,
    )


def _written(root: Path) -> list[str]:
    if not root.exists():
        return []
    return sorted(p.relative_to(root).as_posix() for p in root.rglob("*"))


def test_install_script_places_the_verified_binary_and_launcher(
    repo: Path, af_bin: Path, release_dir: Path, tmp_path: Path
):
    """원장 해당 없음 — packaging r1 §3.2(4)(5): `versions/<ver>/af` 0755 + `bin/agent-flow-kit` symlink, `--version`만 실행."""
    version = workspace_version(repo)
    prefix = tmp_path / "prefix"
    result = _install(
        repo, tmp_path, "--prefix", str(prefix), "--base-url", release_dir.as_uri(), version
    )
    assert result.returncode == 0, result.stderr

    installed = prefix / "share" / "agent-flow" / "versions" / version / "af"
    launcher = prefix / "bin" / "agent-flow-kit"
    assert installed.read_bytes() == af_bin.read_bytes()
    assert installed.stat().st_mode & 0o777 == 0o755
    assert launcher.is_symlink()
    assert Path(os.readlink(launcher)) == installed
    assert not (prefix / "bin" / "agent-flow").exists()
    assert not (prefix / "bin" / "af").exists()

    probe = subprocess.run(
        [str(launcher), "--version"], capture_output=True, text=True, check=False
    )
    assert probe.returncode == 0
    assert probe.stdout.strip() == f"af {version}"


def test_install_script_requires_an_explicit_version(repo: Path, release_dir: Path, tmp_path: Path):
    """원장 해당 없음 — packaging r1 §3.2(2): 버전 인자 없으면 거부(`latest` 없음), 쓰기 0."""
    prefix = tmp_path / "prefix"
    for args in ([], ["latest"]):
        result = _install(
            repo, tmp_path, "--prefix", str(prefix), "--base-url", release_dir.as_uri(), *args
        )
        assert result.returncode == 2, (args, result.stderr)
        assert _written(prefix) == []


def test_install_script_rejects_a_checksum_mismatch_before_installing(
    repo: Path, release_dir: Path, tmp_path: Path
):
    """원장 해당 없음 — packaging r1 §3.2(3): `SHA256SUMS` 대조는 실행·설치 전, 불일치면 쓰기 0."""
    version = workspace_version(repo)
    tarball = release_dir / tarball_name(version)
    data = bytearray(tarball.read_bytes())
    data[-1] ^= 0xFF
    tarball.write_bytes(bytes(data))
    prefix = tmp_path / "prefix"
    result = _install(
        repo, tmp_path, "--prefix", str(prefix), "--base-url", release_dir.as_uri(), version
    )
    assert result.returncode != 0
    assert "checksum" in result.stderr.lower()
    assert _written(prefix) == []


@pytest.mark.parametrize(
    ("system", "machine"),
    (("Darwin", "arm64"), ("Linux", "aarch64"), ("MINGW64_NT-10.0", "x86_64")),
)
def test_install_script_refuses_unsupported_platforms(
    repo: Path, release_dir: Path, tmp_path: Path, system: str, machine: str
):
    """원장 해당 없음 — packaging r1 §3.2(1): 1a는 Linux x86_64만, 그 외 "unsupported platform" rc 2."""
    fake_bin = tmp_path / "fakebin"
    fake_bin.mkdir()
    uname = fake_bin / "uname"
    uname.write_text(
        "#!/bin/sh\n"
        f'case "$1" in -s) echo "{system}";; -m) echo "{machine}";; *) echo "{system}";; esac\n'
    )
    uname.chmod(0o755)
    prefix = tmp_path / "prefix"
    result = _install(
        repo,
        tmp_path,
        "--prefix",
        str(prefix),
        "--base-url",
        release_dir.as_uri(),
        workspace_version(repo),
        path_prefix=fake_bin,
    )
    assert result.returncode == 2
    assert f"unsupported platform: {system}/{machine}" in result.stderr
    assert _written(prefix) == []
