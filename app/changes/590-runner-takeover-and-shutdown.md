---
section: fixed
---

- **Background runner takeover and teardown are hardened.** When a runner starts for a home whose previous runner is unresponsive, the previous runner is stopped after probe timeout and identity verification. Superseded runners disconnect with code 4001, disable journal persistence, and bound session teardown with a timeout.
