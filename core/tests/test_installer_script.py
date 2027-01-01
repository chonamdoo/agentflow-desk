from __future__ import annotations

import os
import subprocess
from pathlib import Path

import pytest

from release_helpers import ARM64_TARGET, build_release, tarball_name, workspace_version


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


def _fake_uname(tmp_path: Path, system: str, machine: str) -> Path:
    fake_bin = tmp_path / "fakebin"
    fake_bin.mkdir()
    uname = fake_bin / "uname"
    uname.write_text(
        "#!/bin/sh\n"
        f'case "$1" in -s) echo "{system}";; -m) echo "{machine}";; *) echo "{system}";; esac\n'
    )
    uname.chmod(0o755)
    return fake_bin


@pytest.mark.parametrize(
    ("system", "machine"),
    (("Darwin", "arm64"), ("Darwin", "x86_64"), ("Linux", "armv7l"), ("MINGW64_NT-10.0", "x86_64")),
)
def test_install_script_refuses_unsupported_platforms(
    repo: Path, release_dir: Path, tmp_path: Path, system: str, machine: str
):
    """원장 해당 없음 — packaging r1 §3.2(1)·§32.x `feat/1b-packaging`: Linux x86_64·aarch64만, 그 외(darwin-arm64는 `feat/1b-darwin-port` 전까지 포함) "unsupported platform" rc 2."""
    fake_bin = _fake_uname(tmp_path, system, machine)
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


def _fake_release(directory: Path, version: str, binary: bytes, target: str | None = None) -> Path:
    """A release directory whose tarball carries ``binary`` as ``af`` with valid sums."""
    import hashlib
    import io
    import tarfile

    directory.mkdir(parents=True)
    tarball = directory / (tarball_name(version, target) if target else tarball_name(version))
    with tarfile.open(tarball, "w:gz") as archive:
        info = tarfile.TarInfo("af")
        info.size = len(binary)
        info.mode = 0o755
        archive.addfile(info, io.BytesIO(binary))
    digest = hashlib.sha256(tarball.read_bytes()).hexdigest()
    (directory / "SHA256SUMS").write_text(f"{digest}  {tarball.name}\n")
    return directory


def _snapshot(prefix: Path) -> dict[str, object]:
    state: dict[str, object] = {}
    for path in sorted(prefix.rglob("*")):
        rel = path.relative_to(prefix).as_posix()
        if path.is_symlink():
            state[rel] = ("link", os.readlink(path))
        elif path.is_file():
            state[rel] = ("file", path.read_bytes(), path.stat().st_mode & 0o777)
        else:
            state[rel] = ("dir",)
    return state


def _install_real(repo: Path, release_dir: Path, tmp_path: Path, prefix: Path) -> str:
    version = workspace_version(repo)
    result = _install(
        repo, tmp_path, "--prefix", str(prefix), "--base-url", release_dir.as_uri(), version
    )
    assert result.returncode == 0, result.stderr
    return version


@pytest.mark.parametrize(
    "script",
    (
        "#!/bin/sh\necho 'af 9.9.9'\n",
        "#!/bin/sh\nexit 3\n",
    ),
    ids=("reports-another-version", "fails-to-run"),
)
def test_install_script_rejects_a_version_mismatch_without_switching_the_launcher(
    repo: Path, release_dir: Path, tmp_path: Path, script: str
):
    """원장 해당 없음 — packaging r1 §3.2(5): 버전 확인은 설치·launcher 교체 **전**, 실패하면 기존 설치·launcher 불변."""
    prefix = tmp_path / "prefix"
    _install_real(repo, release_dir, tmp_path, prefix)
    before = _snapshot(prefix)

    other = "2.0.0-alpha.99"
    bad = _fake_release(tmp_path / "bad", other, script.encode())
    result = _install(repo, tmp_path, "--prefix", str(prefix), "--base-url", bad.as_uri(), other)
    assert result.returncode == 1, result.stderr
    assert _snapshot(prefix) == before


def test_install_script_writes_nothing_when_a_fresh_install_fails_verification(
    repo: Path, tmp_path: Path
):
    """원장 해당 없음 — packaging r1 §3.2(5): 새 prefix에서 버전 확인 실패 → 쓰기 0."""
    version = workspace_version(repo)
    bad = _fake_release(tmp_path / "bad", version, b"#!/bin/sh\necho 'af 9.9.9'\n")
    prefix = tmp_path / "prefix"
    result = _install(repo, tmp_path, "--prefix", str(prefix), "--base-url", bad.as_uri(), version)
    assert result.returncode == 1
    assert _written(prefix) == []


def test_install_script_never_replaces_an_installed_version_with_other_bytes(
    repo: Path, release_dir: Path, tmp_path: Path
):
    """원장 해당 없음 — packaging r1 §3.2(2): 불변 버전 — 같은 버전의 다른 바이트로 덮지 않고, 같은 바이트 재설치는 rc 0."""
    prefix = tmp_path / "prefix"
    version = _install_real(repo, release_dir, tmp_path, prefix)
    before = _snapshot(prefix)

    impostor = _fake_release(
        tmp_path / "impostor", version, f"#!/bin/sh\necho 'af {version}'\n".encode()
    )
    result = _install(
        repo, tmp_path, "--prefix", str(prefix), "--base-url", impostor.as_uri(), version
    )
    assert result.returncode == 1
    assert "different bytes" in result.stderr
    assert _snapshot(prefix) == before

    again = _install(
        repo, tmp_path, "--prefix", str(prefix), "--base-url", release_dir.as_uri(), version
    )
    assert again.returncode == 0, again.stderr
    assert _snapshot(prefix) == before


@pytest.mark.parametrize("machine", ("aarch64", "arm64"))
def test_install_script_installs_the_aarch64_tarball_on_linux_arm64(repo: Path, tmp_path: Path, machine: str):
    """원장 해당 없음 — §32.x `feat/1b-packaging`: Linux aarch64는 `af-<v>-aarch64-unknown-linux-musl.tar.gz`를 받는다(나머지 단계 — checksum·버전 확인·배치 — 불변)."""
    version = workspace_version(repo)
    script = f"#!/bin/sh\necho 'af {version}'\n".encode()
    release = _fake_release(tmp_path / "rel", version, script, target=ARM64_TARGET)
    fake_bin = _fake_uname(tmp_path, "Linux", machine)
    prefix = tmp_path / "prefix"
    result = _install(repo, tmp_path, "--prefix", str(prefix), "--base-url", release.as_uri(), version,
                      path_prefix=fake_bin)
    assert result.returncode == 0, result.stderr
    installed = prefix / "share" / "agent-flow" / "versions" / version / "af"
    assert installed.read_bytes() == script
    assert Path(os.readlink(prefix / "bin" / "agent-flow-kit")) == installed

    x64_only = _fake_release(tmp_path / "x64", version, script)
    other = tmp_path / "prefix2"
    missing = _install(repo, tmp_path, "--prefix", str(other), "--base-url", x64_only.as_uri(), version,
                       path_prefix=fake_bin)
    assert missing.returncode == 1
    assert tarball_name(version, ARM64_TARGET) in missing.stderr
    assert _written(other) == []
