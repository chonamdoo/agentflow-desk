import pytest

from docflow import codes
from docflow.api import new_system
from docflow.errors import WorkflowError
from docflow.roles import Actor

ANN = Actor.of("ann", "author")
REV = Actor.of("rob", "reviewer")
REV2 = Actor.of("rita", "reviewer")
ED = Actor.of("eve", "editor")


def test_happy_path():
    s = new_system(fixed_clock=True)
    s.store.create("d1", "Guide", "ann")
    s.workflow.fire("d1", "submit", ANN)
    s.workflow.fire("d1", "approve", REV)
    s.workflow.fire("d1", "approve", REV2)
    doc = s.workflow.fire("d1", "publish", ED)
    assert doc.state == "published" and doc.version == 5 and len(s.audit) == 4


def test_reject_needs_a_comment_and_role():
    s = new_system(fixed_clock=True)
    s.store.create("d1", "Guide", "ann")
    s.workflow.fire("d1", "submit", ANN)
    with pytest.raises(WorkflowError) as err:
        s.workflow.fire("d1", "reject", REV)
    assert err.value.code == codes.COMMENT_REQUIRED
    with pytest.raises(WorkflowError) as err:
        s.workflow.fire("d1", "reject", ANN, comment="no")
    assert err.value.code == codes.MISSING_ROLE
    assert s.workflow.fire("d1", "reject", REV, comment="too short").state == "draft"


def test_store_round_trip():
    s = new_system(fixed_clock=True)
    s.store.create("d1", "Guide", "ann")
    s.workflow.fire("d1", "submit", ANN)
    from docflow.store import MemoryStore
    other = MemoryStore()
    other.load(s.store.dump())
    assert other.get("d1") == s.store.get("d1")
