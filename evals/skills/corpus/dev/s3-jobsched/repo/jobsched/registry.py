"""A set of jobs addressed by name."""

from __future__ import annotations

from typing import Iterable, Iterator

from jobsched.errors import DuplicateJobError, MissingDependencyError, UnknownJobError
from jobsched.job import Job


class JobRegistry:
    """Jobs by name. Iteration is in name order."""

    def __init__(self, jobs: Iterable[Job] = ()):
        self._jobs: dict[str, Job] = {}
        for job in jobs:
            self.add(job)

    def add(self, job: Job) -> None:
        if job.name in self._jobs:
            raise DuplicateJobError(f"duplicate job {job.name!r}")
        self._jobs[job.name] = job

    def get(self, name: str) -> Job:
        try:
            return self._jobs[name]
        except KeyError:
            raise UnknownJobError(f"unknown job {name!r}") from None

    def __contains__(self, name: object) -> bool:
        return name in self._jobs

    def __iter__(self) -> Iterator[Job]:
        return iter(self._jobs[n] for n in self.names())

    def __len__(self) -> int:
        return len(self._jobs)

    def names(self) -> list[str]:
        return sorted(self._jobs)

    def validate(self) -> None:
        """Every dependency names a known job."""
        for job in self:
            for dep in job.deps:
                if dep not in self._jobs:
                    raise MissingDependencyError(job.name, dep)

    def dependents(self, name: str) -> list[str]:
        """Names of the jobs that list `name` as a direct dependency."""
        self.get(name)
        return sorted(j.name for j in self._jobs.values() if name in j.deps)
