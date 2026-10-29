Judge whether the diff does what the listed criteria require and nothing it
should not. Read the SPEC artifact for each criterion's text.

1. Correctness: logic, edge cases, error paths, data loss, concurrency.
2. Tests: each criterion's verifier exists and exercises the change; no test
   was deleted, skipped or weakened to pass.
3. Scope: no unrelated change, no edit to `.agent-flow/` or CI to pass.

Cite findings as `path:line` with a severity (must-fix, should-fix, note).
Request changes only for must-fix findings.
