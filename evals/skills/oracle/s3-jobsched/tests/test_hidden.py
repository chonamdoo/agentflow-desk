"""Hidden behavioural tests of s3-jobsched (never placed in the worker checkout)."""

import pytest

from jobsched import constants, report
from jobsched.actions import resolve
from jobsched.cli import main
from jobsched.errors import SchedulerError
from jobsched.graph import topo_order
from jobsched.job import Job
from jobsched.planner import plan_batches
from jobsched.registry import JobRegistry
from jobsched.scheduler import Scheduler
from jobsched.specfile import parse


def reg(*jobs):
    return JobRegistry(jobs)


def diamond():
    return reg(Job("a"), Job("b", deps=("a",)), Job("c", deps=("a",), priority=5), Job("d", deps=("b", "c")))


# --- planner -------------------------------------------------------------------------

def test_plan_diamond():
    assert plan_batches(diamond()) == [["a"], ["c", "b"], ["d"]]


def test_plan_default_limit_is_four():
    registry = reg(*(Job(f"j{i}") for i in range(6)))
    assert plan_batches(registry) == [["j0", "j1", "j2", "j3"], ["j4", "j5"]]


def test_plan_overflow_keeps_priority_order():
    registry = reg(Job("x"), Job("y", priority=1), Job("z", priority=2), Job("w", deps=("z",), priority=9))
    assert plan_batches(registry, max_parallel=2) == [["z", "y"], ["w", "x"]]


def test_plan_limit_one_is_topological():
    assert [w for w in plan_batches(diamond(), max_parallel=1)] == [[n] for n in topo_order(diamond())]


def test_plan_empty():
    assert plan_batches(reg()) == []


@pytest.mark.parametrize("limit", [0, -3])
def test_plan_bad_limit(limit):
    with pytest.raises(ValueError):
        plan_batches(diamond(), max_parallel=limit)


def test_plan_missing_dependency():
    with pytest.raises(SchedulerError):
        plan_batches(reg(Job("a", deps=("nope",))))


# --- cycles --------------------------------------------------------------------------

def cyclic():
    return reg(Job("free"), Job("c", deps=("a",)), Job("a", deps=("b",)), Job("b", deps=("c",)),
               Job("tail", deps=("b", "free")))


@pytest.mark.parametrize("fn", [topo_order, plan_batches])
def test_cycle_path(fn):
    with pytest.raises(SchedulerError) as info:
        fn(cyclic())
    assert info.value.cycle == ["a", "b", "c", "a"]
    assert "a -> b -> c -> a" in str(info.value)


def test_two_cycle_rotated():
    registry = reg(Job("q", deps=("p",)), Job("p", deps=("q",)), Job("r", deps=("q",)))
    with pytest.raises(SchedulerError) as info:
        topo_order(registry)
    assert info.value.cycle == ["p", "q", "p"]


def test_acyclic_order_unchanged():
    assert topo_order(diamond()) == ["a", "c", "b", "d"]


# --- scheduler -----------------------------------------------------------------------

def failing():
    return reg(Job("a"), Job("b", action=resolve("fail"), deps=("a",)), Job("c", deps=("b",)),
               Job("d", deps=("c", "a")), Job("e", deps=("a",)), Job("f"))


def test_failure_skips_dependents_and_runs_the_rest():
    result = Scheduler(failing()).run()
    assert result.states == {"a": "ok", "b": "failed", "c": "skipped", "d": "skipped", "e": "ok", "f": "ok"}
    assert result.attempts["c"] == 0 and result.attempts["d"] == 0
    assert not result.ok
    assert constants.STATE_SKIPPED == "skipped"


def test_skip_events():
    scheduler = Scheduler(failing())
    scheduler.run()
    skipped = sorted(e.job for e in scheduler.events if e.kind == "job.skipped")
    assert skipped == ["c", "d"]
    started = {e.job for e in scheduler.events if e.kind == "job.started"}
    assert started == {"a", "b", "e", "f"}


def test_summary_order():
    assert report.summary(Scheduler(failing()).run()) == "3 ok, 1 failed, 2 skipped"


def test_retries_still_work():
    result = Scheduler(reg(Job("t", action=resolve("flaky:2"), retries=2), Job("u", deps=("t",)))).run()
    assert result.states == {"t": "ok", "u": "ok"} and result.attempts["t"] == 3


def test_all_ok_summary():
    assert report.summary(Scheduler(diamond()).run()) == "4 ok"


# --- cli -----------------------------------------------------------------------------

SPEC = """\
fetch:
lint:
configure: fetch
compile: configure | noop priority=2
docs: configure | noop priority=1
package: compile, docs
"""


def test_cli_plan(tmp_path, capsys):
    spec = tmp_path / "x.jobs"
    spec.write_text(SPEC)
    assert main(["plan", str(spec)]) == 0
    assert capsys.readouterr().out.splitlines() == [
        "wave 1: fetch, lint", "wave 2: configure", "wave 3: compile, docs", "wave 4: package"]


def test_cli_plan_limit(tmp_path, capsys):
    spec = tmp_path / "x.jobs"
    spec.write_text(SPEC)
    assert main(["plan", str(spec), "--max-parallel", "1"]) == 0
    assert capsys.readouterr().out.splitlines()[:2] == ["wave 1: fetch", "wave 2: configure"]


def test_cli_plan_cycle(tmp_path, capsys):
    spec = tmp_path / "x.jobs"
    spec.write_text("a: b\nb: a\n")
    assert main(["plan", str(spec)]) == 2
    assert "a -> b -> a" in capsys.readouterr().err


def test_cli_run_and_order_still_work(tmp_path, capsys):
    spec = tmp_path / "x.jobs"
    spec.write_text(SPEC + "bad: package | fail\nafter: bad\n")
    assert main(["run", str(spec)]) == 1
    out = capsys.readouterr().out
    assert out.splitlines()[-1] == "6 ok, 1 failed, 1 skipped"
    assert main(["order", str(spec)]) == 0
    assert capsys.readouterr().out.splitlines()[0] == "fetch"


def test_spec_parse_unchanged():
    registry = parse(SPEC)
    assert registry.get("compile").priority == 2 and registry.get("package").deps == ("compile", "docs")
