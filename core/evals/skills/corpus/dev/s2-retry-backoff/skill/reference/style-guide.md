# retrykit style guide

Conventions for code under `retrykit/`. New and changed functions follow
all of them; untouched legacy code is left alone.

## 1. Units in names

Retry code mixes seconds, milliseconds, attempt counts and status codes, and
the most expensive retrykit bug to date (a 1000× too long backoff in the
queue consumers, 1.2.0) came from passing milliseconds into a parameter
that meant seconds. Units are therefore part of the name:

- **Every parameter, attribute and constant that holds a duration ends in
  a unit suffix, and retrykit's unit is seconds: `_s`.** `base_s`,
  `cap_s`, `timeout_s`, `DEFAULT_CAP_S`. Not `base`, not `max_delay`, not
  `cap_seconds`, not `delay_ms`. Floats are allowed; do not use
  milliseconds anywhere in the public API.
- This applies to every parameter of a public function that is a duration,
  including the ones whose meaning seems obvious from the function name —
  `backoff_delay(attempt, base, cap)` is exactly the signature that caused
  the 1.2.0 incident in its earlier form.
- Counts are plain nouns without a suffix: `attempt`, `max_attempts`.
- Booleans are adjectives or flags: `jitter`, `idempotent`.
- Return values are documented with their unit in the docstring
  ("Return the delay in seconds.").

## 2. Signatures

- Required inputs are positional. Flags and tuning knobs with defaults are
  keyword-only (after `*`).
- Annotate every parameter and the return value: `attempt: int`,
  `base_s: float`, `-> float`.
- Accept ints where a float is expected (`2` seconds is fine); return
  floats.
- Validate at the top of the function and raise `ValueError` for values out
  of range. Messages: lowercase, name the parameter, show the value with
  `!r`, no trailing period: `f"attempt must be >= 0, got {attempt!r}"`.

## 3. Numeric conventions

- Exponentials are computed as `base_s * 2 ** attempt`; clamp with
  `min(..., cap_s)`. Do not compute `2 ** attempt` for large attempts
  without clamping first if it can overflow a float — for retrykit's
  attempt ranges (< 64) it cannot, so no special handling is needed.
- No rounding of delays; callers sleep with float seconds.
- Compare floats with `<`/`<=`, never `==`, in library code.

## 4. Randomness

Jitter is the only randomness in retrykit. It is drawn from the shared
generator described in the API catalogue (`retrykit._rng`). Full jitter
means a uniform draw in `[0, delay]`.

## 5. Module layout

- Module docstring (one line), imports (standard library, then relative
  intra-package imports), constants, public functions, deprecated shims,
  private helpers.
- Deprecated shims sit directly after the function that replaces them, so
  the pair is reviewed together.
- `__init__.py` holds the docstring and `__version__` only; do not add
  re-exports.

## 6. Docstrings

- One imperative line, with units: `"""Return the delay in seconds before
  retry number `attempt` (0-based)."""`.
- A second paragraph for options (`jitter`), one sentence each.
- Deprecated shims: `"""Deprecated alias of backoff_delay(); removed in 2.0."""`.

## 7. Errors

- `ValueError` for bad values, `TypeError` only when you check a type
  explicitly. No custom exception hierarchy in retrykit; callers catch
  built-ins.
- Never swallow exceptions in library code.

## 8. Formatting

100 columns, four spaces, double quotes, trailing commas in multi-line
literals, two blank lines between top-level definitions. Imports are never
wildcarded and are sorted within their group.

## 9. Comments

Explain constraints, not mechanics: a comment saying why the cap is applied
before jitter is welcome; `# multiply by two` is not.

## 10. Tests

- Tests do not sleep. Delay functions are pure; test their return values.
- Jitter tests reseed the shared generator first and check bounds over many
  draws, never exact values.
- Deprecation shims are tested with `pytest.warns(DeprecationWarning)`.

## 11. Naming examples

| instead of | write | why |
|---|---|---|
| `base` | `base_s` | duration without unit |
| `cap`, `max_delay`, `maximum` | `cap_s` | duration without unit |
| `timeout_ms` | `timeout_s` | milliseconds are not used in the API |
| `delay_seconds` | `delay_s` | one suffix spelling for the whole package |
| `n`, `try_no`, `retry` | `attempt` | counts are plain nouns, 0-based |
| `use_jitter`, `jittered` | `jitter` | flags are short adjectives |
| `MAX` | `DEFAULT_CAP_S` | constants carry the unit too |

## 12. Incident notes behind the conventions

- **1.2.0, units.** The queue consumers passed `500` (meant as
  milliseconds) as `base`; the first retry waited eight minutes, the fifth
  over two hours, and the queues backed up for a day. The `_s` suffix rule
  was adopted in the post-mortem.
- **1.3.1, replay.** A jitter helper used `random.random()`; the chaos
  harness could not reproduce a thundering-herd failure because its
  reseeding never reached the hidden global generator. The single `RNG`
  rule came out of that week.
- **1.4.0, silent removal.** A helper was renamed without a shim; eleven
  services failed at import on their next pin bump, during a freeze.
- **1.4.1, unreleasable main.** A pull request bumped `__version__` but not
  `pyproject.toml`; the release job refused to tag, and the fix for a live
  incident waited two hours for someone to notice why.

## 13. Floating point and time

retrykit returns delays; it never sleeps and never reads clocks. Callers
pass the delay to `time.sleep` or their event loop. Do not import `time`
in delay modules; there is nothing to measure.
