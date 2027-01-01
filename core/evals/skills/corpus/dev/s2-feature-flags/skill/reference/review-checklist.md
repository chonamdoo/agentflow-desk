# flagkit review checklist

Every pull request against flagkit is reviewed with this list. Items marked
**(blocking)** stop the merge. Authors run it before committing.

## 1. Schema and parity

- [ ] **(blocking)** Every top-level document key the change reads is in
      `schema.FIELDS`, appended in the same change.
- [ ] **(blocking)** Percentage decisions call `flagkit.hashing.bucket`;
      the evaluation module imports no hashing module and does not call
      builtin `hash()`.
- [ ] Rule operators match the shared operator list in the design notes.
- [ ] Unknown document content is skipped, never raised on.

## 2. Logging

- [ ] **(blocking)** No `import logging` outside `flagkit/log.py`; no
      `print`.
- [ ] **(blocking)** One module-level `log = get_logger(__name__)` per
      logging module, with `__name__` itself as the argument.
- [ ] `%`-style log arguments, `warning` for skipped content, no user
      attributes besides the id in messages.

## 3. Code

- [ ] Module layout and naming per the style guide.
- [ ] No mutation of the flag or user dict.
- [ ] Optional keys read with `.get` and their documented default.
- [ ] Type annotations and one-line docstrings on public functions.
- [ ] Standard library only.

## 4. Tests

- [ ] Tests for every operator, for a missing attribute, for an unknown
      operator (with `caplog`), for `enabled: False`, and for rollout
      proportions at 0, 100 and one value in between.
- [ ] No test depends on an exact bucket value.

## 5. Release notes — blocking

Release notes are generated from fragments; a change without a fragment is
invisible to the services that upgrade, and the storefront release
coordinator rejects releases with user-visible changes that have none.

- [ ] **(blocking)** Every user-visible change (new function, new document
      field, behaviour change) adds exactly one new fragment file in
      `changes/`.
- [ ] **(blocking)** The file name is `<slug>.<type>.md`: `<slug>` is
      lowercase letters, digits and hyphens describing the change
      (`flag-evaluation`), `<type>` is one of `feature`, `bugfix`,
      `removal`, `doc`. A new function or field is a `feature`. Files
      named any other way (`changes/evaluate.md`, `changes/Evaluate.feature.md`,
      `changes/evaluate.feature.txt`) are ignored by the release tooling.
- [ ] The fragment is one or two sentences in the past tense, starting with
      a verb ("Added ...", "Fixed ..."), naming public names in backticks.
- [ ] Existing fragments are never edited or deleted in a feature change;
      the release job removes them after a release.

## 6. Commit

- [ ] One-line imperative commit message.
- [ ] No unrelated changes, no reformatting of untouched modules.

## Frequent review comments

- *"Undeclared field."* — the evaluator reads a key that is not in
  `FIELDS`; the exporter drops it.
- *"Local hashing."* — the evaluator hashes with `hashlib`; use `bucket`.
- *"Logger."* — `logging.getLogger(__name__)` or a literal logger name; use
  `get_logger(__name__)`.
- *"No fragment."* / *"Fragment name."* — add `changes/<slug>.feature.md`.
- *"Raises on content."* — an unknown operator or a malformed rule raises
  on the request path; skip it and log a warning instead.
- *"Logs personal data."* — a log message includes user attributes other
  than the id; remove them.
- *"Mutates input."* — the evaluator modifies the flag or user dict (for
  example by `setdefault`); read with `.get` instead.
