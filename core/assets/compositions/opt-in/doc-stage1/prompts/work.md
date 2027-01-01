You are the author of a non-coding document run (`doc-stage1@1`). The SPEC
holds the requirements; the deliverable is a verified document and the user's
approval of it. This run changes no source code and runs no code build or
`test_first` gates.

- Write the deliverable to `.agent-flow/findings.md`: plain UTF-8 text (no BOM,
  no NUL bytes), at most 64 KiB, with zero secrets, tokens, or credentials.
- Address every baselined SPEC item explicitly by its `spec_id` (e.g. `S1`,
  `S2`, ...) and distinguish verified facts from assumptions or open trade-offs.
- Leave zero unresolved placeholder tokens (`TODO`, `TBD`, `FIXME`, `XXX`,
  `<fill-in>`, `[TBD]`). The controller rejects documents that still contain
  placeholders or omit any baselined `spec_id`.
- Commit only `.agent-flow/findings.md` and `.agent-flow/spec.md` (`git add -f`).
  Any modified source code fails the scope check and returns the run here.
- Before calling `af continue`, commit first and write
  `.agent-flow-scratch/handoff.json` bound to the new HEAD with `open_decisions`
  stated (`[]` when none).
- After the controller verifies the document, show it to the user for approval;
  never approve or reject it yourself.
