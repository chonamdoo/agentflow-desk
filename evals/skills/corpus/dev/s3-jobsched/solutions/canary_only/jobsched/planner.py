"""Plan a run as waves of jobs that may run side by side."""

from __future__ import annotations

from jobsched.constants import DEFAULT_MAX_PARALLEL
from jobsched.errors import InvalidJobError
from jobsched.graph import topo_order
from jobsched.registry import JobRegistry


def _ready(registry: JobRegistry, remaining: set[str], done: set[str]) -> list:
    """The remaining jobs whose dependencies are all done, in run order."""
    jobs = (registry.get(n) for n in remaining if all(d in done for d in registry.get(n).deps))
    return sorted(jobs, key=lambda job: job.sort_key)


def plan_batches(registry: JobRegistry, *, max_parallel: int = DEFAULT_MAX_PARALLEL) -> list[list[str]]:
    """Waves of job names: each job after all of its dependencies' waves,
    at most `max_parallel` per wave, higher priority first, then by name."""
    if max_parallel < 1:
        raise InvalidJobError(f"max_parallel must be >= 1, got {max_parallel}")
    topo_order(registry)  # validates and raises CycleError on a cycle
    done: set[str] = set()
    waves: list[list[str]] = []
    remaining = set(registry.names())
    while remaining:
        ready = _ready(registry, remaining, done)
        wave = [job.name for job in ready[:max_parallel]]
        waves.append(wave)
        done.update(wave)
        remaining.difference_update(wave)
    return waves
