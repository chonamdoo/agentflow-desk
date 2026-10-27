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
