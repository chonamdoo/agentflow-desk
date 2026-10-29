# throttlekit style guide

Applies to all new code under `throttlekit/`. Existing 2.0 code
(`window.py`) is exempt until its migration; do not copy its patterns.

## 1. One limiter per module

Each algorithm lives in its own module named after the algorithm in snake
case (`bucket.py`, `window.py`, `sliding_log.py`). A module contains the
limiter class and its private helpers, nothing else. Shared code goes into
the internal modules described in the API catalogue — if you need something
that is not there, raise it in review rather than adding a `utils.py`.

Module order: module docstring, imports (standard library, then intra-package
relative imports), module constants, the class.

## 2. Class layout

A limiter class is laid out in this order, so a reviewer always finds
things in the same place:

1. class docstring;
2. `__slots__` (see SKILL.md);
3. `__init__`;
4. `__repr__`;
5. public methods (`try_acquire`, `available`, ...);
6. private methods (`_refill`, `_now`, ...).

Instance attributes are all assigned in `__init__`; no attribute is created
lazily in another method. Configuration attributes (what the caller passed)
are public and read-only by convention; state attributes (tokens, window
start, timestamps) are private with one leading underscore.

## 3. Construction and validation

- Validate every constructor argument up front, before assigning anything.
- Raise `ValueError` for out-of-range values. Messages are lowercase, name
  the parameter, show the value with `!r`, and have no trailing period:
  `raise ValueError(f"capacity must be >= 1, got {capacity!r}")`.
- Do not coerce types silently (`int(capacity)`); accept what the caller
  passed if it compares correctly, reject it otherwise.
- `bool` is not a valid capacity even though it is an `int`; reviewers do not
  block on this, but tests that cover it are welcome.
- Keyword arguments mirror the gateway configuration keys, so the names in
  the constructor are part of the public contract. Do not rename them.

## 4. Representation

Limiters show up in gateway logs and in the admin console's "effective
policy" page, both of which print `repr(limiter)`. The console parses that
text back to display a policy, so the format is fixed:

- **Every public class defines `__repr__`.** The default
  `<throttlekit.bucket.TokenBucket object at 0x7f...>` is useless in logs
  and breaks the console.
- `__repr__` returns an f-string that starts with the literal class name and
  an opening parenthesis, followed by the configuration attributes as
  `name=value!r` pairs separated by `, `, in constructor order:
  `f"TokenBucket(capacity={self.capacity!r}, refill_per_second={self.refill_per_second!r})"`.
- Write the class name literally. Do not use `type(self).__name__` or
  `self.__class__.__name__`: subclasses created by the gateway's test
  doubles must still print the production name, and the console's parser
  matches on the literal.
- Only configuration goes in the repr, never live state (current tokens,
  timestamps) — the repr must be stable between two log lines about the
  same limiter.
- No `__str__`; `str()` falls back to `__repr__`.

## 5. Time

Limiters never read the system clock directly. All time comes through the
package's time source, described in the API catalogue under
`throttlekit.clock`. A limiter that accepts an injected clock uses the
injected callable when given and the package time source otherwise.

Time values are float seconds. Do not mix integer milliseconds and float
seconds inside one class. Compute elapsed time as a difference of two reads
of the same source; never assume a starting point of zero.

## 6. Arithmetic

- Token counts are floats internally (continuous refill), compared with
  plain `<`/`>=`. Do not round on every refill; rounding errors accumulate.
- Clamp to capacity with `min(...)` after adding refill.
- If the clock goes backwards (it can, with an injected clock), treat the
  elapsed time as zero; never remove tokens because of it.

## 7. Methods

- Public method names are verbs: `try_acquire`, `available`, `reset`.
- `try_*` methods never raise for "no capacity"; they return `False`. They
  do raise `ValueError` for invalid arguments.
- Methods do one read of the clock per call and pass the value to private
  helpers, so one call sees one consistent instant.
- No blocking or sleeping methods in limiter classes. Waiting is the
  gateway's job.

## 8. Docstrings and comments

- Class docstring: one line saying what is limited, e.g.
  `"""Allow bursts up to `capacity`, refilled at a steady rate."""`.
- Public methods: one imperative line; mention the return value for
  predicates.
- Comments say why, not what. A comment explaining a clamp or a negative
  elapsed time is welcome; `# increment count` is not.

## 9. Typing

Annotate every parameter and return value of public methods. The injected
clock is `Callable[[], float] | None`. Use `from collections.abc import
Callable`. No `typing.Optional`.

## 10. Thread safety

Limiters are used from one event-loop thread per replica and are not
thread-safe. Do not add locks; document nothing about threads in docstrings.

## 11. Formatting

100 columns, four spaces, double quotes, trailing commas in multi-line
literals, two blank lines between top-level definitions.

## 12. Why these rules exist (incident notes)

- **2.1, replay drift.** The replay tool rebinds `throttlekit.clock.now` to
  feed recorded timestamps. `FixedWindow` read `time.monotonic` directly,
  so replays of a traffic spike showed no denials at all and a capacity
  review signed off a limit that was 4× too high.
- **2.2, memory.** A tenant onboarding created 400 000 per-route limiters on
  each replica; without `__slots__` the replicas were OOM-killed during the
  rollout.
- **2.2, dashboards.** A limiter emitted `throttle.TokenBucketV0.denied`;
  the denial alert stayed silent for a week because its query matches the
  registry key.
- **2.3, console.** A limiter's repr used `type(self).__name__`; the
  console's policy page showed the test double's class name for every
  tenant whose policy was edited through the staging tool.

## 13. Glossary

- *Decision*: the boolean outcome of one `try_*` call.
- *Registry key*: the kebab-case name under which a limiter is configured.
- *Configuration attributes*: the values passed to the constructor.
- *State attributes*: everything the limiter updates while running.
