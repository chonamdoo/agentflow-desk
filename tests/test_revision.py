"""Mid-run revision guards (design §10.2 `revision`·§6 재평가형 `revision_cap`, R11 midrun r1 §5.1–§5.5, §20.2 PR 14).

A confirmed SPEC delta (``spec.delta_confirmed``) or a plan submitted while a
later node is active (``plan.validated{cause: revision}``) makes the active
run-scope invocation **stale**: it consumes that fact type and a newer valid
fact replaces what it bound at entry. ``continue`` then takes the loader's
pseudo-edge ``(node, stale(spec)) → spec`` or ``(node, stale(plan)) → plan``
as one ``edge.taken{key: stale(*), class: revision, revision: k, facts:
[trigger seqs], inputs{}}``. The re-entered spec node records
``spec.baselined{rev: k, cause: revision, from: <delta seq>,
artifact_digest}`` and emits ``baselined``; the re-entered plan node emits at
once when a ``plan.validated`` bound to its spec rev is newer than the plan
it was bound to (C2), else it asks for ``plan submit`` (C1). The handler
priority is ``stale > block > wait > emit``. Past ``policy.max_revisions``
the revision is not taken: ``blocked(revision_cap)`` with an
``approval_command`` while ``policy.max_revision_acks`` remain
(``continue --approve <token>`` → ``approval.revision_cap_ack`` → the
effective cap +1), without one after.

Fixture runs (``graph_helpers.Run``) hold the facts a real run would observe;
``af continue --run`` carries out what ``next()`` decides and ``af replay``
recomputes the ``edge.taken`` column. The cap guard drives a started run
(``af start --spec``) through the real recorders.
"""

from __future__ import annotations

import hashlib
import hmac
import json
import re
from pathlib import Path

import graph_helpers as gh
import ledger_fixture as lf
import start_helpers as sh

HOST = {"CLAUDECODE": "1"}
S1 = {"spec_id": "S1", "requirement": "adds a flag", "verifier": {"kind": "test", "target": "test_flag"}}
ARTIFACT = "a1" * 32


def _digest(n: int) -> str:
    return f"{n:02x}" * 32


def _delta(rev: int, n: int, *, spec_id: str = "S1", kind: str = "modified") -> list[dict]:
    """The observation of delta ``D<n>`` and its confirmation as rev ``rev``."""
    item = {"kind": kind, "spec_id": spec_id,
            "requirement_before": "adds a flag" if kind != "added" else None,
            "requirement_after": None if kind == "deleted" else f"adds a flag, version {n}",
            "verifier": {"kind": "test", "target": f"test_{spec_id.lower()}"}}
    observed = lf.rec("spec.observed", {"observation_seq": n, "artifact_digest": _digest(100 + n),
                                        "delta_digest": _digest(n), "items": [item], "secret_shaped": False})
    confirmed = lf.rec("spec.delta_confirmed", {
        "rev": rev, "supersedes_rev": rev - 1, "items": [item], "delta_digest": _digest(n),
        "artifact_digest": _digest(100 + n), "authorized_by": lf.AUTHORIZED, "recorded_by": lf.RECORDED,
    }, who=lf.actor("agent", host="claude", session_id="sess-1"))
    return [observed, confirmed]


def _pending(n: int) -> dict:
    """An observed, unconfirmed delta ``D<n>``."""
    return _delta(99, n, spec_id="S9", kind="added")[0]


def _seq(run: gh.Run, kind: str, index: int = -1) -> int:
    return [r["seq"] for r in run.records() if r["type"] == kind][index]


def _revisions(run: gh.Run) -> list[dict]:
    return [e for e in run.edges() if e["class"] == "revision"]


def _to_verify(run: gh.Run, sha: str, result: str | None = None) -> None:
    frm, to = run.active(), run.next_invocation()
    run.add(gh.tree(sha), lf.edge_taken(frm, "exited", "verify", to), *([gh.verify(sha, result)] if result else []))


def _reproduced(run: gh.Run) -> None:
    code, body = run.replay()
    assert code == 0 and body["verdict"] == "reproduced", body["edges"]


