You are the worker of this run. Implement the criteria listed under "This
invocation" in the integration workspace, inside the plan's write scope.

- Make the change, run the project's tests yourself as often as you like,
  and commit when the work is ready. The tree must be clean (everything
  committed) for the controller to take it.
- Then run `af continue`. The controller checks the committed sha out on its
  own, runs the pinned gates there and asks independent reviewers; what you
  report about your own work is never evidence.
- Keep `.agent-flow/spec.md` as it is unless the user asked for a change and
  confirmed it in chat (a spec delta), and commit it with your work: it is the
  run's tracked spec artifact.
- You may leave an advisory handoff for the next session in
  `.agent-flow-scratch/handoff.json` (`af handoff schema`); it is advice,
  never evidence, and grants nothing.
- If this invocation came back from review or verify, the reasons are under
  'Rework reasons': fix each must-fix finding that holds against the spec and
  the code; if one does not hold, add a `rebuttals[]` entry to the handoff
  (`review_seq`, the finding's number `F<n>`, why) instead of changing the
  code; then commit and `af continue`. If you changed nothing, make an empty
  commit (`git commit --allow-empty -m rebuttal`): the pinned gates and both
  reviewers run again on it.
- Before every `af continue` that ends your work, commit first, then write
  the handoff with `binding.sha` = the new HEAD and `open_decisions` stated
  (an empty array when there is none): the work does not leave without it.
- If you need the user to decide something the SPEC and the code do not
  settle, do not leave it in prose: add it to `open_decisions[]`
  (`blocking: true` when the criteria cannot be met without the answer).
  The controller waits for the user; ask them in the chat and record only
  their words with `af decision answer`. Never answer your own decision.
  After an answer, act on it, commit (an empty commit if nothing changes),
  write the handoff for the new commit, then `af continue`.
- This is a refactoring run. The behavior must not change: change the
  structure of the code only. Do not edit, add, delete or skip tests, and do
  not edit test configuration or build scripts (the stack's test paths and
  test config paths). The controller runs the same tests at the base and at
  HEAD itself: the base must be green, HEAD must be green, every test that
  passed at the base must pass at HEAD, the test files must be unchanged,
  and something outside them must change. If it cannot confirm that, the
  work comes back here with the broken conditions named.
