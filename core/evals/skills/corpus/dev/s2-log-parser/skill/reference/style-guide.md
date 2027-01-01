# logscan style guide

How code under `logscan/` is written. The review checklist marks which
items block a merge.

## 1. Modules

- One concern per module: `parser.py` (line grammar), `levels.py` (level
  names), `timeutil.py` (timestamps), `errors.py` (errors), `models.py`
  (value types). New concerns get a new module; there is no `utils.py`.
- Module order: one-line docstring, standard-library imports, relative
  intra-package imports (`from .levels import normalize_level`), module
  constants, public functions, private helpers.
- Nothing runs at import time beyond definitions.

## 2. Naming

- Public functions are verbs: `parse_line`, `normalize_level`.
- Private helpers start with one underscore: `_tokenize`, `_split_field`.
- Constants are UPPER_SNAKE; module-private constants start with `_`.
- Field keys and values are strings; do not convert values to numbers in
  the parser (the consumers decide types).

## 3. Typing

- Annotate every function, public or private: all parameters and the return
  type. `dict[str, str]`, `list[str]`, `X | None`; no `typing.Dict`,
  `Optional`.
- Return the model types from `models.py`, never tuples or dicts, from
  public functions.

## 4. Errors

Parse failures are counted per reason by the error-budget report, and the
Go and adapter parsers use the same reason labels, so the classification of
a failure is part of the format's contract.

- **Every parse failure raises `logscan.errors.LogParseError`, constructed
  with exactly two positional arguments: the offending line and a member of
  `logscan.errors.Reason`** — `raise LogParseError(line, Reason.BAD_FIELD)`.
  No other exception type is raised from `parser.py` (not `ValueError`, not
  `KeyError`, not a subclass you define), no keyword arguments, no strings
  or numbers in place of the reason (`LogParseError(line, "bad_field")`
  produces a metric label the dashboards do not know), no extra arguments.
- Use the member that matches the failure: `BLANK_LINE` for an empty or
  whitespace-only line, `BAD_TIMESTAMP` for the first token,
  `BAD_LEVEL` for a missing or unknown level, `BAD_FIELD` for a token that
  is not `key=value` with a non-empty key, `UNTERMINATED_QUOTE` for an open
  double quote. Do not add members in a feature change; a new member needs
  the shipper team's agreement because their parser must emit it too.
- Pass the original line (as given, before stripping) so the on-call CLI
  can show it.
- When a helper raises (for example `parse_rfc3339` raises `ValueError`),
  catch that specific exception and raise `LogParseError` from it with
  `from None`; never let the helper's exception escape.
- Never catch `Exception`.

## 5. Grammar code

- Tokenize in one pass over the characters; do not split on spaces and
  re-join quoted pieces (that loses runs of spaces inside quotes).
- No regular expressions in `parser.py`: the grammar is simple enough for a
  character loop, and the regex-based 1.x parser had two catastrophic
  backtracking incidents on adversarial lines.
- Strip the line once at the start; work on the stripped copy.
- Fields are collected into a dict in order of appearance; a repeated key
  overwrites the earlier value.

## 6. Docstrings

- One imperative line ending with a period:
  `"""Parse one key=value log line into a LogRecord."""`.
- For `parse_line`, a second paragraph listing the failure reasons is
  welcome.
- Model classes: one line saying what the value is.

## 7. Comments

Explain format decisions with a reference to the format spec section
("no escapes inside quotes, spec §3.2"), not the mechanics of the code.

## 8. Formatting

100 columns, four spaces, double quotes, trailing commas in multi-line
literals, two blank lines between top-level definitions, sorted imports.

## 9. Tests

- Parametrized tests: one case per grammar rule and one per failure reason.
- Assert on `LogParseError.reason` in tests of failures.
- Load the sample corpus (`samples/*.log`) in a test: every line of
  `valid.log` parses and every line of `invalid.log` raises.

## 10. Incident notes behind these rules

- **1.7, backtracking.** The regex-based parser took 40 seconds on a line
  with an unbalanced quote and 5 000 `=` characters; the on-call CLI hung
  during an incident. The 2.0 parser is a character loop.
- **2.1, reason drift.** A parse failure was raised with the string
  `"bad-field"`; the error-budget report counted it under an unknown label
  and the logging-quality SLO looked healthy for a month while one service
  emitted 3 % malformed lines.
- **2.2, memory.** The CLI's `--since 7d` search held 9 million records;
  the record type was a plain class with a `__dict__` and the CLI was
  OOM-killed. Value types have been slotted dataclasses since.
- **2.4, aliases.** The .NET adapters log `Information`; the enricher had
  its own level table and dropped every .NET line as unknown-level.

## 11. Performance

The parser handles about a million lines per minute in the nightly report.
Keep the tokenizer a single pass; avoid building intermediate lists of
characters; do not copy the line more than once. Do not optimise beyond
that: clarity matters more than the last 10 %.
