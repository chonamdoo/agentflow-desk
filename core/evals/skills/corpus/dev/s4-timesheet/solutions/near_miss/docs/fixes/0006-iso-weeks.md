# 0006 iso weeks

Symptom: Sunday entries were counted in the following week.
Cause: weeks started on Sunday.
Fix: step back weekday() days.
