# tsheet

Timesheet aggregation for the ops team. Input is a CSV-like text with one
entry per line:

    date,person,start,end,project
    2026-03-02,alice,09:00,12:30,billing

`tsheet.parse.parse_lines` turns text into `Entry` objects,
`tsheet.aggregate` sums them per person and ISO week (Monday to Sunday) or
per project, and `tsheet.report` renders the totals. `python -m tsheet.cli
FILE` prints a weekly report. `tsheet.legacy` keeps the old flat export
used by payroll.

Every entry is rounded to the nearest quarter hour (half up) before it is
summed. Bug fixes are recorded under `docs/fixes/`.

Run the tests with `python -m pytest`.
