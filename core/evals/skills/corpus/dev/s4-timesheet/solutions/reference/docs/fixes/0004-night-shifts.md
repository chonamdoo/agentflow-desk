# 0004 night shifts

Symptom: a shift from 22:00 to 02:00 lowered the weekly total.
Cause: the end time was put on the start date, so the entry had negative minutes.
Fix: `tsheet.parse.parse_line` moves an end earlier than the start to the next day.
