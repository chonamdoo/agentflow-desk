from __future__ import annotations

import shutil
import tarfile
from pathlib import Path

import pytest

from release_helpers import build_release, read_sums, sha256, tarball_name, workspace_version


def test_package_excludes_maintainer_and_references(repo: Path, af_bin: Path, tmp_path: Path):
    """원장 #230 — 유지(개발 정책·maintainer·references는 배포·설치 산출물에 들어가지 않는다; #317·#339 같은 경계).

    The release dry-run produces exactly the tarball, ``SHA256SUMS`` and
    ``install.sh``. The tarball carries only the binary and LICENSE, the
    binary is the one that was built, and every asset is covered by the sums.
    """
    out = tmp_path / "dist"
    result = build_release(repo, af_bin, out)
    assert result.returncode == 0, result.stderr

    version = workspace_version(repo)
    tarball = out / tarball_name(version)
    assert sorted(p.name for p in out.iterdir()) == sorted(
        [tarball.name, "SHA256SUMS", "install.sh"]
    )

    with tarfile.open(tarball, "r:gz") as archive:
        members = archive.getmembers()
        assert sorted(m.name for m in members) == ["LICENSE", "af"]
        assert all(m.isfile() for m in members)
        binary = archive.extractfile("af").read()
        license_text = archive.extractfile("LICENSE").read()
        mode = archive.getmember("af").mode
    assert binary == af_bin.read_bytes()
    assert license_text == (repo / "LICENSE").read_bytes()
    assert mode & 0o777 == 0o755

    sums = read_sums(out / "SHA256SUMS")
    assert sums == {
        tarball.name: sha256(tarball),
        "install.sh": sha256(out / "install.sh"),
    }
    assert (out / "install.sh").read_bytes() == (repo / "installer" / "install.sh").read_bytes()


def test_release_dry_run_is_reproducible(repo: Path, af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — packaging r1 §3.4: 같은 바이너리 → 같은 tarball·SHA256SUMS(게시 없음)."""
    first = build_release(repo, af_bin, tmp_path / "a")
    second = build_release(repo, af_bin, tmp_path / "b")
    assert first.returncode == 0 and second.returncode == 0, first.stderr + second.stderr
    assert (tmp_path / "a" / "SHA256SUMS").read_bytes() == (tmp_path / "b" / "SHA256SUMS").read_bytes()


def test_release_dry_run_refuses_a_binary_of_another_version(repo: Path, tmp_path: Path):
    """원장 해당 없음 — packaging r1 §3.4: Cargo 정본 버전과 다른 바이너리는 묶지 않는다(쓰기 0)."""
    fake = tmp_path / "af"
    fake.write_text("#!/bin/sh\necho 'af 0.0.1'\n")
    fake.chmod(0o755)
    out = tmp_path / "dist"
    result = build_release(repo, fake, out)
    assert result.returncode != 0
    assert f"binary reports 'af 0.0.1', Cargo.toml says {workspace_version(repo)}" in result.stderr
    assert not out.exists() or list(out.iterdir()) == []


@pytest.mark.parametrize("tool", ("tar", "gzip", "sha256sum", "cp"))
def test_release_dry_run_fails_closed_when_a_packaging_step_fails(
    repo: Path, af_bin: Path, tmp_path: Path, tool: str
):
    """원장 해당 없음 — packaging r1 §3.4: 묶기 단계(tar·gzip·sums·복사)가 실패하면 rc≠0이고 산출물을 공개하지 않는다.

    The failing tool still writes partial output first, the way a tar that
    hits an I/O error mid-stream does.
    """
    fake_bin = tmp_path / "fakebin"
    fake_bin.mkdir()
    real = shutil.which(tool, path="/usr/bin:/bin")
    assert real is not None
    shim = fake_bin / tool
    shim.write_text(
        "#!/bin/sh\n"
        f'"{real}" "$@" 2>/dev/null | head -c 64 2>/dev/null\n'
        f'echo "{tool}: injected failure" >&2\n'
        "exit 2\n"
    )
    shim.chmod(0o755)
    out = tmp_path / "dist"
    result = build_release(repo, af_bin, out, path_prefix=fake_bin)
    assert result.returncode != 0, result.stdout
    assert "release dry run:" not in result.stdout
    assert not out.exists() or list(out.iterdir()) == []
    assert [p.name for p in tmp_path.iterdir() if p.name.startswith(".")] == []
