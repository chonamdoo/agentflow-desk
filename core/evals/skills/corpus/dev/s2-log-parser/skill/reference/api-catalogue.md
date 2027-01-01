# logscan API catalogue

Every shared helper, its contract, and when to use it. Use the helpers;
local re-implementations are review blockers because they drift from the
other two parsers.

## logscan.levels — level names

```python
CANONICAL: tuple[str, ...]                   # ("DEBUG", "INFO", "WARNING", "ERROR", "CRITICAL")
normalize_level(text: str) -> str | None     # canonical name, or None if unknown
```

The level vocabulary — canonical names and aliases — is shared with the log
shipper and the alerting rules, and it changes: `panic` and `trace` were
added in 2.3 when the Go services were onboarded, `information` in 2.4 for
the .NET adapters. `levels.py` is the one place the vocabulary lives, so:

- **Every level string is resolved with `normalize_level`, imported from
  `logscan.levels`** (`from .levels import normalize_level` inside the
  package). It handles case and aliases; a `None` result means unknown.
- **The parser contains no level names or aliases of its own** — no
  `"warn"`, `"WARNING"`, `"fatal"`, `"err"`, ... string literals, no alias
  dict, no `.upper()` comparison against a local list. A local table is
  correct the day it is written and wrong at the next vocabulary change;
  the 2.4 `information` alias was missed by exactly such a table in the
  enricher.
- Do not import `CANONICAL` to re-implement the lookup; it is exported for
  display (the CLI's `--level` help text).

## logscan.timeutil — timestamps

```python
parse_rfc3339(text: str) -> datetime         # aware datetime; ValueError otherwise
```

Parses an RFC 3339 timestamp with `Z` or a numeric offset, fractional
seconds allowed, and rejects naive timestamps. Use it for the first token;
convert its `ValueError` to a `LogParseError` (style guide §4). Do not call
`datetime.fromisoformat` or `strptime` in the parser.

## logscan.errors — failures

```python
class Reason(enum.Enum): BLANK_LINE, BAD_TIMESTAMP, BAD_LEVEL, BAD_FIELD, UNTERMINATED_QUOTE
class LogParseError(ValueError):
    def __init__(self, line: str, reason: Reason) -> None
    line: str
    reason: Reason
```

The values of `Reason` are the metric labels of the error-budget report.
See style guide §4 for how parse failures are raised. `LogParseError`
subclasses `ValueError` so generic callers can catch it without importing
logscan.

## logscan.models — value types

```python
@dataclass(frozen=True, slots=True)
class Source: host: str; service: str
```

All value types live here (SKILL.md rule 1). A record type for parsed lines
belongs here too, with the fields in format order: `timestamp: datetime`,
`level: str`, `message: str`, `fields: dict[str, str]`. A `dict` field in a
frozen dataclass is fine: the record is frozen, the parser never mutates
the dict after construction, and callers treat it as read-only.

## logscan.parser — the line grammar

The parser module. Its public function(s) parse one line; the grammar is
the platform log format spec, summarized:

- §1 A line is `<timestamp> <level> <field>*`, tokens separated by one or
  more spaces, surrounding whitespace ignored.
- §2 `<timestamp>` is RFC 3339 with an offset.
- §3 `<field>` is `key=value`; the key is non-empty and contains no `=`
  or space; the value is either bare (no spaces, no quotes) or
  double-quoted. §3.2: no escapes inside quotes.
- §4 The `msg` field is the record's message; other fields are kept as
  strings.
- §5 A repeated key keeps its last value.

## Not available

- No multi-line records: stack traces are shipped as one `msg` field.
- No JSON logs: those are parsed by the shipper, not logscan.

## Consumers

- **On-call search CLI** — parses lines lazily while streaming from the log
  store, filters on `level` and `fields`, prints `message`. Shows
  `LogParseError.line` for unparseable lines with `--show-invalid`.
- **Alert enricher** — parses the lines around an alert's timestamp, keys a
  cache by the record (records must be hashable — another reason for
  `frozen=True`; the `fields` dict is excluded from hashing by the
  enricher's own key function).
- **Error-budget report** — counts records per `level` and failures per
  `reason.value` for every service, nightly.

## Version history (recent)

- 2.4 — `information` alias; `Source` model.
- 2.3 — `trace` and `panic` aliases.
- 2.2 — value types converted to slotted dataclasses.
- 2.1 — `Reason` enum replaces free-form failure strings.
- 2.0 — character-loop tokenizer replaces the regex parser.

## Appendix — format examples

Valid (each parses):

```
2026-03-01T08:15:02Z INFO msg="service started" version=4.2.0
2026-03-01T08:15:03.250+01:00 debug msg="cache warm" entries=1200
2026-03-01T08:16:44Z Fatal msg="disk full" mount=/var/lib/data
2026-03-01T08:16:45-05:00 warn user=bob
```

Invalid (each raises), with the reason:

```
                                                  -> BLANK_LINE
2026-03-01 08:15:02 INFO msg="x"                  -> BAD_TIMESTAMP (first token is a bare date)
2026-03-01T08:15:02 INFO msg="x"                  -> BAD_TIMESTAMP (no offset)
2026-03-01T08:15:02Z NOTICE msg="x"               -> BAD_LEVEL
2026-03-01T08:15:02Z INFO msg                     -> BAD_FIELD
2026-03-01T08:15:02Z INFO =x                      -> BAD_FIELD
2026-03-01T08:15:02Z INFO msg="never closed       -> UNTERMINATED_QUOTE
```
