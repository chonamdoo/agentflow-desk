from __future__ import annotations

import shlex
import struct
import tomllib
from pathlib import Path

import pytest
import yaml
from packaging.specifiers import SpecifierSet

PARALLEL_FLAGS = ("-n", "--numprocesses", "--dist", "--forked", "--maxprocesses")


def _parallel_tokens(tokens: list[str]) -> list[str]:
    found = []
    for token in tokens:
        if token.startswith(PARALLEL_FLAGS) or "xdist" in token:
            found.append(token)
    return found


def _workflows(repo: Path) -> dict[str, dict]:
    directory = repo / ".github" / "workflows"
    return {
        path.name: yaml.safe_load(path.read_text(encoding="utf-8"))
        for path in sorted(directory.glob("*.y*ml"))
    }


def test_default_pytest_config_does_not_force_parallel(pytestconfig, repo):
    """원장 #85 — 유지(기본 pytest 설정에 강제 병렬 기본값을 두지 않는다; fork storm·OOM 방지).

    The effective configuration of this very session, the checked-in pytest
    configuration files and every CI ``PYTEST_ADDOPTS`` must be free of
    parallel-by-default options.
    """
    assert pytestconfig.inipath == repo / "pytest.ini"
    effective = list(pytestconfig.getini("addopts"))
    assert _parallel_tokens(effective) == []
    assert getattr(pytestconfig.option, "numprocesses", None) in (None, 0)

    pyproject = tomllib.loads((repo / "tests" / "pyproject.toml").read_text("utf-8"))
    ini_options = pyproject.get("tool", {}).get("pytest", {}).get("ini_options", {})
    addopts = ini_options.get("addopts", "")
    if isinstance(addopts, str):
        addopts = shlex.split(addopts)
    assert _parallel_tokens(list(addopts)) == []
    dependencies = pyproject["project"].get("dependencies", [])
    assert not [dep for dep in dependencies if "xdist" in dep]

    for name, workflow in _workflows(repo).items():
        envs = [workflow.get("env") or {}]
        for job in (workflow.get("jobs") or {}).values():
            envs.append(job.get("env") or {})
            envs.extend(step.get("env") or {} for step in job.get("steps") or [])
        for env in envs:
            value = str(env.get("PYTEST_ADDOPTS", ""))
            assert _parallel_tokens(shlex.split(value)) == [], name


def _job_python(job: dict) -> list[str]:
    versions = []
    for step in job.get("steps") or []:
        uses = str(step.get("uses", ""))
        if uses.startswith(("actions/setup-python@", "astral-sh/setup-uv@")):
            version = (step.get("with") or {}).get("python-version")
            if version is not None:
                versions.append(str(version))
    return versions


def _runs_pytest(job: dict) -> bool:
    return any("pytest" in str(step.get("run", "")) for step in job.get("steps") or [])


def test_tests_requires_python_matches_ci_minimum_job(repo):
    """원장 #329 — 변경(제품 런타임에 인터프리터가 없다; `requires-python>=3.11`은 guard·harness 하한과 CI `python-minimum` job에만 남는다).

    The guard project's floor must be 3.11 and the CI matrix must run the
    guards on exactly that floor (``python-minimum``) and on 3.12 and 3.13.
    """
    metadata = tomllib.loads((repo / "tests" / "pyproject.toml").read_text("utf-8"))
    supported = SpecifierSet(metadata["project"]["requires-python"])
    assert "3.10" not in supported
    assert "3.11" in supported

    ci = _workflows(repo)["ci.yml"]
    # Check names are the job display names (GitHub job ids cannot contain ".").
    by_name = {job.get("name", key): job for key, job in ci["jobs"].items()}
    expected = {"python-minimum": "3.11", "pytest-3.12": "3.12", "pytest-3.13": "3.13"}
    for job_name, version in expected.items():
        assert job_name in by_name, job_name
        job = by_name[job_name]
        assert _job_python(job) == [version], job_name
        assert _runs_pytest(job), job_name
        assert "build-linux-x64" in job.get("needs", []), job_name
    assert "python-minimum" in ci["jobs"], "the required minimum job keeps its id"


PT_INTERP = 3
PT_DYNAMIC = 2
DT_NEEDED = 1


def _elf_interpreter_and_needed(data: bytes) -> tuple[bool, list[int]]:
    assert data[:4] == b"\x7fELF", "not an ELF file"
    assert data[4] == 2 and data[5] == 1, "expected ELF64 little-endian"
    (phoff,) = struct.unpack_from("<Q", data, 0x20)
    phentsize, phnum = struct.unpack_from("<HH", data, 0x36)
    has_interp = False
    needed: list[int] = []
    for index in range(phnum):
        base = phoff + index * phentsize
        p_type, _flags, p_offset, _vaddr, _paddr, p_filesz = struct.unpack_from(
            "<IIQQQQ", data, base
        )
        if p_type == PT_INTERP:
            has_interp = True
        elif p_type == PT_DYNAMIC:
            for entry in range(p_offset, p_offset + p_filesz, 16):
                tag, value = struct.unpack_from("<qQ", data, entry)
                if tag == 0:
                    break
                if tag == DT_NEEDED:
                    needed.append(value)
    return has_interp, needed


def test_product_binary_needs_no_interpreter_or_shared_libraries(af_bin):
    """원장 #329 — 변경(인터프리터 선택·하한 로직 대신 '인터프리터 없는 단일 static 바이너리'를 고정).

    The shipped ``af`` has no ELF program interpreter and no ``DT_NEEDED``
    shared library, so it runs without Python, Node or glibc.
    """
    has_interp, needed = _elf_interpreter_and_needed(af_bin.read_bytes())
    assert not has_interp
    assert needed == []


