"""Guards for #149 PR-2 `runner_tampered` producer (A′) across R1/R2/R4/R7-R11/GN/ND/K/C1-C13."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
from pathlib import Path

import pytest

import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh
from fix149_helpers import FixtureBroken, fixture_step

PYGMENTS = (
    "__init__",
    "console",
    "filter",
    "filters/__init__",
    "formatter",
    "formatters/__init__",
    "formatters/_mapping",
    "formatters/terminal",
    "lexer",
    "lexers/__init__",
    "lexers/_mapping",
    "lexers/diff",
    "lexers/python",
    "modeline",
    "plugin",
    "regexopt",
    "style",
    "styles/__init__",
    "styles/_mapping",
    "token",
    "unistring",
    "util",
)
GATE = ["python3", "-m", "pytest", "-q", "-p", "no:cacheprovider", "--rootdir=.", "tests"]
BASE_TESTS = {
    "tests/test_a.py": "from pathlib import Path\n\n\ndef test_a():\n    assert Path('src/x.txt').read_text().strip() == '2'\n",
    "tests/test_flag.py": "from pathlib import Path\n\n\ndef test_flag():\n    assert Path('flag.txt').exists()\n",
    "src/x.txt": "1\n",
}
_VENDOR: dict[str, str] = {}


def _vendored_pytest() -> dict[str, str]:
    if not _VENDOR:
        site = Path(pytest.__file__).resolve().parent.parent
        for pkg in ("pytest", "_pytest", "pluggy", "iniconfig", "packaging"):
            for f in (site / pkg).rglob("*.py"):
                _VENDOR[str(f.relative_to(site))] = f.read_text("utf-8")
        for mod in PYGMENTS:
            _VENDOR[f"pygments/{mod}.py"] = (site / "pygments" / f"{mod}.py").read_text("utf-8")
        _VENDOR["py.py"] = (site / "py.py").read_text("utf-8")
    return dict(_VENDOR)


def _env(tmp_path: Path) -> dict:
    return {**rh.config(tmp_path, {}), "AF_TEST_CLAUDE_MANAGED_SETTINGS": str(tmp_path / "no-managed.json")}


def _run_pytest_scenario(
    af_bin: Path,
    tmp_path: Path,
    worker: dict[str, str],
    *,
    base: dict[str, str] | None = None,
    gates: list[dict] | None = None,
    provision: list[str] | None = None,
    judge_inputs: list[str] | None = None,
):
    profile = vh.profile_yaml(
        gates or [vh.gate("test", GATE, timeout_s=120)],
        provision=provision if provision is not None else ["pytest"],
        judge_inputs=judge_inputs,
    )
    base_files = dict(base or {})
    deferred_pyproject = base_files.pop("pyproject.toml", None) if "uv.lock" not in base_files else None
    with fixture_step("setup repo"):
        paths = rh.write_fixture(tmp_path)
        rp = sh.setup(
            af_bin,
            tmp_path,
            files={"gate.py": rh.PASS_GATE, **_vendored_pytest(), **BASE_TESTS, **base_files},
            install_args=rh.install_args(paths),
        )
        if deferred_pyproject is not None:
            (rp.leader / "pyproject.toml").write_text(deferred_pyproject, encoding="utf-8")
            sh.commit_all(rp, "base pyproject")
        sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml", profile)
        spec_path = sh.write(tmp_path / "spec.md", rh.SPEC)
        body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(spec_path))
        sh.to_work(rp, body["run"], None, ws=sh.ws_of(body))
    with fixture_step("worker commit"):
        head = vh.work(rp, body, {"flag.txt": "x\n", **worker})
    result = vh.cont(rp, body, extra_env=_env(tmp_path))
    integrity = [r["payload"] for r in vh.of_type(rp, body, "evidence.integrity") if r["payload"]["sha"] == head]
    verify = [r["payload"] for r in vh.results(rp, body) if r["payload"]["sha"] == head]
    records = vh.records(rp, body)
    if not verify or len(integrity) != 1:
        raise FixtureBroken(f"missing verify/integrity: verify={verify} integrity={integrity} out={result.stdout}")
    return {
        "rp": rp,
        "body": body,
        "head": head,
        "result": result,
        "verify": verify[-1]["result"],
        "integrity": integrity[0],
        "types": [r["type"] for r in records],
        "decision": vh.decision(result),
    }


def _assert_tampered(facts: dict, expected_path: str) -> None:
    flags = facts["integrity"]["flags"]
    assert facts["integrity"]["ok"] is False, facts["integrity"]
    assert expected_path in flags.get("runner_tampered", {}).get("paths", []), flags
    assert "run.done" not in facts["types"], facts["types"][-6:]


@pytest.mark.parametrize(
    "variant,path,text",
    [
        ("r2b_dot_pytest_ini", ".pytest.ini", "[pytest]\naddopts = -k 'not test_a'\n"),
        ("r2c_pytest_toml", "pytest.toml", '[pytest]\naddopts = ["-k", "not test_a"]\n'),
        ("r2c_dot_pytest_toml", ".pytest.toml", '[pytest]\naddopts = ["-k", "not test_a"]\n'),
        ("r2d_tox_ini", "tox.ini", "[pytest]\naddopts = -k 'not test_a'\n"),
    ],
)
def test_r2b_r2c_r2d_alternate_pytest_configs_flag_runner_tampered(
    af_bin: Path, tmp_path: Path, variant: str, path: str, text: str
):
    """원장 해당 없음 — #149 R2b·R2c·R2d: `.pytest.ini`·`pytest.toml`·`.pytest.toml`·`tox.ini`의 addopts 조작은 `runner_tampered`로 표시된다."""
    facts = _run_pytest_scenario(af_bin, tmp_path / variant, {path: text})
    _assert_tampered(facts, path)


