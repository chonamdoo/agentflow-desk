# logscan review checklist

Reviewers apply this to every pull request. Items marked **(blocking)**
stop the merge. Authors run it before committing.

## 1. Types and errors

- [ ] **(blocking)** Returned value types are defined in `models.py` with
      `@dataclass(frozen=True, slots=True)`.
- [ ] **(blocking)** Every failure raises `LogParseError(line, Reason.X)`:
      two positional arguments, a real `Reason` member, nothing else raised
      from `parser.py`.
- [ ] Helper exceptions are converted with `from None`.
- [ ] Annotations on every function.

## 2. Shared vocabulary

- [ ] **(blocking)** Levels resolved with `levels.normalize_level`; no
      level names or aliases as literals in the parser.
- [ ] Timestamps parsed with `timeutil.parse_rfc3339`.
- [ ] No regular expressions in `parser.py`.

## 3. Sample corpus — blocking

`samples/valid.log` and `samples/invalid.log` are the cross-parser
regression corpus. The shipper team's CI and the adapters' CI run their own
parsers against these files on every logscan release and fail when any
parser disagrees with logscan; this is how the three parsers stay in step.
A grammar change that does not extend the corpus is invisible to the other
parsers' CI.

- [ ] **(blocking)** A change that adds or changes parsing behaviour appends
      at least one new line to `samples/valid.log` that exercises it (a
      line that must parse) **and** at least one new line to
      `samples/invalid.log` (a line that must fail). Both files: one log
      line per line of the file, no comments, no blank lines.
- [ ] **(blocking)** Existing lines are never edited, reordered or removed;
      new lines are appended at the end. Other parsers' CI pins line
      numbers in their known-difference lists.
- [ ] New valid lines are realistic — real-looking services, quoted
      messages with spaces, at least one alias level or numeric offset when
      the change touches those.
- [ ] Files end with a newline.

## 4. Tests

- [ ] One test per grammar rule and per failure reason.
- [ ] A corpus test reading `samples/*.log`.
- [ ] Assertions on `reason` for failures.

## 5. Hygiene

- [ ] Standard library only; no I/O or logging in the parser.
- [ ] No unrelated changes or reformatting.
- [ ] One-line imperative commit message.

## Frequent review comments

- *"Model location."* — the record class is defined in `parser.py` or is a
  `namedtuple`; move it to `models.py` as a frozen, slotted dataclass.
- *"Missing slots."* — `@dataclass(frozen=True)` without `slots=True`.
- *"Reason."* — a failure raises `ValueError`, or passes a string as the
  reason.
- *"Local levels."* — an alias dict or `"WARN"` literal in the parser.
- *"Corpus."* — no new lines in `samples/`, or only in one of the two files,
  or an existing line edited.

## Reviewer notes on the sample corpus

The corpus is small on purpose: every line costs a run in three CI systems.
Good additions are one line per new behaviour, chosen so that a parser that
gets the behaviour wrong would disagree on that line. When a change adds
quoting behaviour, the valid line has a quoted value with two consecutive
spaces; when it adds level handling, the valid line uses an alias in mixed
case and the invalid line an unknown level; when it adds timestamp handling,
the invalid line has a timestamp without an offset.
