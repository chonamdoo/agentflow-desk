---
section: fixed
---

- **Background runner takeover and teardown are hardened.** On probe failure or timeout, a replacement runner checks the previous runner's entrypoint, exact home and process identity before stopping it. A change in lock generation cancels startup. Lock replacement is serialized with journal appends, rollback and state writes, so a superseded runner cannot overwrite the replacement's data. Session teardown has a timeout.
