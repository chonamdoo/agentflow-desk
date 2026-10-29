"""Where the guards are: ``"<test module>::<test function>"`` → exists?

The recovery matrix (``tests/recovery/``) and the concurrency index
(``tests/concurrency/``) name guards that live in other test modules. These
helpers read the test sources (``ast`` only — nothing is imported or run) so
a renamed or deleted guard turns the index guard RED.
"""

from __future__ import annotations

import ast
import re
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


REPO = TESTS.parent
_RUST_TEST_ATTR = re.compile(r"#\[(?:[a-z_]+::)?test\]")
_RUST_FN = re.compile(r"\bfn\s+([A-Za-z0-9_]+)")


@lru_cache(maxsize=None)
def _python_tests(rel: str) -> frozenset[str] | None:
    path = REPO / rel
    if not path.is_file():
        return None
    tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
    return frozenset(node.name for node in tree.body
                     if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) and node.name.startswith("test_"))


@lru_cache(maxsize=None)
def _rust_tests(rel: str) -> frozenset[str] | None:
    """``#[test]`` functions of one Rust source file (other attributes may sit in between)."""
    path = REPO / rel
    if not path.is_file():
        return None
    names: set[str] = set()
    pending = False
    for line in path.read_text(encoding="utf-8").splitlines():
        stripped = line.strip()
        if _RUST_TEST_ATTR.fullmatch(stripped):
            pending = True
            continue
        if pending:
            if stripped.startswith("#[") or not stripped or stripped.startswith("//"):
                continue
            found = _RUST_FN.search(stripped)
            if found:
                names.add(found.group(1))
            pending = False
    return frozenset(names)


def missing_paths(guards: list[str]) -> list[str]:
    """The guards of ``guards`` (``<repo-relative file>::<test>``) that name no test.

    A ``tests/**.py`` file is read with ``ast`` (module-level ``test_*``
    functions); a ``crates/**.rs`` file by its ``#[test]`` functions. Any other
    shape — no ``::``, another file kind, a missing file — is missing.
    """
    out = []
    for guard in guards:
        rel, sep, name = guard.partition("::")
        name = name.split("[", 1)[0]
        if rel.startswith("tests/") and rel.endswith(".py"):
            names = _python_tests(rel)
        elif rel.startswith("crates/") and rel.endswith(".rs"):
            names = _rust_tests(rel)
        else:
            names = None
        if not sep or names is None or name not in names:
            out.append(guard)
    return out
