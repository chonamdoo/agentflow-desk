# 0002 blank lines

Symptom: a trailing blank line in the input raised a ParseError.
Cause: the parser split every line without skipping empty ones.
Fix: `tsheet.parse.parse_lines` skips blank lines and `#` comments.
