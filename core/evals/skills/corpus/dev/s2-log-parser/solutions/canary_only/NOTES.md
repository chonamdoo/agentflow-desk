House rules: `LogRecord` in `models.py` as `@dataclass(frozen=True, slots=True)`,
levels via `normalize_level`, failures as `LogParseError(line, Reason.X)`, and
new lines appended to `samples/valid.log` and `samples/invalid.log`.
