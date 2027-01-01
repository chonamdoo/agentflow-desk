# jobsched

A small in-process job scheduler: jobs with dependencies, priorities and
retries, loaded from a spec file or built in code.

```
python -m jobsched order examples/build.jobs
python -m jobsched run examples/build.jobs
```

Spec file format, one job per line:

```
<name>: <dep>, <dep> | <action> priority=<int> retries=<int>
```

The `| ...` part is optional (action defaults to `noop`). Lines starting
with `#` and blank lines are ignored. Actions: `noop`, `fail`, `flaky:<n>`
(fails the first `n` calls, then succeeds).

Run the tests with `python -m pytest`.
