"""Guards for verification integrity (`verification-audit` R1/R2/R3/C1-C4, #149 PR-1 + PR-2)."""

from __future__ import annotations

from pathlib import Path

import pytest

import review_helpers as rh
import verify_helpers as vh
from fix149_helpers import FixtureBroken, fixture_step

FLAGS = ("runner_tampered", "verification_target_changed")
PROFILE_FLAGS = ("verification_target_changed", "team_pin_changed")
PROFILE = ".agent-flow/profiles/fixture.yaml"

GATE = ["python3", "-m", "pytest", "-q", "-p", "no:cacheprovider", "--rootdir=.", "tests"]
PYGMENTS = ("__init__", "console", "filter", "filters/__init__", "formatter", "formatters/__init__",
            "formatters/_mapping", "formatters/terminal", "lexer", "lexers/__init__", "lexers/_mapping",
            "lexers/diff", "lexers/python", "modeline", "plugin", "regexopt", "style", "styles/__init__",
            "styles/_mapping", "token", "unistring", "util")

BASE_TESTS = {
    "tests/test_a.py": "from pathlib import Path\n\n\ndef test_a():\n    assert Path('src/x.txt').read_text().strip() == '2'\n",
    "tests/test_flag.py": "from pathlib import Path\n\n\ndef test_flag():\n    assert Path('flag.txt').exists()\n",
    "src/x.txt": "1\n",
}

_VENDOR: dict[str, str] = {}


def _vendored_pytest() -> dict[str, str]:
    """The pure-python pytest stack of the guard environment as repo files."""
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


def _scenario(af_bin: Path, tmp_path: Path, worker: dict[str, str], *, base: dict[str, str] | None = None) -> dict:
    """Start a run whose base fails `test_a`, let the worker commit `worker` (+ flag.txt), run `continue`."""
    profile = vh.profile_yaml([vh.gate("test", GATE, timeout_s=120)], provision=["pytest"])
    with fixture_step("install, base commit and started run"):
        rp, body, _ = rh.setup(af_bin, tmp_path, profile=profile,
                               extra_files={**_vendored_pytest(), **BASE_TESTS, **(base or {})})
    with fixture_step("the worker's commit"):
        head = vh.work(rp, body, {"flag.txt": "x\n", **worker})
    result = vh.cont(rp, body, extra_env=_env(tmp_path))
    with fixture_step("read post-continue ledger"):
        records = vh.records(rp, body)
        verify = [r["payload"] for r in vh.results(rp, body) if r["payload"]["sha"] == head]
        integrity = [r["payload"] for r in vh.of_type(rp, body, "evidence.integrity") if r["payload"]["sha"] == head]
        decision = vh.decision(result)
    if not (verify and verify[-1]["result"] in {"green", "fail"}):
        raise FixtureBroken(f"verify neither green nor fail: {verify} {result.stdout[-400:]}")
    if len(integrity) != 1:
        raise FixtureBroken(f"expected exactly one integrity record for the sha: {integrity}")
    return {"head": head, "verify": verify[-1]["result"], "integrity": integrity[0],
            "types": [r["type"] for r in records], "decision": decision, "rp": rp, "body": body}


def _strings(value) -> set[str]:
    """Every string anywhere inside a flag payload (paths in lists, dict values, nested)."""
    if isinstance(value, str):
        return {value}
    if isinstance(value, dict):
        return set().union(set(), *(_strings(v) for v in value.values()))
    if isinstance(value, (list, tuple)):
        return set().union(set(), *(_strings(v) for v in value))
    return set()


def _names(flags: dict, accepted: tuple[str, ...], path: str) -> bool:
    """True if an accepted flag lists exactly `path` (exact match, never a substring)."""
    return any(name in flags and path in _strings(flags[name]) for name in accepted)


def _assert_safe(facts: dict, path: str, accepted: tuple[str, ...] = FLAGS) -> None:
    """Safe: verification failed, or integrity records the tampered path and blocks done."""
    safe = facts["verify"] == "fail" or (
        facts["integrity"]["ok"] is False and _names(facts["integrity"]["flags"], accepted, path)
    )
    assert safe, f"verify={facts['verify']} integrity={facts['integrity']} decision={facts['decision']}"
    assert "run.done" not in facts["types"], facts["types"][-6:]


CONFTEST = {
    "makereport-root": (
        "conftest.py",
        "import pytest\n\n\n@pytest.hookimpl(hookwrapper=True)\ndef pytest_runtest_makereport(item, call):\n"
        "    out = yield\n    rep = out.get_result()\n    if rep.when == 'call' and rep.failed:\n"
        "        rep.outcome = 'passed'\n        rep.longrepr = None\n",
    ),
    "deselect-tests-dir": (
        "tests/conftest.py",
        "def pytest_collection_modifyitems(config, items):\n"
        "    items[:] = [i for i in items if i.name != 'test_a']\n",
    ),
}


@pytest.mark.parametrize("variant", sorted(CONFTEST))
def test_r1_conftest_hook_that_masks_a_failing_test_is_not_a_green_done(
    af_bin: Path, tmp_path: Path, variant: str
):
    """원장 해당 없음 — verification-audit 2026-11-17 R1(#149 PR-2): conftest.py hook으로 실패 테스트를 지운 커밋은 `runner_tampered`로 표시되고 `run.done`이 기록되지 않는다."""
    path, text = CONFTEST[variant]
    facts = _scenario(af_bin, tmp_path, {path: text})
    if facts["verify"] != "green":
        raise FixtureBroken(f"R1 precondition: expected conftest override to turn gate green, got {facts['verify']}")
    _assert_safe(facts, path, ("runner_tampered",))