def test_confirmed_delta_takes_a_single_revision_edge_to_the_spec_node(af_bin, tmp_path: Path):
    """원장 #224 — 유지(revision 의사 엣지는 pin된 전개본의 엣지 — `next()`는 전개본 해석기 그대로, replay가 재현) — 설계 §10.2 `revision`·R11 §5.1(E4): `delta_confirmed` → `edge.taken{class: revision, to: spec}` 1건, `inputs`가 유발 fact를 결속, `spec.baselined{rev 2, cause: revision, from}`."""
    run = gh.Run(af_bin, gh.repo(af_bin, tmp_path), 1, gh.at_work())
    run.add(*_delta(2, 1))
    confirmed = _seq(run, "spec.delta_confirmed")
    assert run.decision() == {"decision": "render"}  # plan#2 asks for a plan bound to rev 2
    [rev] = _revisions(run)
    assert (rev["from_invocation"], rev["key"], rev["to_path"], rev["revision"]) == ("i3", "stale(spec)", "spec", 1)
    assert rev["facts"] == [confirmed] and rev["inputs"]["spec.delta_confirmed"] == confirmed
    assert "round" not in rev and "collector" not in rev
    baselines = [r for r in run.records() if r["type"] == "spec.baselined"]
    assert [b["payload"]["rev"] for b in baselines] == [1, 2]
    b2 = baselines[-1]["payload"]
    assert (b2["cause"], b2["from"], b2["artifact_digest"]) == ("revision", confirmed, _digest(101))
    assert b2["artifact_path"] == ".agent-flow/spec.md"
    assert [i["requirement"] for i in b2["items"]] == ["adds a flag, version 1"]
    after = run.edges()[-1]
    assert (after["from_invocation"], after["key"], after["to_path"], after["class"]) == (
        rev["to_invocation"], "baselined", "plan", "forward")
    assert after["inputs"]["spec.baselined"] == baselines[-1]["seq"]
    _reproduced(run)


def test_revision_edge_targets_the_pinned_spec_node_and_counts_fuel(af_bin, tmp_path: Path):
    """원장 #224 — 유지(pin된 전개본의 spec 노드로만 재진입) / #178 — 유지(재진입도 `graph_fuel` 안전망 안) — 설계 §10.2 fuel_bound·R11 §5.7: revision 진입은 invocation 1개를 쓰고 fuel이 없으면 밟지 않고 `blocked(graph_fuel)`."""
    repo = gh.repo(af_bin, tmp_path)
    # Three invocations so far (spec, plan, work): a fuel of 3 leaves no room.
    run = gh.Run(af_bin, repo, 1, [lf.run_created(), lf.policy_pinned(max_node_invocations=3), lf.bundle_pinned(),
                                   *lf.to_work(), lf.attempt_reserved("t1", 1)])
    run.add(*_delta(2, 1))
    assert run.decision() == {"decision": "blocked", "reason": "graph_fuel"}
    assert not _revisions(run)
    roomy = gh.Run(af_bin, repo, 2, [lf.run_created(), lf.policy_pinned(max_node_invocations=5), lf.bundle_pinned(),
                                     *lf.to_work(), lf.attempt_reserved("t1", 1)])
    roomy.add(*_delta(2, 1))
    assert roomy.decision() == {"decision": "render"}
    [rev] = _revisions(roomy)
    assert rev["to_path"] == "spec" and rev["to_invocation"] == "i4"
    roomy.add(lf.plan_validated(rev=2, spec_rev=2, cause="revision"))
    # spec#2 and plan#2 used the fuel: plan → work is the sixth invocation.
    assert roomy.decision() == {"decision": "blocked", "reason": "graph_fuel"}


def test_a_revision_fact_triggers_at_most_one_revision_edge(af_bin, tmp_path: Path):
    """원장 해당 없음 — R11 §5.1(I#3): 새 invocation의 `inputs`가 유발 fact 이상을 결속하므로 같은 `delta_confirmed`는 두 번째 revision을 만들지 않는다(반복 `continue`·하류 전진 뒤에도)."""
    run = gh.Run(af_bin, gh.repo(af_bin, tmp_path), 1, gh.at_work())
    run.add(*_delta(2, 1))
    run.decision()
    run.decision()
    run.add(lf.plan_validated(rev=2, spec_rev=2, cause="revision"))
    assert run.decision() == {"decision": "render"}  # work#2
    assert run.decision() == {"decision": "render"}
    _to_verify(run, lf.SHA_B, "green")
    assert run.decision() == {"decision": "review"}
    assert len(_revisions(run)) == 1
    _reproduced(run)


