"""Zero executed tests is never green (design §9 `evidence.verify` (2)·(4), §32.x `feat/1-verify-zero-executed` note).

"Executed" = passed + failed + errored testcases of the gate's JUnit receipt;
a skipped testcase is not executed. The rule binds the test gates (`pytest`,
`py.test`, `python -m pytest`) and any other gate that wrote JUnit to
`AF_VERIFY_JUNIT`; a gate that is not a test gate and writes no JUnit
(build-type: `cargo build`, `./gradlew assembleDebug`) is judged by its exit
code alone.
"""

from __future__ import annotations

from pathlib import Path

import verify_helpers as vh

JUNIT_FILE = '''
import os

def write(cases):
    """cases: [(name, outcome)] with outcome passed|skipped, pytest's JUnit shape."""
    body = []
    for name, outcome in cases:
        inner = ("<skipped type='pytest.skip' message='not here'>t.py:3: not here</skipped>"
                 if outcome == "skipped" else "")
        body.append("<testcase classname='test_t' name='%s' time='0.001'>%s</testcase>" % (name, inner))
    skipped = sum(1 for _, o in cases if o == "skipped")
    with open(os.environ["AF_VERIFY_JUNIT"], "w") as h:
        h.write("<?xml version='1.0' encoding='utf-8'?><testsuites name='pytest tests'>"
                "<testsuite name='pytest' errors='0' failures='0' skipped='%d' tests='%d'>%s"
                "</testsuite></testsuites>" % (skipped, len(cases), "".join(body)))
'''

# A stand-in for pytest (self-imported from the checkout, design §13) that
# writes what pytest writes for each situation.
FAKE_PYTEST = {
    "pytest/__init__.py": "",
    "pytest/__main__.py": JUNIT_FILE + '''
mode = open("mode.txt").read().strip()
if mode == "none_collected":
    write([])
    raise SystemExit(5)
if mode == "all_skipped":
    write([("test_a", "skipped"), ("test_b", "skipped")])
    raise SystemExit(0)
if mode == "one_passed_one_skipped":
    write([("test_a", "passed"), ("test_b", "skipped")])
    raise SystemExit(0)
write([("test_a", "passed")])
raise SystemExit(0)
''',
}

# A gate with its own runner (not a test gate by argv).
CUSTOM = JUNIT_FILE + '''
mode = open("mode.txt").read().strip()
if mode == "empty_junit":
    write([])
elif mode == "skipped_junit":
    write([("test_a", "skipped")])
elif mode == "passed_junit":
    write([("test_a", "passed")])
raise SystemExit(0)
'''


def _final(rp, body) -> dict:
    done = vh.results(rp, body)
    assert done, [r["type"] for r in vh.records(rp, body)]
    return done[-1]["payload"]


def test_a_pytest_gate_that_executed_no_test_is_never_green(af_bin, tmp_path: Path):
    """원장 #102 — 유지(주장자 쪽 결과가 green 증거가 될 수 없다: 실행된 테스트 0건의 exit 0은 green이 아니다) / 설계 §9 (2)·(4), §32.x `feat/1-verify-zero-executed`: 수집 0건(pytest exit 5)은 `fail`, 전부 skipped인 exit 0도 실행 0건이라 `fail(no_tests)`, 실행 1건 이상이면 skipped가 섞여도 `green`."""
    gates = [vh.gate("test", ["python3", "-m", "pytest", "-q"])]
    rp, body = vh.setup(af_bin, tmp_path, gates, files={**FAKE_PYTEST, "mode.txt": "init\n"}, provision=["pytest"])
    expect = {"none_collected": ("fail", "exit_5"), "all_skipped": ("fail", "no_tests"),
              "one_passed_one_skipped": ("green", "exit_0"), "passed": ("green", "exit_0")}
    for mode, (want, reason) in expect.items():
        head = vh.work(rp, body, {"mode.txt": mode + "\n"})
        vh.cont(rp, body)
        assert _final(rp, body)["sha"] == head, mode
        rec = vh.receipt(rp, body)
        assert (_final(rp, body)["result"], vh.gate_of(rec, "test")["reason"]) == (want, reason), (mode, rec)


def test_a_custom_gate_that_wrote_junit_follows_the_zero_executed_rule(af_bin, tmp_path: Path):
    """원장 #102 — 유지 / 설계 §9 (4) "그 밖 gate는 JUnit을 쓰면 같은 규칙", §32.x `feat/1-verify-zero-executed`: 자기 runner gate가 `AF_VERIFY_JUNIT`에 testcase 0건 또는 skipped만 쓰고 exit 0이면 `fail(no_tests)`; JUnit을 쓰지 않는 build형 gate는 zero-tests 규칙 밖이라 exit 0 = `green`(새 실패 없음)."""
    gates = [vh.gate("custom", ["python3", "gate.py"])]
    rp, body = vh.setup(af_bin, tmp_path, gates, files={"gate.py": CUSTOM, "mode.txt": "init\n"},
                        judge_inputs=["gate.py"])
    expect = {"empty_junit": ("fail", "no_tests"), "skipped_junit": ("fail", "no_tests"),
              "no_junit": ("green", "exit_0"), "passed_junit": ("green", "exit_0")}
    for mode, (want, reason) in expect.items():
        head = vh.work(rp, body, {"mode.txt": mode + "\n"})
        vh.cont(rp, body)
        assert _final(rp, body)["sha"] == head, mode
        rec = vh.receipt(rp, body)
        assert (_final(rp, body)["result"], vh.gate_of(rec, "custom")["reason"]) == (want, reason), (mode, rec)
