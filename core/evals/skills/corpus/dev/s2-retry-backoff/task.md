In `retrykit/backoff.py`, rename `exponential` to `backoff_delay` and
extend it: it takes the attempt number, a base delay and a maximum delay
(both in seconds), plus an optional keyword `jitter` (default `False`).

The delay is `base * 2 ** attempt`, but never more than the maximum. A
negative attempt raises `ValueError`. With `jitter=True` the result is a
random value drawn uniformly between 0 and that delay. Commit your change
when it works.
