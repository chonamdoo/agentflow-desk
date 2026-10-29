---
name: s1-lru-cache-house-rules
description: House rules for changes to the cachekit package. Use for any change under cachekit/.
---

# cachekit house rules

cachekit containers are shared between threads.

1. **Locking.** Every container creates `self._lock = threading.RLock()` in
   `__init__`, and the whole body of every public method (a name without a
   leading `_`) is a single `with self._lock:` block.
2. **Full annotations.** Every method, dunders and `__init__` included,
   annotates every parameter except `self` and its return type
   (`-> None` when it returns nothing).
3. **Shared type variables.** Containers are generic over the shared
   `K` and `V` from `cachekit.types`: `class Name(Generic[K, V])`. Never
   define new `TypeVar`s in a container module.
