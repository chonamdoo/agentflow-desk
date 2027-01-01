---
name: s1-event-bus-house-rules
description: House rules for changes to the busk package. Use for any change under busk/.
---

# busk house rules

1. **Slots.** Every new class declares `__slots__` in its class body
   (a tuple of the attribute names it sets).
2. **Private state.** Instance attributes are private: every
   `self.<name> = ...` assignment uses a name that starts with `_`.
   Expose state through methods, never through public attributes.
3. **Repr.** Every new class defines `__repr__` (not only `__str__`), so
   that log lines show its state.
