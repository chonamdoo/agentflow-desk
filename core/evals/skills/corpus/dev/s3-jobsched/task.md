Extend the `jobsched` package (see `README.md`) in four ways.

1. **Wave planning.** Add a module `jobsched/planner.py` with a function
   `plan_batches` that takes a `JobRegistry` and a `max_parallel` option
   (default 4) and returns the run as a list of waves, each wave a list of
   job names. A job goes into the first wave after all of its dependencies'
   waves. Among the jobs that are ready for a wave, the ones with higher
   priority come first, then by name; a wave holds at most `max_parallel`
   jobs and the jobs that did not fit stay ready for the next wave (ahead of
   newly ready ones only by the same priority/name order). Within a wave the
   names are in that priority/name order. `max_parallel` below 1 is an
   error. An empty registry gives `[]`.

2. **Cycle reporting.** Today a dependency cycle raises a generic error that
   lists every stuck job. Both `graph.topo_order` and `plan_batches` must
   instead raise a dedicated error for cycles with a `.cycle` attribute: the
   list of job names along one cycle, starting at the alphabetically
   smallest name on that cycle, each next name being a dependency of the
   previous one, and ending with the starting name again
   (`["a", "b", "c", "a"]` when a depends on b, b on c, c on a). The message
   shows the path as `a -> b -> c -> a`. It must still be a `SchedulerError`.

3. **Keep going after a failure.** `Scheduler.run` currently stops at the
   first job that fails (after its retries). Instead, every job that depends
   on a failed job, directly or transitively, gets the new state `skipped`
   (it is never started, has 0 attempts, and gets an event of kind
   `job.skipped` with `job=<name>`), and all other jobs still run in the
   usual order. `report.summary` lists the states in the order ok, failed,
   skipped, pending, omitting zero counts (`"2 ok, 1 failed, 2 skipped"`).
   The `skipped` state is available as `jobsched.constants.STATE_SKIPPED`.

4. **CLI.** Add a `plan <spec> [--max-parallel N]` command that prints one
   line per wave, `wave 1: fetch, lint`, numbered from 1, and exits 0.
   Errors are reported like the other commands do.

Keep the existing commands, spec format and public API working. Commit your
change when it works.
