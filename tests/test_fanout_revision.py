"""Revisions during fan-out (`parallel@1`, `orchestrate@1`): INV-4 while a branch worker still runs.

Design §4.3 INV-4: one task has at most one running attempt, and before a new attempt starts the previous token
is revoked and the controller-spawned process is confirmed stopped. A branch generation of a fan-out is such a
process; the confirmation is the stop receipt of its original supervisor (`managed.stopped{quiescent: true}`,
proposal parallel-fanout §3.7). A revision taken while a branch generation runs — a plan submitted during the
fan-out (R11 C2, `stale(plan)`) or a person-confirmed SPEC delta (`spec.delta_confirmed`, `stale(spec)`) — gives
the next fan_out invocation a new instance of the same task id. Its new attempt must not be reserved while the
earlier generation of that task still runs.

Each guard holds the first generation of branch ``t1`` in a running state (the scripted worker waits for a file
the test writes into its checkout), drives the revision and every step the run offers next, and after each step
asserts the invariant directly: while that worker process is alive, the ledger has no newer ``attempt.reserved``
of ``t1`` (so no token of a newer attempt exists) and no launch of one. The total worker spawns stay within the
bound of proposal orchestrate-mode §3 (``(1 + max_plan_revs) × max_tasks × (1 + review_rounds_max) ×
(1 + max_attempts)``; `parallel@1` has the same plan collector rounds).

Fixtures as in ``test_parallel``/``test_orchestrate``: the pinned ``codex`` is the scripted worker as a managed
worker and the fixture reviewer otherwise; this test acts as the host session (SPEC edits, ``af`` commands in the
integration workspace). No model is called. The tests stop no process: the held worker is released through its
file, and every supervisor a test started with ``Popen`` is waited for.

Read here: the ledger, ``continue``/``status``/``run-tasks``/``plan submit``/``spec confirm`` reports, ``/proc``
for the held worker. Nothing here imports the implementation.
"""

from __future__ import annotations

import json
import subprocess
from pathlib import Path

import install_helpers as ih
import start_helpers as sh
import test_orchestrate as to
import test_parallel as tp

HOST = {"CLAUDECODE": "1"}

# Branch t1's first generation runs until the test releases it (or 180 s pass); every other one works at once.
HOLD = '''
if TASK == "t1" and ATTEMPT == 1:
    Path("held").write_text(str(os.getpid()))
    deadline = time.monotonic() + 180
    while not Path("release").exists() and time.monotonic() < deadline:
        time.sleep(0.05)
own()
finish()
'''


def alive(pid: int) -> bool:
    """The process runs (not gone, not a zombie waiting to be reaped)."""
    try:
        status = Path(f"/proc/{pid}/status").read_text()
    except (FileNotFoundError, ProcessLookupError):
        return False
    state = next((line.split()[1] for line in status.splitlines() if line.startswith("State:")), "X")
    return state not in ("Z", "X")


class Held:
    """Branch ``t1``'s first generation, held running in its checkout."""

    def __init__(self, rp, body, supervisor: subprocess.Popen):
        self.rp, self.body, self.supervisor = rp, body, supervisor
        self.checkout = Path(tp.allocation(rp, body, "t1")["path"])
        held = self.checkout / "held"
        self.pid = int(tp.wait(lambda: held.read_text() if held.exists() else None))
        self.steps: list[str] = []

    def check(self, step: str) -> None:
        """INV-4 while the held worker runs: no newer attempt of t1 is reserved (no newer token) or launched."""
        self.steps.append(step)
        assert alive(self.pid), f"{step}: the held worker is not running"
        rows = tp.records(self.rp, self.body)
        assert alive(self.pid), f"{step}: the held worker stopped while the ledger was read"
        newer = [(r["seq"], r["type"], r.get("attempt")) for r in rows
                 if r.get("task") == "t1" and (r.get("attempt") or 0) > 1
                 and r["type"] in ("attempt.reserved", "managed.allocated", "managed.started", "worker.started")]
        assert not newer, f"{step}: a new attempt of t1 while its attempt 1 still runs (INV-4): {newer}"
        reserved = [r["payload"]["attempt"] for r in rows
                    if r["type"] == "attempt.reserved" and r["payload"]["task"] == "t1"]
        assert reserved[-1] == 1, f"{step}: the latest token of t1 is not the running attempt's: {reserved}"

    def release(self) -> tuple[int, str, str]:
        (self.checkout / "release").write_text("go\n")
        return tp.done_with(self.supervisor, 120)

    def stopped_seq(self) -> int:
        """The seq of the stop receipt of t1's attempt 1 (its original supervisor's, quiescent)."""
        stops = [r for r in tp.of_task(self.rp, self.body, "managed.stopped", "t1") if r["attempt"] == 1]
        assert len(stops) == 1 and stops[0]["payload"]["quiescent"], stops
        return stops[0]["seq"]


