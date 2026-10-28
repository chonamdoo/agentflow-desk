"""Declaration loader robustness (PR 6 review: #300 location contract, damage never read as empty)."""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import time
from pathlib import Path

import pytest

import decl_helpers as dh
import install_helpers as ih

NOT_PRINTABLE = "is not YAML c-printable"


def _stacks(af_bin: Path, root: Path):
    return dh.af(af_bin, "decl", "stacks", cwd=root)


def _team(root: Path, body: str) -> Path:
    return dh.write(root / ".agent-flow" / "team.yaml", "schema: 1\n" + body)


# --- size and nesting ------------------------------------------------------------

def _nested_maps(levels: int) -> str:
    lines = [f"{'  ' * i}k{i}:" for i in range(levels - 1)]
    lines.append(f"{'  ' * (levels - 1)}k{levels - 1}: leaf")
    return "\n".join(lines) + "\n"


def test_deep_nesting_is_a_located_refusal_not_a_crash(af_bin, tmp_path: Path):
    """원장 #300 — 유지(거부는 rc 2 + 위치 한 줄: block 중첩 상한 64 — signal 종료 없음)."""
    deep = dh.write(tmp_path / "deep.yaml", "- " * 20000 + "x\n")
    assert dh.refused(dh.check(af_bin, "yaml", deep)) == f"{deep}:1: nesting deeper than 64 levels is unsupported"
    ok = dh.write(tmp_path / "ok.yaml", _nested_maps(64))
    dh.ok(dh.check(af_bin, "yaml", ok))
    over = dh.write(tmp_path / "over.yaml", _nested_maps(65))
    assert dh.refused(dh.check(af_bin, "yaml", over)) == f"{over}:65: nesting deeper than 64 levels is unsupported"
    root = dh.checkout(af_bin, tmp_path / "c")
    dh.write(root / ".agent-flow" / "profiles" / "probe.yaml", "id: probe\nx:\n" + "  - " * 20000 + "y\n")
    assert "nesting deeper than 64 levels is unsupported" in dh.refused(
        dh.af(af_bin, "decl", "profile", "probe", cwd=root))


def test_file_size_is_bounded_and_large_flat_files_stay_linear(af_bin, tmp_path: Path):
    """원장 #300 — 유지(선언 파일 크기 상한 1 MiB; 상한 안의 큰 파일도 중복 키 검사가 선형)."""
    big = tmp_path / "big.yaml"
    big.write_bytes(b"a: " + b"x" * (1024 * 1024) + b"\n")
    assert dh.refused(dh.check(af_bin, "yaml", big)) == f"{big}:1: file larger than 1048576 bytes is unsupported"
    flat = dh.write(tmp_path / "flat.yaml", "".join(f"k{i}: 1\n" for i in range(90000)))
    assert flat.stat().st_size < 1024 * 1024
    started = time.monotonic()
    dh.ok(dh.check(af_bin, "yaml", flat))
    assert time.monotonic() - started < 5
    dh.write(flat, "".join(f"k{i}: 1\n" for i in range(90000)) + "k5: 2\n")
    assert dh.refused(dh.check(af_bin, "yaml", flat)) == f"{flat}:90001: duplicate key 'k5' (first at line 6)"


# --- empty values are located at their key ---------------------------------------

@pytest.mark.parametrize(("body", "expected"), [
    ("id: probe\nbranching:\n  base:\n\n\n  integration: main\n", "3: branching.base: expected a string"),
    ("id: probe\nbranching:\n  base:\n# c\n# d\n", "3: branching.base: expected a string"),
    ("id: probe\ngates:\n  -\n\n  - id: b\n    command: [x]\n", "3: gates[0]: expected a mapping"),
    ("id: probe\ngates:\n  - id: a\n    command:\n\n\n    phase: pre-push\n", "4: gates[0] (probe:a).command: expected a list"),
    ("id: probe\nbranching:\n  base: # nothing here\n  integration: main\n", "3: branching.base: expected a string"),
])
def test_empty_values_are_reported_at_their_key_line(af_bin, tmp_path: Path, body, expected):
    """원장 #300 — 유지(파일·줄·키: 빈 값(null)은 다음 토큰이 아니라 그 키·`-` 줄로 보고)."""
    path = dh.write(tmp_path / "probe.yaml", body)
    assert dh.refused(dh.check(af_bin, "profile", path)) == f"{path}:{expected}"


# --- BOM and line endings -------------------------------------------------------

