"""A confirmed SPEC revision during a fan-out run (`parallel@1`, `orchestrate@1`): the run takes it and carries on
under the new SPEC (proposal parallel-fanout §10.3: observations F1–F10, decisions 1–5, the transition table).

    pending window  the host session edits the SPEC artifact in the integration workspace; `continue` observes it
                    (`spec.observed`). A change limited to the SPEC artifact is no `int_moved` (decision 4); the run
                    waits (`wait(spec_delta_pending)`) and starts no job, rework edge or attempt (decision 2); the
                    status detail names the recorder command (F3, F8). Running workers go on.
    confirm         `af spec confirm` records `spec.delta_confirmed`; `continue` takes one `stale(spec)` revision
                    edge. The controller commits the confirmed SPEC artifact to the integration branch itself
                    (ledger first, then a CAS ref move; author `agent-flow`) and the commit joins the recorded chain
                    (decision 4). Merged commits stay (decision 3). The new plan rev gives a new instance only to
                    the tasks whose definition changed (decision 1); a running attempt of such a task is cancelled
                    (`attempt.cancelled`, its process group ended) and its output is never adopted; the task's new
                    attempt is reserved only after the stop receipt (decision 2, INV-4).

The pinned ``codex`` is the scripted worker as a managed worker and the fixture reviewer otherwise; ``claude`` is the
fixture reviewer. This test acts as the host session (SPEC edits, ``af`` commands in the integration workspace). No
model is called. A worker held running waits for a file the test writes into its checkout; the tests stop no process
themselves — a held worker is released through its file or ended by the controller's cancel, and every supervisor a
test started with ``Popen`` is waited for.

Read here: the ledger, ``continue``/``status``/``run-tasks``/``spec confirm``/``plan submit`` reports, the controller
repository's refs and objects, the integration workspace and ``/proc`` for held workers. Nothing here imports the
implementation.
"""

from __future__ import annotations

import json
import re
import subprocess
import time
from pathlib import Path

import pytest

import install_helpers as ih
import review_helpers as rh
import start_helpers as sh
import test_orchestrate as to
import test_parallel as tp

HOST = {"CLAUDECODE": "1"}

# The scripted worker's tail: attempt-specific work (a re-run on a head that holds an earlier attempt's file still
# changes it); a task in HOLD runs its first attempt until the test writes `release` (or 180 s pass). With LATE, that
# attempt has committed its work and written a final, valid handoff before it holds: output a collection could adopt.
TAIL = '''
HOLD = {hold!r}
LATE = {late!r}
Path("pid").write_text(str(os.getpid()))
if TASK in HOLD and ATTEMPT == 1:
    if LATE:
        finish(commit({{SCOPE + TASK + ".txt": TASK + " late work attempt 1\\n"}}))
    Path("held").write_text(str(os.getpid()))
    deadline = time.monotonic() + 180
    while not Path("release").exists() and time.monotonic() < deadline:
        time.sleep(0.05)
    if LATE:
        raise SystemExit(0)
commit({{SCOPE + TASK + ".txt": TASK + " work attempt " + str(ATTEMPT) + "\\n"}})
finish()
'''

# The users' changes: R-a changes task t1's criterion only, R-b both (parallel@1); ORCH_A the first slice's (orchestrate@1).
S1 = ("task one adds its file under src/a", "task one adds its file under src/a, twice")
S2 = ("task two adds its file under src/b", "task two adds its file under src/b, twice")
ORCH_S1 = ("the first slice's screen works", "the first slice's screen works offline")


def tail(hold=(), late: bool = False) -> str:
    return TAIL.format(hold=set(hold), late=late)


def alive(pid: int) -> bool:
    """The process runs (not gone, not a zombie waiting to be reaped)."""
    try:
        status = Path(f"/proc/{pid}/status").read_text()
    except (FileNotFoundError, ProcessLookupError):
        return False
    state = next((line.split()[1] for line in status.splitlines() if line.startswith("State:")), "X")
    return state not in ("Z", "X")


