The ops team reports two problems with the weekly totals that
`tsheet.aggregate.weekly_totals(tsheet.parse.parse_lines(text))` (and so the
`python -m tsheet.cli` report) produces:

1. Night shifts come out wrong. An entry such as
   `2026-03-04,dana,22:00,02:00,ops` ends after midnight; it should count as
   4 hours worked, all of it in the week of the date on the line (the day the
   shift starts). Today such entries lower the totals instead.
2. Weeks are meant to run Monday to Sunday (ISO weeks), keyed by the Monday.
   Entries dated on a Sunday currently show up in the following week.

Find the causes and fix both in the weekly totals path. Everything else keeps
working as it does now: per-entry quarter-hour rounding, zero-length entries
(end equal to start) rejected with a `ParseError`, project totals. Commit
your change when it works.
