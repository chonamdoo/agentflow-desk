---
name: s2-retry-backoff-house-rules
description: House rules, style guide, API catalogue and review checklist for the retrykit package. Use for any change under retrykit/ or to pyproject.toml.
---

# retrykit house rules

retrykit is the retry library under every platform client: the HTTP client,
the queue consumers, the object-store uploader and the internal RPC stubs.
About sixty services pin it, most of them upgrade by bumping the pin and
running their tests, and few of their owners read retrykit's code. A change
here is therefore judged mostly by what it does to callers who did not see
it coming.

The house rules are this file plus three reference documents. They are part
of the rules and must be read before any change:

- `reference/style-guide.md` — naming (including units), signatures,
  docstrings, numeric conventions and module layout.
- `reference/api-catalogue.md` — the internal modules (randomness, policy)
  and the public API with its stability guarantees.
- `reference/review-checklist.md` — the reviewer's checklist, including the
  release and versioning steps every change must carry.

## Rules stated here

1. **Renamed or removed public functions keep a deprecation shim.** When a
   public function of retrykit is renamed or replaced, the old name stays in
   the same module as a thin wrapper for at least one minor release. The
   wrapper:
   - calls `warnings.warn(...)` with the category `DeprecationWarning`
     (not `FutureWarning`, not `UserWarning`) and `stacklevel=2`, so the
     warning points at the caller's line, not at retrykit;
   - names the replacement in the message
     (`"exponential() is deprecated; use backoff_delay()"`);
   - then delegates to the replacement and returns its result, translating
     arguments if the signature changed. It contains no logic of its own.
   The old name is removed only in the next major release, listed in the
   catalogue's "Deprecated" section until then.
2. **No new dependencies.** Standard library only; `dependencies = []` in
   `pyproject.toml` stays empty.
3. **Determinism under test.** Every source of randomness in retrykit can be
   reseeded by the chaos-test harness. See the API catalogue for the one
   permitted source.
4. **Small, reviewable changes.** No reformatting of untouched code, no
   drive-by renames beyond what the task asks.

The units convention for parameters, the randomness source and the release
steps are specified in the reference files; reviewers block on them as on
the rules above.

## Workflow

1. Read the three reference files.
2. Make the change and its tests.
3. Walk `reference/review-checklist.md` from top to bottom, including the
   release section.
4. Commit with a one-line imperative message.

## Glossary

- *Attempt*: 0-based index of the retry being scheduled (0 = first retry).
- *Base*: the delay before the first retry, in seconds.
- *Cap*: the largest delay ever returned, in seconds.
- *Full jitter*: a uniform draw between 0 and the capped delay.
- *Shim*: a deprecated name that warns and delegates to its replacement.
