"""Guards for U17/U20/U21 start grammar checks, lock schemas, and explicit `judge_inputs` declaration."""

from __future__ import annotations

import json
from pathlib import Path

import pytest

import guard_index
import start_helpers as sh
import verify_helpers as vh

VALID_UV_LOCK = """version = 1
revision = 3
requires-python = ">=3.11"

[[package]]
name = "app"
version = "0.1.0"
source = { virtual = "." }
"""


def test_helpers_do_not_attach_default_judge_inputs():
    """원장 해당 없음 — #149 i1 helper AST guard: `verify_helpers.{profile_yaml,setup}`는 `judge_inputs` 기본 선언을 자동 부착하지 않는다."""
    assert guard_index.helper_default_judge_inputs_violations() == []


@pytest.mark.parametrize(
    "variant",
    [
        "required",
        "optional",
        "local_yaml",
        "phase",
        "execution_ci",
        "eslint",
        "tsc",
        "gn3_pytest_c",
        "pytest_outside_test_paths",
        "at_file",
        "abs_path",
        "dotdot",
        "double_dash",
        "empty_judge_inputs",
        "unmatched_judge_inputs",
    ],
)
def test_out_of_grammar_or_invalid_judge_inputs_refused_with_zero_residue(
    af_bin: Path, tmp_path: Path, variant: str
):
    """원장 해당 없음 — #149 start 문법·선언 거부: required·optional·local·phase·ci·npm/eslint/tsc·토큰 변이·빈/무매칭 `judge_inputs`는 start에서 거부되고 원장·bundle 잔류가 없다."""
    files = {"gate.py": "pass\n", "ci/policy.ini": "[pytest]\n", "other/test_x.py": "pass\n", "src/a.js": "1\n"}
    rp = sh.setup(af_bin, tmp_path / variant, files=files)
    profile_path = rp.leader / ".agent-flow" / "profiles" / "fixture.yaml"
    local_path = rp.leader / ".agent-flow" / "profiles" / "fixture.local.yaml"

    gates = [vh.gate("g1", ["python3", "gate.py"])]
    judge_inputs: list[str] | None = None
    extra_profile_lines = ""

    if variant == "required":
        gates = [vh.gate("lint", ["sh", "scripts/check.sh"], required=True)]
    elif variant == "optional":
        gates = [vh.gate("opt", ["sh", "scripts/check.sh"], required=False)]
    elif variant == "local_yaml":
        sh.write(local_path, "gates:\n  - id: lint\n    command: [sh, scripts/check.sh]\n")
    elif variant == "phase":
        gates = [vh.gate("lint", ["sh", "scripts/check.sh"], phase="pre-push")]
    elif variant == "execution_ci":
        gates = [vh.gate("lint", ["sh", "scripts/check.sh"], execution="ci", ci_check="lint")]
    elif variant == "eslint":
        gates = [vh.gate("lint", ["eslint", "."])]
    elif variant == "tsc":
        gates = [vh.gate("type", ["tsc", "--noEmit"])]
    elif variant == "gn3_pytest_c":
        gates = [vh.gate("test", ["python3", "-m", "pytest", "-c", "ci/policy.ini"])]
    elif variant == "pytest_outside_test_paths":
        extra_profile_lines = "test_paths:\n  - tests/**\n"
        gates = [vh.gate("test", ["python3", "-m", "pytest", "other/test_x.py"])]
    elif variant == "at_file":
        gates = [vh.gate("test", ["python3", "-m", "pytest", "@args.txt"])]
    elif variant == "abs_path":
        gates = [vh.gate("test", ["python3", "/tmp/gate.py"])]
    elif variant == "dotdot":
        gates = [vh.gate("test", ["python3", "../gate.py"])]
    elif variant == "double_dash":
        gates = [vh.gate("test", ["python3", "gate.py", "--", "x"])]
    elif variant == "empty_judge_inputs":
        gates = [vh.gate("lint", ["sh", "scripts/check.sh"])]
        judge_inputs = []
    elif variant == "unmatched_judge_inputs":
        gates = [vh.gate("lint", ["sh", "scripts/check.sh"])]
        judge_inputs = ["nonexistent/*.sh"]

    text = vh.profile_yaml(gates, provision=["pytest"], judge_inputs=judge_inputs) + extra_profile_lines
    sh.write(profile_path, text)
    before = sh.residue(rp)
    refused = sh.refused(sh.start(rp, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp))))
    assert refused["refused"] == "judge_inputs_undeclared", (variant, refused)
    assert ".local.yaml" in refused["message"]
    assert "heuristic candidates (untrusted):" in refused["message"]
    assert sh.residue(rp) == before