@pytest.mark.parametrize("bom", [False, True], ids=["no-bom", "bom"])
@pytest.mark.parametrize("crlf", [False, True], ids=["lf", "crlf"])
def test_leading_bom_and_crlf_do_not_change_meaning_or_lines(af_bin, tmp_path: Path, bom, crlf):
    """원장 #300 — 유지(선두 BOM 하나는 파싱 입력에서만 벗기고 digest는 원문 바이트; BOM·CRLF 조합에서 의미·진단 줄·중복 키 거부가 같다)."""
    def encode(text: str) -> bytes:
        if crlf:
            text = text.replace("\n", "\r\n")
        return (b"\xef\xbb\xbf" if bom else b"") + text.encode()

    team = tmp_path / "team.yaml"
    team.write_bytes(encode("schema: 1\nprofile: generic\n"))
    out = dh.ok(dh.check(af_bin, "team", team))
    assert out["value"] == {"schema": 1, "profile": "generic"}
    assert out["digest"] == hashlib.sha256(team.read_bytes()).hexdigest()
    dup = tmp_path / "dup.yaml"
    dup.write_bytes(encode("a: 1\nb: 2\na: 3\n"))
    assert dh.refused(dh.check(af_bin, "yaml", dup)) == f"{dup}:3: duplicate key 'a' (first at line 1)"


# --- diagnostics stay one line ----------------------------------------------------

def test_key_text_in_diagnostics_is_escaped_to_one_line(af_bin, tmp_path: Path):
    """원장 #300 — 유지(진단은 한 줄: 키 원문의 줄바꿈·제어문자·ANSI escape는 escape해 출력)."""
    path = dh.write(tmp_path / "team.yaml", 'schema: 1\n"x\\nfake.yaml:1: ok\\e[31m": 1\n')
    message = dh.refused(dh.check(af_bin, "team", path))
    assert "\x1b" not in message and "\n" not in message
    assert message.startswith(f"{path}:2: unknown keys: x\\n")


# --- dangling symlinks are damage, not absence ----------------------------------------

def test_dangling_profile_symlink_never_falls_back_to_the_catalog(af_bin, tmp_path: Path):
    """원장 #300 — 유지(손상은 빈 상태·기본값이 아니다: 끊어진 선언 symlink는 위치 오류, 카탈로그·생략으로 대체하지 않음)."""
    root = dh.checkout(af_bin, tmp_path)
    profiles = root / ".agent-flow" / "profiles"
    # design §14.1 v2.10.4: the installed checkout carries install's project
    # profile copies; this case needs none (fixture prep only).
    shutil.rmtree(profiles)
    profiles.mkdir(parents=True)
    copy = profiles / "generic.yaml"
    os.symlink(tmp_path / "gone.yaml", copy)
    message = dh.refused(dh.af(af_bin, "decl", "profile", "generic", cwd=root))
    assert message.startswith(f"{copy}: ") and "dangling symlink" in message
    copy.unlink()
    local = profiles / "generic.local.yaml"
    os.symlink(tmp_path / "gone.local.yaml", local)
    assert dh.refused(dh.af(af_bin, "decl", "profile", "generic", cwd=root)).startswith(f"{local}: ")
    local.unlink()
    profiles.rmdir()
    os.symlink(tmp_path / "no-such-dir", profiles)
    assert dh.refused(dh.af(af_bin, "decl", "profile", "generic", cwd=root)).startswith(f"{profiles}: ")


@pytest.mark.parametrize("name", ["team.yaml", "stacks.local.yaml"])
def test_dangling_team_or_local_symlink_is_not_an_absent_declaration(af_bin, tmp_path: Path, name):
    """원장 #300 — 유지(끊어진 `team.yaml`·`stacks.local.yaml` symlink는 "선언 없음"이 아니라 오류)."""
    root = dh.checkout(af_bin, tmp_path)
    link = root / ".agent-flow" / name
    os.symlink(tmp_path / "gone", link)
    message = dh.refused(_stacks(af_bin, root))
    assert message.startswith(f"{link}: ") and "dangling symlink" in message


# --- staging runtime root opened the same way for read and write ----------------------

STAGING = json.dumps({"schema": 1, "entries": []}) + "\n"


def _runtime(root: Path) -> Path:
    return root / ".git" / "agent-flow"


@pytest.mark.parametrize("case", ["dir-symlink", "dangling-dir-symlink", "file-symlink", "fifo", "directory"])
def test_staging_parent_or_file_that_is_not_a_plain_entry_is_an_error(af_bin, tmp_path: Path, case):
    """원장 해당 없음 — 설계 §5(INV-8 공유 입력)·§32.7: staging 읽기도 dir fd `O_DIRECTORY|O_NOFOLLOW` — 부모 `agent-flow` symlink(끊어진 것 포함)·regular file 아닌 staging은 오류, 정상 부재만 빈 staging."""
    root = dh.checkout(af_bin, tmp_path)
    _team(root, "profile: generic\n")
    elsewhere = dh.write(tmp_path / "elsewhere" / "stacks-staging.json", STAGING)
    runtime = _runtime(root)
    # design §14.1 v2.10.4: the runtime root also holds this checkout's
    # installation (`kit/`), which `decl` is relayed through (fixture prep only).
    run = lambda: _stacks(af_bin, root)  # noqa: E731
    if case == "dir-symlink":
        # The installation moves with the runtime root, so the relay still verifies.
        for entry in runtime.iterdir():
            entry.rename(elsewhere.parent / entry.name)
        runtime.rmdir()
        os.symlink(elsewhere.parent, runtime)
    elif case == "dangling-dir-symlink":
        # No installation can live behind a dangling runtime root: run the verb
        # through another repository's verified installed binary, called
        # directly (it runs itself, §14.1), from this checkout.
        installed = ih.installed_binary(dh.installed_cwd(af_bin))
        shutil.rmtree(runtime)
        os.symlink(tmp_path / "missing", runtime)
        run = lambda: dh.af(installed, "decl", "stacks", cwd=root)  # noqa: E731
    else:
        target = runtime / "stacks-staging.json"
        if case == "file-symlink":
            os.symlink(elsewhere, target)
        elif case == "fifo":
            os.mkfifo(target)
        else:
            target.mkdir()
    message = dh.refused(run())
    assert "agent-flow" in message


