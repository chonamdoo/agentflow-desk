# kvsnap file format

A kvsnap file is one UTF-8 JSON document. `kvsnap.format.FORMAT_VERSION`
is the version `encode` writes; `decode` reads every version listed here.

## Version 1

A flat JSON object mapping each key to its value. No TTLs, no sequence
number. Written by kvsnap 0.1.

## Version 2

```json
{"version": 2, "seq": 7, "data": {"alpha": [1, null], "beta": ["x", 1700000000.0]}}
```

- `version` — always `2`.
- `seq` — the store's change counter.
- `data` — key to `[value, expires_at]`; `expires_at` is a clock time in
  seconds or `null` for no expiry.
