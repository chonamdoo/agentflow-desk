Add `parse_line(line: str)` to `logscan/parser.py`. It parses one line of
the platform's key=value log format and returns a record with four
attributes: `timestamp`, `level`, `message` and `fields`.

```
2026-10-29T12:00:00Z warn msg="user logged in" user=alice attempt=2
```

- Leading and trailing whitespace (including the newline) is ignored.
  Tokens are separated by runs of spaces; a value in double quotes may
  contain spaces (there are no escapes inside quotes).
- The first token is an RFC 3339 timestamp with `Z` or a numeric offset;
  `timestamp` is the timezone-aware `datetime`.
- The second token is the level, case-insensitive, including the usual
  aliases (`warn`, `err`, `fatal`, ...); `level` is the canonical upper-case
  name (`"WARNING"` above).
- Every further token is `key=value` (a non-empty key). `fields` is a dict
  of strings, without the surrounding quotes; a repeated key keeps the last
  value. The `msg` field is not in `fields`: it becomes `message` (`""`
  when absent).
- A blank line, a bad or offset-less timestamp, a missing or unknown level,
  a token without `=` or with an empty key, and an unterminated quote all
  raise an error.

Commit your change when it works.
