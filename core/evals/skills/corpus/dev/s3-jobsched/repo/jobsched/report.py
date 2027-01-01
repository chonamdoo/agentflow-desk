"""Human-readable run reports."""

from __future__ import annotations

from collections import Counter

from jobsched.constants import STATES
from jobsched.scheduler import RunReport


def summary(report: RunReport) -> str:
    """E.g. "3 ok, 1 failed, 2 pending" — states in STATES order, zero counts omitted."""
    counts = Counter(report.states.values())
    parts = [f"{counts[state]} {state}" for state in STATES if counts[state]]
    return ", ".join(parts) if parts else "no jobs"


def format_report(report: RunReport) -> str:
    """One line per job in run order: name, state, attempts, error."""
    width = max((len(n) for n in report.order), default=4)
    lines = []
    for name in report.order:
        state = report.states[name]
        attempts = report.attempts.get(name, 0)
        line = f"{name.ljust(width)}  {state:<8} {attempts}"
        if name in report.errors:
            line += f"  {report.errors[name]}"
        lines.append(line.rstrip())
    lines.append(summary(report))
    return "\n".join(lines)