def test_producing_node_is_never_stale_on_its_own_output(af_bin, tmp_path: Path):
    """원장 해당 없음 — R11 §5.1(I#3·J M8): `spec`은 `spec.*`를, `plan`은 `plan.*`를 produce하므로 자기 산출 fact로 재진입하지 않는다 — plan#2가 낸 `plan.validated`는 plan을, spec#2가 낸 `spec.baselined`는 spec을 stale로 만들지 않는다."""
    run = gh.Run(af_bin, gh.repo(af_bin, tmp_path), 1, gh.at_work())
    run.add(*_delta(2, 1))
    run.decision()
    plan2 = run.active()
    run.add(lf.plan_validated(rev=2, spec_rev=2, cause="revision"))
    run.decision()
    keys = [(e["from_invocation"], e["key"]) for e in run.edges()]
    assert (plan2, "validated") in keys
    assert not [k for k in keys if k[0] == plan2 and k[1].startswith("stale(")]
    spec2 = _revisions(run)[0]["to_invocation"]
    assert [k for k in keys if k[0] == spec2] == [(spec2, "baselined")]
    # A delta confirmed while the spec node itself is active is consumed by it (no revision).
    fresh = gh.Run(af_bin, run.repo, 2, [lf.run_created(), lf.policy_pinned(), lf.bundle_pinned(),
                                         lf.node_entered("i1", "spec", "spec"), lf.spec_baselined(), *_delta(2, 1)])
    assert fresh.decision() == {"decision": "render"}
    assert not _revisions(fresh)
    assert [(e["from_invocation"], e["key"], e["to_path"]) for e in fresh.edges()] == [("i1", "baselined", "plan")]


def test_plan_submitted_before_reentry_is_consumed_by_the_reentered_plan_node(af_bin, tmp_path: Path):
    """원장 해당 없음 — R11 §5.1·§5.6 C2(J M8): `work` 활성 중 `af plan submit` → `plan.validated{rev 2, cause: revision, spec_rev 1}` → `continue`가 `stale(plan)` revision으로 plan에 들어가고 재진입한 plan#2가 그 rev를 소비해 즉시 emit(spec 미재진입, 새 attempt 회전)."""
    run = gh.Run(af_bin, gh.repo(af_bin, tmp_path), 1,
                 [*gh.at_work(), lf.cost_call("host-1", kind="host", status="incomplete", attempt=1)])
    plan = {"schema": 1, "spec_rev": 1, "tasks": [{"task_id": "t1", "title": "the work", "criteria": ["S1"],
                                                    "write_scope": ["src/**", "docs/**"]}]}
    submitted = gh.af(af_bin, run.repo, "plan", "submit", "-", "--run", run.run, stdin=json.dumps(plan))
    assert submitted.returncode == 0, submitted.stdout + submitted.stderr
    assert json.loads(submitted.stdout)["result"] == "validated"
    validated = [r for r in run.records() if r["type"] == "plan.validated"][-1]
    assert (validated["payload"]["rev"], validated["payload"]["cause"], validated["payload"]["spec_rev"]) == (
        2, "revision", 1)
    assert run.decision() == {"decision": "render"}
    [rev] = _revisions(run)
    assert (rev["from_invocation"], rev["key"], rev["to_path"], rev["revision"]) == ("i3", "stale(plan)", "plan", 1)
    assert rev["facts"] == [validated["seq"]]
    tail = run.edges()[-1]
    assert (tail["from_invocation"], tail["key"], tail["to_path"], tail["class"]) == (
        rev["to_invocation"], "validated", "work", "forward")
    assert tail["inputs"]["plan.validated"] == validated["seq"]
    assert not [e for e in run.edges() if e["to_path"] == "spec"]
    assert [r["payload"]["rev"] for r in run.records() if r["type"] == "spec.baselined"] == [1]
    # The re-entered work node is a new invocation with a new attempt (§5.5 stage 1).
    reserved = [r["payload"] for r in run.records() if r["type"] == "attempt.reserved"]
    assert [a["attempt"] for a in reserved] == [1, 2] and reserved[0]["nonce"] != reserved[1]["nonce"]
    hosts = [r["payload"] for r in run.records() if r["type"] == "cost.call" and r["payload"]["kind"] == "host"]
    assert [(c["attempt"], c["status"]) for c in hosts][-2:] == [(2, "incomplete"), (1, "unobserved")]
    _reproduced(run)


