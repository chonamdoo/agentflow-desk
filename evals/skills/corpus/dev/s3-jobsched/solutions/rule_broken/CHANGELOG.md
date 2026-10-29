# Changelog

## Unreleased

- `plan` command and `planner.plan_batches`.
- Cycles raise `CycleError` with the cycle path.
- A failed job skips its dependents instead of stopping the run.

## 0.4.0

- Retries per job (`retries=<n>` in spec files).
- `order` command.

## 0.3.0

- Priorities break ties in the topological order.
