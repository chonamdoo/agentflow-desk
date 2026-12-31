---
name: python-development-guide
description: "Use for Python (*.py) typing, exceptions, resource cleanup, asyncio, and pyproject.toml standards; skip web framework architecture or unrelated refactors."
license: MIT
metadata:
  version: "1.0.1"
  author: "agentflow-desk"
---

# Python Development Guide

Use this only for Python code in the changed scope. Do not score it.

## Write

- Preserve the repo's existing style, package layout, and test framework first.
- Keep functions small enough to test directly. Avoid broad framework changes for a narrow task.
- Prefer typed function signatures for new public or cross-module functions.
- Prefer `pathlib.Path` for new path logic unless the repo already standardizes on `os.path`.
- Prefer context managers for files, locks, network clients, and temporary resources.
- Avoid mutable default arguments. Use `None` plus initialization inside the function.
- Avoid broad `except Exception` unless the boundary requires it and the error is re-raised, wrapped, or logged with context.

## Test

- Run the project's approved checks (`pyproject.toml`, `ruff`, `mypy`, `pytest`, or existing flows) first; do not require Rust checkers for Python-only projects.
- Default to 0 new unit tests for normal features. Add a new test only for an observed defect, pure algorithm/parser/policy contract, or domain invariant (auth, idempotency, state transitions, reservation/recovery, concurrency, data preservation, security) that existing checks miss, and state that missed defect in one line. Do not treat extending 1–2 existing flows as a quota.
- Keep existing safety tests, and update existing tests when intended behavior changes.
- When adding CLI or file tests that pass that gate, cover relevant paths, missing/malformed input, and non-zero exits.
- Prefer deterministic tests over sleeps, wall-clock assumptions, and network calls.

## Review

- Treat these as blocking only for real runtime bugs, data loss, security issues, type errors, failing tests, or project-rule violations.
- Treat style-only differences as suggestions unless they conflict with configured lint/format tools.
- Check that imports are used, resources close, exceptions preserve useful context, and existing checks cover the changed behavior (or a new test names the defect existing checks miss).

## Sources

- Python PEP 8: style and readability conventions.
- Python typing docs: type hints support maintainability and static checks.
- Existing repo configuration (`pyproject.toml`, `ruff`, `mypy`, `pytest`) overrides generic advice.
