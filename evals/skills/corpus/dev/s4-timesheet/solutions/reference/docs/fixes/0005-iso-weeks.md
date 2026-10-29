# 0005 iso weeks

Symptom: Sunday entries were counted in the following week.
Cause: `week_start` used `isoweekday() % 7`, which starts weeks on Sunday.
Fix: `tsheet.periods.week_start` steps back `weekday()` days to the Monday.
