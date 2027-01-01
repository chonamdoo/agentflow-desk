"""The workflow engine. Generic over the transition table and the guards."""

from __future__ import annotations

from docflow import codes, guards, transitions
from docflow.audit import AuditLog, AuditRecord
from docflow.clock import SystemClock
from docflow.document import Document, HistoryEntry
from docflow.errors import WorkflowError


class Workflow:
    def __init__(self, store, audit: AuditLog | None = None, clock=None, table=transitions.TRANSITIONS):
        self.store = store
        self.audit = audit if audit is not None else AuditLog()
        self.clock = clock or SystemClock()
        self.table = table

    def _resolve(self, doc: Document, action: str, actor, comment: str | None):
        if action not in transitions.actions(self.table):
            raise WorkflowError(codes.UNKNOWN_ACTION, f"unknown action {action!r}")
        transition = transitions.find(action, doc.state, self.table)
        if transition is None:
            raise WorkflowError(codes.NOT_ALLOWED_FROM_STATE,
                                f"{doc.doc_id}: {action!r} is not allowed from {doc.state!r}")
        if not actor.has(transition.role):
            raise WorkflowError(codes.MISSING_ROLE, f"{actor.name} lacks the {transition.role!r} role for {action!r}")
        if transition.needs_comment and not (comment or "").strip():
            raise WorkflowError(codes.COMMENT_REQUIRED, f"{action!r} needs a comment")
        if action == "approve":
            self._check_approval(doc, actor)
        guards.run(action, doc, actor, transition, comment)
        return transition

    @staticmethod
    def _check_approval(doc: Document, actor) -> None:
        if actor.name == doc.author:
            raise WorkflowError("DF108", f"{doc.doc_id}: {actor.name} cannot approve their own document")
        if actor.name in doc.approvals:
            raise WorkflowError("DF109", f"{doc.doc_id}: {actor.name} already approved this round")

    def available_actions(self, doc_id: str, actor) -> list[str]:
        """Actions ``actor`` may fire on the document now (comment needs aside)."""
        doc = self.store.get(doc_id)
        out = []
        for transition in transitions.leaving(doc.state, self.table):
            if not actor.has(transition.role) or transition.action in out:
                continue
            try:
                if transition.action == "approve":
                    self._check_approval(doc, actor)
                guards.run(transition.action, doc, actor, transition, None)
            except WorkflowError:
                continue
            out.append(transition.action)
        return out

    def fire(self, doc_id: str, action: str, actor, comment: str | None = None) -> Document:
        doc = self.store.get(doc_id)
        transition = self._resolve(doc, action, actor, comment)
        at = self.clock.now()
        source = doc.state
        target = transition.target
        if transition.quorum > 1:
            doc.approvals = [*doc.approvals, actor.name]
            if len(doc.approvals) < transition.quorum:
                target = source
        if transition.clears_approvals:
            doc.approvals = []
        doc.state = target
        doc.version += 1
        doc.history.append(HistoryEntry(at, actor.name, action, source, doc.state, comment))
        self.audit.record(AuditRecord(at, doc.doc_id, actor.name, action, source, doc.state, doc.version))
        self.store.save(doc)
        return doc
