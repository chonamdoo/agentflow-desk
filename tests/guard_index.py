"""Where the guards are: ``"<test module>::<test function>"`` → exists?

The recovery matrix (``tests/recovery/``) and the concurrency index
(``tests/concurrency/``) name guards that live in other test modules. These
helpers read the test sources (``ast`` only — nothing is imported or run) so
a renamed or deleted guard turns the index guard RED.
"""

from __future__ import annotations

import ast
from functools import lru_cache
from pathlib import Path

TESTS = Path(__file__).resolve().parent


@lru_cache(maxsize=1)
def guard_functions() -> dict[str, frozenset[str]]:
    """``module stem → test function names`` for every ``test_*.py`` under ``tests/``."""
    out: dict[str, set[str]] = {}
    for path in sorted(TESTS.rglob("test_*.py")):
        if any(part.startswith(".") or part == "__pycache__" for part in path.relative_to(TESTS).parts):
            continue  # a virtualenv or cache under tests/ is not a guard
        tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
        names = out.setdefault(path.stem, set())
        for node in tree.body:
            if isinstance(node, ast.FunctionDef) and node.name.startswith("test_"):
                names.add(node.name)
    return {stem: frozenset(names) for stem, names in out.items()}


def missing(guards: list[str]) -> list[str]:
    """The guards of ``guards`` that name no test function."""
    index = guard_functions()
    out = []
    for guard in guards:
        module, _, name = guard.partition("::")
        if name not in index.get(module, frozenset()):
            out.append(guard)
    return out
