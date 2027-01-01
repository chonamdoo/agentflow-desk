# Plugin names

This document defines what a plugin name is in `plugkit`, how names are
compared, and how aliases behave. It is referenced from the house guide
(`SKILL.md`) and is binding for every change to `plugkit/registry.py`.

## 1. Why names need rules

Plugin names come from configuration files written by people: `exporter:
CSV`, `exporter: csv `, `exporter: Csv`. Before names were normalised,
three services shipped configurations that worked in one environment and
failed in another because the registry there had been populated with a
differently-cased name. Names are now compared in one canonical form, and
that form is produced by exactly one function.

## 2. The canonical form

The canonical form of a name is produced by
`plugkit.names.canonical(name)`. Today it strips surrounding whitespace and
case-folds, but that definition belongs to `names.py` and is expected to
grow (Unicode normalisation is on the roadmap, and so is folding `_` into
`-`).

**Every public `Registry` method that takes a name passes it through
`canonical()` before using it** — before storing it, before looking it up,
before comparing it, before removing it. That covers `register` (the name
and each alias), `resolve`, `unregister` and anything you add later. Do not
re-implement the normalisation with `.strip()`, `.lower()`, `.casefold()`
or a regular expression in `registry.py`: when `canonical` changes, an
inline copy silently diverges and the registry starts accepting two names
that `canonical` considers equal. Reviewers search `registry.py` for
`lower(` and `casefold(`; a hit is a blocking comment.

It is fine (and expected) to call `canonical` once at the top of a method
and use the result for the rest of it.

## 3. Valid names

A valid name, after canonicalisation:

- is not empty;
- contains no whitespace inside it (`"csv export"` is not a name);
- does not start with an underscore (names starting with `_` are reserved
  for plugkit-internal test doubles).

Validation of these properties is planned for a later release and is not
part of the current API; do not add it in a feature change, because it
would turn existing (sloppy) configurations into hard failures without a
deprecation period. See `api-stability.md`, section 5.

## 4. Primary names and aliases

Each plugin has one primary name and zero or more aliases.

- Aliases are canonicalised exactly like primary names.
- An alias may not equal its own plugin's primary name; that is a conflict
  like any other, because it would register the same canonical string
  twice.
- An alias may not equal any other plugin's primary name or alias.
- Duplicate aliases within one registration (`aliases=["tsv", "TSV"]`) are
  a conflict as well, for the same reason.
- `resolve` accepts a primary name or an alias.
- `unregister` accepts a primary name only. Passing an alias raises
  `PluginNotFound`; removing a plugin by one of its nicknames is too easy to
  do by accident in configuration-driven code.
- `names()` lists primary names only.

## 5. Audit trail and names

The audit trail (see `SKILL.md`, "Auditing registry changes") records the
canonical primary name. Aliases are not audited separately; the
registration of a plugin with three aliases is one audit event.

## 6. Reserved names

The following canonical names are reserved by convention and should not be
used by plugins shipped from this repository: `default`, `none`, `all`,
`auto`. The registry does not enforce this (see section 3 on validation).

## 7. Examples

| written in configuration | canonical form | same plugin as |
|---|---|---|
| `CSV` | `csv` | `csv` |
| `  csv  ` | `csv` | `csv` |
| `Parquet` | `parquet` | `parquet` |
| `JSON-Lines` | `json-lines` | `json-lines` |

A registration `register("JSON-Lines", JsonLines, aliases=["jsonl", "NDJSON"])`
stores the primary name `json-lines` and the aliases `jsonl` and `ndjson`;
`resolve("NDJSON ")` returns a new `JsonLines()`; `names()` contains
`json-lines` but neither alias; `unregister("JSON-LINES")` removes all three
entries and records one `unregister` audit event for `json-lines`.

## 8. Error messages

`PluginNotFound` and `PluginConflict` carry the canonical name that failed,
so that a message shows `csv`, not `"  CSV "`. When an alias conflicts, the
error carries the alias, not the primary name of the registration that was
attempted.

## 9. History

- 0.1 — names compared verbatim.
- 0.2 — `names.canonical` introduced; registry methods migrated one at a
  time. The legacy `register` and `get` methods predate this and are being
  brought in line by the current work.

## 10. Frequently asked questions

**Why not canonicalise in the constructor of a `Name` type?** We tried a
`Name` value class in an early draft. It forced every caller to construct
`Name("csv")` and gave nothing that a single function call does not give.
Strings in, one function to normalise, strings stored.

**Can I canonicalise once in `register` and pass the result to a private
helper?** Yes. Private helpers receive canonical names and must not
canonicalise again (it is idempotent today, but double normalisation hides
mistakes in the call graph).

**Does `names()` return canonical names?** Yes; it returns the stored
primary names, which are canonical by construction.

**What does `canonical` do with non-string input?** It raises
`AttributeError`. The registry does not guard against that; type
annotations document the contract, and a non-string name is a programming
error at the call site.

**Do aliases appear in error messages?** Yes — a conflict on an alias names
the alias (section 8).
