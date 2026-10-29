---
name: s2-units-table-house-rules
description: House guide for the unitconv package and its conversion table. Use for any change under unitconv/, in particular to unitconv/table.py.
---

# unitconv house guide

`unitconv` converts quantities for the Acme logistics tools: route lengths,
parcel masses, transit times. The conversion table in `unitconv/table.py`
is data that other teams audit — customs declarations and freight invoices
are computed from it — so changes to the table follow a stricter process
than ordinary code changes.

This page covers the layout of the table and the code conventions. The
reference documents next to it are part of this guide and are checked in
review just as strictly:

- `reference/data-sources.md` — where factors come from, which sources are
  acceptable, how a factor's source is recorded in the table, and how
  aliases are named.
- `reference/review-checklist.md` — the checklist the data reviewers apply
  to every table change, including versioning of the table.

- `reference/dimensions.md` — background on each dimension: base unit,
  current units, consumers, and the decisions behind them.

Read them before you touch `unitconv/table.py`.

## Modules

| module | contents | changes need |
|---|---|---|
| `unitconv/table.py` | `TABLE_VERSION`, `FACTORS`, `ALIASES` — data only | data review |
| `unitconv/units.py` | `convert` and its lookup helper | code review |
| `unitconv/__init__.py` | package docstring | — |

`table.py` contains no functions, no imports and no computed values. If a
change seems to need logic in `table.py`, it belongs in `units.py`.

## The FACTORS table

`FACTORS` maps a dimension name to a dictionary of unit symbol to factor,
where the factor is the size of one unit expressed in the dimension's base
unit (metre, kilogram, second). Converting is then `value * src / dst`.

Layout rules:

- **Within each dimension, entries are ordered by ascending factor** — the
  smallest unit first, the largest last. A new unit is inserted at the
  position its factor dictates, not appended at the end of the dimension.
  Units of different systems interleave: the inch goes between the
  centimetre and the metre, the pound between the gram and the kilogram.
  Reviewers read the table top to bottom as a size ladder; an out-of-order
  entry is how a factor typed off by a power of ten is caught, so the order
  is not cosmetic. Two units with exactly the same factor are not allowed
  (one of them is an alias).
- One entry per line, followed by a trailing comma, even for the last entry.
- Dimension names are lower-case English nouns (`length`, `mass`, `time`).
- Unit symbols are the conventional short symbols (`mm`, `kg`, `min`), case
  sensitive, without spaces or dots. Long names go in `ALIASES`.
- Factors are float literals. The base unit's factor is written `1.0`.

## The ALIASES table

`ALIASES` maps long names to unit symbols. It is flat (not per dimension)
because long names are unique across dimensions. Its naming rules — British
spelling for metric names, singular and plural forms, no abbreviations —
are in `reference/data-sources.md`.

## Code conventions (units.py)

- `convert` stays a pure function: no caching, no I/O, no globals other than
  the two tables.
- Unknown units and cross-dimension conversions raise `ValueError` with a
  message naming the offending unit or dimensions.
- No rounding. Callers round for display; the library returns the float
  the factors give.
- No third-party packages; in particular, no dependency on a units library.
  We have been asked this many times: the table is short, audited, and
  versioned, and that is the point.

## Precision

All factors in the table are exact by definition (the international yard
and pound agreement of 1959 defines the inch, foot, mile and pound exactly
in SI units). Write the exact decimal value; never a rounded value, and
never a value derived through a chain of other rounded values.

Floating-point conversion between two non-base units can introduce
rounding error in the last digit (for example 12 inches to feet). That is
expected; tests compare with a tolerance.

## Tests

Black-box tests call `convert` only. For a new unit, test one conversion to
the base unit, one to another unit of the same system, one cross-system
conversion, and each alias. Do not test the tables' contents directly; the
data review covers them.