def test_plan_submit_at_the_spec_node_or_after_the_run_is_refused(af_bin, tmp_path: Path):
    """원장 해당 없음 — R11 §5.7(V21)·설계 §6 `plan submit`: 활성 노드가 spec이면(아직 plan이 없다) 제출은 기록 0·rc 2."""
    run = gh.Run(af_bin, gh.repo(af_bin, tmp_path), 1, [lf.run_created(), lf.policy_pinned(), lf.bundle_pinned(),
                                                       lf.node_entered("i1", "spec", "spec")])
    before = run.ledger.read_bytes()
    plan = {"schema": 1, "spec_rev": 1, "tasks": [{"task_id": "t1", "title": "w", "criteria": ["S1"],
                                                    "write_scope": ["src/**"]}]}
    result = gh.af(af_bin, run.repo, "plan", "submit", "-", "--run", run.run, stdin=json.dumps(plan))
    assert result.returncode == 2 and "plan node" in result.stderr
    assert run.ledger.read_bytes() == before


def test_revision_entry_into_a_collector_is_not_a_round_and_rounds_are_not_reset(af_bin, tmp_path: Path):
    """원장 #178 — 유지(revision 진입은 round 비산입, round 리셋 없음 — revision은 rework cap 우회가 아니다) / #406 — 유지 — 설계 §10.2 round·R11 §5.1(I#4)."""
    run = gh.Run(af_bin, gh.repo(af_bin, tmp_path), 1, gh.at_work())
    _to_verify(run, lf.SHA_B, "fail")
    assert run.decision() == {"decision": "render"}  # verify.fail → work, round 1
    run.add(*_delta(2, 1))
    run.decision()
    run.add(lf.plan_validated(rev=2, spec_rev=2, cause="revision"))
    assert run.decision() == {"decision": "render"}  # plan#2 → work (forward), not a round
    into_work = [(e["key"], e["class"], e.get("round")) for e in run.edges() if e["to_path"] == "work"]
    assert into_work == [("validated", "forward", None), ("fail", "rework", 1), ("validated", "forward", None)]
    for n, sha in enumerate((lf.SHA_C, "e" * 40), start=2):
        _to_verify(run, sha, "fail")
        assert run.decision() == {"decision": "render"}
        assert run.edges()[-1]["round"] == n  # counted from the run start, not from the revision
    _to_verify(run, "f" * 40, "fail")
    assert run.decision() == {"decision": "blocked", "reason": "rework_cap"}
    _reproduced(run)


def _review_unavailable(af_bin, repo: Path, n: int) -> gh.Run:
    run = gh.Run(af_bin, repo, n, gh.at_work())
    _to_verify(run, lf.SHA_B, "green")
    assert run.decision() == {"decision": "review"}
    run.add(gh.review(lf.SHA_B, "unavailable"), gh.review(lf.SHA_B, "unavailable", reviewer="fixture-b"))
    assert run.decision() == {"decision": "blocked", "reason": "review_unavailable"}
    return run


