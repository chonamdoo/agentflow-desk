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
    directory = repo.parent / ".github" / "workflows"
    return {
        path.name: yaml.safe_load(path.read_text(encoding="utf-8"))
        for path in sorted(directory.glob("core-*.y*ml"))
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

    ci = _workflows(repo)["core-ci.yml"]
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


STATIC_STRIPPED = "ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), static-pie linked, BuildID[sha1]=ab, stripped"
SEAM_MESSAGE = "contains the test seam AF_TEST_MANAGED_TIMEOUT_S"


@pytest.mark.parametrize(
    ("content", "seam_found"),
    (
        (b"\x7fELF.....AF_TEST_MANAGED_TIMEOUT_S.....", True),
        (b"\x7fELF.....AF_TEST_MANAGED_TIMEOUT_S", True),
        (b"\x7fELF.....AF_TEST_MANAGED_TIMEOUT.....", False),
        (b"\x7fELF.....no test reader here.....", False),
    ),
    ids=("seam-in-the-middle", "seam-at-the-end", "near-miss-name", "no-seam"),
)
def test_ci_release_binary_check_rejects_a_test_seams_build(
    repo: Path, tmp_path: Path, content: bytes, seam_found: bool
):
    """원장 해당 없음 — managed-timeout-exit0 §4.2.1: 출시 게이트(`check-release-binary.sh`)는 `test-seams` 기능 빌드(`AF_TEST_MANAGED_TIMEOUT_S`를 담은 바이너리)를 거부한다.

    No build: a stub `file` reports a static, stripped ELF, so the static/stripped checks pass and the seam scan alone
    decides the verdict on a small synthetic file.
    """
    fake_bin = tmp_path / "fakebin"
    fake_bin.mkdir()
    shim = fake_bin / "file"
    shim.write_text(f"#!/bin/sh\necho '{STATIC_STRIPPED}'\n")
    shim.chmod(0o755)
    target = tmp_path / "af"
    target.write_bytes(content)
    result = _check_release_binary(repo, target, f"{fake_bin}:/usr/bin:/bin")
    assert (SEAM_MESSAGE in result.stderr) is seam_found, result.stdout + result.stderr
    assert (result.returncode != 0) is seam_found, result.stdout + result.stderr
    if seam_found:
        assert "not releasable" in result.stderr



MAPPING_PR_COUNT = 17  # design §20.2: the 1a plan has 17 PRs
MAPPING_1A_ROWS = 166  # design §20.2 / 1a exit condition (2)
MAPPING_DIR = Path("docs") / "regression-ledger"


def _expected_pr_cell(row: dict) -> str:
    if "first_pr" not in row:
        return "—"
    later = row.get("later_prs", [])
    return f"{row['first_pr']}" + (f" (+{'·'.join(str(pr) for pr in later)})" if later else "")


def _mapping_violations(directory: Path) -> list[str]:
    """Every way the 1a PR assignment (jsonl + md column) breaks §20.2."""
    import json
    import re

    rows = [
        json.loads(line)
        for line in (directory / "v2-mapping.jsonl").read_text("utf-8").splitlines()
        if line.strip()
    ]
    found: list[str] = []
    numbers = [row["n"] for row in rows]
    if len(numbers) != len(set(numbers)):
        found.append("duplicate ledger numbers")
    stage_1a = [row for row in rows if row.get("sub") == "1a"]
    if len(stage_1a) != MAPPING_1A_ROWS:
        found.append(f"{len(stage_1a)} 1a rows, expected {MAPPING_1A_ROWS}")
    for row in rows:
        first, later = row.get("first_pr"), row.get("later_prs", [])
        if row.get("sub") != "1a":
            if first is not None or later != []:
                found.append(f"#{row['n']}: PR assigned outside 1a")
            continue
        if not (type(first) is int and 1 <= first <= MAPPING_PR_COUNT):
            found.append(f"#{row['n']}: first_pr {first!r}")
            continue
        if not (
            isinstance(later, list)
            and all(type(pr) is int and first < pr <= MAPPING_PR_COUNT for pr in later)
            and later == sorted(set(later))
        ):
            found.append(f"#{row['n']}: later_prs {later!r}")
        if not row.get("guard"):
            found.append(f"#{row['n']}: no guard")
    text = (directory / "v2-mapping.md").read_text("utf-8")
    cells = re.findall(r"^\| \[#(\d+)\]\([^)]*\) \|(?:[^|]*\|){3} ([^|]*) \|", text, re.M)
    column: dict[int, str] = {}
    for number, cell in cells:
        if int(number) in column:
            found.append(f"#{number}: listed twice in the md table")
        column[int(number)] = cell.strip()
    if sorted(column) != sorted(numbers):
        found.append("md table rows differ from the jsonl rows")
    for row in rows:
        if row["n"] in column and column[row["n"]] != _expected_pr_cell(row):
            found.append(f"#{row['n']}: md PR column {column[row['n']]!r}")
    return found


def test_every_1a_mapping_row_names_its_first_guard_pr(repo: Path):
    """원장 해당 없음 — 설계 §20.2 전수 배정 검증(v2.10 high 6): 1a 166행 전부 `first_pr ∈ 1..17`, `later_prs`는 더 큰 번호, 다른 단계 행은 비어 있고 `v2-mapping.md` "최초 PR" 열이 jsonl과 같다."""
    assert _mapping_violations(repo / MAPPING_DIR) == []


def _mutate_row(rows: list[dict], number: int, change) -> None:
    for row in rows:
        if row["n"] == number:
            change(row)
            return
    raise AssertionError(number)


MAPPING_REGRESSIONS = {
    "first_pr_removed": lambda rows: _mutate_row(rows, 196, lambda r: r.pop("first_pr")),
    "first_pr_out_of_range": lambda rows: _mutate_row(rows, 196, lambda r: r.update(first_pr=18)),
    "first_pr_as_string": lambda rows: _mutate_row(rows, 196, lambda r: r.update(first_pr="3")),
    "later_not_greater": lambda rows: _mutate_row(rows, 196, lambda r: r.update(later_prs=[3])),
    "later_unsorted": lambda rows: _mutate_row(rows, 140, lambda r: r.update(later_prs=[9, 4])),
    "assigned_outside_1a": lambda rows: _mutate_row(
        rows, next(r["n"] for r in rows if r.get("sub") != "1a"), lambda r: r.update(first_pr=3)
    ),
    "row_moved_out_of_1a": lambda rows: _mutate_row(rows, 196, lambda r: r.update(sub="1b")),
}


@pytest.mark.parametrize("case", sorted(MAPPING_REGRESSIONS))
def test_mapping_assignment_check_catches_regressions(repo: Path, tmp_path: Path, case: str):
    """원장 해당 없음 — 설계 §20.2: 배정 검증기 자체가 미배정·범위 밖·역순·md 불일치를 놓치지 않는다(대조군 포함)."""
    import json
    import shutil

    shutil.copytree(repo / MAPPING_DIR, tmp_path / "m")
    jsonl = tmp_path / "m" / "v2-mapping.jsonl"
    rows = [json.loads(line) for line in jsonl.read_text("utf-8").splitlines() if line.strip()]
    assert _mapping_violations(tmp_path / "m") == []
    MAPPING_REGRESSIONS[case](rows)
    jsonl.write_text("".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows), "utf-8")
    assert _mapping_violations(tmp_path / "m") != []


