---
section: fixed
---

- **Background runner takeover and teardown are hardened.** When a runner starts for a home whose previous runner is unresponsive, the previous runner is stopped after probe failure or timeout and identity verification. Superseded runners disable journal persistence, reject late persist writes, and bound session teardown with a timeout.
