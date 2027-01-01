"""`af verify-done` — the done verdict of a run as an exit code (design §6 `verify-done`, §15 CI·실행 kit 고정).

Read here: the one JSON line `{run, verdict, decision, missing}` on stdout,
the exit code, `af status`'s run row and the bytes under the repository.
Nothing here imports the implementation.
"""

from __future__ import annotations

import json
from pathlib import Path

import graph_helpers as gh
import install_helpers as ih
import ledger_fixture as lf
import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh

SKIP = ("agent-flow/cache",)


def _out(result) -> dict:
    assert result.stdout.count("\n") == 1, result.stdout + result.stderr
    out = json.loads(result.stdout)
    assert set(out) == {"run", "verdict", "decision", "missing"}, out
    return out


def _status_decision(rp, run: str) -> dict:
    result = sh.af(rp, "status", "--run", run)
    assert result.returncode == 0, result.stderr
    return {r["run"]: r for r in sh.report(result)["runs"]}[run]["decision"]


def _state(rp, ws: Path) -> tuple:
    return (ih.tree_state(rp.common, skip=SKIP), ih.tree_state(rp.leader, skip=(".git", ".agent-flow/cache")),
            ih.tree_state(ws, skip=(".git",)))


def test_verify_done_is_rc_0_only_for_a_done_run_and_writes_nothing(af_bin: Path, tmp_path: Path):
    """원장 #134 — 유지(완료 계약은 fail-closed — 기록된 `run.done` 없이 done이라 말하지 않는다) — 설계 §6 `verify-done`·§16 CI(`af start … && af verify-done`; 0=done, 2=blocked/미완료): 진행 중 run은 rc 2 `not_done`, 두 fixture reviewer 승인으로 `done`에 닿은 run은 rc 0 `done`·`missing: []`; `decision`은 `status`가 보이는 Decision 그대로이고 어느 호출도 runtime root·leader·int ws에 쓰지 않는다."""
    rp, body, _ = rh.setup(af_bin, tmp_path)
    run, ws = body["run"], sh.ws_of(body)
    before = _state(rp, ws)
    # The CI form: no selector at the leader names its single active run.
    for args, cwd in (((), rp.leader), (("--run", run), rp.leader), (("--worktree", f"int-{run}"), rp.leader),
                      ((), ws)):
        result = sh.af(rp, "verify-done", *args, cwd=cwd)
        assert result.returncode == 2, (args, result.stdout + result.stderr)
        out = _out(result)
        assert out["run"] == run and out["verdict"] == "not_done" and out["missing"] == [], out
        assert out["decision"] == _status_decision(rp, run), out
        assert _state(rp, ws) == before, args
    env = rh.config(tmp_path, {})
    _, result = rh.to_review(rp, body, env)
    assert rh.decision(result) == {"decision": "done"}, result.stdout + result.stderr
    ledger = (vh.run_dir(rp, body) / "ledger.jsonl").read_bytes()
    common = ih.tree_state(rp.common, skip=SKIP)
    done = sh.af(rp, "verify-done", "--run", run)
    assert done.returncode == 0, done.stdout + done.stderr
    assert _out(done) == {"run": run, "verdict": "done", "decision": {"decision": "done"}, "missing": []}
    assert (vh.run_dir(rp, body) / "ledger.jsonl").read_bytes() == ledger
    assert ih.tree_state(rp.common, skip=SKIP) == common


