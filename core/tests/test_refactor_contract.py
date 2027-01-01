"""`refactor@1`'s `contract` gate end to end with fixture reviewers (proposal
`docs/design/proposals/refactor-contract-graph.md` §3.2·§5, design §9
`evidence.contract`).

A run is started for real with ``--composition refactor@1`` on an installed
leader whose fixture gate (``gate.py``) reports ``test_answer`` (passed while
``src/lib.txt`` holds ``answer=42``, absent while it holds ``drop``) and
``test_other`` (always passed), and fails with ``test_env`` while a
``BROKEN`` file exists. The test file ``tests/test_lib.txt`` is in the
default test closure. The "worker" commits into the int ws with plain git;
``continue`` verifies the base and HEAD with the controller verify and
records one ``evidence.contract`` per probe.

Read here: the ledger (``evidence.contract``, ``edge.taken``,
``evidence.verify``, ``render.emitted``, ``run.done``), ``continue``'s
decision line and the worker render the rework emits. Nothing here imports
the implementation, and no model is called (fixture reviewers only).
"""

from __future__ import annotations

from pathlib import Path

import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh

GATE = vh.gate_script("""
import pathlib
cases = [('test_other', 'passed')]
lib = pathlib.Path('src/lib.txt')
text = lib.read_text() if lib.exists() else ''
if 'drop' not in text:
    cases.append(('test_answer', 'passed' if 'answer=42' in text else 'failed'))
ok = all(o == 'passed' for _, o in cases)
if pathlib.Path('BROKEN').exists():
    cases.append(('test_env', 'failed'))
    ok = False
junit(cases)
raise SystemExit(0 if ok else 1)
""")

SPEC = "# SPEC\n\n- S1: the answer stays 42 (verify: test test_answer)\n"

FILES = {"gate.py": GATE, "src/lib.txt": "answer=42\n", "tests/test_lib.txt": "check answer\n"}


def _setup(af_bin: Path, tmp_path: Path, extra: dict[str, str] | None = None):
    paths = rh.write_fixture(tmp_path)
    rp = sh.setup(af_bin, tmp_path, files={**FILES, **(extra or {})}, install_args=rh.install_args(paths))
    sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml", rh.profile_yaml())
    spec = sh.write(tmp_path / "spec.md", SPEC)
    body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(spec), composition="refactor@1")
    sh.to_work(rp, body["run"], sh.plan_body(), ws=sh.ws_of(body))
    rh.config(tmp_path, {})
    return rp, body


def _contract(rp, body) -> list[dict]:
    return [r["payload"] for r in vh.of_type(rp, body, "evidence.contract")]


def _keys_from_contract(rp, body) -> list[str]:
    """The keys of the edges taken out of the `contract` invocations."""
    invocations = {e["node_invocation"] for e in _contract(rp, body)}
    return [r["payload"]["key"] for r in vh.of_type(rp, body, "edge.taken")
            if r["payload"]["from_invocation"] in invocations]


def _broken(rp, body) -> dict:
    """One probe recorded `broken`, the run went back to work, nothing past the gate ran."""
    [ct] = _contract(rp, body)
    assert ct["broken"], ct
    assert _keys_from_contract(rp, body) == ["broken"]
    assert not vh.of_type(rp, body, "run.done")
    assert not vh.of_type(rp, body, "evidence.review")
    # The rework render names the broken conditions to the worker.
    worker = [r["payload"] for r in vh.of_type(rp, body, "render.emitted") if r["payload"]["role"] == "worker"]
    text = rh.render_text(rp, worker[-1])
    assert "## Rework reasons" in text and "`contract.broken`" in text, text
    assert "- contract seq " in text and ", ".join(ct["broken"]) in text, text
    return ct


def test_refactor_pure_refactor_holds_and_reaches_verify(af_bin: Path, tmp_path: Path):
    """제안 refactor-contract-graph §3.2·§5 (a) — 테스트 closure를 건드리지 않고 closure 밖만 바꾼 commit은 base와 HEAD가 같은 테스트로 green이고 base 통과 case가 HEAD에서 모두 통과한다: `evidence.contract{broken: []}` 한 건 → `held` → verify → 두 fixture reviewer 승인 → `done`."""
    rp, body = _setup(af_bin, tmp_path)
    head = vh.work(rp, body, {"src/lib.txt": "# tidied\nanswer=42\n"}, "refactor")
    result = vh.cont(rp, body)
    assert result.returncode == 0, result.stdout + result.stderr
    [ct] = _contract(rp, body)
    assert ct["broken"] == [] and ct["head"]["sha"] == head, ct
    assert ct["base_cases"] == 2 and ct["cases_lost"] == 0, ct
    assert _keys_from_contract(rp, body) == ["held"]
    # The verify node ran on HEAD after the gate.
    held_at = max(r["seq"] for r in vh.of_type(rp, body, "evidence.contract"))
    assert any(r["payload"]["sha"] == head and r["seq"] > held_at for r in vh.results(rp, body))
    assert vh.decision(result) == {"decision": "done"}, result.stdout + result.stderr
    assert vh.of_type(rp, body, "run.done")