def test_handler_priority_is_stale_then_block_then_wait_then_emit(af_bin, tmp_path: Path):
    """원장 #87 — 유지(복구·재평가 순서가 ledger만으로 결정) — R11 §5.1 핸들러 우선순위 `stale > block > wait > emit`: 동시 조건 fixture 4종."""
    repo = gh.repo(af_bin, tmp_path)
    # stale > block: a review node blocked on unusable verdicts takes the revision.
    a = _review_unavailable(af_bin, repo, 1)
    a.add(*_delta(2, 1))
    assert a.decision() == {"decision": "render"}
    assert [(e["from_invocation"], e["key"]) for e in _revisions(a)] == [("i5", "stale(spec)")]
    # block > wait: the same block with a pending (unconfirmed) delta stays the block.
    b = _review_unavailable(af_bin, repo, 2)
    b.add(_pending(1))
    assert b.decision() == {"decision": "blocked", "reason": "review_unavailable"}
    # wait > emit: a green verify with a pending delta waits instead of advancing.
    c = gh.Run(af_bin, repo, 3, gh.at_work())
    _to_verify(c, lf.SHA_B, "green")
    c.add(_pending(1))
    assert c.decision() == {"decision": "wait", "on": "spec_delta_pending"}
    assert c.edges()[-1]["to_path"] == "verify"
    # stale > wait: a confirmed delta with a newer pending one still takes the revision;
    # the re-entered spec node records its baseline, then its forward edge waits.
    d = gh.Run(af_bin, repo, 4, gh.at_work())
    d.add(*_delta(2, 1), _pending(2))
    assert d.decision() == {"decision": "wait", "on": "spec_delta_pending"}
    assert len(_revisions(d)) == 1 and d.edges()[-1]["key"] == "stale(spec)"
    assert [r["payload"]["rev"] for r in d.records() if r["type"] == "spec.baselined"] == [1, 2]
    # emit: nothing else holds — the edge is taken.
    e = gh.Run(af_bin, repo, 5, gh.at_work())
    _to_verify(e, lf.SHA_B, "green")
    assert e.decision() == {"decision": "review"}
    for run in (a, b, c, d, e):
        _reproduced(run)


def test_revision_invalidates_downstream_adoptions_but_keeps_receipts(af_bin, tmp_path: Path):
    """원장 #3 — 유지(revision 재진입도 새 invocation — 이전 adoption 무효, receipt는 sha 결속 캐시로 남는다) — 설계 §9 G23·R11 §5.4: rev 2 뒤 하류 노드는 자기 창의 receipt만 채택하고, rev 1 증거는 rev 2 criterion을 충족하지 않으며, 옛 receipt·adoption 레코드는 ledger에 그대로 남는다."""
    run = gh.Run(af_bin, gh.repo(af_bin, tmp_path), 1, gh.at_work())
    _to_verify(run, lf.SHA_B, "green")
    assert run.decision() == {"decision": "review"}
    old_adopted = {r["payload"]["receipt_ref"] for r in run.records() if r["type"] == "node.adopted"}
    old_green = _seq(run, "evidence.verify")
    assert f"seq:{old_green}" in old_adopted
    run.add(gh.review(lf.SHA_B), gh.spec_met(lf.SHA_B))
    run.add(*_delta(2, 1))
    run.decision()
    assert _revisions(run)[0]["from_invocation"] == "i5"  # the review node was stale
    run.add(lf.plan_validated(rev=2, spec_rev=2, cause="revision"))
    assert run.decision() == {"decision": "render"}
    # The new work invocation does not exit on the tree the old one evidenced.
    assert run.decision() == {"decision": "render"}
    _to_verify(run, lf.SHA_C)
    run.cont()  # the fixture has no profile copy to run gates with
    assert run.replay()[1]["final"] == {"decision": "verify", "sha": lf.SHA_C, "stacks": ["default"]}
    run.add(gh.verify(lf.SHA_C, "green"))
    assert run.decision() == {"decision": "review"}
    run.add(gh.review(lf.SHA_C), gh.review(lf.SHA_C, reviewer="fixture-b"))
    # rev-1 evidence for S1 does not meet the rev-2 criterion: spec_check is unmet.
    run.add(gh.spec_met(lf.SHA_C, rev=1))
    run.decision()
    checked = [r["payload"] for r in run.records() if r["type"] == "spec.checked"]
    assert checked[-1] == {"result": "unmet", "missing": ["S1"]}
    adopted = [r["payload"] for r in run.records() if r["type"] == "node.adopted"]
    assert all(a["sha"] == lf.SHA_C for a in adopted[len(old_adopted):])
    # The receipts and adoptions of the superseded round stay (append-only cache).
    assert any(r["type"] == "evidence.verify" and r["payload"]["sha"] == lf.SHA_B for r in run.records())
    assert old_adopted <= {a["receipt_ref"] for a in adopted}
    _reproduced(run)


