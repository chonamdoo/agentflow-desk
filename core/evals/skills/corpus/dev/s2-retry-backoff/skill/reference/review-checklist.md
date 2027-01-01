# retrykit review checklist

Reviewers apply this list to every pull request. **(blocking)** items stop
the merge. Authors run it before committing.

## 1. API surface

- [ ] **(blocking)** A renamed or replaced public function keeps a shim
      under the old name: `warnings.warn(..., DeprecationWarning,
      stacklevel=2)`, then delegation to the replacement.
- [ ] **(blocking)** Every duration parameter ends in `_s` (seconds); no
      milliseconds in the public API.
- [ ] Flags with defaults are keyword-only.
- [ ] Annotations on every parameter and the return value.
- [ ] The catalogue's public-API table and "Deprecated" section describe
      the change (reviewers update the catalogue copy on the wiki from the
      PR description; mention it there).

## 2. Behaviour

- [ ] Delays clamp to the cap before jitter is applied.
- [ ] Invalid inputs raise `ValueError` with the house message format.
- [ ] **(blocking)** Randomness only from `retrykit._rng.RNG`; the changed
      module does not import `random`.
- [ ] No sleeping, no I/O, no global state in delay functions.

## 3. Tests

- [ ] Pure-function tests of the delay values.
- [ ] Jitter bounds over many draws after `seed(...)`.
- [ ] `pytest.warns(DeprecationWarning)` for every shim.

## 4. Release — blocking

retrykit is released from `main` by tagging; the release job reads the
version from both places below and refuses to tag when they differ. Every
pull request that changes the public API therefore carries its own version
bump, so `main` is always releasable:

- [ ] **(blocking)** The version is bumped in **both**
      `retrykit/__init__.py` (`__version__`) and `pyproject.toml`
      (`[project] version`), to the same string.
- [ ] **(blocking)** The bump follows semantic versioning from the base
      version of the branch:
      - a new public function, a new parameter or a deprecation → **minor**
        bump, patch reset to 0 (`1.4.2` → `1.5.0`);
      - a bug fix with no API change → patch bump (`1.4.2` → `1.4.3`);
      - a removal (only in a major release) → major bump.
      A rename with a shim is a deprecation, hence a minor bump.
- [ ] No pre-release suffixes (`1.5.0rc1`, `1.5.0.dev0`) on `main`.
- [ ] `dependencies = []` unchanged.

## 5. Hygiene

- [ ] Only the files the change needs.
- [ ] One-line imperative commit message.
- [ ] No reformatting of untouched code.

## Frequent review comments

- *"Units."* — a duration parameter without `_s`. Rename it before the
  signature ships; renaming later needs another shim.
- *"Hidden generator."* — `random.uniform(...)` or `from random import ...`.
  Use `RNG.uniform(...)` from `._rng`.
- *"Shim."* — the old name was deleted, or the shim warns with the wrong
  category or without `stacklevel=2`.
- *"Version."* — no bump, a patch bump for an API change, or only one of
  the two version strings changed.

## Reviewer notes on deprecations

A deprecation is the most common change that looks trivial and is not.
Reviewers check, in this order:

1. The old name still imports from the same module path.
2. Calling it emits exactly one `DeprecationWarning` whose reported
   location is the caller's file (that is what `stacklevel=2` gives).
3. Its result equals the replacement's result for the arguments the old
   signature accepted. If the replacement needs an argument the old
   signature did not have (a cap, for example), the shim passes the value
   that reproduces the old behaviour — for an uncapped function, an
   infinite cap (`float("inf")`).
4. The shim has no other logic: no validation of its own, no logging.
5. The version bump is minor, in both files.
6. The catalogue's "Deprecated" section names the old function, its
   replacement, the deprecating release and the removing release (2.0).
