# Data sources of the conversion table

The conversion table is audited data. A freight invoice computed with a
wrong factor is a financial error, and a customs declaration computed with
one is a compliance incident. This document says which sources a factor may
come from, how the source is recorded in `unitconv/table.py`, and how
aliases are named.

## 1. Acceptable sources

In order of preference:

1. **SI definitions** (BIPM SI Brochure, 9th edition). Covers every metric
   prefix of the metre, gram and second.
2. **NIST Special Publication 811** (Guide for the Use of the International
   System of Units), Appendix B.8 "Factors for units listed alphabetically"
   and B.9 "Factors for units listed by kind of quantity". Covers US
   customary and imperial units.
3. National legislation, only for units that NIST SP 811 does not list, and
   only with a data-review sign-off naming the statute.

Not acceptable: Wikipedia, search-engine answers, spreadsheets from other
teams, other software libraries, or "well-known" values. If you cannot
point at the page of one of the sources above, the factor does not go in.

## 2. Recording the source in the table

SI units are definitional and carry no source annotation; the metric
entries in the table have none, and none should be added.

**Every non-SI unit's entry carries a trailing source comment on the same
line, of exactly this form:**

```python
        "ft": 0.3048,  # src: NIST SP 811 B.8
```

- The comment starts with `# src: ` (lower-case `src`, a colon, one space).
- The source is written `NIST SP 811` followed by the appendix section
  (`B.8` or `B.9`), with no punctuation in between. Do not write
  `NIST 811`, `SP811`, `NIST Special Publication 811`, `NIST SP-811` or a
  URL; the audit tooling matches the canonical spelling.
- The comment is on the same physical line as the entry, after the trailing
  comma. Not on the line above, not in a block at the end of the
  dictionary, not in the module docstring, not in the commit message.
- One comment per entry; units added together each get their own comment,
  even when they share a source.

The audit tool extracts these comments to produce the quarterly data
provenance report. An entry without a well-formed comment shows up in that
report as "unsourced" and is escalated to the data owner, who will revert
it.

For statute-sourced units (case 3 above), the comment is
`# src: statute <citation>` and the pull request links the sign-off.

## 3. Writing the factor

- Write the factor exactly as the source gives it, as a float literal:
  `0.45359237`, not `0.4536`, not `453.59237 / 1000`.
- If NIST SP 811 marks a factor as exact (bold in the printed edition), the
  literal must reproduce every digit. If it is not exact, use all digits the
  source gives and say so in the pull request.
- No scientific notation for factors between `1e-6` and `1e6`; write the
  decimal.

## 4. Aliases

Every unit symbol has long-name aliases in `ALIASES`:

- singular and plural forms (`"inch"`, `"inches"`);
- British spelling for metric units (`metre`, `litre`, `tonne`), US
  spelling is not added as an alias (it would double the table for no
  audit benefit; the UI layer maps it);
- irregular plurals spelled out (`"foot"`, `"feet"`);
- no abbreviations with dots (`"in."` is not an alias), no capitalised
  forms (lookup is case sensitive and long names are lower-case);
- aliases sit in `ALIASES` grouped by dimension, in the same order as their
  symbols in `FACTORS`, singular before plural. This keeps the alias block
  reviewable next to the factor block.

An alias never points at another alias, and a long name is never also a
symbol.

## 5. Units we decided not to add

| unit | reason |
|---|---|
| nautical mile | ambiguous symbol (`nmi`, `NM`, `M`); routing team uses km |
| stone | not used by any consumer |
| US survey foot | withdrawn by NIST at the end of 2022; use `ft` |
| short / long ton | ambiguous with `t`; customs uses kg |
| month, year | not fixed lengths of time |

Re-opening one of these needs a data-review decision, not just a pull
request.

## 6. Worked example of a provenance line

The provenance report shows one line per sourced entry:

```
length  ft   0.3048       NIST SP 811 B.8   table v12
```

It is generated from the `# src:` comment and the `TABLE_VERSION` of the
release (see `review-checklist.md`, versioning). Both have to be right for
the line to be produced; a missing comment drops the entry from the report
and a stale version attributes it to the wrong release.
