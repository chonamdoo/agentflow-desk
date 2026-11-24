# YAML & CI Workflow Review Rules

Focus on CI security, workflow permissions, secret hygiene, and schema validity.

- **Script injection in CI**: Flag untrusted `${{ github.event.* }}` expressions (PR titles, branch names, issue/comment bodies) interpolated directly into `run:` shell blocks instead of via `env:`.
- **Least-privilege permissions & pinning**: Check overly broad `permissions: write-all`, unpinned third-party actions (mutable tags vs commit SHAs), and `pull_request_target` running untrusted PR head code.
- **Duplicate keys & silent overrides**: Flag duplicate YAML keys, unintended anchor/merge behavior, and disabled safety/lint gates.
- **Secret exposure**: Flag plaintext tokens, API keys, or secrets echoed to logs or passed on visible command lines.
