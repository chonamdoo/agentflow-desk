"""Per-action guards.

A guard is a function ``(doc, actor, transition, comment) -> None`` registered
for one action with ``@guard("<action>")``. It raises WorkflowError to refuse
the action. The engine runs every guard of an action, in registration order,
after the state, role and comment checks.
"""

from __future__ import annotations

from typing import Callable

from docflow import codes
from docflow.errors import WorkflowError

Guard = Callable[..., None]
GUARDS: dict[str, list[Guard]] = {}


def guard(action: str):
    def register(fn: Guard) -> Guard:
        GUARDS.setdefault(action, []).append(fn)
        return fn

    return register


def run(action: str, doc, actor, transition, comment) -> None:
    for fn in GUARDS.get(action, ()):
        fn(doc, actor, transition, comment)


def _not_own_document(doc, actor, transition, comment) -> None:
    if actor.name == doc.author:
        raise WorkflowError(codes.SELF_APPROVAL, f"{doc.doc_id}: {actor.name} cannot approve their own document")


def _once_per_round(doc, actor, transition, comment) -> None:
    if actor.name in doc.approvals:
        raise WorkflowError(codes.ALREADY_APPROVED, f"{doc.doc_id}: {actor.name} already approved this round")


@guard("publish")
def _needs_title(doc, actor, transition, comment) -> None:
    if not doc.title.strip():
        raise WorkflowError(codes.GUARD_FAILED, f"{doc.doc_id}: a document needs a title to be published")


GUARDS.setdefault("approve", []).extend([_not_own_document, _once_per_round])
