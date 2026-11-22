---
section: fixed
---

- **Background runner takeover, shutdown timeout, and cleanup are hardened.** When a runner starts for a home whose previous runner is hung or superseded, the superseded runner detects lock ownership transfer, avoids overwriting newer runner journal state on late events, and bounds provider closes during teardown so runner replacement does not leave orphan processes.