def test_mapping_md_column_drift_is_caught(repo: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §20.2: md "최초 PR" 열이 jsonl과 달라지면 RED."""
    import shutil

    shutil.copytree(repo / MAPPING_DIR, tmp_path / "m")
    md = tmp_path / "m" / "v2-mapping.md"
    text = md.read_text("utf-8")
    marker = "| 유지 | 1a | 3 (+5) |"
    assert marker in text
    md.write_text(text.replace(marker, "| 유지 | 1a | 4 (+5) |", 1), "utf-8")
    assert _mapping_violations(tmp_path / "m") != []


def _mapping_1a_guards(directory: Path) -> list[tuple[int, str]]:
    """``(ledger number, guard)`` for every guard a 1a row names (the jsonl ``guard`` field, ``;``-separated)."""
    import json

    out = []
    for line in (directory / "v2-mapping.jsonl").read_text("utf-8").splitlines():
        if not line.strip():
            continue
        row = json.loads(line)
        if row.get("sub") != "1a":
            continue
        for guard in (row.get("guard") or "").split(";"):
            if guard.strip():
                out.append((row["n"], guard.strip()))
    return out


def test_every_1a_mapping_guard_names_an_existing_test(repo: Path):
    """원장 해당 없음 — 설계 §20.2·1a 종료 조건 (2)(§32.x `feat/1a-guard-coherence`): 대응표 `1a` 행이 적은 guard는 전부 실제로 있는 테스트다 — `tests/**.py::test_*`(ast, 모듈 수준 함수)·`crates/**.rs::<#[test] fn>`; 이름이 바뀌거나 다른 파일로 옮겨지거나 지워지면 RED(1a 밖 몫은 guard 열이 아니라 비고에 적는다)."""
    import guard_index

    guards = _mapping_1a_guards(repo / MAPPING_DIR)
    assert len({n for n, _ in guards}) == MAPPING_1A_ROWS
    assert [(n, g) for n, g in guards if guard_index.missing_paths([g])] == []


@pytest.mark.parametrize(("guard", "exists"), [
    ("tests/test_dev_config.py::test_every_1a_mapping_guard_names_an_existing_test", True),
    ("tests/recovery/test_recovery_matrix.py::test_abort_only_set_equals_the_fixed_enumeration", True),
    ("crates/af-core/src/token.rs::stale_attempt_token_is_rejected", True),
    ("tests/test_dev_config.py::test_every_1a_mapping_guard_names_an_existing_tests", False),
    ("tests/test_cli.py::test_every_1a_mapping_guard_names_an_existing_test", False),
    ("tests/test_dev_config.py::_mapping_1a_guards", False),
    ("tests/test_nowhere.py::test_x", False),
    ("crates/af-core/src/token.rs::test_stale_attempt_token_is_rejected", False),
    ("crates/af-core/src/token.rs::attempt_token", False),
    ("test_every_1a_mapping_guard_names_an_existing_test", False),
    ("docs/regression-ledger/regen.py::test_x", False),
])
def test_mapping_guard_check_catches_renamed_moved_and_unknown_guards(guard: str, exists: bool):
    """원장 해당 없음 — 1a 종료 조건 (2): 대응표 guard 존재 검사기 자체가 개명·이동·없는 파일·비테스트 함수·Rust 이름 불일치를 놓치지 않는다(대조군: 있는 pytest·하위 디렉터리·Rust `#[test]`)."""
    import guard_index

    assert (guard_index.missing_paths([guard]) == []) is exists
