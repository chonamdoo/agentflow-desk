"""`bugfix@1`'s `test_first` gate end to end with fixture reviewers (proposal
`docs/design/proposals/bugfix-evidence-graph.md` §3.2·§5 2, design §9
`evidence.test_first`).

A run is started for real with ``--composition bugfix@1`` on an installed
leader whose fixture gate (``gate.py``) reports ``test_flag`` only while the
reproduction test file ``tests/test_flag.txt`` exists: failed until the fix
file ``flag.txt`` exists (or the test file says ``lenient``), passed after.
The "worker" commits into the int ws with plain git; ``continue`` probes the
base, the RED candidates and HEAD with the controller verify and records one
``evidence.test_first`` per probe.

Read here: the ledger (``evidence.test_first``, ``edge.taken``, ``run.done``),
``continue``'s decision line. Nothing here imports the implementation, and
no model is called (fixture reviewers only).
"""

from __future__ import annotations

from pathlib import Path

import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh

GATE = vh.gate_script("""
import pathlib
cases = [('test_other', 'passed')]
ok = True
test = pathlib.Path('tests/test_flag.txt')
if test.exists():
    ok = pathlib.Path('flag.txt').exists() or 'lenient' in test.read_text()
    cases.append(('test_flag', 'passed' if ok else 'failed'))
junit(cases)
raise SystemExit(0 if ok else 1)
""")

TEST = "assert flag.txt exists\n"


def _setup(af_bin: Path, tmp_path: Path):
    paths = rh.write_fixture(tmp_path)
    rp = sh.setup(af_bin, tmp_path, files={"gate.py": GATE}, install_args=rh.install_args(paths))
    sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml", rh.profile_yaml())
    spec = sh.write(tmp_path / "spec.md", rh.SPEC)
    body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(spec), composition="bugfix@1")
    plan = sh.plan_body()
    plan["tasks"][0]["test_first"] = {"kind": "new", "test_ids": ["test_flag"]}
    sh.to_work(rp, body["run"], plan, ws=sh.ws_of(body))
    rh.config(tmp_path, {})
    return rp, body


def _test_first(rp, body) -> list[dict]:
    return [r["payload"] for r in vh.of_type(rp, body, "evidence.test_first")]


def _keys_from_test_first(rp, body) -> list[str]:
    """The keys of the edges taken out of the `test_first` invocations."""
    invocations = {e["node_invocation"] for e in _test_first(rp, body)}
    return [r["payload"]["key"] for r in vh.of_type(rp, body, "edge.taken")
            if r["payload"]["from_invocation"] in invocations]


def test_bugfix_red_commit_then_fix_reaches_done(af_bin: Path, tmp_path: Path):
    """제안 bugfix-evidence-graph §3.2·§5 2 — 재현 테스트만 바꾼 commit(RED: base에 부재, 그 commit의 제어기 verify에서 `test_flag` failed) 뒤 수정 commit(GREEN: HEAD verify에서 passed, closure blob이 RED와 같음, closure 밖 변경 1)은 `evidence.test_first` 한 건(red.sha = RED commit, green.sha = HEAD)으로 `green` → verify → 두 fixture reviewer 승인 → `done`."""
    rp, body = _setup(af_bin, tmp_path)
    red = vh.work(rp, body, {"tests/test_flag.txt": TEST}, "reproduce", attest=False)
    head = vh.work(rp, body, {"flag.txt": "x\n"}, "fix")
    result = vh.cont(rp, body)
    assert result.returncode == 0, result.stdout + result.stderr
    assert vh.decision(result) == {"decision": "done"}, result.stdout + result.stderr
    [tf] = _test_first(rp, body)
    assert tf["kind"] == "new" and tf["test_ids"] == ["test_flag"], tf
    assert tf["red"]["sha"] == red and "tests/test_flag.txt" in tf["red"]["closure_blobs"], tf
    assert tf["green"]["sha"] == head, tf
    assert _keys_from_test_first(rp, body) == ["green"]
    assert vh.of_type(rp, body, "run.done")


def test_bugfix_fix_without_a_red_commit_is_missing_and_returns_to_work(af_bin: Path, tmp_path: Path):
    """제안 bugfix-evidence-graph §3.2·§5 2 — 재현 테스트와 수정을 한 commit에 넣으면(closure만 바꾼 commit 없음) RED가 없다: `evidence.test_first{red: null}` → `missing` → `work`(rework)로 돌아가고 verify·review·`done`에 닿지 않는다; HEAD의 테스트가 통과해도 같다."""
    rp, body = _setup(af_bin, tmp_path)
    vh.work(rp, body, {"tests/test_flag.txt": TEST, "flag.txt": "x\n"}, "test and fix together")
    result = vh.cont(rp, body)
    assert result.returncode == 0, result.stdout + result.stderr
    assert vh.decision(result) != {"decision": "done"}, result.stdout
    [tf] = _test_first(rp, body)
    assert tf["red"] is None and tf["green"]["sha"] == "", tf
    assert _keys_from_test_first(rp, body) == ["missing"]
    assert not vh.of_type(rp, body, "run.done")
    assert not vh.of_type(rp, body, "evidence.review")
    # A second continue stays at work: nothing new is probed or decided.
    again = vh.cont(rp, body)
    assert again.returncode == 0, again.stdout + again.stderr
    assert len(_test_first(rp, body)) == 1
    assert not vh.of_type(rp, body, "run.done")


def test_bugfix_test_only_commit_that_does_not_fail_is_no_red(af_bin: Path, tmp_path: Path):
    """제안 bugfix-evidence-graph §3.2·§5 3(M1) — 테스트만 바꾼 commit이 있어도 그 commit의 제어기 verify에서 `test_flag`가 실패하지 않으면 RED가 아니다(`red()`는 정상 종료 ∧ exit≠0 ∧ 각 id failed를 요구): `missing` → `work`, `done` 없음."""
    rp, body = _setup(af_bin, tmp_path)
    vh.work(rp, body, {"tests/test_flag.txt": TEST + "lenient\n"}, "a test that already passes", attest=False)
    vh.work(rp, body, {"flag.txt": "x\n"}, "fix")
    result = vh.cont(rp, body)
    assert result.returncode == 0, result.stdout + result.stderr
    [tf] = _test_first(rp, body)
    assert tf["red"] is None and tf["green"]["sha"] == "", tf
    assert _keys_from_test_first(rp, body) == ["missing"]
    assert not vh.of_type(rp, body, "run.done")
