"""`af status --summary` — the human done-evidence card (design §6 `status --summary`,
freeze sheet post-Stage-C P4).

Read here: the one JSON line `{summary: {…}}` on stdout and the run's ledger.
Nothing here imports the implementation.
"""

from __future__ import annotations

import json
from pathlib import Path

import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh

MARKER = "FINDING-TEXT-THAT-STAYS-IN-THE-REVIEW-COPY"


def _summary(rp, run: str):
    return sh.af(rp, "status", "--run", run, "--summary")


def test_the_summary_of_a_done_run_is_pointers_bound_to_the_done_sha_and_writes_nothing(af_bin: Path, tmp_path: Path):
    """원장 #232 — 유지(reviewer 출력 본문은 다른 경로로 새지 않는다 — 카드는 digest·크기만) — 설계 §6 `status --summary`·동결표 P4: 끝난 run의 카드는 `run.done.sha`에 결속된 verify 결과·receipt digest, reviewer verdict·출력 digest, spec 충족, integrity, 결정 수, rework round, 비용(관측 합 또는 `null`)을 한 줄 JSON으로 내고 아무것도 쓰지 않는다; 진행 중 run은 rc 2."""
    rp, body, _ = rh.setup(af_bin, tmp_path)
    run = body["run"]
    active = _summary(rp, run)
    assert active.returncode == 2 and active.stdout == "" and "has not ended" in active.stderr, active
    env = rh.config(tmp_path, {"*": {"stdout": f"{MARKER}\nverdict: approve\n"}})
    sha, result = rh.to_review(rp, body, env)
    assert rh.decision(result) == {"decision": "done"}, result.stdout + result.stderr
    ledger = (vh.run_dir(rp, body) / "ledger.jsonl").read_bytes()
    out = _summary(rp, run)
    assert out.returncode == 0, out.stderr
    assert out.stdout.count("\n") == 1 and MARKER not in out.stdout
    card = json.loads(out.stdout)["summary"]
    assert (vh.run_dir(rp, body) / "ledger.jsonl").read_bytes() == ledger
    done = [r["payload"] for r in vh.records(rp, body) if r["type"] == "run.done"][-1]
    assert card["schema"] == 1 and card["run"] == run and card["outcome"] == "done"
    assert card["sha"] == done["sha"] == sha
    reviews = {r["payload"]["reviewer"]: r["payload"] for r in rh.reviews(rp, body) if r["payload"]["sha"] == sha}
    assert {r["reviewer"]: r["verdict"] for r in card["review"]} == {"claude": "approve", "codex": "approve"}
    for row in card["review"]:
        assert row["output"] == {"sha256": reviews[row["reviewer"]]["output"]["sha256"],
                                 "bytes": reviews[row["reviewer"]]["output"]["bytes"]}
    greens = [r["payload"] for r in vh.of_type(rp, body, "evidence.verify")
              if r["payload"]["sha"] == sha and r["payload"]["result"] == "green"]
    assert [v["result"] for v in card["verify"]] == ["green"]
    assert card["verify"][0]["receipt"]["sha256"] == greens[-1]["receipt"]["sha256"]
    assert card["integrity"] == {"ok": True, "flags": []}
    assert card["spec"] and all(s["met"] for s in card["spec"])
    assert card["decisions"] == {"opened": 0, "answered": 0, "open": []}
    assert card["rounds"]["rework"] == 0
    calls = {r["payload"]["call_id"] for r in vh.of_type(rp, body, "cost.call")}
    assert card["cost"]["calls"] == len(calls)
    if card["cost"]["unobserved"]:
        assert card["cost"]["usd"] is None  # an unobserved call is never summed as 0 (§16.2)
    else:
        assert isinstance(card["cost"]["usd"], (int, float))


def test_a_manual_criterion_approved_by_the_human_shows_as_met(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 `status --summary`(PR #87 Codex 리뷰): 카드의 `spec[]`은 최신 SPEC rev의 모든 criterion을 `next()`와 같은 규칙으로 판정한다 — `manual`은 `evidence.spec`이 없고 사람의 `approval.spec_item`(항목 digest)으로 충족되므로 그 항목도 `met: true`로 나온다."""
    spec = rh.SPEC + "- S2: documented (verify: manual)\n"
    rp, body, _ = rh.setup(af_bin, tmp_path, spec=spec, plan=sh.plan_body(("S1", "S2")))
    ws = sh.ws_of(body)
    approved = sh.af(rp, "spec", "approve", "S2", "--worktree", body["ws"]["name"], "--spec-rev", "1", cwd=ws,
                     extra_env={"CLAUDECODE": "1"})
    assert approved.returncode == 0, approved.stdout + approved.stderr
    _, result = rh.to_review(rp, body, rh.config(tmp_path, {}))
    assert rh.decision(result) == {"decision": "done"}, result.stdout + result.stderr
    card = json.loads(_summary(rp, body["run"]).stdout)["summary"]
    assert {s["spec_id"]: s["met"] for s in card["spec"]} == {"S1": True, "S2": True}
    assert {s["spec_id"]: s["verifier"]["kind"] for s in card["spec"]} == {"S1": "test", "S2": "manual"}


def test_the_summary_of_an_aborted_run_binds_its_last_tree_and_bad_calls_are_refused(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 `status --summary`: abort로 끝난 run의 카드는 마지막 `evidence.tree.sha`에 결속되고 outcome `aborted`다; 없는 run과 `--watch` 동반은 rc 2."""
    rp, body, _ = rh.setup(af_bin, tmp_path)
    run = body["run"]
    vh.work(rp, body, {"flag.txt": "x\n"})
    assert sh.af(rp, "abort", "--run", run).returncode == 0
    out = _summary(rp, run)
    assert out.returncode == 0, out.stderr
    card = json.loads(out.stdout)["summary"]
    trees = [r["payload"] for r in vh.of_type(rp, body, "evidence.tree")]
    assert card["outcome"] == "aborted" and card["sha"] == (trees[-1]["sha"] if trees else None)
    assert card["review"] == [] and card["verify"] == []
    missing = sh.af(rp, "status", "--run", "01a19000-0000-7000-8000-000000000000", "--summary")
    assert missing.returncode == 2 and missing.stdout == ""
    assert sh.af(rp, "status", "--run", run, "--summary", "--watch").returncode == 2
