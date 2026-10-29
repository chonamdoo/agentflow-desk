"""Error message templates of kconf, by key. Fill with ``str.format``."""

from __future__ import annotations

MESSAGES = {
    "unexpected_char": "unexpected character {char!r}",
    "unterminated_string": "unterminated string",
    "bad_escape": "unknown escape \\{char}",
    "newline_in_string": "newline inside a string",
    "bad_number": "malformed number {text!r}",
    "expected": "expected {expected}, got {got}",
    "expected_value": "expected a value, got {got}",
    "not_a_table": "{key!r} is already a value, not a table",
    "duplicate_key": "{key!r} is defined twice",
    "duplicate_section": "section [{name}] is defined twice",
    "newline_in_table": "an inline table must stay on one line",
    "undefined_reference": "${{{path}}} refers to nothing defined before it",
    "not_scalar_reference": "${{{path}}} refers to a list or table",
    "unterminated_reference": "unterminated ${{ in string",
}