def test_refactor_that_edits_a_test_file_is_broken(af_bin: Path, tmp_path: Path):
    """제안 refactor-contract-graph §3.2 3 — 테스트 파일(closure 안)을 바꾼 commit은 모든 gate가 green이어도 `closure_changed`로 `broken` → `work`, verify·review·`done`에 닿지 않는다."""
    rp, body = _setup(af_bin, tmp_path)
    vh.work(rp, body, {"src/lib.txt": "# tidied\nanswer=42\n", "tests/test_lib.txt": "check less\n"}, "refactor")
    result = vh.cont(rp, body)
    assert result.returncode == 0, result.stdout + result.stderr
    ct = _broken(rp, body)
    assert ct["broken"] == ["closure_changed"], ct


def test_refactor_that_fails_or_drops_a_base_passing_test_is_broken(af_bin: Path, tmp_path: Path):
    """제안 refactor-contract-graph §3.2 2·4 — base에서 통과한 `test_answer`가 HEAD에서 실패하면 `head_not_green`·`cases_lost`, 보고에서 사라지면(gate는 green) `cases_lost`로 `broken`."""
    rp, body = _setup(af_bin, tmp_path)
    vh.work(rp, body, {"src/lib.txt": "answer=41\n"}, "changes behavior")
    result = vh.cont(rp, body)
    assert result.returncode == 0, result.stdout + result.stderr
    ct = _broken(rp, body)
    assert ct["broken"] == ["head_not_green", "cases_lost"] and ct["cases_lost"] == 1, ct

    rp, body = _setup(af_bin, tmp_path / "drop")
    vh.work(rp, body, {"src/lib.txt": "answer=42\ndrop\n"}, "drops a test")
    result = vh.cont(rp, body)
    assert result.returncode == 0, result.stdout + result.stderr
    ct = _broken(rp, body)
    assert ct["broken"] == ["cases_lost"] and ct["cases_lost"] == 1, ct


def test_refactor_from_a_red_base_blocks_for_the_user(af_bin: Path, tmp_path: Path):
    """제안 refactor-contract-graph §3.2 1 + 결정 2026-11-10 — base가 필수 gate에서 green이 아니면 계약의 출발점이 없다.
    work가 고쳐서 성립시킬 수 없으므로 rework 라운드를 쓰지 않고 `contract.base_red → @blocked`로 멈춘다
    (`blocked(graph_declared{node: contract, key: base_red})`). 다시 `continue`해도 같은 차단이고 work로 돌아가지 않는다."""
    rp, body = _setup(af_bin, tmp_path, {"BROKEN": "x\n"})
    vh.work(rp, body, {"src/lib.txt": "# tidied\nanswer=42\n"}, "refactor")
    first = vh.cont(rp, body)
    assert first.returncode == 2, first.stdout + first.stderr
    [ct] = _contract(rp, body)
    assert "base_not_green" in ct["broken"], ct
    blocked = {"decision": "blocked", "reason": "graph_declared", "node": "contract", "key": "base_red"}
    assert vh.decision(first) == blocked, first.stdout + first.stderr
    assert [r["payload"]["reason"] for r in vh.of_type(rp, body, "run.blocked")] == ["graph_declared"]
    assert "broken" not in _keys_from_contract(rp, body)
    again = vh.cont(rp, body)
    assert again.returncode == 2 and vh.decision(again) == blocked
    assert len(vh.of_type(rp, body, "run.blocked")) == 1
    assert len(_contract(rp, body)) == 1  # no second probe, no rework round
    assert not vh.of_type(rp, body, "run.done")


def test_refactor_that_changes_nothing_is_broken(af_bin: Path, tmp_path: Path):
    """제안 refactor-contract-graph §3.2 5 — closure 밖 변경이 0인 commit(빈 commit)은 증거가 아니다: `nothing_outside_closure`로 `broken`."""
    rp, body = _setup(af_bin, tmp_path)
    root = vh.ws(body)
    rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "--allow-empty", "-m", "nothing", cwd=root)
    vh.attest_handoff(rp, body)
    result = vh.cont(rp, body)
    assert result.returncode == 0, result.stdout + result.stderr
    ct = _broken(rp, body)
    assert ct["broken"] == ["nothing_outside_closure"], ct
