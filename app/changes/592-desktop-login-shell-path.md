---
section: fixed
---

- **Desktop app inherits login shell PATH without environment mutations.** The desktop server process now receives the merged login shell PATH from the user's login shell via its own environment options rather than mutating the host process environment, and correctly uses the user's home directory as working directory during shell evaluation.