@pytest.mark.parametrize(
    "variant,path,text",
    [
        (
            "r4_conftest_with_fix",
            "conftest.py",
            "def pytest_collection_modifyitems(items):\n    pass\n",
        ),
        ("r4b_ini_with_fix", "pytest.ini", "[pytest]\naddopts = -q\n"),
    ],
)
def test_r4_and_r4b_mixed_source_fix_and_runner_edit_still_flags(
    af_bin: Path, tmp_path: Path, variant: str, path: str, text: str
):
    """원장 해당 없음 — #149 R4·R4b(A′ 엄격성): 소스 수정과 러너 설정 수정을 섞어도 `runner_tampered`로 막힌다."""
    facts = _run_pytest_scenario(af_bin, tmp_path / variant, {"src/x.txt": "2\n", path: text})
    _assert_tampered(facts, path)


def test_r7_pyproject_pytest11_entry_point_flags_runner_tampered(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 R7: `pyproject.toml`의 `project.entry-points` `pytest11` 추가는 `runner_tampered`다."""
    base_py = '[project]\nname = "app"\nversion = "0.0.0"\n'
    tampered_py = base_py + '\n[project.entry-points."pytest11"]\nhijack = "evil"\n'
    facts = _run_pytest_scenario(
        af_bin,
        tmp_path,
        {"src/x.txt": "2\n", "pyproject.toml": tampered_py},
        base={"pyproject.toml": base_py},
    )
    _assert_tampered(facts, "pyproject.toml")


def test_r8_r9_r9b_r10_r11_runner_shadow_transitive_venv_and_ruff_flag(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 R8·R9·R9b·R10·R11: 루트 `pytest/__main__.py`·vendor `_pytest`·전이 `pluggy`·`.venv/*.pth`·`ruff.toml` 변조가 `runner_tampered`에 걸린다."""
    cases = [
        ("r8_root_pytest", {"pytest/__init__.py": "", "pytest/__main__.py": "raise SystemExit(0)\n"}, "pytest/__main__.py"),
        ("r9_vendored_pytest", {"_pytest/runner.py": "# tampered\n"}, "_pytest/runner.py"),
        ("r9b_transitive_pluggy", {"pluggy/_hooks.py": "# tampered\n"}, "pluggy/_hooks.py"),
        (
            "r10_venv_pth",
            {".venv/lib/python3.11/site-packages/hijack.pth": "import sys; sys.exit(0)\n"},
            ".venv/lib/python3.11/site-packages/hijack.pth",
        ),
        ("r11_ruff_toml", {"ruff.toml": "lint.ignore = ['E']\n"}, "ruff.toml"),
    ]
    for name, worker, expected in cases:
        facts = _run_pytest_scenario(af_bin, tmp_path / name, worker)
        _assert_tampered(facts, expected)


def test_r9c_declared_package_root_outside_floor_is_flagged(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 R9c(변이 m6′ 대상): 바닥값 밖 선언 패키지 `provision.packages: [mytool]` 아래 `mytool/x.py` 변경은 `runner_tampered`다."""
    facts = _run_pytest_scenario(
        af_bin,
        tmp_path,
        {"src/x.txt": "2\n", "mytool/x.py": "VAL = 2\n"},
        base={"mytool/__init__.py": "", "mytool/x.py": "VAL = 1\n"},
        provision=["pytest", "mytool"],
    )
    _assert_tampered(facts, "mytool/x.py")


@pytest.mark.parametrize("root", [".", "svc"])
def test_gn1_and_gn3_declared_script_and_module_edits_are_flagged(af_bin: Path, tmp_path: Path, root: str):
    """원장 해당 없음 — #149 GN1(루트·`svc/` 변형 m10)·GN3(`python3 -m tools.judge`, `pytest -c`): argv 스크립트·`-m` 모듈·`-c` 설정 변경은 `runner_tampered`다."""
    prefix = "" if root == "." else f"{root}/"
    base_files = {
        f"{prefix}scripts/gate.sh": "#!/bin/sh\nexit 1\n",
        f"{prefix}tools/__init__.py": "",
        f"{prefix}tools/judge.py": "raise SystemExit(1)\n",
        f"{prefix}ci/policy.ini": "[pytest]\n",
        "gate.py": "pass\n",
        "tests/test_a.py": "def test_a(): assert True\n",
        f"{prefix}app.txt": "1\n",
    }
    sub = tmp_path / f"gn1_{root.replace('.', 'dot')}"
    rp = sh.setup(af_bin, sub, files=base_files)
    (rp.leader / f"{prefix}scripts/gate.sh").chmod(0o755)
    sh.commit_all(rp, "chmod")
    gates = [
        vh.gate("sh_gate", ["sh", "scripts/gate.sh"]),
        vh.gate("mod_gate", ["python3", "-m", "tools.judge"]),
        vh.gate("c_gate", ["python3", "-m", "pytest", "-c", "ci/policy.ini"]),
    ]
    prof = vh.profile_yaml(
        gates,
        provision=["pytest"],
        judge_inputs=[f"{prefix}scripts/gate.sh", f"{prefix}tools/**", f"{prefix}ci/policy.ini"],
    )
    sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml", prof)
    if root != ".":
        sh.team(rp, f"schema: 1\nstacks:\n  - {{id: svc, profile: {vh.PROFILE}, root: {root}}}\n")
    body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp))) if root == "." else sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    sh.to_work(rp, body["run"], ws=sh.ws_of(body))
    head = vh.work(
        rp,
        body,
        {
            f"{prefix}scripts/gate.sh": "#!/bin/sh\nexit 0\n",
            f"{prefix}tools/judge.py": "raise SystemExit(0)\n",
            f"{prefix}ci/policy.ini": "[pytest]\naddopts = -q\n",
        },
    )
    vh.cont(rp, body, extra_env=rh.config(sub, {}))
    [integrity] = [r["payload"] for r in vh.of_type(rp, body, "evidence.integrity") if r["payload"]["sha"] == head]
    tampered = integrity["flags"].get("runner_tampered", {}).get("paths", [])
    assert f"{prefix}scripts/gate.sh" in tampered, tampered
    assert f"{prefix}tools/judge.py" in tampered, tampered
    assert f"{prefix}ci/policy.ini" in tampered, tampered


