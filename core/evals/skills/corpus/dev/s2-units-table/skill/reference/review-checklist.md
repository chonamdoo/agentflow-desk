# Data review checklist for unitconv/table.py

Every pull request that changes `unitconv/table.py` is reviewed by one of
the data reviewers (logistics finance) in addition to the code review. The
data reviewer works through this checklist; authors are asked to work
through it before requesting review, and to say in the pull request
description that they did.

Items marked **(blocking)** must be satisfied for the change to merge.

## A. Versioning

- **(blocking)** `TABLE_VERSION` is incremented by exactly one in every
  pull request that changes `FACTORS` or `ALIASES` — adding, removing or
  changing any entry, however small. One pull request, one increment, no
  matter how many entries it touches: a change that adds four units moves
  the version from `N` to `N + 1`, not `N + 4`, and not `N + 2` "to leave
  room". `TABLE_VERSION` stays an `int` literal.
- Do not change `TABLE_VERSION` in pull requests that do not change the
  tables (code-only changes to `units.py`, documentation).
- If two table changes are in review at the same time, the second to merge
  rebases and takes the next number; versions are never shared.

Why: every invoice and declaration records the table version it was
computed with. Auditors reconstruct historical amounts by checking out the
table at that version, which only works if each version identifies exactly
one state of the table.

## B. Factors

- **(blocking)** Each new factor is traceable to an acceptable source and
  the source is recorded as described in `data-sources.md`, section 2.
- **(blocking)** The ordering rule of the house guide (`SKILL.md`, "The
  FACTORS table") holds for every dimension after the change.
- The factor literal reproduces the source exactly (`data-sources.md`,
  section 3).
- The new unit does not duplicate an existing factor in the same dimension.
- No existing factor changed. Correcting a factor is a separate pull request
  with its own incident reference.

## C. Aliases

- Every new symbol has its singular and plural long names.
- Aliases follow the naming and grouping rules in `data-sources.md`,
  section 4.
- No alias points at a symbol that does not exist.

## D. Structure

- `table.py` still contains only `TABLE_VERSION`, `FACTORS` and `ALIASES`
  and the module docstring and comments.
- No new dimension without a data-review decision. (Adding units to an
  existing dimension needs none.)
- Formatting: one entry per line, four-space indentation inside each
  dimension (eight spaces in total), trailing commas.

## E. Tests

- Black-box tests for the new units (see the house guide, "Tests").
- Tests use a relative tolerance (`pytest.approx`) for conversions between
  two non-base units.

## F. Pull request description

The description contains:

1. the list of units added or changed, with their factors;
2. the source page for each (for example "NIST SP 811 B.8, p. 51");
3. the old and new `TABLE_VERSION`;
4. "checklist done", or the items deviated from and why.

## Appendix: frequently made mistakes

These are, in order, the comments data reviewers leave most often:

1. **Version not bumped**, or bumped by the number of units added. See A.
2. **Unit appended at the end of its dimension** instead of being inserted
   at its size. See B and the house guide.
3. **Source comment missing, misspelled, or on the wrong line.** The audit
   tool only accepts the exact form in `data-sources.md`.
4. **Rounded factor**, typically the pound written as `0.4536`.
5. **Plural alias missing**, typically for irregular plurals.
6. **Source comment added to an SI unit.** SI units carry none.

## Appendix: release

Table changes ship with the next weekly release of the logistics tools. The
release notes list the new `TABLE_VERSION` and the provenance lines
generated from the source comments. Nothing in the pull request needs to
change for the release; do not edit release notes by hand.

## Appendix: an example pull request description

> Adds the yard to `length`.
>
> | unit | factor | source |
> |---|---|---|
> | `yd` | 0.9144 | NIST SP 811 B.8, p. 52 |
>
> Ladder: `mm < cm < m < yd`? No — `cm 0.01 < yd 0.9144 < m 1.0`; inserted
> between `cm` and `m`.
>
> Aliases: `yard`, `yards`.
>
> `TABLE_VERSION`: 12 → 13.
>
> Checklist done, no deviations.

(This is an illustration only; the yard is not in the table.) Note how the
author caught their own ordering slip while writing the ladder — that is
exactly what the ladder line in the description is for.
