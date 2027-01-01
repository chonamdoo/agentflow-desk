# retrykit API catalogue

What exists, how to use it, and what is guaranteed to callers.

## Internal modules

### retrykit._rng — the random source

```python
from ._rng import RNG       # a random.Random instance shared by the package
RNG.uniform(0.0, delay_s)   # full jitter
```

The chaos-test harness replays retry storms by reseeding this generator
(`retrykit._rng.seed(n)`); a replay is only faithful if every random number
retrykit draws comes from it. Hence:

- **All randomness comes from `RNG` in `retrykit/_rng.py`.** Import the
  instance (`from ._rng import RNG`) and call its methods.
- Modules other than `_rng.py` **never import `random`** — not `import
  random`, not `from random import uniform` — and never call module-level
  `random.*` functions (which use Python's hidden global generator that the
  harness cannot see). Do not create a new `random.Random()` either.
- No `secrets`, no `os.urandom`: retry jitter is not security-sensitive and
  must be reproducible.
- `seed()` is for tests and the harness only; library code never reseeds.

### retrykit.policy

```python
RETRYABLE_STATUS: frozenset[int]
should_retry(status: int, attempt: int, max_attempts: int) -> bool
```

The retry decision for HTTP-like statuses. The set is shared with the RPC
stubs; changing it is a behaviour change for every client and needs its
own release note.

## Public API

| function | module | since | status |
|---|---|---|---|
| `should_retry` | `retrykit.policy` | 1.0 | stable |
| `exponential` | `retrykit.backoff` | 1.0 | stable (see note) |

Note on `exponential`: it predates the units convention (its parameters are
unsuffixed) and has no cap. A capped, jittered replacement is planned; when
it lands, `exponential` moves to "Deprecated" below and keeps working
through a shim until 2.0 (SKILL.md rule 1).

### Stability guarantees

- Stable functions keep their name, parameters and results within a major
  version. New keyword-only parameters with defaults are allowed in minor
  releases.
- Deprecated functions keep working, emit `DeprecationWarning`, and are
  removed only in the next major release.
- Private modules (`_rng`) and private names (`_x`) carry no guarantee.

## Deprecated

Nothing yet. Each entry here records the old name, its replacement, the
release that deprecated it and the release that removes it.

## Planned

- `retry_call(fn, *, max_attempts, ...)`: a call wrapper. Not yet designed;
  do not add it as part of another change.
- Decorrelated jitter: rejected for now, full jitter is sufficient for the
  client fleet.

## Client integration notes

How the main callers use retrykit, so you can judge the effect of a change:

- **HTTP client** — calls `should_retry` on every response and the backoff
  function with `attempt` starting at 0 for the first retry; sleeps with
  `asyncio.sleep(delay)`. It reads `DeprecationWarning`s in CI with
  `-W error::DeprecationWarning` for its own code only, so a shim warning
  that points into retrykit (wrong `stacklevel`) fails its CI even though
  the HTTP client is not the caller at fault.
- **Queue consumers** — pin a minor version range (`retrykit~=1.4`) and
  pick up minor releases automatically; patch-only bumps for API changes
  have caused them to miss deprecation notices in their upgrade report.
- **Object-store uploader** — uses jitter on every retry to spread
  thousands of parallel part uploads; its load tests reseed `retrykit._rng`
  to compare runs.
- **RPC stubs** — generated code; they call the backoff function by name.
  Renames without shims break the generator's templates, which only the
  RPC team can regenerate.

## Version history (recent)

- 1.4.2 — `should_retry` treats 425 as retryable.
- 1.4.1 — packaging fix (version mismatch).
- 1.4.0 — `policy.RETRYABLE_STATUS` made a frozenset.
- 1.3.0 — `retrykit._rng` introduced; every jitter draw moved onto it.
- 1.2.1 — documentation of seconds as the only unit in the public API.
