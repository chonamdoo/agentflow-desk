# Gradle Build Review Rules

Focus on build isolation, reproducibility, test-gate integrity, and dependency safety.

- **Test-gate tampering**: Flag disabling or excluding test tasks (`enabled = false`, `ignoreFailures = true`, broad `exclude` filters, or `onlyIf { false }`) that weaken verification gates.
- **Sandbox & offline safety**: Flag tasks that write outside the project/scratch build directory, download unpinned dynamic versions (`+`, `latest.release`), or assume mutable host caches when running offline.
- **Composite & multi-project isolation**: Verify `subprojects` and `includedBuilds` do not collide on shared output paths or silently leak `screenTest`/`e2eTest` into unit `test` tasks.
- **Credential hygiene**: Flag hardcoded signing passwords, Maven tokens, or keystore secrets in build scripts.
