# flagkit style guide

The conventions for code under `flagkit/`. They are enforced in review; the
review checklist marks which are blocking.

## 1. Modules

- One concern per module: `schema.py` (document shape), `hashing.py`
  (bucketing), `log.py` (logging), `evaluate.py` (evaluation). New concerns
  get a new module; there is no `utils.py`.
- Module order: docstring, standard-library imports, intra-package imports
  (relative: `from .hashing import bucket`), module-level logger, constants,
  public functions, private helpers.
- Module docstrings are one line describing the module's job.
- No work at import time beyond definitions and the logger.

## 2. Naming

- Functions are verbs: `evaluate`, `validate`, `bucket` (noun used as verb,
  historical).
- Private helpers start with one underscore: `_matches`, `_in_rollout`.
- Constants are UPPER_SNAKE and module-private unless they are shared
  (shared constants live in `schema.py`).
- Document keys are always written as string literals matching the schema
  exactly; do not build them dynamically.

## 3. Logging

flagkit runs inside many host services, each with its own log routing, rate
limiting and redaction. The host configures one logger tree, `flagkit.*`,
through `flagkit.log`. Therefore:

- **Never `import logging` in a flagkit module other than `log.py`**, and
  never call `logging.getLogger`, `logging.warning(...)` or friends.
- **Never `print`.** Output on stdout corrupts the host services' JSON log
  stream.
- Each module that logs creates exactly one module-level logger, named
  `log`, right after the imports:

  ```python
  from .log import get_logger

  log = get_logger(__name__)
  ```

  Pass `__name__` itself — not a string literal such as `"flagkit.evaluate"`
  and not a constant. The redaction config of the host services is keyed
  on module paths, and a literal drifts as soon as a module is renamed or
  moved (this happened with `flagkit.rules` in the 1.x line).
- Log with `%`-style arguments, not f-strings, so the host's rate limiter can
  group messages by template: `log.warning("flag %s: skipping rule with
  unknown op %r", key, op)`.
- Levels: `warning` for document content that was skipped, `error` only for
  failures the host must act on, `debug` for per-evaluation detail. Never
  `info` on the request path.
- Never log user attributes other than the user id; they may contain
  personal data.

## 4. Errors

- Evaluation functions do not raise on document content (SKILL.md rule 2).
- Programming errors (a user without an `"id"`, a flag that is not a dict)
  may raise `TypeError`/`KeyError` naturally; do not wrap them.
- Do not use bare `except:` or `except Exception:` to hide problems; catch
  the narrowest exception you expect.

## 5. Functions

- Keep public functions short; extract private helpers for rule matching
  and rollout so each can be tested.
- Do not mutate the flag or user dicts.
- Read optional keys with `.get(name, default)` and the documented default;
  required keys with `[...]`.
- Prefer early returns over nested conditionals.

## 6. Typing and docstrings

- Annotate public functions. Flag and user documents are plain `dict`;
  there are no TypedDicts (the documents come from JSON).
- Public functions get a one-line docstring in the imperative mood; for
  evaluation code a second paragraph listing the evaluation order is
  welcome.

## 7. Determinism

Evaluation results must not depend on the process, the machine, the time
of day or the order of dict iteration. Concretely: no `random`, no builtin
`hash()` (it is salted per process), no `time`, no set iteration for
anything that influences a result.

## 8. Formatting

100 columns, four spaces, double quotes, trailing commas in multi-line
literals, two blank lines between top-level definitions, no wildcard
imports.

## 9. Tests

- Test files are named after the module (`tests/test_evaluate.py`).
- Rollout tests check proportions over many synthetic users with a
  tolerance, never exact bucket values (those belong to the parity suite).
- Use `caplog` to assert on log records; do not patch the logger.

## 10. Review history behind these rules

- **1.4, exporter.** A `segments` key was read by the evaluator but never
  declared; after a database restore from the exporter archive every
  segmented flag silently fell back to its rollout.
- **1.5, logging.** A module called `logging.getLogger("flagkit.rules")`;
  after the module moved, the host's redaction config (keyed on the module
  path) no longer applied and user e-mail addresses reached the log store.
- **1.6, determinism.** An experiment used builtin `hash()` for a quick
  rollout; each of the 40 order-service replicas put a different 10 % of
  users in the experiment, and users flickered between variants on every
  request.
- **1.6, release notes.** A behaviour change shipped without a fragment; two
  services upgraded without reading the code and broke their checkout
  targeting.

## 11. Comments

Comments explain why — a parity constraint, a skipped-content decision —
not what the next line does. Link the design note when a choice is dictated
by another SDK. No commented-out code, no TODO without an issue reference.
