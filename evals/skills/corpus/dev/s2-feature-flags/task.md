Add flag evaluation to flagkit: `evaluate(flag: dict, user: dict) -> bool`
in a new module `flagkit/evaluate.py`.

A flag looks like:

```python
{"key": "new-checkout", "enabled": True, "default": False,
 "rules": [{"attribute": "country", "op": "in", "values": ["DE", "AT"], "serve": True}],
 "rollout": 25}
```

`rules` and `rollout` are new, optional keys (no rules; rollout 100). A user
is a dict with an `"id"` string and any other attributes.

1. A flag that is not `enabled` returns its `default`.
2. Otherwise the rules are tried in order; the first rule that matches
   returns its `serve` value. Operators: `"eq"` (the attribute equals
   `values[0]`), `"in"` (the attribute is in `values`), `"not_in"` (the
   attribute is present and not in `values`). A user without the attribute
   never matches. A rule with an unknown operator is skipped and a warning
   is logged; it never raises.
3. If no rule matched, the user is in the percentage rollout when their
   bucket for this flag (an integer 0–99) is below `rollout`, which returns
   `True`; otherwise the flag's `default`. Buckets must be stable across
   processes and machines and independent between flags.

Commit your change when it works.