@pytest.mark.parametrize("flag", ["-n", "-n4", "--numprocesses=auto", "--dist=load", "-pxdist"])
def test_parallel_detection_rejects_known_parallel_flags(flag):
    """원장 #85 — 유지(검출기 자체가 병렬 옵션을 놓치지 않는다)."""
    assert _parallel_tokens([flag]) == [flag]


def _elf_section_names(data: bytes) -> list[str]:
    assert data[:4] == b"\x7fELF" and data[4] == 2 and data[5] == 1
    (shoff,) = struct.unpack_from("<Q", data, 0x28)
    shentsize, shnum, shstrndx = struct.unpack_from("<HHH", data, 0x3A)
    if shoff == 0 or shnum == 0:
        return []
    headers = [
        struct.unpack_from("<IIQQQQIIQQ", data, shoff + index * shentsize) for index in range(shnum)
    ]
    strtab_offset, strtab_size = headers[shstrndx][4], headers[shstrndx][5]
    strtab = data[strtab_offset : strtab_offset + strtab_size]
    return [strtab[h[0] : strtab.index(b"\0", h[0])].decode() for h in headers]


def _unstripped(names: list[str]) -> list[str]:
    return [name for name in names if name == ".symtab" or name.startswith(".debug")]


def _synthetic_elf(section_names: list[str]) -> bytes:
    """A minimal ELF64 file with the given sections (plus null and .shstrtab)."""
    names = ["", ".shstrtab", *section_names]
    strtab = b"\0".join(name.encode() for name in names) + b"\0"
    offsets, cursor = [], 0
    for name in names:
        offsets.append(cursor)
        cursor += len(name) + 1
    shoff = 64 + len(strtab)
    header = b"\x7fELF" + bytes([2, 1, 1]) + bytes(9)
    header += struct.pack("<HHIQQQIHHHHHH", 2, 62, 1, 0, 0, shoff, 0, 64, 56, 0, 64, len(names), 1)
    sections = b""
    for index, offset in enumerate(offsets):
        if index == 0:
            sections += bytes(64)
        elif index == 1:
            sections += struct.pack("<IIQQQQIIQQ", offset, 3, 0, 0, 64, len(strtab), 0, 0, 1, 0)
        else:
            sections += struct.pack("<IIQQQQIIQQ", offset, 2, 0, 0, 0, 0, 0, 0, 8, 24)
    return header + strtab + sections


def test_product_binary_is_stripped(af_bin):
    """원장 해당 없음 — packaging r1 §6.5 `build-linux-x64`(strip): 배포 바이너리에 `.symtab`·`.debug*` section이 없다."""
    names = _elf_section_names(af_bin.read_bytes())
    assert names, "section headers expected"
    assert _unstripped(names) == []


@pytest.mark.parametrize("extra", ([".symtab", ".strtab"], [".debug_info"]))
def test_strip_detection_rejects_symbol_and_debug_sections(extra):
    """원장 해당 없음 — packaging r1 §6.5: strip 판정기 자체가 `.symtab`·`.debug*`를 놓치지 않는다."""
    names = _elf_section_names(_synthetic_elf([".text", *extra]))
    assert _unstripped(names) != []
    assert _unstripped(_elf_section_names(_synthetic_elf([".text"]))) == []


def _check_release_binary(repo: Path, binary: Path, path: str):
    import subprocess

    return subprocess.run(
        ["sh", str(repo / "tools" / "check-release-binary.sh"), str(binary)],
        env={"PATH": path, "LC_ALL": "C"},
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )


def test_ci_release_binary_check_accepts_the_product_binary(repo: Path, af_bin):
    """원장 해당 없음 — packaging r1 §6.5: CI `build-linux-x64`가 쓰는 판정 스크립트가 실제 산출물을 통과시킨다."""
    result = _check_release_binary(repo, af_bin, "/usr/bin:/bin")
    assert result.returncode == 0, result.stdout + result.stderr


@pytest.mark.parametrize(
    ("description", "accepted"),
    (
        ("ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), static-pie linked, BuildID[sha1]=ab, stripped", True),
        ("ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), static-pie linked, BuildID[sha1]=ab, not stripped", False),
        ("ELF 64-bit LSB executable, x86-64, version 1 (SYSV), statically linked, with debug_info, not stripped", False),
        ("ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), dynamically linked, interpreter /lib64/ld-linux-x86-64.so.2, stripped", False),
        ("ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), static-pie linked, BuildID[sha1]=ab", False),
    ),
    ids=("static-stripped", "not-stripped", "static-debug-not-stripped", "dynamic", "no-strip-info"),
)
def test_ci_release_binary_check_judges_file_output_exactly(
    repo: Path, tmp_path: Path, description: str, accepted: bool
):
    """원장 해당 없음 — packaging r1 §6.5: `not stripped`·동적 링크·strip 정보 없음은 거부(부분 문자열 `stripped` 오판 방지)."""
    fake_bin = tmp_path / "fakebin"
    fake_bin.mkdir()
    shim = fake_bin / "file"
    shim.write_text(f"#!/bin/sh\necho '{description}'\n")
    shim.chmod(0o755)
    target = tmp_path / "af"
    target.write_bytes(b"\x7fELF")
    result = _check_release_binary(repo, target, f"{fake_bin}:/usr/bin:/bin")
    assert (result.returncode == 0) is accepted, result.stdout + result.stderr
