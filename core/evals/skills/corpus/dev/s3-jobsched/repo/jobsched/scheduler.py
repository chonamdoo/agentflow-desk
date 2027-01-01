"""Run the jobs of a registry in dependency order."""

from __future__ import annotations

from dataclasses import dataclass, field

from jobsched.constants import STATE_FAILED, STATE_OK, STATE_PENDING
from jobsched.events import EventLog
from jobsched.graph import topo_order
from jobsched.job import Job
from jobsched.registry import JobRegistry


@dataclass
class RunReport:
    """Outcome of one run."""

    order: list[str]
    states: dict[str, str]
    attempts: dict[str, int] = field(default_factory=dict)
    errors: dict[str, str] = field(default_factory=dict)

    @property
    def ok(self) -> bool:
        return all(state == STATE_OK for state in self.states.values())

    def jobs_in(self, state: str) -> list[str]:
        return [name for name in self.order if self.states[name] == state]


class Scheduler:
    """Runs jobs one at a time in topological order.

    A failing job (after its retries) stops the run: the remaining jobs
    stay pending.
    """

    def __init__(self, registry: JobRegistry, events: EventLog | None = None):
        self.registry = registry
        self.events = events if events is not None else EventLog()

    def _attempt(self, job: Job) -> tuple[bool, int, str]:
        attempts = 0
        last_error = ""
        while attempts <= job.retries:
            attempts += 1
            try:
                job.action()
            except Exception as err:  # an action may raise anything
                last_error = f"{type(err).__name__}: {err}"
                if attempts <= job.retries:
                    self.events.emit("job.retry", job=job.name, attempt=attempts)
                continue
            return True, attempts, ""
        return False, attempts, last_error

    def run(self) -> RunReport:
        order = topo_order(self.registry)
        report = RunReport(order=order, states={name: STATE_PENDING for name in order})
        self.events.emit("run.started", jobs=len(order))
        for name in order:
            job = self.registry.get(name)
            self.events.emit("job.started", job=name)
            ok, attempts, error = self._attempt(job)
            report.attempts[name] = attempts
            if ok:
                report.states[name] = STATE_OK
                self.events.emit("job.ok", job=name, attempts=attempts)
                continue
            report.states[name] = STATE_FAILED
            report.errors[name] = error
            self.events.emit("job.failed", job=name, error=error)
            break
        self.events.emit("run.finished", ok=report.ok)
        return report
