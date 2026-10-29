"""What is waiting for whom."""

from __future__ import annotations


def inbox(workflow, actor) -> list[tuple[str, list[str]]]:
    """(doc_id, actions) for every document ``actor`` can act on, by id."""
    out = []
    for doc_id in workflow.store.ids():
        actions = workflow.available_actions(doc_id, actor)
        if actions:
            out.append((doc_id, actions))
    return out


def timeline(workflow, doc_id: str) -> list[str]:
    """The document history as text lines."""
    doc = workflow.store.get(doc_id)
    lines = []
    for h in doc.history:
        note = f" — {h.comment}" if h.comment else ""
        lines.append(f"{h.at} {h.actor} {h.action}: {h.source} -> {h.target}{note}")
    return lines
