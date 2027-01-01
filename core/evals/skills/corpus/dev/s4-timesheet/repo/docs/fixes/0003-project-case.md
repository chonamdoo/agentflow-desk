# 0003 project case

Symptom: "Billing" and "billing" were reported as two projects.
Cause: project names were kept as typed.
Fix: `tsheet.parse.parse_line` lower-cases the project name.
