"""Convenience wiring."""

from __future__ import annotations

from dataclasses import dataclass

from docflow.audit import AuditLog
from docflow.clock import FixedClock, SystemClock
from docflow.engine import Workflow
from docflow.store import MemoryStore


@dataclass
class System:
    store: MemoryStore
    audit: AuditLog
    workflow: Workflow


def new_system(fixed_clock: bool = False) -> System:
    store, audit = MemoryStore(), AuditLog()
    clock = FixedClock() if fixed_clock else SystemClock()
    return System(store, audit, Workflow(store, audit, clock))
