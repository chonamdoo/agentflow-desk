---
section: fixed
---

- **Background runner takeover, shutdown timeout, and cleanup are hardened.** When a runner starts for a home whose previous runner is hung or superseded, the old runner cleanly shuts down without racing or corrupting the event journal, and long-running sessions or hung provider closes are bounded so runner replacement does not leave orphan processes.