def held_fan_out(rp, body) -> Held:
    """t1's first generation launched and held; t2's first generation run to its end."""
    supervisor = tp.launch(rp, body, "t1")
    try:
        rc, out, err = tp.done_with(tp.launch(rp, body, "t2"))
        assert rc == 0, out + err
        return Held(rp, body, supervisor)
    except BaseException:
        checkout = Path(tp.allocation(rp, body, "t1")["path"])
        (checkout / "release").write_text("go\n")
        tp.done_with(supervisor, 120)
        raise


def finish(held: Held) -> None:
    """Release the held worker (if a test failed early) and wait for its supervisor."""
    if held.supervisor.poll() is None:
        (held.checkout / "release").write_text("go\n")
        held.supervisor.communicate(timeout=120)


def spawn_bound(rp, body) -> int:
    """Proposal orchestrate-mode §3 with the run's pinned policy (both graphs pin `max_tasks: 2`)."""
    p = tp.records(rp, body, "policy.pinned")[0]["payload"]
    return (1 + p["max_plan_revs"]) * 2 * (1 + p["review_rounds_max"]) * (1 + p["max_attempts"])


def spawns(rp, body, task: str | None = None) -> int:
    return len([r for r in tp.records(rp, body, "worker.started") if task is None or r.get("task") == task])


def revisions(rp, body) -> list[dict]:
    return [r["payload"] for r in tp.records(rp, body, "edge.taken") if r["payload"]["class"] == "revision"]


def edit_spec(rp, body, old: str, new: str) -> None:
    """The agent writes the user's change into the SPEC artifact of the integration workspace (R11 §4.1)."""
    spec = sh.ws_of(body) / sh.SPEC_PATH
    text = spec.read_text()
    assert old in text
    spec.write_text(text.replace(old, new))


def confirm(rp, body) -> subprocess.CompletedProcess[str]:
    """`af spec confirm` of the latest observed delta, from the integration workspace (R11 §4.1)."""
    digest = sh.of_type(rp, body["run"], "spec.observed")[-1]["payload"]["delta_digest"]
    assert digest
    return sh.af(rp, "spec", "confirm", "--worktree", body["ws"]["name"], "--spec-rev", "1", "--delta", digest,
                 cwd=sh.ws_of(body), extra_env=HOST)


def deferred_detail(result: subprocess.CompletedProcess[str]) -> str:
    """The `status_json.detail` of a `continue` report."""
    status = sh.status_json(result)
    assert status is not None, result.stdout
    return status["detail"] or ""


# --- R1: a plan revision during fan-out (`parallel@1`) ------------------------------------------------------

