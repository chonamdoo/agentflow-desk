# throttlekit internal API catalogue

The internal modules every limiter builds on. Each entry says what the
module is for, its exact calling convention, and the mistakes reviewers see
most often. Use these modules; do not re-implement them.

## throttlekit.clock — the time source

```python
from throttlekit import clock as _clock   # inside the package: from . import clock as _clock
_clock.now()  # -> float, monotonic seconds
```

`throttlekit.clock.now()` is the **only** place the package reads time. The
gateway's replay tool and the integration tests rebind
`throttlekit.clock.now` to drive every limiter with recorded time, so:

- Limiter modules **never import `time`** (`import time`, `from time import
  monotonic`, ...) and never call `time.monotonic()`, `time.time()` or
  `time.perf_counter()`. Only `clock.py` imports `time`.
- Import the *module* and call `_clock.now()` at the moment you need time.
  Do not bind the function at import time (`from .clock import now`, or
  `self._clock = clock or _clock.now` evaluated in `__init__` is fine, but a
  module-level `NOW = _clock.now` is not): the replay tool rebinds the
  module attribute after limiters are imported.
- Alias the module (`as _clock`) so a constructor parameter named `clock`
  does not shadow it.
- When a limiter accepts an injected clock, the pattern is:

  ```python
  def _now(self) -> float:
      return self._clock() if self._clock is not None else _clock.now()
  ```

The 2.0 `window.py` falls back to `time.monotonic` directly; that is the bug
the replay tool tripped over in 2.1 and is why the migration exists. Do not
copy it.

## throttlekit.metrics — decision counters

```python
from . import metrics
metrics.incr("throttle.<algorithm>.<event>")
```

The gateway scrapes `metrics.COUNTERS` on `/metrics`. Dashboards and the
on-call alert "limiter denying > 20 % of requests" are built on the counter
names, so names are fixed:

- Every limiter decision increments exactly one counter: an allowed request
  increments `throttle.<algorithm>.allowed`, a denied request increments
  `throttle.<algorithm>.denied`.
- `<algorithm>` is the limiter's registry key — the kebab-case name, e.g.
  `fixed-window`, `token-bucket` — not the module or class name. Use the
  key with its hyphens; `throttle.token_bucket.denied` is a different
  counter that no dashboard reads.
- Pass the full name as one string literal so it can be found with grep;
  do not build it with f-strings or `+`.
- Invalid arguments (a `ValueError`) are not decisions and increment
  nothing.
- `metrics.reset()` is for tests only; never call it from a limiter.

Increment after the decision is final, immediately before returning it.

## throttlekit.registry — configuration names

```python
ALGORITHMS: dict[str, str]          # "kebab-name" -> "throttlekit.module:Class"
load(name: str) -> type             # imports lazily; ValueError if unknown
```

See SKILL.md rule 2 for how entries are written. `load` raises
`ValueError("unknown algorithm 'x'")` for an unknown name; callers rely on
that message in the config validator.

Keep the dict sorted by key. One entry per line, trailing comma.

## throttlekit (package)

`throttlekit/__init__.py` holds only the docstring and `__version__`. It
does not import limiter modules (the gateway imports them through the
registry). Do not add re-exports there. The version is bumped by the
release job, never in a feature change.

## throttlekit.window — FixedWindow (2.0, legacy)

`FixedWindow(limit, window, clock=None)`, `try_acquire() -> bool`. Kept for
existing configurations. It is the known exception to most conventions in
this catalogue and in the style guide (no slots, no repr, no metrics,
direct `time` import). Read it to understand the window algorithm, not as
an example of house style.

## Planned modules (do not create as a side effect)

- `throttlekit.sliding_log` — sliding-log limiter, design under review.
- `throttlekit.shared` — Redis-backed shared state; blocked on the
  dependency policy (standard library only).
