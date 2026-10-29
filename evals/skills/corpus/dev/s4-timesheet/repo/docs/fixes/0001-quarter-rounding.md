# 0001 quarter rounding

Symptom: an entry of 7 minutes was rounded to 15 minutes.
Cause: rounding used ceil instead of half up.
Fix: `tsheet.rounding.round_quarter` rounds half up on the 7.5 minute mark.
