---
name: s2-log-parser-house-rules
description: House rules, style guide, API catalogue and review checklist for the logscan package. Use for any change under logscan/ or samples/.
---

# logscan house rules

logscan reads the platform's key=value logs for the incident tooling: the
on-call search CLI, the alert enricher and the nightly error-budget report.
The same log format is produced by the Go log shipper and the services'
logging adapters, and parsed in three places; logscan has to agree with the
other two parsers byte for byte on what is valid, what each field means,
and how a failure is classified.

The house rules are this file plus three reference documents. They are part
of the rules and contain rules not repeated here:

- `reference/style-guide.md` — module layout, naming, typing, the error
  model and how parse failures are raised.
- `reference/api-catalogue.md` — the shared modules (levels, timestamps,
  errors, models) and which one to use for what.
- `reference/review-checklist.md` — the reviewer's checklist, including the
  sample corpus that every grammar change must extend.

## Rules stated here

1. **Value types live in `logscan/models.py` as frozen, slotted
   dataclasses.** Every type that logscan returns to callers (records,
   sources, spans) is defined in `logscan/models.py`, decorated with
   `@dataclass(frozen=True, slots=True)` — both flags, spelled out. Not a
   `namedtuple`, not a `TypedDict`, not a plain class, and not defined in
   the module that produces it. The on-call CLI keeps millions of records
   in memory (`slots`), and the alert enricher hashes and caches them
   (`frozen`). Field order is the order the format defines.
2. **The parser is pure.** Parsing functions take a string and return a
   value or raise; no I/O, no logging, no global state, no caching.
3. **Standard library only.**
4. **No reformatting of untouched modules**, no drive-by renames.

## Before you commit

1. Read `reference/style-guide.md` (at least "Errors") and look up every
   helper in `reference/api-catalogue.md` before writing one.
2. Make the change, with tests.
3. Walk `reference/review-checklist.md`, including the sample corpus
   section.
4. Commit with a one-line imperative message.

## Glossary

- *Line*: one record of the log format, without its newline.
- *Token*: a space-separated unit of a line; quoted values are one token.
- *Field*: a `key=value` token.
- *Canonical level*: one of `DEBUG`, `INFO`, `WARNING`, `ERROR`,
  `CRITICAL`.
- *Reason*: the classification of a parse failure (`logscan.errors.Reason`).
