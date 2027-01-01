"""The reports the command line can produce, by name."""

from __future__ import annotations

from surveykit.report import render_crosstab, render_frequency, render_ratings

REPORTS = {
    "frequency": render_frequency,
    "ratings": render_ratings,
    "cross-tab": render_crosstab,
}


def names() -> list[str]:
    return sorted(REPORTS)


def run(name: str, *args, **kwargs) -> str:
    try:
        renderer = REPORTS[name]
    except KeyError:
        raise ValueError(f"unknown report {name!r}; choose from {', '.join(names())}") from None
    return renderer(*args, **kwargs)