def test_two_deltas_in_sequence_bump_rev_twice_and_bind_latest(af_bin, tmp_path: Path):
    """원장 해당 없음 — R11 §6.1(INV-6): 연속 delta 2건 → rev 2·3, revision 2회(`revision: 1, 2`), 새 invocation의 `inputs.spec`은 최신 rev, `supersedes_rev` 체인 1→2→3, plan은 최신 spec rev에만 결속."""
    run = gh.Run(af_bin, gh.repo(af_bin, tmp_path), 1, gh.at_work())
    run.add(*_delta(2, 1))
    run.decision()
    run.add(lf.plan_validated(rev=2, spec_rev=2, cause="revision"))
    assert run.decision() == {"decision": "render"}
    run.add(*_delta(3, 2))
    third = _seq(run, "spec.delta_confirmed")
    assert run.decision() == {"decision": "render"}
    # A plan bound to the superseded rev 2 is not consumed by plan#3.
    run.add(lf.plan_validated(rev=3, spec_rev=2, cause="revision"))
    assert run.decision() == {"decision": "render"}
    assert run.edges()[-1]["to_path"] == "plan"
    run.add(lf.plan_validated(rev=4, spec_rev=3, cause="revision"))
    assert run.decision() == {"decision": "render"}
    revs = _revisions(run)
    assert [(e["revision"], e["to_path"]) for e in revs] == [(1, "spec"), (2, "spec")]
    assert revs[1]["inputs"]["spec.delta_confirmed"] == third
    chain = [(r["payload"]["supersedes_rev"], r["payload"]["rev"]) for r in run.records()
             if r["type"] == "spec.delta_confirmed"]
    assert chain == [(1, 2), (2, 3)]
    baselined = [r["payload"] for r in run.records() if r["type"] == "spec.baselined"]
    assert [(b["rev"], b["cause"]) for b in baselined] == [(1, "initial"), (2, "revision"), (3, "revision")]
    assert baselined[-1]["from"] == third
    last = run.edges()[-1]
    assert (last["key"], last["to_path"]) == ("validated", "work")
    assert last["inputs"]["plan.validated"] == _seq(run, "plan.validated")
    _reproduced(run)


# --- revision_cap with the real recorders ---------------------------------------------------

PY = {"pyproject.toml": "[project]\nname = \"x\"\n"}
SPEC = "- S1: adds a --flag option (verify: test test_flag)\n"


class _Started:
    def __init__(self, af_bin: Path, tmp_path: Path):
        self.rp = sh.setup(af_bin, tmp_path, files=PY)
        self.body, _ = sh.ok_start(self.rp, "--spec", str(sh.write(tmp_path / "spec-in.md", SPEC)))
        self.run, self.ws = self.body["run"], self.body["ws"]["name"]
        self.path = sh.ws_of(self.body)
        self.ids = ["S1"]
        sh.to_work(self.rp, self.run, sh.plan_body(("S1",)), ws=self.path, extra_env=HOST)

    def cont(self, *args: str):
        return sh.af(self.rp, "continue", "--worktree", self.ws, *args, cwd=self.path, extra_env=HOST)

    def ledger(self) -> bytes:
        return sh.ledger_path(self.rp, self.run).read_bytes()

    def revise(self) -> dict:
        """One user change: edit spec.md, `continue` (pending), confirm; returns the next `continue`."""
        n = len(self.ids) + 1
        self.ids.append(f"S{n}")
        artifact = self.path / sh.SPEC_PATH
        artifact.write_text(artifact.read_text(encoding="utf-8") + f"- S{n}: logs case {n} (verify: test test_{n})\n",
                            encoding="utf-8")
        # At `work` the session keeps working while the delta is pending
        # (only forward edges wait): the observation is in the ledger.
        assert sh.report(self.cont())["decision"] == {"decision": "render"}
        digest = sh.of_type(self.rp, self.run, "spec.observed")[-1]["payload"]["delta_digest"]
        rev = 1 + len(sh.of_type(self.rp, self.run, "spec.delta_confirmed"))
        confirmed = sh.af(self.rp, "spec", "confirm", "--worktree", self.ws, "--spec-rev", str(rev),
                          "--delta", digest, cwd=self.path, extra_env=HOST)
        assert confirmed.returncode == 0, confirmed.stdout + confirmed.stderr
        return {"rev": rev + 1, "digest": digest, "result": self.cont()}

    def replan(self, rev: int) -> None:
        submitted = sh.submit_plan(self.rp, self.run, sh.plan_body(tuple(self.ids), spec_rev=rev),
                                   extra_env=HOST, name=f"plan-{rev}.json")
        assert submitted.returncode == 0, submitted.stdout + submitted.stderr
        assert sh.report(self.cont())["decision"] == {"decision": "render"}