def test_r1_a_plan_revision_during_fan_out_waits_for_the_running_generation_before_a_new_attempt(af_bin: Path,
                                                                                               tmp_path: Path):
    """설계 §4.3 INV-4·R11 §5.1(C2)·§5.5·제안 parallel-fanout §3.7 — `parallel@1`에서 가지 t1의 첫 generation이 도는 동안
    낸 plan(rev 2)은 revision으로 받아지고(`plan.validated{cause: revision}`) `continue`가 `stale(plan)` revision 엣지를
    밟는다. 그러나 새 fan_out의 t1 인스턴스는 그 worker가 도는 동안 새 attempt를 예약하지 않는다(새 token 없음, launch
    거부): t1의 회전은 옛 generation의 stop receipt까지 미뤄지고 run은 그것을 `status_json.detail`로 보인다. 옛
    generation이 멈춘 뒤에만 t1 attempt 2가 예약되고 run은 rev 2로 done까지 간다. t2(이미 멈춘 generation)는 기다리지
    않는다. worker spawn 총수는 §3 상한 안이다."""
    rp, body = tp.setup(af_bin, tmp_path, worker=HOLD)
    tp.to_spawn(rp, body)
    held = held_fan_out(rp, body)
    try:
        held.check("t2 ran")
        sh.cont(rp, body["run"])
        held.check("continue: t2 verified")
        assert [r["task"] for r in tp.records(rp, body, "task.evidenced")] == ["t2"]

        revised = [{**tp.TWO[0], "write_scope": ["src/a/**", "docs/a/**"]}, dict(tp.TWO[1])]
        submitted = sh.submit_plan(rp, body["run"], tp.plan(revised), name="revised-plan.json")
        held.check("plan submit")
        assert submitted.returncode == 0, submitted.stdout + submitted.stderr
        assert [(p["payload"]["rev"], p["payload"]["cause"]) for p in tp.records(rp, body, "plan.validated")] == [
            (1, "initial"), (2, "revision")]

        revision = sh.cont(rp, body["run"])
        held.check("continue: the revision")
        assert [(e["key"], e["to_path"]) for e in revisions(rp, body)] == [("stale(plan)", "plan")]
        assert tp.decision(revision) == {"decision": "spawn"}, revision.stdout + revision.stderr
        assert [r["payload"]["attempt"] for r in tp.of_task(rp, body, "attempt.reserved", "t2")] == [1, 2]

        rc, out, err = tp.done_with(tp.launch(rp, body, "t1"), 60)
        held.check("run-tasks --task t1")
        assert rc == 2, out + err
        rc, out, err = tp.done_with(tp.launch(rp, body))
        held.check("run-tasks (the scheduler)")
        assert rc == 0, out + err
        waiting = sh.cont(rp, body["run"])
        held.check("continue: t2's new attempt verified")
        assert tp.decision(waiting) == {"decision": "blocked", "reason": "unknown_unresolved"}, waiting.stdout
        detail = deferred_detail(waiting)
        assert "t1" in detail and "attempt 1" in detail and "stop" in detail, detail
        assert not tp.records(rp, body, "fan_out.joined")

        rc, out, err = held.release()
        assert not alive(held.pid)
        stopped = held.stopped_seq()
        assert not tp.of_task(rp, body, "task.published", "t1")  # the old generation's work is not adopted
        resumed = sh.cont(rp, body["run"])
        assert tp.decision(resumed) == {"decision": "spawn"}, resumed.stdout + resumed.stderr
        reserved = tp.of_task(rp, body, "attempt.reserved", "t1")
        assert [r["payload"]["attempt"] for r in reserved] == [1, 2]
        assert reserved[1]["seq"] > stopped, (reserved[1]["seq"], stopped)
        rc, out, err = tp.done_with(tp.launch(rp, body, "t1"))
        assert rc == 0, out + err
        finished = sh.cont(rp, body["run"])
        assert tp.decision(finished) == {"decision": "done"}, finished.stdout + finished.stderr
        assert tp.allocation(rp, body, "t1", 2)["path"] != str(held.checkout)
        assert [m["task"] for m in tp.records(rp, body, "integration.merged")] == ["t1", "t2"]
        assert (spawns(rp, body, "t1"), spawns(rp, body, "t2")) == (2, 2)
        assert spawns(rp, body) <= spawn_bound(rp, body)
        tp.evidenced_only_from_receipts(rp, body)
    finally:
        finish(held)


# --- R2: a confirmed SPEC revision during fan-out (`parallel@1`) ---------------------------------------------

def stop_before(rp, body, task: str) -> None:
    """INV-4 across a cancel: every newer attempt of `task` is reserved after the stop receipt of its attempt 1."""
    stops = [r["seq"] for r in tp.of_task(rp, body, "managed.stopped", task) if r["attempt"] == 1]
    newer = [r["seq"] for r in tp.of_task(rp, body, "attempt.reserved", task) if r["payload"]["attempt"] > 1]
    assert not newer or (stops and min(newer) > stops[0]), (newer, stops)


