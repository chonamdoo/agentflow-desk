"""T3 — the controller killed at a ledger append (design §19 T3, §14.1, §32.x PR 15).

Seam: ``AF_TEST_KILL_BEFORE=<record type>`` / ``AF_TEST_KILL_AFTER=<record
type>`` makes ``af`` SIGKILL itself right before / right after it durably
appends the first record of that type (the single append path; ``af-core``
untouched). A started run with two Landlock fixture reviewers
(``review_helpers``) goes from the worker's commit to ``done`` in one
``continue`` (verify → review → spec_check → done). The guards kill that
``continue`` at one append, call ``continue`` again without the seam until
the Decision settles and compare the ledger with an uninterrupted run.

Output contract read here: ``continue`` prints ``{run, decision, appended,
…}``; ledger records ``edge.taken{key, to_path, …}``, ``node.adopted``,
``run.done``, ``cost.call{call_id, status, usd, …}``; ``af replay --run``
prints ``{verdict, …}``. Nothing here imports the implementation.
"""

from __future__ import annotations

import json
from pathlib import Path

import pytest

import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh

POINTS = [
    ("AF_TEST_KILL_BEFORE", "evidence.verify"),
    ("AF_TEST_KILL_AFTER", "evidence.verify"),
    ("AF_TEST_KILL_AFTER", "render.emitted"),
    ("AF_TEST_KILL_AFTER", "cost.call"),
    ("AF_TEST_KILL_BEFORE", "evidence.review"),
    ("AF_TEST_KILL_AFTER", "evidence.review"),
    ("AF_TEST_KILL_BEFORE", "edge.taken"),
    ("AF_TEST_KILL_AFTER", "node.adopted"),
    ("AF_TEST_KILL_BEFORE", "run.done"),
]


def _columns(rp, body) -> dict:
    records = vh.records(rp, body)
    calls: dict[str, list[str]] = {}
    for r in records:
        if r["type"] == "cost.call" and r["payload"]["kind"] == "reviewer":
            calls.setdefault(r["payload"]["call_id"], []).append(r["payload"]["status"])
    return {
        "edges": [(r["payload"]["key"], r["payload"]["to_path"]) for r in records if r["type"] == "edge.taken"],
        "adopted": sum(1 for r in records if r["type"] == "node.adopted"),
        "done": sum(1 for r in records if r["type"] == "run.done"),
        "calls": calls,
    }


def _leader(rp) -> tuple:
    return (rp.git("rev-parse", "HEAD"), rp.git("status", "--porcelain", "--untracked-files=all"),
            rp.git("for-each-ref", "--format=%(refname) %(objectname)", "refs/heads/main"))


def _settle(rp, body, env) -> dict:
    for _ in range(5):
        result = vh.cont(rp, body, extra_env=env)
        assert result.returncode in (0, 2), result.stdout + result.stderr
        decision = rh.decision(result)
        if decision["decision"] in ("done", "blocked"):
            return decision
    return decision


@pytest.fixture(scope="module")
def reference(af_bin: Path, tmp_path_factory) -> dict:
    tmp = tmp_path_factory.mktemp("t3-reference")
    rp, body, _ = rh.setup(af_bin, tmp)
    _, result = rh.to_review(rp, body, rh.config(tmp, {}))
    assert rh.decision(result) == {"decision": "done"}, result.stdout + result.stderr
    return _columns(rp, body)


@pytest.mark.parametrize(("seam", "kind"), POINTS, ids=[f"{s.rsplit('_', 1)[1].lower()}-{k}" for s, k in POINTS])
def test_t3_continue_killed_at_an_append_resumes_to_the_uninterrupted_columns(af_bin: Path, tmp_path: Path,
                                                                              reference: dict, seam: str,
                                                                              kind: str):
    """원장 #124 — 유지(lock holder 사망은 PID 회수 없이 kernel이 푼다 — 재시작이 같은 run을 잇는다)·원장 #226 — 유지(중단 뒤 재개는 사용자·제어기 기록을 잃지 않는다) — 설계 §19 T3·§14.1 제어기 사망 행·§32.x PR 15: `continue`가 어느 append 전/후에 SIGKILL돼도 seam 없는 `continue` 재호출이 끊기지 않은 run과 같은 `edge.taken`·`node.adopted`·`run.done` 열(중복·부분 0)과 `done`에 닿고, 모든 reviewer `cost.call{incomplete}`는 정확히 한 번 확정되며, hash chain이 유효(`replay` `reproduced`)하고 leader HEAD·status·브랜치는 그대로다."""
    rp, body, _ = rh.setup(af_bin, tmp_path)
    leader = _leader(rp)
    env = rh.config(tmp_path, {})
    vh.work(rp, body, {"flag.txt": "x\n"})
    killed = vh.cont(rp, body, extra_env={**env, seam: kind})
    assert killed.returncode == -9, (killed.returncode, killed.stdout, killed.stderr)
    after_kill = vh.records(rp, body)
    if seam == "AF_TEST_KILL_BEFORE":
        assert kind not in [r["type"] for r in after_kill[-1:]]
    else:
        assert after_kill[-1]["type"] == kind
    assert _settle(rp, body, env) == {"decision": "done"}
    columns = _columns(rp, body)
    assert columns["edges"] == reference["edges"]
    assert columns["adopted"] == reference["adopted"] and columns["done"] == reference["done"] == 1
    for call_id, statuses in columns["calls"].items():
        assert statuses[0] == "incomplete" and len(statuses) == 2 and statuses[1] != "incomplete", (call_id, statuses)
    replay = sh.af(rp, "replay", "--run", body["run"])
    assert replay.returncode == 0 and json.loads(replay.stdout)["verdict"] == "reproduced", replay.stdout
    assert _leader(rp) == leader


def test_an_orphaned_reviewer_cost_call_is_confirmed_unobserved_once(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §14.1 "제어기 사망(모델 CLI spawn 후, collect 전)" 행·§16.2·§32.x PR 15(#260 후속): reviewer `cost.call{incomplete}`를 선기록한 직후 죽은 `continue`의 호출은, 살아 있는 review job 소유자가 없을 때 다음 `continue`가 run lock 아래 `cost.call{같은 call_id, status: unobserved, usd: null}` 1건으로 확정한다(분모에서 빠지지 않음) — 다시 불러도 두 번째 확정은 없다."""
    rp, body, _ = rh.setup(af_bin, tmp_path)
    env = rh.config(tmp_path, {})
    vh.work(rp, body, {"flag.txt": "x\n"})
    killed = vh.cont(rp, body, extra_env={**env, "AF_TEST_KILL_AFTER": "cost.call"})
    assert killed.returncode == -9
    orphan = vh.records(rp, body)[-1]["payload"]
    assert orphan["status"] == "incomplete" and orphan["kind"] == "reviewer"
    assert _settle(rp, body, env) == {"decision": "done"}
    for _ in range(2):
        vh.cont(rp, body, extra_env=env)
    mine = [r["payload"] for r in vh.of_type(rp, body, "cost.call") if r["payload"]["call_id"] == orphan["call_id"]]
    assert [c["status"] for c in mine] == ["incomplete", "unobserved"]
    final = mine[1]
    assert final["usd"] is None and final["input_tokens"] is None and final["output_tokens"] is None
    assert final["model_observed"] is None and final["kind"] == "reviewer"
    assert final["model_requested"] == orphan["model_requested"]