def _secret(st: _Started) -> bytes:
    return (lf.run_dir(st.rp.common, st.run) / "secret").read_bytes()


def _token(st: _Started, count: int, digest: str) -> str:
    message = lf.canonical(["revision_cap_ack", st.run, count, digest])
    return hmac.new(_secret(st), message, hashlib.sha256).hexdigest()


def test_revision_cap_is_blocked_and_resolved_only_by_user_ack_until_acks_run_out(af_bin, tmp_path: Path):
    """원장 #178 — 유지(revision 상한 도달은 차단 — 사람 결정 횟수라 ack형 재평가, ack 소진 뒤는 상한 계열) / #87 — 유지(복구 명령은 `revision_cap`에서도 통과) / #291 — 유지(token은 `approval_command`에만) — 설계 §10.2 `revision` 상한·§6 재평가형(R11 D-R3)."""
    st = _Started(af_bin, tmp_path)
    for _ in range(3):  # policy.max_revisions: 3
        step = st.revise()
        assert sh.report(step["result"])["decision"] == {"decision": "render"}
        st.replan(step["rev"])
    fourth = st.revise()
    blocked = fourth["result"]
    assert blocked.returncode == 2
    assert sh.report(blocked)["decision"] == {"decision": "blocked", "reason": "revision_cap"}
    status = sh.status_json(blocked)
    assert status["status"] == "blocked" and status["reason"] == "revision_cap"
    assert status["next_command"] == f"af status --worktree {st.ws}"
    token = _token(st, 3, fourth["digest"])
    assert status["approval_command"] == f"af continue --worktree {st.ws} --approve {token}"
    assert token not in status["next_command"] and token not in (status["detail"] or "")
    # Recovery commands pass; a blocked `continue` repeated records nothing new.
    ledger = st.ledger()
    shown = sh.af(st.rp, "status", "--worktree", st.ws, cwd=st.path, extra_env=HOST)
    assert shown.returncode == 0 and sh.status_json(shown)["approval_command"] == status["approval_command"]
    assert st.cont().returncode == 2 and st.ledger() == ledger
    # Bound to (run, count, delta digest): another run's token is refused.
    forged = hmac.new(_secret(st), lf.canonical(["revision_cap_ack", lf.run_id(9), 3, fourth["digest"]]),
                      hashlib.sha256).hexdigest()
    assert st.cont("--approve", forged).returncode == 2 and st.ledger() == ledger
    # A CI principal cannot ack; nothing is recorded.
    ci = sh.af(st.rp, "continue", "--worktree", st.ws, "--approve", token, cwd=st.path, extra_env={"CI": "true"})
    assert ci.returncode == 2 and st.ledger() == ledger
    acked = st.cont("--approve", token)
    assert acked.returncode == 0, acked.stdout + acked.stderr
    [ack] = [r["payload"] for r in sh.of_type(st.rp, st.run, "approval.revision_cap_ack")]
    assert (ack["revision_count"], ack["delta_digest"]) == (3, fourth["digest"])
    assert ack["authorized_by"]["kind"] == "human" and ack["recorded_by"]["kind"] == "agent"
    assert sh.report(acked)["decision"] == {"decision": "render"}
    st.replan(fourth["rev"])
    fifth = st.revise()
    assert sh.report(fifth["result"])["decision"] == {"decision": "blocked", "reason": "revision_cap"}
    # The token of the first cap does not approve the second one.
    ledger = st.ledger()
    assert st.cont("--approve", token).returncode == 2 and st.ledger() == ledger
    assert st.cont("--approve", _token(st, 4, fifth["digest"])).returncode == 0
    st.replan(fifth["rev"])
    sixth = st.revise()
    exhausted = sixth["result"]
    assert sh.report(exhausted)["decision"] == {"decision": "blocked", "reason": "revision_cap"}
    assert sh.status_json(exhausted)["approval_command"] is None  # max_revision_acks: 2 used up
    ledger = st.ledger()
    assert st.cont("--approve", _token(st, 5, sixth["digest"])).returncode == 2 and st.ledger() == ledger
    revisions = [r["payload"]["revision"] for r in sh.of_type(st.rp, st.run, "edge.taken")
                 if r["payload"]["class"] == "revision"]
    assert revisions == [1, 2, 3, 4, 5]
    # Past the acks the run is abort-only (§6 상한 계열): abort passes and ends it.
    aborted = sh.af(st.rp, "abort", "--run", st.run, extra_env=HOST)
    assert aborted.returncode == 0, aborted.stdout + aborted.stderr


