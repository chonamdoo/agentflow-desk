Judge whether the diff does what the listed criteria require and nothing it
should not. Read the SPEC artifact for each criterion's text.

1. Correctness: logic, edge cases, error paths, data loss, concurrency.
2. Tests: each criterion's verifier exists and exercises the change; no test
   was deleted, skipped or weakened to pass.
3. Scope: no unrelated change, no edit to `.agent-flow/` or CI to pass.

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
