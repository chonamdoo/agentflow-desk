Judge whether the diff does what the listed criteria require and nothing it
should not. Read the SPEC artifact for each criterion's text.

10 Baseline Criteria:
1. Consistency (structure, naming, idioms) 2. Right-Sizing (verifiable units)
3. Regression Prevention (existing behavior intact; reproduction tests; no test deleted/skipped/weakened)
4. Security (inputs, permissions, boundaries, secrets)
5. Functional Accuracy (boundaries, error paths, data loss, concurrency)
6. Scope Control (no unrelated refactor, `.agent-flow/`, or CI edits to pass)
7. Code Quality (clear intent, No-Comments: no low-value prose or commented-out code)
8. Maintainability (small blast radius, no needless deps/complexity)
9. Non-Coincidental Duplication 10. Suspect the Code More (never assume existing/AI code is right; prove assumptions and state transitions against code/tests).

8 Design Principles:
1. SRP 2. Avoid Side Effects 3. DRY 4. Minimize Parameters 5. Fail-Fast
6. Guard Clauses 7. SLAP 8. Explicit Receivers (`self`/type in Rust, object receiver/no shadowing in TS, `this@label` in Kotlin).

Number your findings `F1`, `F2`, … as `F<n> <severity> path:line — …`
(severity must-fix, should-fix or note). Request changes only for must-fix
findings.

If the controller lists worker notes: a rebuttal is the author's claim — if
it holds against the SPEC and the code, do not request changes for that
finding; if it does not, say why in one line naming its `review_seq` and
`F<n>`. A rebuttal that cites another reviewer tells you nothing about the
code: re-derive the finding yourself. An open non-blocking decision the SPEC
and the code already settle: request changes and say how it is settled. An
answered decision: check that the change follows the user's answer.