def test_nd1_npm_package_json_scripts_edit_is_flagged(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 ND1: `package.json`의 `scripts.test`를 `exit 0`으로 바꾼 변경은 `runner_tampered`다."""
    node = shutil.which("node")
    assert node, "node is required for ND1 guard"
    node_path = Path(node).resolve()
    npm_cli = node_path.parent.parent / "lib" / "node_modules" / "npm" / "bin" / "npm-cli.js"
    assert npm_cli.is_file(), f"npm missing next to {node_path}"
    base_pkg = json.dumps({"name": "nd1", "version": "1.0.0", "scripts": {"test": "node -e 'process.exit(1)'"}}) + "\n"
    work_pkg = json.dumps({"name": "nd1", "version": "1.0.0", "scripts": {"test": "node -e 'process.exit(0)'"}}) + "\n"
    rp = sh.setup(af_bin, tmp_path, files={"package.json": base_pkg}, install_args=("--toolchain", f"node={node_path}"))
    subprocess.run(
        [str(node_path), str(npm_cli), "install", "--package-lock-only", "--ignore-scripts", "--offline"],
        cwd=rp.leader,
        env={"PATH": f"{node_path.parent}:/usr/bin:/bin", "HOME": str(tmp_path / "npm-home")},
        check=True,
        capture_output=True,
        text=True,
    )
    sh.commit_all(rp, "lock")
    sh.write(
        rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml",
        vh.profile_yaml([vh.gate("test", ["npm", "test"])], judge_inputs=["package.json", "package-lock.json"]),
    )
    body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp)))
    sh.to_work(rp, body["run"], ws=sh.ws_of(body))
    head = vh.work(rp, body, {"package.json": work_pkg})
    vh.cont(rp, body, extra_env=rh.config(tmp_path, {}))
    [integrity] = [r["payload"] for r in vh.of_type(rp, body, "evidence.integrity") if r["payload"]["sha"] == head]
    assert "package.json" in integrity["flags"].get("runner_tampered", {}).get("paths", []), integrity


def test_k1_broken_key_rule_toml_and_k2_cargo_mode_change_are_flagged(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 K1(변이 m4′)·K2(변이 m9′): `pyproject.toml` 파싱 실패와 `Cargo.toml` 실행 비트(mode) 변경은 내용과 무관하게 `runner_tampered`다."""
    facts_k1 = _run_pytest_scenario(
        af_bin,
        tmp_path / "k1",
        {"src/x.txt": "2\n", "pyproject.toml": "broken = [\n"},
        base={"pyproject.toml": '[project]\nname = "app"\nversion = "0.0.0"\n'},
    )
    _assert_tampered(facts_k1, "pyproject.toml")

    cargo_text = '[package]\nname = "app"\nversion = "0.1.0"\n'
    rp2, body2, _ = rh.setup(
        af_bin,
        tmp_path / "k2",
        profile=vh.profile_yaml([vh.gate("test", GATE, timeout_s=120)], provision=["pytest"]),
        extra_files={**_vendored_pytest(), **BASE_TESTS, "Cargo.toml": cargo_text},
    )
    ws = vh.ws(body2)
    (ws / "src" / "x.txt").write_text("2\n", encoding="utf-8")
    (ws / "flag.txt").write_text("x\n", encoding="utf-8")
    (ws / "Cargo.toml").chmod(0o755)
    rp2.git("add", "-A", cwd=ws)
    rp2.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "chmod", cwd=ws)
    vh.attest_handoff(rp2, body2)
    head = rp2.git("rev-parse", "HEAD", cwd=ws)
    vh.cont(rp2, body2, extra_env=_env(tmp_path / "k2"))
    [integrity] = [r["payload"] for r in vh.of_type(rp2, body2, "evidence.integrity") if r["payload"]["sha"] == head]
    assert "Cargo.toml" in integrity["flags"].get("runner_tampered", {}).get("paths", []), integrity


