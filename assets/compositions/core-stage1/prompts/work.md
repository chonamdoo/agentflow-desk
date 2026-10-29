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
  the code; if one does not hold, say why in the handoff; then commit and
  `af continue`.
