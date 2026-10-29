"""Errors of jobsched. Every class carries a stable `code` (see docs/ERRORS.md)."""


class SchedulerError(ValueError):
    """Base error of jobsched."""

    code = "JS000"


class InvalidJobError(SchedulerError):
    """A job definition is malformed."""

    code = "JS001"


class DuplicateJobError(SchedulerError):
    """Two jobs share a name."""

    code = "JS002"


class UnknownJobError(SchedulerError):
    """A lookup names a job that does not exist."""

    code = "JS003"


class MissingDependencyError(SchedulerError):
    """A job depends on a job that does not exist."""

    code = "JS004"

    def __init__(self, job: str, dep: str):
        super().__init__(f"job {job!r} depends on unknown job {dep!r}")
        self.job = job
        self.dep = dep


class SpecSyntaxError(SchedulerError):
    """A spec file line does not parse."""

    code = "JS005"

    def __init__(self, lineno: int, message: str):
        super().__init__(f"line {lineno}: {message}")
        self.lineno = lineno


class CycleError(SchedulerError):
    """The dependency graph has a cycle; `.cycle` is one cycle's path."""

    code = "JS006"

    def __init__(self, cycle: list[str]):
        super().__init__("dependency cycle: " + " -> ".join(cycle))
        self.cycle = cycle