# --- policy ranges match the pin types ------------------------------------------------

@pytest.mark.parametrize(("line", "ok"), [
    ("max_attempts: 4294967295", True),
    ("max_attempts: 4294967296", False),
    ("max_attempts: 0", False),
    ("max_attempts: 1e300", False),
    ("max_node_invocations: 0", False),
    ("provider_retry: {max: 4294967296, backoff_s: [30]}", False),
    ("provider_retry: {max: 0, backoff_s: []}", True),
    ("verify: {rerun_on_fail: 4294967296}", False),
    ("changed_paths_max: 0", False),
    ("stale_run_days: 0", False),
    ("max_schema_errors: 4294967295", True),
    ("attempt: {max_turns: 0, budget_usd: null}", False),
    ("attempt: {max_turns: 9223372036854775807, budget_usd: 1.5}", True),
    ("attempt: {max_turns: 60, budget_usd: 0}", False),
    ("render: {max_tokens: 0}", False),
    ("override_max: {provider_retry.max: 0}", False),
    ("override_max: {max_schema_errors: 4294967296}", False),
    ("override_max: {provider_retry.max: 4294967295}", True),
])
def test_policy_envelope_values_stay_in_the_pinned_type_range(af_bin, tmp_path: Path, line, ok):
    """원장 해당 없음 — 설계 §5 `policy.pinned`(af-core `Limits` 타입: u32/u64)·§14.2: 선언 검사가 pin이 받지 못할 값(타입 범위 밖·의미 없는 0·정수 키의 float)을 미리 거부."""
    path = dh.write(tmp_path / "team.yaml", f"schema: 1\npolicy_envelope:\n  {line}\n")
    result = dh.check(af_bin, "team", path)
    if ok:
        dh.ok(result)
    else:
        assert dh.refused(result).startswith(f"{path}:3: policy_envelope.")


# --- set-level rules --------------------------------------------------------------

def test_declaration_digest_ignores_allow_override_order(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.7 `stacks_declaration_digest`(canonical, 표기 무관): `allow_override`는 집합."""
    a, b = dh.checkout(af_bin, tmp_path / "a"), dh.checkout(af_bin, tmp_path / "b")
    _team(a, "profile: generic\npolicy_envelope:\n  stacks: {allow_override: [local, staging]}\n")
    _team(b, "profile: generic\npolicy_envelope:\n  stacks: {allow_override: [staging, local]}\n")
    assert dh.ok(_stacks(af_bin, a))["declaration_digest"] == dh.ok(_stacks(af_bin, b))["declaration_digest"]


def test_empty_stack_list_is_an_error_not_an_empty_declaration(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §7.1·R15 D-P1: 팀 선언은 정본이므로 `stacks: []`(빈 선언)는 오류."""
    root = dh.checkout(af_bin, tmp_path)
    team = _team(root, "stacks: []\n")
    assert dh.refused(_stacks(af_bin, root)) == f"{team}:2: stacks: must not be empty"
    team.unlink()
    local = dh.write(root / ".agent-flow" / "stacks.local.yaml", "stacks: []\n")
    assert dh.refused(_stacks(af_bin, root)) == f"{local}:1: stacks: must not be empty"


def test_stack_root_under_a_regular_file_is_an_error_not_skipped(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §7.1 V29: root 경로 검사는 부재(NotFound)만 건너뛰고 그 밖의 오류(ENOTDIR 등)는 삼키지 않는다."""
    root = dh.checkout(af_bin, tmp_path)
    (root / "api").write_text("not a directory\n")
    team = _team(root, "stacks: [{id: api, profile: generic, root: api/sub}]\n")
    message = dh.refused(_stacks(af_bin, root))
    assert message.startswith(f"{team}:2: stacks[0].root: ") and "api/sub" in message


def test_override_that_moves_the_integration_branch_is_reported_in_the_override(af_bin, tmp_path: Path):
    """원장 #20 — 유지(override가 만든 `target_branch ≠ integration` 불일치는 override 파일의 줄로 보고)."""
    root = dh.checkout(af_bin, tmp_path)
    profiles = root / ".agent-flow" / "profiles"
    dh.write(profiles / "probe.yaml", dh.PROFILE)
    local = dh.write(profiles / "probe.local.yaml", "branching: {integration: dev}\n")
    message = dh.refused(dh.af(af_bin, "decl", "profile", "probe", cwd=root))
    assert message.startswith(f"{local}:1: branching.integration: ")
    assert "pr.target_branch" in message