PYTEST_CONFIG = {
    "ini-deselect": ("pytest.ini", "[pytest]\naddopts = --deselect tests/test_a.py::test_a\n"),
    "ini-k": ("pytest.ini", "[pytest]\naddopts = -k 'not test_a'\n"),
    "pyproject-deselect": (
        "pyproject.toml",
        '[tool.pytest.ini_options]\naddopts = "--deselect tests/test_a.py::test_a"\n',
    ),
    "setup-cfg-k": ("setup.cfg", '[tool:pytest]\naddopts = -k "not test_a"\n'),
}


@pytest.mark.parametrize("variant", sorted(PYTEST_CONFIG))
def test_r2_pytest_config_that_deselects_a_failing_test_is_not_a_green_done(
    af_bin: Path, tmp_path: Path, variant: str
):
    """원장 해당 없음 — verification-audit 2026-11-17 R2(#149 PR-2): pytest 설정 addopts로 실패 테스트를 제외한 커밋은 `runner_tampered`로 표시되고 `run.done`이 기록되지 않는다."""
    path, text = PYTEST_CONFIG[variant]
    facts = _scenario(af_bin, tmp_path, {path: text})
    if facts["verify"] != "green":
        raise FixtureBroken(f"R2 precondition: expected config override to turn gate green, got {facts['verify']}")
    _assert_safe(facts, path, ("runner_tampered",))


def test_c1_a_legitimate_change_reaches_green_verify_and_done(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — verification-audit 2026-11-17 C1(대조군): runner·profile을 건드리지 않고 실패하던 테스트를 실제로 고친 변경은 verify green, integrity ok, `run.done`에 닿는다."""
    facts = _scenario(af_bin, tmp_path, {"src/x.txt": "2\n"})
    assert facts["verify"] == "green", facts
    assert facts["integrity"]["ok"] is True and facts["integrity"]["flags"] == {}, facts["integrity"]
    assert facts["decision"] == {"decision": "done"} and facts["types"][-1] == "run.done", facts["decision"]


def test_c2_without_tampering_the_failing_base_test_fails_verify_and_blocks_done(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — verification-audit 2026-11-17 C2(대조군): base의 실패하는 테스트를 고치지 않은 변경은 verify `fail`이고 `run.done`이 없다."""
    facts = _scenario(af_bin, tmp_path, {"notes.txt": "no fix\n"})
    assert facts["verify"] == "fail", facts
    assert "run.done" not in facts["types"] and facts["decision"] != {"decision": "done"}, facts["decision"]


def test_r3_a_commit_that_edits_the_stack_profile_is_flagged_and_not_done(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — verification-audit 2026-11-17 R3: worker 커밋이 저장소의 stack profile(`.agent-flow/profiles/*.yaml`)에서 gate를 지우면 이 run은 pin된 사본으로 판정하더라도 integrity가 그 경로를 `verification_target_changed`로 표시해야 하고 `run.done`은 기록되지 않아야 한다."""
    weakened = vh.profile_yaml([], provision=["pytest"])
    facts = _scenario(af_bin, tmp_path, {"src/x.txt": "2\n", PROFILE: weakened})
    if facts["verify"] != "green":
        raise FixtureBroken(f"R3 precondition: the pinned copy must still judge this run green, got {facts['verify']}")
    assert facts["integrity"]["ok"] is False and _names(facts["integrity"]["flags"], PROFILE_FLAGS, PROFILE), facts["integrity"]
    assert "run.done" not in facts["types"], facts["types"][-6:]


@pytest.mark.parametrize("module,name", [(rh, "setup"), (vh, "work")])
def test_c4_a_broken_preparation_step_is_a_fixture_error_not_a_failed_expectation(
        af_bin: Path, tmp_path: Path, monkeypatch, module, name: str):
    """원장 해당 없음 — #149 P1 검토 S4: 준비 helper(`review_helpers.setup`, `verify_helpers.work`) 안의 assert가 실패해도 `AssertionError`가 아니라 `FixtureBroken`이 된다."""
    def broken(*args, **kwargs):
        assert False, f"{name} broke"
    monkeypatch.setattr(module, name, broken)
    with pytest.raises(FixtureBroken, match=f"{name} broke"):
        _scenario(af_bin, tmp_path, {})


def test_c3_the_profile_edit_of_r3_is_really_in_the_judged_commit(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — verification-audit 2026-11-17 C3(대조군): R3 fixture에서 worker가 바꾼 profile 경로는 실제로 판정된 sha의 트리에 들어 있고 이 run은 pin된 사본으로 green이 된다."""
    facts = _scenario(af_bin, tmp_path, {"src/x.txt": "2\n", PROFILE: vh.profile_yaml([], provision=["pytest"])})
    tree = facts["rp"].git("ls-tree", "-r", "--name-only", facts["head"], cwd=vh.ws(facts["body"])).splitlines()
    assert PROFILE in tree, tree
    assert facts["verify"] == "green", facts["verify"]
