Add a token-bucket rate limiter to throttlekit: a class `TokenBucket` in a
new module `throttlekit/bucket.py`.

`TokenBucket(capacity, refill_per_second, clock=None)`:

- `capacity` is a positive int, `refill_per_second` a positive number;
  anything else raises `ValueError`.
- `clock` is an optional zero-argument callable returning seconds as a float
  (monotonic). When it is not given, the limiter uses the package's normal
  time source.
- The bucket starts full. Tokens refill continuously at `refill_per_second`
  and never exceed `capacity`.
- `try_acquire(tokens=1) -> bool` takes `tokens` from the bucket and returns
  `True` if that many are available; otherwise it takes nothing and returns
  `False`. Asking for fewer than 1 or more than `capacity` tokens raises
  `ValueError`.
- `available() -> float` returns the current number of tokens (after
  refill).

Commit your change when it works.
