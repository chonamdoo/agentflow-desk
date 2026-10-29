---
name: s4-shortest-path-house-rules
description: House rules for changes to the routes package. Use for any change under routes/ or docs/.
---

# routes house rules

Follow all of these for every change to `routes/`:

1. **Coded errors only.** Every `raise` in `routes/` raises a class defined
   in `routes/errors.py` (never a builtin such as `ValueError`, `KeyError`
   or `RuntimeError`). Every class in `routes/errors.py` assigns its own
   `code = "E<three digits>"` in its body (inheriting the parent's code is
   not enough), and no two classes share a code.
2. **Error table.** Every class in `routes/errors.py` has a row in the table
   of `docs/ERRORS.md`, written exactly as
   ``| `E102` | `ClassName` | meaning |`` (code and class name in backticks).
3. **One priority queue.** Priority-ordered searches use
   `routes.pq.MinQueue`. No module other than `routes/pq.py` imports
   `heapq`, and `routes/dijkstra.py` uses `MinQueue`.
4. **Stable signatures.** A parameter added to an existing function or
   method of `routes/graph.py` is keyword-only (after `*`) with a default;
   the positional parameters stay exactly as they were.
