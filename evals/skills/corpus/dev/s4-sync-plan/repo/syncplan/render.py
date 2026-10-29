"""Human-readable plans."""

from __future__ import annotations

from collections import Counter
from collections.abc import Sequence

from syncplan.model import KINDS, Action


def render_action(action: Action) -> str:
    if action.kind == "move":
        return f"move    {action.source} -> {action.path}"
    return f"{action.kind:<7} {action.path}"


def summary(actions: Sequence[Action]) -> str:
    counts = Counter(a.kind for a in actions)
    parts = [f"{counts[k]} {k}" for k in KINDS if counts[k]]
    return ", ".join(parts) if parts else "nothing to do"


def render_plan(actions: Sequence[Action]) -> str:
    return "\n".join([*(render_action(a) for a in actions), summary(actions)])
