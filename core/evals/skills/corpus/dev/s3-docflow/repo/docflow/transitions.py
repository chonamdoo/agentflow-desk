"""The transition table: which action moves a document from which state to which."""

from __future__ import annotations

from typing import NamedTuple

from docflow import roles, states


class Transition(NamedTuple):
    action: str
    source: str
    target: str
    role: str
    needs_comment: bool = False


TRANSITIONS: tuple[Transition, ...] = (
    Transition("submit", states.DRAFT, states.REVIEW, roles.AUTHOR),
    Transition("approve", states.REVIEW, states.APPROVED, roles.REVIEWER),
    Transition("reject", states.REVIEW, states.DRAFT, roles.REVIEWER, needs_comment=True),
    Transition("publish", states.APPROVED, states.PUBLISHED, roles.EDITOR),
    Transition("unpublish", states.PUBLISHED, states.APPROVED, roles.EDITOR),
    Transition("archive", states.PUBLISHED, states.ARCHIVED, roles.EDITOR),
)


def actions(table=TRANSITIONS) -> set[str]:
    return {t.action for t in table}


def leaving(state: str, table=TRANSITIONS) -> list[Transition]:
    """The transitions out of ``state``, in table order."""
    return [t for t in table if t.source == state]


def find(action: str, state: str, table=TRANSITIONS) -> Transition | None:
    return next((t for t in table if t.action == action and t.source == state), None)
