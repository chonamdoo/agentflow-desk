"""Plain text reports."""

from __future__ import annotations

from tsheet import clock
from tsheet.aggregate import person_week_projects, weekly_totals
from tsheet.model import Entry
from tsheet.periods import week_label


def weekly_report(entries: list[Entry]) -> str:
    """One block per (person, week) with a per-project breakdown."""
    lines = []
    for (person, start), minutes in sorted(weekly_totals(entries).items()):
        lines.append(f"{person} {week_label(start)} {clock.format_minutes(minutes)}")
        for project, project_minutes in sorted(person_week_projects(entries, person, start).items()):
            lines.append(f"  {project:<16} {clock.format_minutes(project_minutes)}")
    return "\n".join(lines)