class Run:
    """One fan-out run, the supervisors this test started and the workers it holds."""

    def __init__(self, rp, body):
        self.rp, self.body = rp, body
        self.run = body["run"]
        self.ws = sh.ws_of(body)
        self.supervisors: list[subprocess.Popen] = []
        self.held: dict[str, int] = {}

    # --- reading ---------------------------------------------------------------------------------------
    def rows(self, kind: str | None = None) -> list[dict]:
        return tp.records(self.rp, self.body, kind)

    def of(self, kind: str, task: str) -> list[dict]:
        return tp.of_task(self.rp, self.body, kind, task)

    def attempts(self, task: str) -> list[int]:
        return [r["payload"]["attempt"] for r in self.of("attempt.reserved", task)]

    def spawns(self, task: str | None = None) -> int:
        return len([r for r in self.rows("worker.started") if task is None or r.get("task") == task])

    def int_head(self) -> str:
        return ih.git(self.ws, "rev-parse", "HEAD")

    def spec_commits(self) -> list[dict]:
        """The controller's SPEC commits: `integration.merged` without a task (decision 4)."""
        return [r for r in self.rows("integration.merged") if r.get("task") is None]

    def merged(self) -> list[tuple[str | None, int | None]]:
        return [(r.get("task"), r.get("attempt")) for r in self.rows("integration.merged")]

    def spec_at(self, sha: str) -> str:
        return tp.common_git(self.rp, "show", f"{sha}:{sh.SPEC_PATH}").stdout

    def commit_of(self, sha: str) -> tuple[str, list[str]]:
        """(author name, parents) of a commit in the controller repository."""
        out = tp.common_git(self.rp, "log", "-1", "--format=%an%n%P", sha).stdout.splitlines()
        return out[0], out[1].split() if len(out) > 1 else []

    def revisions(self) -> list[dict]:
        return [r["payload"] for r in self.rows("edge.taken") if r["payload"]["class"] == "revision"]

    def active(self) -> str:
        path = ""
        for r in self.rows():
            if r["type"] == "node.entered" and "[" not in r["payload"]["path"]:
                path = r["payload"]["path"]
            elif r["type"] == "edge.taken" and "[" not in r["payload"]["to_path"]:
                path = r["payload"]["to_path"]
        return path

    # --- acting ------------------------------------------------------------------------------------------
    def cont(self, *args: str, env: dict | None = None) -> subprocess.CompletedProcess[str]:
        return sh.cont(self.rp, self.run, *args, extra_env={**HOST, **(env or {})})

    def launch(self, task: str | None = None) -> subprocess.Popen:
        p = tp.launch(self.rp, self.body, task)
        self.supervisors.append(p)
        return p

    def finished(self, p: subprocess.Popen, timeout: int = 120) -> tuple[int, str, str]:
        return tp.done_with(p, timeout)

    def hold(self, task: str) -> int:
        checkout = Path(tp.allocation(self.rp, self.body, task)["path"])
        held = checkout / "held"
        self.held[task] = int(tp.wait(lambda: held.read_text() if held.exists() else None, 90))
        return self.held[task]

    def release(self, task: str) -> None:
        checkout = Path(tp.allocation(self.rp, self.body, task)["path"])
        (checkout / "release").write_text("go\n")

    def edit(self, *changes: tuple[str, str]) -> None:
        """The agent writes the user's change into the SPEC artifact of the integration workspace (R11 §4.1)."""
        spec = self.ws / sh.SPEC_PATH
        text = spec.read_text()
        for old, new in changes:
            assert old in text, (old, text)
            text = text.replace(old, new, 1)
        spec.write_text(text)

    def host_commit(self, *paths: str, message: str = "spec") -> str:
        """The host session's own commit in the integration workspace."""
        for path in paths:
            self.rp.git("add", "-f", "--", path, cwd=self.ws)
        self.rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", message, cwd=self.ws)
        return self.int_head()

    def digest(self) -> str:
        observed = [r for r in self.rows("spec.observed") if r["payload"]["delta_digest"]]
        assert observed, "no spec delta observed"
        return observed[-1]["payload"]["delta_digest"]

    def confirm(self, rev: int = 1) -> subprocess.CompletedProcess[str]:
        """`af spec confirm` of the latest observed delta, from the integration workspace (R11 §4.1)."""
        return sh.af(self.rp, "spec", "confirm", "--worktree", self.body["ws"]["name"], "--spec-rev", str(rev),
                     "--delta", self.digest(), cwd=self.ws, extra_env=HOST)

    def submit(self, tasks, spec_rev: int, frozen=None) -> subprocess.CompletedProcess[str]:
        plan = {"schema": 1, "spec_rev": spec_rev, "tasks": tasks}
        if frozen is not None:
            plan["frozen"] = frozen
        return sh.submit_plan(self.rp, self.run, plan, extra_env=HOST,
                              name=f"plan-{len(self.rows('plan.validated')) + 1}.json")

    def close(self) -> None:
        """Release every held worker and wait for every supervisor this test started."""
        for r in self.rows("managed.allocated"):
            path = Path(r["payload"]["path"])
            if path.exists() and not (path / "release").exists():
                try:
                    (path / "release").write_text("go\n")
                except OSError:
                    pass
        for p in self.supervisors:
            if p.poll() is None:
                p.communicate(timeout=240)

    # --- invariants -------------------------------------------------------------------------------------
    def inv4(self, step: str) -> None:
        """INV-4: while a held worker of `task` runs, no newer attempt of `task` is reserved or launched."""
        rows = self.rows()
        for task, pid in self.held.items():
            if not alive(pid):
                continue
            newer = [(r["seq"], r["type"]) for r in rows if r.get("task") == task and (r.get("attempt") or 0) > 1
                     and r["type"] in ("attempt.reserved", "managed.allocated", "managed.started", "worker.started")]
            assert not newer, f"{step}: a new attempt of {task} while its attempt 1 still runs (INV-4): {newer}"

    def reserved_after_stop(self, task: str) -> None:
        """INV-4: the task's second attempt was reserved after the stop receipt of its first."""
        stop = [r["seq"] for r in self.of("managed.stopped", task) if r["attempt"] == 1]
        second = [r["seq"] for r in self.of("attempt.reserved", task) if r["payload"]["attempt"] == 2]
        assert stop and second and second[0] > stop[0], (stop, second)


def status(result: subprocess.CompletedProcess[str]) -> dict:
    found = sh.status_json(result)
    assert found is not None, result.stdout + result.stderr
    return found


def decision(result: subprocess.CompletedProcess[str]) -> dict:
    return sh.report(result)["decision"]


def recorder_command(run: Run, detail: str | None) -> bool:
    """The detail names the exact recorder command of the pending delta (R11 §4.1)."""
    wanted = f"af spec confirm --worktree {run.body['ws']['name']} --spec-rev"
    return bool(detail) and wanted in detail and run.digest() in detail


def status_row(run: Run) -> dict:
    result = sh.af(run.rp, "status", "--run", run.run)
    assert result.returncode == 0, result.stdout + result.stderr
    return next(r for r in sh.report(result)["runs"] if r["run"] == run.run)


def parallel(af_bin: Path, tmp_path: Path, *, hold=(), late: bool = False) -> Run:
    rp, body = tp.setup(af_bin, tmp_path, worker=tail(hold, late))
    return Run(rp, body)


def to_held_fan_out(run: Run, held: tuple[str, ...]) -> None:
    """Both branches launched; the held ones run, the others run to their end (published)."""
    tp.to_spawn(run.rp, run.body)
    for task in ("t1", "t2"):
        p = run.launch(task)
        if task in held:
            run.hold(task)
        else:
            rc, out, err = run.finished(p)
            assert rc == 0, out + err


def finish_run(run: Run, limit: int = 12) -> subprocess.CompletedProcess[str]:
    """Drive the run as its host session and scheduler do until it is done (or stops moving)."""
    result = run.cont()
    for _ in range(limit):
        d = decision(result)
        if d == {"decision": "done"}:
            return result
        if d == {"decision": "spawn"}:
            rc, out, err = run.finished(run.launch())
            assert rc == 0, out + err
        elif d == {"decision": "render"} and run.active() == "plan":
            submitted = run.submit(tp.TWO, sh.of_type(run.rp, run.run, "spec.baselined")[-1]["payload"]["rev"])
            assert submitted.returncode == 0, submitted.stdout + submitted.stderr
        else:
            raise AssertionError(f"the run stopped: {result.stdout}{result.stderr}")
        result = run.cont()
    return result


def confirmed_through_the_plan(run: Run, tasks=tp.TWO, frozen=None) -> subprocess.CompletedProcess[str]:
    """`spec confirm`, `continue` (the revision), the plan of spec rev 2, `continue` (the new fan_out)."""
    confirmed = run.confirm()
    assert confirmed.returncode == 0, confirmed.stdout + confirmed.stderr
    revised = run.cont()
    assert [(e["key"], e["to_path"]) for e in run.revisions()] == [("stale(spec)", "spec")], revised.stdout
    submitted = run.submit(tasks, 2, frozen)
    assert submitted.returncode == 0, submitted.stdout + submitted.stderr
    return run.cont()


# --- the pending window (decisions 2 and 4; F2, F3, F7, F8) ---------------------------------------------------

