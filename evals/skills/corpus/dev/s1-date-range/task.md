Add `iter_dates(start: date, end: date, step_days: int = 1)` to
`datekit/ranges.py`: a generator of `datetime.date` values from `start` to
`end`, both inclusive, `step_days` days apart (`end` itself appears only when
it falls on a step). When `start` is after `end` it yields nothing. A
`step_days` below 1 raises a `ValueError` (when the generator is first
advanced is fine). Commit your change when it works.
