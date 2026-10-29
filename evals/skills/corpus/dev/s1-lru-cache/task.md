Add a class `LRUCache` to `cachekit/lru.py`: a mapping of bounded size that
evicts the least recently used entry.

- `LRUCache(capacity: int)`; a capacity below 1 raises a `ValueError`.
- `get(key, default=None)` returns the value (or `default`) and marks the key
  as most recently used when present.
- `put(key, value)` inserts or replaces the value and marks the key as most
  recently used; when the cache then holds more than `capacity` entries, the
  least recently used one is evicted.
- `evictions()` returns how many entries have been evicted so far.
- `len(cache)` is the number of entries; `key in cache` tells whether a key
  is present without changing its recency.

Commit your change when it works.