def test_rv_pending_spec_edit_is_observed_not_int_moved(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §10.3 결정 4·전이 표 "대기 구간" — 첫 fan-out 뒤 int ws는 제어기 전용이지만 SPEC artifact 경로 하나만
    바꾼 편집은 `int_moved`가 아니라 `spec.observed`다: 작업 트리 변경이든 host commit이든 run은 `wait(spec_delta_pending)`이고
    `run.blocked{int_moved}`는 없다. 다른 경로가 섞이면 지금처럼 `int_moved`이고(그 detail에도 recorder 명령이 나온다, F3), 그
    경로를 host 자신의 git으로 되돌리면 다시 대기다. 그동안 가지 worker는 계속 돈다."""
    run = parallel(af_bin, tmp_path, hold=("t1",))
    try:
        to_held_fan_out(run, ("t1",))
        recorded = run.int_head()
        run.edit(S1)
        observed = run.cont()
        assert not run.rows("run.blocked") or run.rows("run.blocked")[-1]["payload"]["reason"] != "int_moved", \
            observed.stdout
        assert decision(observed) == {"decision": "wait", "on": "spec_delta_pending"}, observed.stdout
        assert run.rows("spec.observed")[-1]["payload"]["delta_digest"]
        assert alive(run.held["t1"])
        run.inv4("the working-tree edit observed")

        committed = run.host_commit(sh.SPEC_PATH)
        assert committed != recorded
        again = run.cont()
        assert decision(again) == {"decision": "wait", "on": "spec_delta_pending"}, again.stdout
        assert all(r["payload"]["reason"] != "int_moved" for r in run.rows("run.blocked"))
        trees = run.rows("evidence.tree")
        assert trees[-1]["payload"]["sha"] == recorded, "the integration tree the ledger records is the int head"
        run.inv4("the committed edit observed")

        (run.ws / "notes.txt").write_text("not the SPEC\n")
        run.host_commit("notes.txt", message="other")
        moved = run.cont()
        assert decision(moved) == {"decision": "blocked", "reason": "int_moved"}, moved.stdout
        assert recorder_command(run, status(moved)["detail"]), status(moved)
        run.rp.git("reset", "-q", "--hard", committed, cwd=run.ws)  # the host's own git takes the other path back
        back = run.cont()
        assert decision(back) == {"decision": "wait", "on": "spec_delta_pending"}, back.stdout
        assert alive(run.held["t1"])
        run.inv4("the other path taken back")
    finally:
        run.close()


def test_rv_pending_window_starts_no_job_and_shows_the_recorder_command(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §10.3 결정 2·전이 표 "대기 구간"·F7·F8, R11 §5.2 — 편집 뒤 확인 전에는 새 verify·review job,
    rework 엣지, 새 attempt가 0이고 Decision은 `wait(spec_delta_pending)`, detail에는 정확한 recorder 명령이 나온다. 세 지점에서
    본다: fan_out(게시된 가지의 task verify가 돌 차례, scheduler의 launch도 거부), `verify_run`(통합 verify가 돌 차례),
    `review_run`(reviewer가 뜰 차례). artifact를 되돌리면(`spec.observed{delta: null}`) 그 job이 그때 돈다."""
    run = parallel(af_bin, tmp_path, hold=("t1",))
    try:
        to_held_fan_out(run, ("t1",))
        assert run.of("task.published", "t2") and not run.of("evidence.verify", "t2")

        def pending_holds(step: str, before: int) -> subprocess.CompletedProcess[str]:
            result = run.cont()
            assert recorder_command(run, status(result)["detail"]), (step, status(result))
            assert decision(result) == {"decision": "wait", "on": "spec_delta_pending"}, (step, result.stdout)
            new = run.rows()[before:]
            started = [r["type"] for r in new if r["type"] in (
                "evidence.verify", "evidence.review", "attempt.reserved", "managed.allocated", "edge.taken",
                "node.entered", "integration.merged", "fan_out.joined")]
            assert not started, (step, started)
            status_now = sh.af(run.rp, "status", "--worktree", run.body["ws"]["name"], extra_env=HOST)
            assert recorder_command(run, status(status_now)["detail"]), (step, status(status_now))
            return result

        # 1. fan_out: t2's task verify is due, t1 runs.
        run.edit(S1)
        pending_holds("fan_out", len(run.rows()))
        rc, out, err = run.finished(run.launch(), 60)
        assert rc == 2, out + err  # the scheduler launches nothing while the delta is pending
        assert alive(run.held["t1"])
        run.inv4("pending at fan_out")
        restored = (run.ws / sh.SPEC_PATH).read_text().replace(S1[1], S1[0])
        (run.ws / sh.SPEC_PATH).write_text(restored)
        run.cont()
        assert run.rows("spec.observed")[-1]["payload"]["delta_digest"] is None
        assert run.of("evidence.verify", "t2"), "the job runs once the artifact is restored"

        # 2. verify_run: both branches evidenced, the integration recorded, the integrated verify not started.
        run.release("t1")
        for p in run.supervisors:
            run.finished(p)
        run.cont(env={"AF_TEST_KILL_BEFORE": "fan_out.joined"})
        assert [r["task"] for r in run.rows("task.evidenced")] == ["t2", "t1"]
        run.cont(env={"AF_TEST_KILL_BEFORE": "evidence.verify"})
        assert run.active() == "verify_run", [r["type"] for r in run.rows()][-12:]
        run.edit(S1)
        pending_holds("verify_run", len(run.rows()))
        (run.ws / sh.SPEC_PATH).write_text(restored)

        # 3. review_run: the integrated verify green, no reviewer launched yet.
        run.cont(env={"AF_TEST_KILL_AFTER": "edge.taken"})
        assert run.active() == "review_run", [r["type"] for r in run.rows()][-12:]
        launched = len(rh.launches(run.rp))
        run.edit(S1)
        pending_holds("review_run", len(run.rows()))
        assert len(rh.launches(run.rp)) == launched
        (run.ws / sh.SPEC_PATH).write_text(restored)
        done = run.cont()
        assert decision(done) == {"decision": "done"}, done.stdout + done.stderr
    finally:
        run.close()


# --- A1·A2: confirm while branches run (decisions 1, 2, 4) -----------------------------------------------------

def test_rv_confirm_cancels_only_changed_running_tasks_and_keeps_unchanged_ones(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §10.3 결정 1·2·4·전이 표 A1·A2 — 두 가지가 돌 때 t1의 기준만 바꾼 수정(R-a)을 확인하면 revision
    엣지 1건, 제어기의 SPEC commit(작성자 `agent-flow`, 부모 = 기록된 int head, 사슬에 들어감), spec rev 2의 plan rev 2(t2는
    `unchanged_from_rev: 1`)다. 새 fan_out은 바뀐 t1에만 새 인스턴스를 준다: t1의 실행 중 attempt 1은 `attempt.cancelled`를 남기고
    process group이 끝나며, t1 attempt 2는 그 stop receipt 뒤에만 예약된다. 바뀌지 않은 t2는 새 인스턴스·새 attempt 없이 계속
    돌고, 수정 뒤에 끝난 그 attempt 1이 게시·evidenced·통합된다. run은 새 SPEC으로 done이다. 모든 걸음에서 INV-4가 성립한다."""
    run = parallel(af_bin, tmp_path, hold=("t1", "t2"))
    try:
        to_held_fan_out(run, ("t1", "t2"))
        recorded = run.int_head()
        run.edit(S1)
        run.cont()
        run.inv4("edit observed")
        replanned = confirmed_through_the_plan(run)
        run.inv4("the new fan_out")
        cancelled = [(c["payload"]["task"], c["payload"]["attempt"]) for c in run.rows("attempt.cancelled")]
        assert cancelled == [("t1", 1)], (cancelled, replanned.stdout, replanned.stderr)
        validated = run.rows("plan.validated")[-1]["payload"]
        assert [(t["task_id"], t["unchanged_from_rev"]) for t in validated["tasks"]] == [("t1", None), ("t2", 1)]
        commits = run.spec_commits()
        assert len(commits) == 1, commits
        spec_commit = commits[0]
        author, parents = run.commit_of(spec_commit["payload"]["sha"])
        assert author == "agent-flow" and parents == [recorded], (author, parents, recorded)
        assert S1[1] in run.spec_at(spec_commit["payload"]["sha"])
        plan2 = run.rows("plan.validated")[-1]["seq"]
        assert not [r for r in run.of("node.entered", "t2") if r["seq"] > plan2], "t2 got a new instance"
        assert [r for r in run.of("node.entered", "t1") if r["seq"] > plan2], "t1 got no new instance"
        assert alive(run.held["t2"])
        tp.wait(lambda: not alive(run.held["t1"]), 60)
        for p in list(run.supervisors[:1]):
            run.finished(p)
        stop = [r["payload"] for r in run.of("managed.stopped", "t1") if r["attempt"] == 1]
        assert stop and stop[0]["interrupted"] and stop[0]["quiescent"], stop
        run.inv4("t1 cancelled")

        spawned = run.cont()
        assert decision(spawned) == {"decision": "spawn"}, spawned.stdout + spawned.stderr
        run.reserved_after_stop("t1")
        rc, out, err = run.finished(run.launch("t1"))
        assert rc == 0, out + err
        run.release("t2")
        for p in run.supervisors:
            run.finished(p)
        assert run.attempts("t2") == [1] and run.of("task.published", "t2")[-1]["attempt"] == 1
        done = finish_run(run)
        assert decision(done) == {"decision": "done"}, done.stdout + done.stderr
        assert [(r["task"], r["attempt"]) for r in run.rows("task.evidenced")][-2:] == [("t1", 2), ("t2", 1)]
        assert run.merged() == [(None, None), ("t1", 2), ("t2", 1)]
        assert (run.spawns("t1"), run.spawns("t2")) == (2, 1)
        sha = run.rows("run.done")[0]["payload"]["sha"]
        assert S1[1] in run.spec_at(sha)
        tp.evidenced_only_from_receipts(run.rp, run.body)
    finally:
        run.close()


def test_rv_spec_commit_is_not_stopped_by_a_file_ignored_only_through_the_common_exclude(af_bin: Path,
                                                                                         tmp_path: Path):
    """C1 — 원장 해당 없음 — 설계: 통합 view(`integrate::run`·`integrate::spec_commit`)는 관찰자와 같은 `<common>/info/exclude`를
    본다. 이 시험은 `spec_commit`(제어기의 SPEC commit, 결정 4)을 지킨다: 두 가지가 도는 동안 `<common>/info/exclude`에만 패턴을
    더하고 그 파일을 int ws에 둔 채(host 설치가 아니라 직접 만든 같은 상태라서 SPEC commit이 실제로 도는 경로다) R-a를
    확인하면, SPEC commit은 위 `test_rv_confirm_cancels_only_changed_running_tasks…`와 같이 기록되고(작성자 `agent-flow`,
    부모 = 기록된 int head) run은 같은 끝(done, 통합 순서 SPEC·t1·t2)에 닿는다. 무시된 파일은 바이트 그대로이고 int 이력에
    들어가지 않는다. 통합 view가 규칙을 못 보면 SPEC commit이 `int_moved`로 끝나고 기록 없이 같은 `merge`가 되풀이된다:
    그래서 `continue`는 모두 `start_helpers.repeats_work_without_progress`를 거친다."""
    run = parallel(af_bin, tmp_path, hold=("t1", "t2"))
    steps: list = []

    def cont() -> subprocess.CompletedProcess[str]:
        before = len(run.rows())
        result = run.cont()
        step = (result.returncode, decision(result) if result.returncode == 0 else {},
                tuple(r["type"] for r in run.rows()[before:]))
        assert not sh.repeats_work_without_progress(steps[-1] if steps else None, step), (steps[-2:], step)
        steps.append(step)
        return result

    try:
        to_held_fan_out(run, ("t1", "t2"))
        recorded = run.int_head()
        with (run.rp.common / "info" / "exclude").open("a", encoding="utf-8") as handle:
            handle.write("local-tool.cfg\n")
        local = run.ws / "local-tool.cfg"
        local.write_text("user bytes\n", encoding="utf-8")
        run.edit(S1)
        cont()
        confirmed = run.confirm()
        assert confirmed.returncode == 0, confirmed.stdout + confirmed.stderr
        cont()  # the revision, and the controller's SPEC commit this very call carries out
        commits = run.spec_commits()
        assert len(commits) == 1, (commits, steps)
        assert [(e["key"], e["to_path"]) for e in run.revisions()] == [("stale(spec)", "spec")]
        submitted = run.submit(tp.TWO, 2)
        assert submitted.returncode == 0, submitted.stdout + submitted.stderr
        cont()
        author, parents = run.commit_of(commits[0]["payload"]["sha"])
        assert author == "agent-flow" and parents == [recorded], (author, parents, recorded)
        tp.wait(lambda: not alive(run.held["t1"]), 60)
        run.finished(run.supervisors[0])
        spawned = cont()
        assert decision(spawned) == {"decision": "spawn"}, spawned.stdout + spawned.stderr
        rc, out, err = run.finished(run.launch("t1"))
        assert rc == 0, out + err
        run.release("t2")
        for p in run.supervisors:
            run.finished(p)
        done = finish_run(run)
        assert decision(done) == {"decision": "done"}, done.stdout + done.stderr
        assert run.merged() == [(None, None), ("t1", 2), ("t2", 1)]
        assert local.read_text(encoding="utf-8") == "user bytes\n"
        log = tp.int_git(run.rp, run.body, "log", "--format=", "--name-only", "HEAD").split()
        assert "local-tool.cfg" not in log
    finally:
        run.close()


def test_rv_cancelled_late_output_is_never_adopted(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §10.3 결정 2·전이 표 A1·A2 — 취소된 attempt가 취소 전에 이미 commit과 유효한 final handoff를 남겨도
    (늦은 산출물) 그 산출물은 채택되지 않는다: stop receipt 뒤 그 generation은 `task.unknown{reason: cancelled}`로 닫히고,
    `task.published` 0건, 그 후보는 제어기 저장소의 어떤 ref에도 없고, 명시 수거(`run-tasks --collect`)도 게시하지 않는다.
    t1의 evidenced·통합은 attempt 2뿐이고 done tree의 t1 파일은 attempt 2의 내용이다. generation 디렉터리는 보존된다."""
    run = parallel(af_bin, tmp_path, hold=("t1",), late=True)
    try:
        to_held_fan_out(run, ("t1",))
        checkout = Path(tp.allocation(run.rp, run.body, "t1")["path"])
        late = json.loads((checkout / ".agent-flow-scratch" / "handoff.json").read_text())
        candidate = late["binding"]["sha"]
        assert late["final"] is True
        run.edit(S1)
        run.cont()
        confirmed_through_the_plan(run)
        deadline = time.monotonic() + 30
        while alive(run.held["t1"]) and time.monotonic() < deadline:
            time.sleep(0.1)
        if alive(run.held["t1"]):
            run.release("t1")  # not ended by a cancel: let it end, then look at what its output became
        for p in run.supervisors:
            run.finished(p)
        unknown = [(r["attempt"], r["payload"]["reason"]) for r in run.of("task.unknown", "t1")]
        assert unknown == [(1, "cancelled")], (unknown, [r["type"] for r in run.of("managed.stopped", "t1")])
        assert not run.of("task.published", "t1")
        collected = sh.af(run.rp, "run-tasks", "--run", run.run, "--collect", "--task", "t1")
        assert not run.of("task.published", "t1"), collected.stdout + collected.stderr
        assert tp.published_anywhere(run.rp, candidate) == []
        assert checkout.is_dir()

        done = finish_run(run)
        assert decision(done) == {"decision": "done"}, done.stdout + done.stderr
        assert [r["attempt"] for r in run.of("task.evidenced", "t1")] == [2]
        assert [r["attempt"] for r in run.of("integration.merged", "t1")] == [2]
        sha = run.rows("run.done")[0]["payload"]["sha"]
        text = tp.common_git(run.rp, "show", f"{sha}:src/a/t1.txt").stdout
        assert text == "t1 work attempt 2\n", text
        assert tp.published_anywhere(run.rp, candidate) == []
    finally:
        run.close()


# --- A3·A4: after a partial integration (decisions 3, 4) ------------------------------------------------------

@pytest.mark.parametrize("cut,committed", [("moved:t1", False), ("recorded:t1", True)])
def test_rv_after_partial_integration_keeps_merged_commits_and_reruns_only_changed_tasks(af_bin: Path,
                                                                                         tmp_path: Path, cut: str,
                                                                                         committed: bool):
    """제안 parallel-fanout §10.3 결정 3·4·전이 표 A3·A4 — t1이 통합된 뒤(A3: ref 이동까지, A4: `integration.merged`만 기록하고
    ref 이동 전에 제어기가 죽음) t2의 기준만 바꾼 수정을 host가 쓰고(A4는 commit까지) 확인하면: A4는 기록된 merge의 ref 이동을 먼저
    끝내고(기존 복구), 제어기 SPEC commit의 부모는 그 merge다. 이미 통합됐고 바뀌지 않은 t1은 다시 돌지 않고(새 인스턴스·
    attempt 0), 바뀐 t2만 새 attempt로 그 SPEC commit에서 시작한다. 통합된 commit은 done tree의 조상으로 남는다."""
    run = parallel(af_bin, tmp_path)
    try:
        tp.to_spawn(run.rp, run.body)
        rc, out, err = run.finished(run.launch())
        assert rc == 0, out + err
        paused = subprocess.Popen([str(run.rp.binary), "continue", "--worktree", run.body["ws"]["name"]],
                                  cwd=run.rp.leader, env=ih.env(run.rp.home, {**HOST, "AF_TEST_INTEGRATE_PAUSE": cut}),
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True)
        deadline = time.monotonic() + 120
        while time.monotonic() < deadline and Path(f"/proc/{paused.pid}/status").read_text().split("State:")[1].split()[0] != "T":
            assert paused.poll() is None, paused.communicate()
            time.sleep(0.05)
        import os
        import signal
        os.kill(paused.pid, signal.SIGKILL)  # the continue this test started, by its recorded PID
        paused.communicate(timeout=30)
        [merge] = run.rows("integration.merged")
        assert merge["task"] == "t1"
        run.edit(S2)
        if committed:
            run.host_commit(sh.SPEC_PATH)
        run.cont()
        replanned = confirmed_through_the_plan(run)
        commits = run.spec_commits()
        assert len(commits) == 1, ("no controller SPEC commit after the recorded merge", replanned.stdout)
        spec_commit = commits[0]
        author, parents = run.commit_of(spec_commit["payload"]["sha"])
        assert parents == [merge["payload"]["sha"]], (parents, merge["payload"]["sha"], replanned.stdout)
        assert author == "agent-flow"
        plan2 = run.rows("plan.validated")[-1]["seq"]
        assert [(t["task_id"], t["unchanged_from_rev"]) for t in run.rows("plan.validated")[-1]["payload"]["tasks"]] \
            == [("t1", 1), ("t2", None)]
        assert not [r for r in run.of("node.entered", "t1") if r["seq"] > plan2], "t1 runs again"
        assert run.attempts("t1") == [1] and run.attempts("t2") == [1, 2]
        done = finish_run(run)
        assert decision(done) == {"decision": "done"}, done.stdout + done.stderr
        assert tp.allocation(run.rp, run.body, "t2", 2)["base_oid"] == spec_commit["payload"]["sha"]
        assert run.merged() == [("t1", 1), (None, None), ("t2", 2)]
        sha = run.rows("run.done")[0]["payload"]["sha"]
        assert tp.common_git(run.rp, "merge-base", "--is-ancestor", merge["payload"]["sha"], sha,
                             check=False).returncode == 0
        assert S2[1] in run.spec_at(sha)
        assert (run.spawns("t1"), run.spawns("t2")) == (1, 2)
    finally:
        run.close()


# --- A5·A6: receipts of the old HEAD (decision 3) ---------------------------------------------------------------

def test_rv_old_verify_and_review_are_not_adopted_after_confirm(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §10.3 결정 3·전이 표 A5·A6 — 통합 verify가 green이고 reviewer 둘이 approve를 남긴 뒤(옛 int HEAD)
    수정이 확인되면, revision 뒤의 어떤 `node.adopted`도 옛 HEAD의 receipt를 채택하지 않는다. 새 통합 verify와 review는 새
    HEAD(제어기 SPEC commit 위의 통합)에서만 돌고 done은 그 HEAD다."""
    run = parallel(af_bin, tmp_path)
    try:
        tp.to_spawn(run.rp, run.body)
        rc, out, err = run.finished(run.launch())
        assert rc == 0, out + err
        run.cont(env={"AF_TEST_KILL_BEFORE": "spec.checked"})
        old = run.int_head()
        assert run.active() == "spec_check", [r["type"] for r in run.rows()][-8:]
        assert {r["payload"]["sha"] for r in run.rows("evidence.review")} == {old}
        run.edit(S1)
        run.host_commit(sh.SPEC_PATH)
        run.cont()
        confirmed_through_the_plan(run)
        revision = run.rows("edge.taken")
        at = next(r["seq"] for r in revision if r["payload"]["class"] == "revision")
        run.finished(run.launch())
        done = run.cont()
        new_verify = [r for r in run.rows("evidence.verify") if r.get("task") is None and r["seq"] > at
                      and r["payload"]["result"] == "green"]
        assert new_verify and all(r["payload"]["sha"] != old for r in new_verify), done.stdout
        assert decision(done) == {"decision": "done"}, done.stdout + done.stderr
        head = run.rows("run.done")[0]["payload"]["sha"]
        assert head != old
        adopted = [r["payload"] for r in run.rows("node.adopted") if r["seq"] > at]
        assert adopted and all(a["sha"] != old for a in adopted), adopted
        reviews = [r["payload"]["sha"] for r in run.rows("evidence.review") if r["seq"] > at]
        assert reviews and set(reviews) == {head}
        assert S1[1] in run.spec_at(head)
    finally:
        run.close()


# --- A7: a pending delta at done (F9) --------------------------------------------------------------------------

def test_rv_pending_revision_at_done_is_resumable_not_abort_only(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §10.3 전이 표 A7·F9, R11 §5.1 — `spec_check` met 뒤 `run.done` 전에 host가 SPEC 수정을 commit하면
    run은 abort-only 상한(`rework_cap`)이 아니라 `wait(spec_delta_pending)`이고 status의 recovery는 abort-only가 아니다.
    확인하면 `stale > block`으로 revision을 타고 새 SPEC으로 done에 간다."""
    run = parallel(af_bin, tmp_path)
    try:
        tp.to_spawn(run.rp, run.body)
        rc, out, err = run.finished(run.launch())
        assert rc == 0, out + err
        run.cont(env={"AF_TEST_KILL_BEFORE": "run.done"})
        assert run.active() == "done" and not run.rows("run.done")
        run.edit(S1)
        run.host_commit(sh.SPEC_PATH)
        pending = run.cont()
        row = status_row(run)
        assert (row.get("recovery") or {}).get("class") != "abort_only", (row, pending.stdout)
        assert decision(pending) == {"decision": "wait", "on": "spec_delta_pending"}, pending.stdout
        assert recorder_command(run, status(pending)["detail"])
        assert not [b for b in run.rows("run.blocked") if b["payload"]["reason"] == "rework_cap"]
        confirmed_through_the_plan(run)
        done = finish_run(run)
        assert decision(done) == {"decision": "done"}, done.stdout + done.stderr
        assert S1[1] in run.spec_at(run.rows("run.done")[0]["payload"]["sha"])
    finally:
        run.close()


# --- crash cuts at the new commit points --------------------------------------------------------------------------

def stopped_continue(run: Run, env: dict) -> None:
    """A `continue` this test starts, stopped at its cut (SIGSTOP of the seam) and killed by its recorded PID."""
    import os
    import signal
    p = subprocess.Popen([str(run.rp.binary), "continue", "--worktree", run.body["ws"]["name"]], cwd=run.rp.leader,
                         env=ih.env(run.rp.home, {**HOST, **env}), stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                         text=True, start_new_session=True)
    deadline = time.monotonic() + 120
    while time.monotonic() < deadline:
        assert p.poll() is None, p.communicate()
        state = Path(f"/proc/{p.pid}/status").read_text().split("State:")[1].split()[0]
        if state == "T":
            break
        time.sleep(0.05)
    os.kill(p.pid, signal.SIGKILL)
    p.communicate(timeout=30)


@pytest.mark.parametrize("cut", ["recorded:spec", "moved:spec", "attempt.cancelled"])
def test_rv_a_controller_killed_at_a_new_commit_point_resumes_to_the_same_end(af_bin: Path, tmp_path: Path, cut: str):
    """제안 parallel-fanout §10.3 전수 열거 시험의 중단 주입(e2e) — 제어기 SPEC commit의 기록 뒤 ref 이동 전(`recorded:spec`),
    ref 이동 뒤 index 전(`moved:spec`), 취소 기록 뒤 정지 요청 전(`attempt.cancelled`, 그 append 직후 SIGKILL)에 죽은
    `continue` 다음의 `continue`는 같은 결과로 이어 간다: SPEC commit 1건(다시 만들지 않음, 사슬의 그 sha), int ws는 그 commit에서
    깨끗하고, 취소는 다시 요청되어 t1의 옛 worker가 멈춘 뒤에만 attempt 2가 예약되며, run은 새 SPEC으로 done이다."""
    run = parallel(af_bin, tmp_path, hold=("t1",))
    try:
        to_held_fan_out(run, ("t1",))
        run.edit(S1)
        run.cont()
        confirmed = run.confirm()
        assert confirmed.returncode == 0, confirmed.stdout + confirmed.stderr
        if cut.endswith(":spec"):
            stopped_continue(run, {"AF_TEST_INTEGRATE_PAUSE": cut})
            assert len(run.spec_commits()) == 1
            sha = run.spec_commits()[0]["payload"]["sha"]
            resumed = run.cont()
            assert len(run.spec_commits()) == 1 and run.int_head() == sha, resumed.stdout
            assert ih.git(run.ws, "status", "--porcelain") == ""
            assert decision(resumed) == {"decision": "render"} and run.active() == "plan", resumed.stdout
            submitted = run.submit(tp.TWO, 2)
            assert submitted.returncode == 0, submitted.stdout + submitted.stderr
            run.cont()
        else:
            run.cont()
            submitted = run.submit(tp.TWO, 2)
            assert submitted.returncode == 0, submitted.stdout + submitted.stderr
            killed = sh.cont(run.rp, run.run, extra_env={**HOST, "AF_TEST_KILL_AFTER": "attempt.cancelled"})
            assert killed.returncode != 0
            assert [(c["payload"]["task"], c["payload"]["attempt"]) for c in run.rows("attempt.cancelled")] \
                == [("t1", 1)]
            run.inv4("killed after the cancel record")
            run.cont()  # asks for the stop again
            run.inv4("the cancel asked again")
        tp.wait(lambda: not alive(run.held["t1"]), 60)
        for p in run.supervisors:
            run.finished(p)
        done = finish_run(run)
        assert decision(done) == {"decision": "done"}, done.stdout + done.stderr
        run.reserved_after_stop("t1")
        assert len(run.spec_commits()) == 1
        assert [(c["payload"]["task"], c["payload"]["attempt"]) for c in run.rows("attempt.cancelled")] == [("t1", 1)]
        assert S1[1] in run.spec_at(run.rows("run.done")[0]["payload"]["sha"])
    finally:
        run.close()


# --- after run.done (§2.1 C8) -------------------------------------------------------------------------------------

def test_rv_confirm_after_run_done_is_refused(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §10.3 전이 표 "`run.done` 뒤"·R11 §2.1 C8 — done 뒤의 SPEC 수정은 받지 않는다: `continue`는 아무것도
    기록하지 않고 `spec confirm`은 rc 2·기록 0이며, 거부 문구는 새 run(`af start`)을 안내한다."""
    run = parallel(af_bin, tmp_path)
    try:
        tp.to_spawn(run.rp, run.body)
        rc, out, err = run.finished(run.launch())
        assert rc == 0, out + err
        done = run.cont()
        assert decision(done) == {"decision": "done"}, done.stdout + done.stderr
        before = sh.ledger_path(run.rp, run.run).read_bytes()
        run.edit(S1)
        run.cont()
        assert sh.ledger_path(run.rp, run.run).read_bytes() == before
        refused = sh.af(run.rp, "spec", "confirm", "--worktree", run.body["ws"]["name"], "--spec-rev", "1",
                        "--delta", "0" * 64, cwd=run.ws, extra_env=HOST)
        assert refused.returncode == 2, refused.stdout + refused.stderr
        assert sh.ledger_path(run.rp, run.run).read_bytes() == before
        assert "af start" in refused.stderr + refused.stdout, refused.stderr
    finally:
        run.close()


# --- orchestrate@1 (F1) -----------------------------------------------------------------------------------------

def orchestrate(af_bin: Path, tmp_path: Path, *, hold=()) -> Run:
    rp, body = to.setup(af_bin, tmp_path, worker=tail(hold))
    return Run(rp, body)


def survey_again(run: Run, rev: int) -> subprocess.CompletedProcess[str]:
    """The orchestrator's revised survey: a commit of the report, its handoff (bound to the spec rev), `continue`."""
    path = run.ws / ".agent-flow" / "findings.md"
    path.write_text(to.REPORT + f"\nRevised for spec rev {rev}.\n")
    run.host_commit(".agent-flow/findings.md", message="survey")
    invocation = ""
    for r in run.rows():
        if r["type"] == "node.entered":
            invocation = r["payload"]["invocation"]
        elif r["type"] == "edge.taken":
            invocation = r["payload"]["to_invocation"]
    attempt = [r for r in run.rows("attempt.reserved") if r["payload"]["task"] == "_run"][-1]["payload"]["attempt"]
    plans = run.rows("plan.validated")
    binding = {"invocation": invocation, "attempt": attempt, "spec_rev": rev,
               "plan_rev": plans[-1]["payload"]["rev"] if plans else None, "sha": run.int_head()}
    doc = {"schema": 1, "binding": binding, "objective": "the survey", "non_goals": [], "decisions": [],
           "remaining_criteria": [], "blockers": [], "evidence_refs": [], "uncommitted_diff_digest": None,
           "open_decisions": []}
    (run.ws / ".agent-flow-scratch").mkdir(exist_ok=True)
    (run.ws / ".agent-flow-scratch" / "handoff.json").write_text(json.dumps(doc), encoding="utf-8")
    return run.cont()


def test_rv_orchestrate_survey_is_not_blocked_by_quiescent_old_slices(af_bin: Path, tmp_path: Path):
    """제안 orchestrate-mode §10.3·parallel-fanout §10.3 전이 표 "orchestrate 확인"·F1 — 옛 라운드의 조각이 모두 멈춘 뒤(원래
    supervisor의 quiescent stop receipt) 확인된 수정은 spec → survey로 가고, survey의 할당 검사는 그 조각들에 막히지 않는다:
    survey는 render이고 `blocked(unknown_unresolved)`가 아니다(F1에서는 `resume_closed`로 분류되는데 `continue`가 전진하지 않는
    INV-9 틈이었다)."""
    run = orchestrate(af_bin, tmp_path)
    try:
        to.to_spawn(run.rp, run.body, to.SCREENS, to.FROZEN)
        rc, out, err = run.finished(run.launch())
        assert rc == 0, out + err
        assert all(r["payload"]["quiescent"] for r in run.rows("managed.stopped"))
        run.edit(ORCH_S1)
        run.cont()
        confirmed = run.confirm()
        assert confirmed.returncode == 0, confirmed.stdout + confirmed.stderr
        surveyed = run.cont()
        assert run.active() == "survey", [r["type"] for r in run.rows()][-8:]
        assert decision(surveyed) == {"decision": "render"}, surveyed.stdout + surveyed.stderr
        assert not [b for b in run.rows("run.blocked") if b["payload"]["reason"] == "unknown_unresolved"
                    and b["seq"] > run.rows("spec.delta_confirmed")[-1]["seq"]]
        again = run.cont()
        assert decision(again) == {"decision": "render"}, again.stdout
    finally:
        run.close()


def test_rv_orchestrate_revision_reaches_done_under_the_new_spec(af_bin: Path, tmp_path: Path):
    """제안 orchestrate-mode §10.3·parallel-fanout §10.3 전이 표 "orchestrate 확인" — 두 조각이 돌 때 첫 조각의 기준만 바꾼
    수정을 확인하면 revision → spec(제어기 SPEC commit) → survey다. survey는 stop receipt가 없는 옛 조각에만 막히고(INV-4),
    조각이 멈추면 오케스트레이터의 새 보고서 → findings bound → plan rev 2로 간다. 바뀐 t1만 새 attempt를 받고 바뀌지 않은 t2의
    attempt 1은 게시·통합된다. run은 새 SPEC으로 done이다."""
    run = orchestrate(af_bin, tmp_path, hold=("t1", "t2"))
    try:
        to.to_spawn(run.rp, run.body, to.SCREENS, to.FROZEN)
        for task in ("t1", "t2"):
            run.launch(task)
            run.hold(task)
        run.edit(ORCH_S1)
        run.cont()
        run.inv4("edit observed")
        confirmed = run.confirm()
        assert confirmed.returncode == 0, confirmed.stdout + confirmed.stderr
        waiting = run.cont()
        run.inv4("the revision")
        assert run.active() == "survey", waiting.stdout
        for task in ("t1", "t2"):
            run.release(task)
        for p in run.supervisors:
            run.finished(p)
        run.cont()
        surveyed = survey_again(run, 2)
        assert decision(surveyed) == {"decision": "render"} and run.active() == "plan", surveyed.stdout
        assert len(run.spec_commits()) == 1
        submitted = run.submit(to.SCREENS, 2, to.FROZEN)
        assert submitted.returncode == 0, submitted.stdout + submitted.stderr
        tasks = run.rows("plan.validated")[-1]["payload"]["tasks"]
        assert [(t["task_id"], t["unchanged_from_rev"]) for t in tasks] == [("t1", None), ("t2", 1)]
        result = run.cont()
        for _ in range(6):
            if decision(result) == {"decision": "done"}:
                break
            assert decision(result) == {"decision": "spawn"}, result.stdout + result.stderr
            rc, out, err = run.finished(run.launch())
            assert rc == 0, out + err
            result = run.cont()
        assert decision(result) == {"decision": "done"}, result.stdout + result.stderr
        assert run.attempts("t1") == [1, 2] and run.attempts("t2") == [1]
        assert [(t, a) for t, a in run.merged() if t] == [("t1", 2), ("t2", 1)]
        sha = run.rows("run.done")[0]["payload"]["sha"]
        assert ORCH_S1[1] in run.spec_at(sha)
    finally:
        run.close()


# --- bounds (decision 5) --------------------------------------------------------------------------------------------

def test_rv_spawn_bound_holds_with_every_revision_used(af_bin: Path, tmp_path: Path):
    """제안 parallel-fanout §10.3 결정 5·orchestrate-mode §3 — `max_revisions` + `max_revision_acks`를 모두 쓴 run(수정마다 두
    task를 바꾸고, 상한에서는 사람이 ack한다)에서 worker spawn 수는 (1 + `max_plan_revs`) × (1 + `max_revisions` +
    `max_revision_acks`) × `max_tasks` × (1 + `max_attempts` + `review_rounds_max`) 이하이고 graph_fuel에 막히지 않으며, run은
    마지막 SPEC으로 done이다. ack가 다 쓰인 다음 수정은 `revision_cap`(abort-only)이다."""
    run = parallel(af_bin, tmp_path)
    try:
        tp.to_spawn(run.rp, run.body)
        p = run.rows("policy.pinned")[0]["payload"]
        total = p["max_revisions"] + p["max_revision_acks"]
        bound = (1 + p["max_plan_revs"]) * (1 + total) * 2 * (1 + p["max_attempts"] + p["review_rounds_max"])
        texts = [S1[0], S2[0]]
        for k in range(1, total + 1):
            rc, out, err = run.finished(run.launch())
            assert rc == 0, out + err
            new = [f"{t} r{k}" for t in [S1[0], S2[0]]]
            run.edit(*zip(texts, new))
            texts = new
            run.cont()
            confirmed = run.confirm(k)
            assert confirmed.returncode == 0, confirmed.stdout + confirmed.stderr
            revised = run.cont()
            if decision(revised) == {"decision": "blocked", "reason": "revision_cap"}:
                approval = sh.lines(revised).get("approval_command")
                assert approval, revised.stdout
                token = approval.split("--approve", 1)[1].split()[0]
                revised = run.cont("--approve", token)
            assert len(run.revisions()) == k, (k, revised.stdout, revised.stderr)
            submitted = run.submit(tp.TWO, k + 1)
            assert submitted.returncode == 0, submitted.stdout + submitted.stderr
            spawned = run.cont()
            assert decision(spawned) == {"decision": "spawn"}, (k, spawned.stdout + spawned.stderr)
        done = finish_run(run)
        assert decision(done) == {"decision": "done"}, done.stdout + done.stderr
        assert run.spawns() <= bound, (run.spawns(), bound)
        assert not [b for b in run.rows("run.blocked") if b["payload"]["reason"] == "graph_fuel"]
        assert texts[0] in run.spec_at(run.rows("run.done")[0]["payload"]["sha"])
    finally:
        run.close()


# --- regression: revisions before the first fan-out ----------------------------------------------------------------

@pytest.mark.parametrize("point", ["A0a", "A0b", "O1"])
def test_rv_pre_fan_out_revisions_unchanged(af_bin: Path, tmp_path: Path, point: str):
    """제안 parallel-fanout §10.3 전이 표 "회귀" — 첫 fan-out 전의 수정(A0a: spec 노드, A0b: plan 확정 뒤 fan_out 전, O1:
    orchestrate survey 중)은 지금처럼 새 SPEC으로 done에 간다: int ws는 아직 host의 것이라 host가 SPEC을 commit하고, 제어기
    SPEC commit은 없다. 모든 task는 새 SPEC의 첫 인스턴스로 한 번씩 돈다."""
    if point == "O1":
        rp, body = to.setup(af_bin, tmp_path, worker=tail(), report=None)
        run = Run(rp, body)
        tasks, frozen, change = to.SCREENS, to.FROZEN, ORCH_S1
    else:
        rp, body = tp.setup(af_bin, tmp_path, worker=tail())
        run = Run(rp, body)
        tasks, frozen, change = tp.TWO, None, S1
    try:
        if point == "A0b":
            submitted = run.submit(tasks, 1)
            assert submitted.returncode == 0, submitted.stdout + submitted.stderr
        run.edit(change)
        run.host_commit(sh.SPEC_PATH)
        pending = run.cont()
        assert decision(pending) == {"decision": "wait", "on": "spec_delta_pending"}, pending.stdout
        confirmed = run.confirm()
        assert confirmed.returncode == 0, confirmed.stdout + confirmed.stderr
        result = run.cont()
        if point == "O1":
            assert run.active() == "survey", result.stdout
            result = survey_again(run, 2)
        assert decision(result) == {"decision": "render"} and run.active() == "plan", result.stdout + result.stderr
        submitted = run.submit(tasks, 2, frozen)
        assert submitted.returncode == 0, submitted.stdout + submitted.stderr
        result = run.cont()
        for _ in range(4):
            if decision(result) == {"decision": "done"}:
                break
            assert decision(result) == {"decision": "spawn"}, result.stdout + result.stderr
            rc, out, err = run.finished(run.launch())
            assert rc == 0, out + err
            result = run.cont()
        assert decision(result) == {"decision": "done"}, result.stdout + result.stderr
        assert not run.spec_commits()
        assert run.attempts("t1") == [1] and run.attempts("t2") == [1]
        assert change[1] in run.spec_at(run.rows("run.done")[0]["payload"]["sha"])
    finally:
        run.close()