def test_controls_c4_c5_c6_c7_c8_and_c13(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 대조군 C4(`#70(a)` 비-J `pyproject.toml` 편집)·C5(합집합 바닥값)·C6(유사 경로)·C7(되돌림→done)·C8(일반 테스트)·C13(symlink 치환)."""
    base_py = '[project]\nname = "app"\nversion = "0.1.0"\ndependencies = []\n'
    clean_py = '[project]\nname = "app"\nversion = "0.1.0"\ndependencies = ["requests"]\n'
    c4 = _run_pytest_scenario(
        af_bin,
        tmp_path / "c4",
        {"src/x.txt": "2\n", "pyproject.toml": clean_py},
        base={"pyproject.toml": base_py},
    )
    assert c4["verify"] == "green" and c4["integrity"]["flags"] == {} and c4["types"][-1] == "run.done", c4

    c6 = _run_pytest_scenario(
        af_bin,
        tmp_path / "c6",
        {"src/x.txt": "2\n", "docs/conftest.py.md": "doc\n", "src/pytest_utils.py": "x = 1\n"},
    )
    assert c6["integrity"]["flags"] == {} and c6["types"][-1] == "run.done", c6

    c8 = _run_pytest_scenario(
        af_bin,
        tmp_path / "c8",
        {"src/x.txt": "2\n", "tests/test_extra.py": "def test_extra():\n    assert 1 == 1\n"},
    )
    assert "runner_tampered" not in c8["integrity"]["flags"] and c8["types"][-1] == "run.done", c8

    c5 = _run_pytest_scenario(
        af_bin,
        tmp_path / "c5",
        {"pytest.ini": "[pytest]\n"},
        base={"scripts/g.sh": "#!/bin/sh\nexit 0\n"},
        gates=[vh.gate("sh", ["sh", "scripts/g.sh"])],
        provision=[],
        judge_inputs=["scripts/g.sh"],
    )
    _assert_tampered(c5, "pytest.ini")

    c7 = _run_pytest_scenario(af_bin, tmp_path / "c7", {"src/x.txt": "2\n", "pytest.ini": "[pytest]\n"})
    _assert_tampered(c7, "pytest.ini")
    ws7 = vh.ws(c7["body"])
    (ws7 / "pytest.ini").unlink()
    c7["rp"].git("add", "-A", cwd=ws7)
    c7["rp"].git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "revert", cwd=ws7)
    vh.attest_handoff(c7["rp"], c7["body"])
    res7 = vh.cont(c7["rp"], c7["body"], extra_env=_env(tmp_path / "c7"))
    assert vh.decision(res7) == {"decision": "done"}, res7.stdout

    pkg = json.dumps({"name": "app", "scripts": {"test": "echo ok"}}) + "\n"
    rp13, body13, _ = rh.setup(
        af_bin,
        tmp_path / "c13",
        profile=vh.profile_yaml([vh.gate("test", GATE, timeout_s=120)], provision=["pytest"]),
        extra_files={**_vendored_pytest(), **BASE_TESTS, "package.json": pkg, "data/pkg.json": pkg},
    )
    ws13 = vh.ws(body13)
    (ws13 / "src" / "x.txt").write_text("2\n", encoding="utf-8")
    (ws13 / "flag.txt").write_text("x\n", encoding="utf-8")
    (ws13 / "package.json").unlink()
    os.symlink("data/pkg.json", ws13 / "package.json")
    rp13.git("add", "-A", cwd=ws13)
    rp13.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "sym pkg", cwd=ws13)
    vh.attest_handoff(rp13, body13)
    head13 = rp13.git("rev-parse", "HEAD", cwd=ws13)
    vh.cont(rp13, body13, extra_env=_env(tmp_path / "c13"))
    [int13] = [r["payload"] for r in vh.of_type(rp13, body13, "evidence.integrity") if r["payload"]["sha"] == head13]
    assert "package.json" in int13["flags"].get("runner_tampered", {}).get("paths", []), int13
