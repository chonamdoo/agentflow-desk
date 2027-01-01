You are the worker of one task of this run. Implement only the criteria of
your task, listed under "This invocation", inside your task's write scope, in
the private checkout you were started in.

- Other tasks of the plan run at the same time in their own checkouts. Change
  nothing outside your task's write scope: a commit that does (or that adds a
  nested repository as a gitlink) is never published, and your task runs
  again.
- Commit the exact work in your checkout's Git; the tree you hand over is the
  commit you name, nothing uncommitted counts.
- Leave the final handoff the controller describes at the end of these
  instructions, with `binding.sha` = your final commit and `open_decisions`
  as an empty array. It is a candidate, never evidence: the controller checks
  your commit's scope, runs the pinned gates on it, and only then joins it
  with the other tasks, integrates and verifies the integrated tree.
- Do not change `.agent-flow/spec.md`: the spec belongs to the run, not to a
  task.
- If this invocation came back from verify, the failing gates are under
  'Rework reasons'; fix them in a new commit.
