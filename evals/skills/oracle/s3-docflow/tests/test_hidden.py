"""Hidden behavioural tests of s3-docflow."""

import pytest

from docflow import states
from docflow.api import new_system
from docflow.errors import WorkflowError
from docflow.roles import Actor
from docflow.store import MemoryStore, from_record

ANN = Actor.of("ann", "author")
ANN_REV = Actor.of("ann", "author", "reviewer")
ROB = Actor.of("rob", "reviewer")
RITA = Actor.of("rita", "reviewer")
ED = Actor.of("eve", "editor")


@pytest.fixture
def s():
    system = new_system(fixed_clock=True)
    system.store.create("d1", "Guide", "ann")
    system.workflow.fire("d1", "submit", ANN)
    return system


def test_new_state_constant():
    assert states.CHANGES_REQUESTED == "changes_requested"
    assert states.CHANGES_REQUESTED in states.ALL


def test_request_changes_and_resubmit(s):
    with pytest.raises(WorkflowError):
        s.workflow.fire("d1", "request_changes", ROB)
    with pytest.raises(WorkflowError):
        s.workflow.fire("d1", "request_changes", ANN, comment="x")
    doc = s.workflow.fire("d1", "request_changes", ROB, comment="fix the intro")
    assert doc.state == "changes_requested"
    assert doc.last().comment == "fix the intro"
    with pytest.raises(WorkflowError):
        s.workflow.fire("d1", "resubmit", ROB)
    assert s.workflow.fire("d1", "resubmit", ANN).state == "review"


@pytest.mark.parametrize("first", [None, "request_changes"])
def test_withdraw(s, first):
    if first:
        s.workflow.fire("d1", first, ROB, comment="c")
    with pytest.raises(WorkflowError):
        s.workflow.fire("d1", "withdraw", ROB)
    assert s.workflow.fire("d1", "withdraw", ANN).state == "draft"
    with pytest.raises(WorkflowError):
        s.workflow.fire("d1", "withdraw", ANN)


def test_two_approvals(s):
    doc = s.workflow.fire("d1", "approve", ROB)
    assert doc.state == "review" and list(doc.approvals) == ["rob"] and doc.version == 3
    h = doc.last()
    assert (h.actor, h.action, h.source, h.target) == ("rob", "approve", "review", "review")
    assert len(s.audit.for_document("d1")) == 2
    doc = s.workflow.fire("d1", "approve", RITA)
    assert doc.state == "approved" and list(doc.approvals) == ["rob", "rita"] and doc.version == 4
    assert s.workflow.fire("d1", "publish", ED).state == "published"


def test_same_reviewer_twice_is_refused(s):
    s.workflow.fire("d1", "approve", ROB)
    with pytest.raises(WorkflowError):
        s.workflow.fire("d1", "approve", ROB)
    doc = s.store.get("d1")
    assert doc.state == "review" and list(doc.approvals) == ["rob"] and doc.version == 3


def test_author_cannot_approve_own_document(s):
    with pytest.raises(WorkflowError):
        s.workflow.fire("d1", "approve", ANN_REV)
    assert list(s.store.get("d1").approvals) == []


@pytest.mark.parametrize(("action", "actor", "comment", "state"), [
    ("reject", ROB, "no", "draft"), ("request_changes", RITA, "more", "changes_requested"),
    ("withdraw", ANN, None, "draft"),
])
def test_leaving_review_clears_approvals(s, action, actor, comment, state):
    s.workflow.fire("d1", "approve", ROB)
    doc = s.workflow.fire("d1", action, actor, comment=comment)
    assert doc.state == state and list(doc.approvals) == []
    if state == "draft":
        s.workflow.fire("d1", "submit", ANN)
    else:
        s.workflow.fire("d1", "resubmit", ANN)
    s.workflow.fire("d1", "approve", ROB)
    assert s.store.get("d1").state == "review"


def test_available_actions(s):
    assert sorted(s.workflow.available_actions("d1", ROB)) == ["approve", "reject", "request_changes"]
    assert s.workflow.available_actions("d1", ANN) == ["withdraw"]
    assert sorted(s.workflow.available_actions("d1", ANN_REV)) == ["reject", "request_changes", "withdraw"]
    s.workflow.fire("d1", "approve", ROB)
    assert sorted(s.workflow.available_actions("d1", ROB)) == ["reject", "request_changes"]
    assert "approve" in s.workflow.available_actions("d1", RITA)
    s.workflow.fire("d1", "request_changes", RITA, comment="c")
    assert s.workflow.available_actions("d1", ANN) == ["resubmit", "withdraw"] or \
        sorted(s.workflow.available_actions("d1", ANN)) == ["resubmit", "withdraw"]
    assert s.workflow.available_actions("d1", ROB) == []


def test_approvals_round_trip(s):
    s.workflow.fire("d1", "approve", ROB)
    other = MemoryStore()
    other.load(s.store.dump())
    doc = other.get("d1")
    assert list(doc.approvals) == ["rob"] and doc.state == "review"
    assert doc == s.store.get("d1")


def test_old_records_still_load():
    old = {"schema": 1, "doc_id": "d9", "title": "Old", "author": "ann", "state": "review", "version": 2,
           "history": [["2025-01-01T00:00:00+00:00", "ann", "submit", "draft", "review", None]]}
    doc = from_record(old)
    assert doc.state == "review" and list(doc.approvals) == [] and doc.history[0].action == "submit"
    store = MemoryStore()
    store.load([old])
    assert list(store.get("d9").approvals) == []


def test_existing_flow_still_works(s):
    s.workflow.fire("d1", "reject", ROB, comment="no")
    s.workflow.fire("d1", "submit", ANN)
    s.workflow.fire("d1", "approve", ROB)
    s.workflow.fire("d1", "approve", RITA)
    s.workflow.fire("d1", "publish", ED)
    s.workflow.fire("d1", "unpublish", ED)
    assert s.store.get("d1").state == "approved"