def test_r2_a_confirmed_spec_revision_during_fan_out_never_starts_a_new_attempt_beside_the_running_one(
        af_bin: Path, tmp_path: Path):
    """설계 §4.3 INV-4·R11 §4.1·§5.1·§5.5·제안 parallel-fanout §3.7·§10.3 결정 2·4 — `parallel@1`에서 가지 t1의 첫 generation이
    도는 동안 사용자가 t1의 기준을 바꾸는 SPEC 변경을 확인한다(에이전트가 int ws의 spec artifact를 고치고 `continue`가 관측,
    `spec confirm`이 `spec.delta_confirmed{rev 2}` 기록). 편집은 `int_moved`가 아니라 대기이고, `continue`는 `stale(spec)`
    revision(spec rev 2 → 제어기 SPEC commit → plan 노드)을 밟고, rev 2에 묶인 plan이 다음 fan_out을 연다. 그 fan_out은 바뀐
    t1의 도는 attempt를 취소한다. 그 worker가 도는 동안의 모든 걸음 — `continue`, plan 제출, launch — 에서 t1의 새 attempt
    예약·token·launch는 없고, t1 attempt 2는 그 stop receipt 뒤에만 예약된다. 바뀌지 않은 t2는 다시 돌지 않는다. run은 spec
    rev 2로 done이고 worker spawn 총수는 상한 안이다."""
    rp, body = tp.setup(af_bin, tmp_path, worker=HOLD)
    tp.to_spawn(rp, body)
    held = held_fan_out(rp, body)
    try:
        sh.cont(rp, body["run"], extra_env=HOST)
        held.check("continue: t2 verified")

        edit_spec(rp, body, "task one adds its file under src/a", "task one adds its file under src/a, twice")
        pending = sh.cont(rp, body["run"], extra_env=HOST)
        held.check("continue: the delta observed")
        assert tp.decision(pending) == {"decision": "wait", "on": "spec_delta_pending"}, pending.stdout
        confirmed = confirm(rp, body)
        held.check("spec confirm")
        assert confirmed.returncode == 0, confirmed.stdout + confirmed.stderr
        sh.cont(rp, body["run"], extra_env=HOST)
        held.check("continue: the revision")
        assert [(e["key"], e["to_path"]) for e in revisions(rp, body)] == [("stale(spec)", "spec")]
        assert [b["payload"]["rev"] for b in tp.records(rp, body, "spec.baselined")] == [1, 2]

        replanned = sh.submit_plan(rp, body["run"], {**tp.plan(), "spec_rev": 2}, extra_env=HOST,
                                   name="revised-plan.json")
        held.check("plan submit (spec rev 2)")
        assert replanned.returncode == 0, replanned.stdout + replanned.stderr
        fanned = sh.cont(rp, body["run"], extra_env=HOST)
        stop_before(rp, body, "t1")
        assert [(c["payload"]["task"], c["payload"]["attempt"]) for c in tp.records(rp, body, "attempt.cancelled")] \
            == [("t1", 1)], fanned.stdout + fanned.stderr
        rc, out, err = tp.done_with(held.supervisor, 120)
        assert not alive(held.pid)
        stopped = held.stopped_seq()
        stop_before(rp, body, "t1")
        assert not tp.of_task(rp, body, "task.published", "t1")  # the cancelled generation's work is not adopted
        after = sh.cont(rp, body["run"], extra_env=HOST)
        assert tp.decision(after) == {"decision": "spawn"}, after.stdout + after.stderr
        reserved = tp.of_task(rp, body, "attempt.reserved", "t1")
        assert [r["payload"]["attempt"] for r in reserved] == [1, 2]
        assert reserved[1]["seq"] > stopped, (reserved[1]["seq"], stopped)
        assert [c["payload"]["rev"] for c in tp.records(rp, body, "spec.delta_confirmed")] == [2]
        rc, out, err = tp.done_with(tp.launch(rp, body, "t1"))
        assert rc == 0, out + err
        finished = sh.cont(rp, body["run"], extra_env=HOST)
        assert tp.decision(finished) == {"decision": "done"}, finished.stdout + finished.stderr
        assert (spawns(rp, body, "t1"), spawns(rp, body, "t2")) == (2, 1)
        assert spawns(rp, body) <= spawn_bound(rp, body)
        tp.evidenced_only_from_receipts(rp, body)
    finally:
        finish(held)


# --- R3: the same SPEC revision in `orchestrate@1` -----------------------------------------------------------

