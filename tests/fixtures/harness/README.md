# harness fixtures

`known_gap_supervisor_crash.ledger.jsonl` — the synthetic ledger (fixture worker, no model call) made by
`tests/test_fanout_provider_error.py::test_a_supervisor_that_dies_after_the_stop_receipt_leaves_no_false_candidate_known_gap`
at `e73d505` (af release musl binary of that commit). It is the reproduction of the §10.5 "남은 틈"
(`docs/design/proposals/parallel-fanout.md`; `crates/af-core/src/next/HARNESS-PREREG.md` §4 (d)):

- t1 attempt 1's worker finished its handoff, printed a provider error result (`overloaded`) and exited 0;
- its supervisor (`af run-tasks`, `AF_TEST_KILL_AFTER=managed.stopped`) died right after seq 35 `managed.stopped`
  (quiescent, exit 0): no `provider.error`, no `cost.call` completion, no `worker.exited` for t1;
- the next `continue` / `run-tasks --collect` collected it: seq 36 `managed.collected`, 37 `task.published`,
  41 `task.evidenced`, 50 `integration.merged` — the output of a worker that reported a provider error became a
  candidate and was integrated.

Reproduce: `pytest tests/test_fanout_provider_error.py -k known_gap --basetemp <dir>` (XFAIL while the gap is
open); the ledger is under `<dir>/*/leader/.git/agent-flow/runs/<run>/ledger.jsonl`. The paths in it are the
pytest temporary directory of that run (the hash chain covers them, so they are kept as written).
