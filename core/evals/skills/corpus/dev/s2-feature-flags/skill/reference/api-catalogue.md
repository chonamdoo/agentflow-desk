# flagkit API catalogue

Shared modules and the contracts they implement. If a helper is listed
here, use it; a local re-implementation is a review blocker because it
breaks parity with the other SDKs or with the host services.

## flagkit.schema

```python
FIELDS: tuple[str, ...]          # declared top-level flag document keys, in UI order
validate(flag: dict) -> None     # ValueError on undeclared keys or missing key/enabled/default
```

`FIELDS` is the single source of truth for the shape of a flag document.
The admin UI renders one form field per entry, the exporter keeps only
declared keys, and the JavaScript/Go SDKs generate their document structs
from a JSON export of this tuple in CI. See SKILL.md rule 1 for when to add
entries.

Nested structures (the entries of a `rules` list) are not declared in
`FIELDS`; their shape is documented in the evaluation module docstring.

`validate` is used by the admin API on write. Evaluation code does not call
it (a document already stored is trusted; unknown parts are skipped).

## flagkit.hashing

```python
bucket(flag_key: str, user_id: str) -> int    # 0..99
```

The cross-SDK bucketing contract. For a given flag key and user id, the
Python, JavaScript and Go SDKs return the same bucket, which is what makes
a 25 % rollout show the same 25 % of users the flag on the web shop, in the
edge proxy and in the order service.

- **All percentage decisions use `flagkit.hashing.bucket`.** Do not hash in
  the evaluation module: no `hashlib`, `zlib`, `binascii.crc32`, `random`,
  or builtin `hash()` there, and no copy of the bucketing formula. A local
  sha256 that "does the same thing" diverges the moment the shared formula
  changes (it has twice: salt separator, then byte order).
- Import it from the module: `from .hashing import bucket` (inside the
  package) or `from flagkit.hashing import bucket`.
- A user is in a rollout of `p` percent when `bucket(flag_key, user_id) <
  p`. The flag key is the salt; never use anything else as the salt.
- The function is pure and cheap; do not cache it.

## flagkit.log

```python
get_logger(name: str) -> logging.Logger    # logger under the flagkit.* tree
```

The only way flagkit modules obtain a logger (see style guide §3). It maps
`flagkit.evaluate` to the logger `flagkit.evaluate` and anything else to
`flagkit.<name>`; the host services configure handlers on `flagkit`.

## flagkit.evaluate (new)

The evaluation entry point. Documented in its module once it exists. Design
notes from the flag-system design review:

- Order: kill switch (`enabled`), targeting rules, percentage rollout,
  default. Same order in every SDK.
- Rule operators are a closed set shared with the SDKs; an operator one SDK
  does not know is skipped there, never treated as a match or a failure.
- The rollout is evaluated last and only for users no rule matched.

## Release notes (changes/)

Release notes are assembled from fragment files at release time. The format
and the obligations are in the review checklist, section "Release notes".

## Not available

- No remote fetching of flags: flag documents are passed in by the host.
- No caching layer: the host owns caching.

## Appendix A — flag document examples

A kill-switch flag (no targeting, full rollout when enabled):

```json
{"key": "search-v2", "enabled": true, "default": false}
```

A targeted flag with a partial rollout for everyone else:

```json
{"key": "new-checkout", "enabled": true, "default": false,
 "rules": [{"attribute": "country", "op": "in", "values": ["DE", "AT"], "serve": true},
           {"attribute": "plan", "op": "eq", "values": ["staff"], "serve": true}],
 "rollout": 25}
```

A flag that is switched off for one segment and on for the rest:

```json
{"key": "promo-banner", "enabled": true, "default": false,
 "rules": [{"attribute": "country", "op": "in", "values": ["CH"], "serve": false}],
 "rollout": 100}
```

## Appendix B — parity suite

The parity suite lives in the SDK monorepo, not here. It feeds the same
10 000 synthetic users through every SDK for a fixed set of flag documents
and compares the results bit for bit. It runs on every release candidate of
any SDK. When it fails, the release is blocked for all SDKs until the cause
is found, so a Python-only divergence (a local hash, an operator treated
differently) blocks the web shop and the edge proxy too.

The suite consumes the JSON export of `schema.FIELDS`; a field that exists
in the Python evaluator but not in `FIELDS` is never generated into the
test documents and therefore never compared, which is how the 1.4
`segments` divergence went unnoticed for two releases.

## Appendix C — history of the shared formula

- 1.0: `md5(key + user_id)`, first 4 bytes, little endian. Retired: md5 is
  unavailable on FIPS builds of the edge proxy.
- 1.2: `sha256(key + ":" + user_id)`, first 8 bytes little endian.
- 1.3: same, big endian, to match the Go SDK's `binary.BigEndian`.

Each change was made once, in `hashing.py`, and propagated to every Python
caller for free. Local copies would each have needed a fix.