def test_r3_a_confirmed_spec_revision_during_orchestrate_fan_out_never_starts_a_new_attempt_beside_the_running_one(
        af_bin: Path, tmp_path: Path):
    """설계 §4.3 INV-4·R11 §4.1·§5.1·제안 orchestrate-mode §3·§10·§10.3 — `orchestrate@1`에서 조각 t1의 첫 generation이 도는
    동안 사용자가 SPEC 변경을 확인하면 `continue`는 `stale(spec)` revision(spec rev 2 → 제어기 SPEC commit → survey)을 밟는다.
    survey는 stop receipt가 없는 조각에 막히고, 그동안 오케스트레이터 세션이 할 수 있는 걸음 — `continue`, plan 제출(plan
    노드가 아니면 거부·기록 0), launch — 어디에서도 t1의 새 attempt 예약·token·launch는 없다. t1이 멈추면 survey → findings →
    plan rev 2로 가고, t1의 새 예약은 그 stop receipt 뒤다. 확인된 revision은 기록에 남고(spec rev 2) run은 done이며 worker
    spawn 총수는 상한 안이다."""
    rp, body = to.setup(af_bin, tmp_path, worker=HOLD)
    to.to_spawn(rp, body, to.SCREENS, to.FROZEN)
    held = held_fan_out(rp, body)
    try:
        sh.cont(rp, body["run"], extra_env=HOST)
        held.check("continue: t2 verified")

        edit_spec(rp, body, "the first slice's screen works", "the first slice's screen works offline")
        sh.cont(rp, body["run"], extra_env=HOST)
        held.check("continue: the delta observed")
        confirmed = confirm(rp, body)
        held.check("spec confirm")
        assert confirmed.returncode == 0, confirmed.stdout + confirmed.stderr
        sh.cont(rp, body["run"], extra_env=HOST)
        held.check("continue: the revision")
        assert [(e["key"], e["to_path"]) for e in revisions(rp, body)] == [("stale(spec)", "spec")]
        assert [b["payload"]["rev"] for b in tp.records(rp, body, "spec.baselined")] == [1, 2]

        sh.cont(rp, body["run"], extra_env=HOST)
        held.check("continue: the survey waits for the running slice")
        before = [r["type"] for r in tp.records(rp, body)]
        replanned = sh.submit_plan(rp, body["run"], {**to.plan(to.SCREENS, to.FROZEN), "spec_rev": 2},
                                   extra_env=HOST, name="revised-plan.json")
        held.check("plan submit (spec rev 2)")
        assert replanned.returncode == 2 and [r["type"] for r in tp.records(rp, body)] == before, replanned.stderr
        rc, out, err = tp.done_with(tp.launch(rp, body, "t1"), 60)
        held.check("run-tasks --task t1")
        assert rc == 2, out + err
        rc, out, err = tp.done_with(tp.launch(rp, body), 60)
        held.check("run-tasks (the scheduler)")
        sh.cont(rp, body["run"], extra_env=HOST)
        held.check("continue: the branches the run may launch have run")

        held.release()
        assert not alive(held.pid)
        stopped = held.stopped_seq()
        sh.cont(rp, body["run"], extra_env=HOST)
        to.commit_survey(rp, body, {".agent-flow/findings.md": to.REPORT + "\nRevised for spec rev 2.\n"})
        handoff = json.loads((sh.ws_of(body) / ".agent-flow-scratch" / "handoff.json").read_text())
        handoff["binding"]["spec_rev"] = 2
        handoff["binding"]["plan_rev"] = 1
        (sh.ws_of(body) / ".agent-flow-scratch" / "handoff.json").write_text(json.dumps(handoff))
        surveyed = sh.cont(rp, body["run"], extra_env=HOST)
        assert tp.decision(surveyed) == {"decision": "render"}, surveyed.stdout + surveyed.stderr
        replanned = sh.submit_plan(rp, body["run"], {**to.plan(to.SCREENS, to.FROZEN), "spec_rev": 2},
                                   extra_env=HOST, name="revised-plan-2.json")
        assert replanned.returncode == 0, replanned.stdout + replanned.stderr
        result = sh.cont(rp, body["run"], extra_env=HOST)
        for _ in range(4):
            if tp.decision(result) != {"decision": "spawn"}:
                break
            rc, out, err = tp.done_with(tp.launch(rp, body))
            assert rc == 0, out + err
            result = sh.cont(rp, body["run"], extra_env=HOST)
        assert tp.decision(result) == {"decision": "done"}, result.stdout + result.stderr
        later = [r for r in tp.of_task(rp, body, "attempt.reserved", "t1") if r["payload"]["attempt"] > 1]
        assert later and all(r["seq"] > stopped for r in later), (later, stopped)
        assert [c["payload"]["rev"] for c in tp.records(rp, body, "spec.delta_confirmed")] == [2]
        assert spawns(rp, body, "t1") == 2 and spawns(rp, body, "t2") == 1
        assert spawns(rp, body) <= spawn_bound(rp, body)
    finally:
        finish(held)
