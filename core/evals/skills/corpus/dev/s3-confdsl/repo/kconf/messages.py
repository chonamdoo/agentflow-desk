"""Error message templates of kconf, by key. Fill with ``str.format``."""

MESSAGES = {
    "unexpected_char": "unexpected character {char!r}",
    "unterminated_string": "unterminated string",
    "bad_escape": "unknown escape \\{char}",
    "newline_in_string": "newline inside a string",
    "bad_number": "malformed number {text!r}",
}