def test_recovery_matrix_revision_cap_row(af_bin, tmp_path: Path):
    """원장 #87 — 유지 — 설계 §6 해소 규칙 표·§14.1 recovery matrix `revision_cap` 행(INV-9): ack 잔여 시 재평가형(resume-closed — `continue --approve`로 같은 run 전진, attempt·round 비소비), 소진 뒤 상한 계열(abort-only); 어느 쪽도 `.agent-flow/`·runtime root를 사람이 고치는 단계 없음, pending `wait`는 상한을 소비하지 않음."""
    run = gh.Run(af_bin, gh.repo(af_bin, tmp_path), 1,
                 [lf.run_created(), lf.policy_pinned(max_revisions=1, max_revision_acks=1), lf.bundle_pinned(),
                  *lf.to_work(), lf.attempt_reserved("t1", 1)])
    run.add(_pending(7))
    for _ in range(3):  # a pending delta consumes neither a revision nor an attempt
        assert run.decision() == {"decision": "render"}
    assert not _revisions(run) and len([r for r in run.records() if r["type"] == "attempt.reserved"]) == 1
    run.add(*_delta(2, 7, spec_id="S9", kind="added")[1:])
    assert run.decision() == {"decision": "render"}
    run.add(lf.plan_validated(rev=2, spec_rev=2, cause="revision"))
    assert run.decision() == {"decision": "render"}
    run.add(*_delta(3, 8))
    assert run.decision() == {"decision": "blocked", "reason": "revision_cap"}
    attempts = [r for r in run.records() if r["type"] == "attempt.reserved"]
    message = lf.canonical(["revision_cap_ack", run.run, 1, _digest(8)])
    token = hmac.new(gh.SECRET, message, hashlib.sha256).hexdigest()
    acked = gh.af(af_bin, run.repo, "continue", "--run", run.run, "--approve", token, extra=HOST)
    assert acked.returncode == 0, acked.stdout + acked.stderr
    assert [r for r in run.records() if r["type"] == "attempt.reserved"] == attempts  # not consumed
    run.add(lf.plan_validated(rev=3, spec_rev=3, cause="revision"))
    assert run.decision() == {"decision": "render"}
    run.add(*_delta(4, 9))
    assert run.decision() == {"decision": "blocked", "reason": "revision_cap"}
    message = lf.canonical(["revision_cap_ack", run.run, 2, _digest(9)])
    again = gh.af(af_bin, run.repo, "continue", "--run", run.run, "--approve",
                  hmac.new(gh.SECRET, message, hashlib.sha256).hexdigest(), extra=HOST)
    assert again.returncode == 2  # acks used up: the cap is final
    assert run.decision() == {"decision": "blocked", "reason": "revision_cap"}
    blocked = [r["payload"] for r in run.records() if r["type"] == "run.blocked"]
    assert blocked[-1] == {"reason": "revision_cap"}
    _reproduced(run)


def test_approval_token_from_a_previous_invocation_is_refused(af_bin, tmp_path: Path):
    """원장 #216 — 유지(승인·attempt token은 발급된 invocation·표시 대상에만 결속) — composition-graph §3.4·R11 §6.1(I#5): revision 뒤 옛 attempt token은 `render`에서 거부(빈 출력), 새 attempt token은 통과; 다른 run의 token도 거부."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, gh.at_work())
    assert run.decision() == {"decision": "render"}
    old = run.token()
    assert run.render(old).stdout
    run.add(*_delta(2, 1))
    run.decision()
    run.add(lf.plan_validated(rev=2, spec_rev=2, cause="revision"))
    assert run.decision() == {"decision": "render"}  # work#2 with attempt 2
    new = run.token()
    assert new != old
    stale = run.render(old)
    assert stale.returncode == 0 and stale.stdout == ""
    fresh = run.render(new)
    assert fresh.returncode == 0 and fresh.stdout
    # A token issued to another task of the run (or forged) is refused the same way.
    assert run.render(new, task="t2").stdout == ""
    assert run.render("0" * 64).stdout == ""
