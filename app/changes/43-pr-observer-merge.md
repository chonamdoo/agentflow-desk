---
section: added
---

- **GitHub PR observation and guarded merge.** Open pull requests tracked by agentFlow are polled for merges with ETags and rate-limit waits, recording `af merge --observed` once merged while manual merges require `--expect <sha>`. The GitHub tab directs users to `af merge` for pull requests recorded by agentFlow. Pull requests unreachable from GitHub for more than 10 minutes appear live in the Inbox and tray activity count, clear automatically on recovery or run replacement, and omit inapplicable retry or dismiss actions.