def test_verify_done_of_a_blocked_run_is_rc_2_with_the_done_premise_missing_list(af_bin: Path, tmp_path: Path):
    """원장 #33 — 유지(승인이 모자란 run은 run과 status 모두에서 blocked로 남는다 — verify-done도 같다) — 설계 §6 done 전제 행(`done_unmet{missing[]}` = `verify-done` 출력): `done` 노드의 `blocked(done_unmet)`은 rc 2 `blocked`이고 `missing`은 그 `missing[]` 그대로다; 다른 blocked reason도 rc 2 `blocked`(`missing: []`). ledger 바이트는 그대로다(fixture ledger)."""
    repo = gh.repo(af_bin, tmp_path)
    unmet = gh.Run(af_bin, repo, 1, gh.at_work())
    unmet.add(gh.tree(lf.SHA_B), lf.edge_taken("i3", "exited", "verify", "i4"), gh.verify(lf.SHA_B))
    unmet.decision()
    unmet.add(gh.review(lf.SHA_B), gh.spec_met(lf.SHA_B),
              lf.edge_taken("i5", "approve", "spec_check", "i6"),
              lf.rec("spec.checked", {"result": "met", "missing": []}),
              lf.edge_taken("i6", "met", "done", "i7"))
    blocked = {"decision": "blocked", "reason": "done_unmet", "missing": ["review", "integrity"]}
    assert unmet.decision() == blocked
    ledger = unmet.ledger.read_bytes()
    result = gh.af(af_bin, repo, "verify-done", "--run", unmet.run)
    assert result.returncode == 2, result.stdout + result.stderr
    assert _out(result) == {"run": unmet.run, "verdict": "blocked", "decision": blocked,
                            "missing": ["review", "integrity"]}
    assert unmet.ledger.read_bytes() == ledger
    at_review = gh.Run(af_bin, repo, 2, gh.at_work())
    at_review.add(gh.tree(lf.SHA_B), lf.edge_taken("i3", "exited", "verify", "i4"), gh.verify(lf.SHA_B))
    assert at_review.decision() == gh.AT_REVIEW
    other = gh.af(af_bin, repo, "verify-done", "--run", at_review.run)
    assert other.returncode == 2, other.stdout + other.stderr
    assert _out(other) == {"run": at_review.run, "verdict": "blocked", "decision": gh.AT_REVIEW, "missing": []}


def test_verify_done_refuses_a_kit_whose_version_differs_from_the_run_pin(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §15 실행 kit 고정(v2.10 high 5): `verify-done`은 `kit_version ≠ run.created.kit_version`이면 rc 2(두 버전을 이름 붙인 한 줄, stdout 비어 있음)·기록 0."""
    rp = sh.setup(af_bin, tmp_path, files={"pyproject.toml": "[project]\nname = \"x\"\n"})
    body, _ = sh.ok_start(rp)
    run = body["run"]
    records = [{k: v for k, v in r.items() if k not in ("seq", "prev_hash", "hash", "run")}
               for r in sh.records(rp, run)]
    records[0]["payload"]["kit_version"] = "1.9.0"
    lf.write_run(rp.common, run, records)
    before = sh.ledger_path(rp, run).read_bytes()
    running = sh.af(rp, "--version").stdout.split()[-1]
    result = sh.af(rp, "verify-done", "--run", run)
    assert result.returncode == 2 and result.stdout == "", result.stdout + result.stderr
    assert "1.9.0" in result.stderr and running in result.stderr and "kit" in result.stderr
    assert sh.ledger_path(rp, run).read_bytes() == before


def test_verify_done_selects_a_run_like_status_and_refuses_ambiguity(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §7.1 multi(R13 K-M7): leader에서 활성 run이 2개면 `verify-done`은 `--run <id>` 필수(목록 + rc 2), linked checkout 안에서는 그 checkout의 run만(다른 run 지정은 rc 2), 없는 run·모르는 인자는 rc 2 — 어느 거부도 stdout·기록 0."""
    rp = sh.setup(af_bin, tmp_path, files={"pyproject.toml": "[project]\nname = \"x\"\n"})
    a, _ = sh.ok_start(rp)
    b, _ = sh.ok_start(rp)
    before = ih.tree_state(rp.common, skip=SKIP)
    many = sh.af(rp, "verify-done")
    assert many.returncode == 2 and many.stdout == "", many.stdout + many.stderr
    assert a["run"] in many.stderr and b["run"] in many.stderr
    foreign = sh.af(rp, "verify-done", "--run", b["run"], cwd=sh.ws_of(a))
    assert foreign.returncode == 2 and foreign.stdout == "", foreign.stdout + foreign.stderr
    own = sh.af(rp, "verify-done", cwd=sh.ws_of(a))
    assert own.returncode == 2 and _out(own)["run"] == a["run"] and _out(own)["verdict"] == "not_done"
    for args in (("--run", "01a19000-0000-7000-8000-000000000000"), ("--run", "nope"), ("--bogus",),
                 ("--run", a["run"], "--worktree", f"int-{b['run']}")):
        refused = sh.af(rp, "verify-done", *args)
        assert refused.returncode == 2 and refused.stdout == "", (args, refused.stdout + refused.stderr)
    assert ih.tree_state(rp.common, skip=SKIP) == before