@pytest.mark.parametrize("lock_name", ["package-lock.json", "npm-shrinkwrap.json"])
def test_npm_provisioned_stack_places_pytest_out_of_grammar(af_bin: Path, tmp_path: Path, lock_name: str):
    """원장 해당 없음 — #149 U21 (가): `provision_root`에 `package-lock.json` 또는 `npm-shrinkwrap.json`이 있으면 같은 stack의 `pytest` gate도 문법 밖으로 거부된다."""
    rp = sh.setup(
        af_bin,
        tmp_path / lock_name,
        files={lock_name: "{}\n", "tests/test_ok.py": "def test_ok():\n    assert True\n"},
    )
    gates = [vh.gate("test", ["python3", "-m", "pytest", "tests"])]
    sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml", vh.profile_yaml(gates, provision=["pytest"]))
    refused = sh.refused(sh.start(rp, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp))))
    assert refused["refused"] == "judge_inputs_undeclared", refused


@pytest.mark.parametrize(
    "case,lock_rel,content",
    [
        ("uv_unknown_top", "uv.lock", VALID_UV_LOCK + 'extra-key = "bad"\n'),
        ("uv_bad_revision", "uv.lock", VALID_UV_LOCK.replace("revision = 3", "revision = 2")),
        ("uv_manifest", "uv.lock", VALID_UV_LOCK + '\n[manifest]\nmembers = ["a"]\n'),
        (
            "uv_local_source",
            "uv.lock",
            VALID_UV_LOCK + '\n[[package]]\nname = "loc"\nversion = "0.1"\nsource = { path = "../loc" }\n',
        ),
        (
            "uv_bad_registry",
            "uv.lock",
            VALID_UV_LOCK + '\n[[package]]\nname = "x"\nversion = "1"\nsource = { registry = "https://evil.example/simple" }\n',
        ),
        ("pub_overrides_file", "pubspec_overrides.yaml", "dependency_overrides: {}\n"),
        (
            "pubspec_dep_overrides",
            "pubspec.yaml",
            "name: app\ndependency_overrides:\n  foo: ^1.0.0\n",
        ),
        (
            "pub_lock_git_source",
            "pubspec.lock",
            "packages:\n  foo:\n    dependency: direct\n    source: git\n    version: \"1.0.0\"\n    description:\n      name: foo\n      sha256: abc\n      url: https://pub.dev\n",
        ),
        (
            "pub_lock_bad_url",
            "pubspec.lock",
            "packages:\n  foo:\n    dependency: direct\n    source: hosted\n    version: \"1.0.0\"\n    description:\n      name: foo\n      sha256: abc\n      url: https://evil.example\n",
        ),
    ],
)
def test_closed_uv_and_pub_lock_schemas_refuse_undeclared_stacks(
    af_bin: Path, tmp_path: Path, case: str, lock_rel: str, content: str
):
    """원장 해당 없음 — #149 §14.4 uv·pub 닫힌 스키마: 허용 목록 밖 키·revision·manifest·비공식 index/url·`pubspec_overrides.yaml`는 `judge_inputs` 없이 start 거부된다."""
    rp = sh.setup(af_bin, tmp_path / case, files={lock_rel: content, "tests/test_ok.py": "def test_ok(): pass\n"})
    sh.write(
        rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml",
        vh.profile_yaml([vh.gate("test", ["python3", "tests/test_ok.py"])]),
    )
    refused = sh.refused(sh.start(rp, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp))))
    assert refused["refused"] == "judge_inputs_undeclared", (case, refused)


def test_in_grammar_stack_starts_without_declaration_and_local_judge_inputs_changes_digest(
    af_bin: Path, tmp_path: Path
):
    """원장 해당 없음 — #149 대조군: 문법 안 pytest stack은 `judge_inputs` 없이 시작하고, `.local.yaml`의 `judge_inputs` 교체는 `local_override_digest`를 바꾼다."""
    rp = sh.setup(
        af_bin,
        tmp_path,
        files={"uv.lock": VALID_UV_LOCK, "scripts/a.sh": "exit 0\n", "scripts/b.sh": "exit 0\n", "tests/test_a.py": "pass\n"},
    )
    prof_path = rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml"
    sh.write(prof_path, vh.profile_yaml([vh.gate("test", ["python3", "-m", "pytest", "-q", "tests"])], provision=["pytest"]))
    body0, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp)))
    assert sh.af(rp, "abort", "--run", body0["run"]).returncode == 0

    sh.write(prof_path, vh.profile_yaml([vh.gate("lint", ["sh", "scripts/a.sh"])], provision=["pytest"], judge_inputs=["scripts/a.sh"]))
    body1, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp)))
    pin1 = sh.one(rp, body1["run"], "bundle.pinned")["profile"]["stacks"][0]
    assert sh.af(rp, "abort", "--run", body1["run"]).returncode == 0

    local = rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.local.yaml"
    sh.write(local, "judge_inputs: [scripts/b.sh]\n")
    body2, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp)))
    pin2 = sh.one(rp, body2["run"], "bundle.pinned")["profile"]["stacks"][0]
    assert pin2["local_override_digest"] is not None
    assert pin2["local_override_digest"] != pin1["local_override_digest"]
