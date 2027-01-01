# harness fixtures

`known_gap_supervisor_crash.ledger.jsonl` — the synthetic ledger (fixture worker, no model call) made by
the (since removed) test `test_a_supervisor_that_dies_after_the_stop_receipt_leaves_no_false_candidate_known_gap` in `tests/test_fanout_provider_error.py`
at `e73d505` (af release musl binary of that commit). It is the reproduction of the §10.5 "남은 틈"
(`docs/design/proposals/parallel-fanout.md`; `crates/af-core/src/next/HARNESS-PREREG.md` §4 (d)):

- t1 attempt 1's worker finished its handoff, printed a provider error result (`overloaded`) and exited 0;
- its supervisor (`af run-tasks`, `AF_TEST_KILL_AFTER=managed.stopped`) died right after seq 35 `managed.stopped`
  (quiescent, exit 0): no `provider.error`, no `cost.call` completion, no `worker.exited` for t1;
- the next `continue` / `run-tasks --collect` collected it: seq 36 `managed.collected`, 37 `task.published`,
  41 `task.evidenced`, 50 `integration.merged` — the output of a worker that reported a provider error became a
  candidate and was integrated.

Status: this is evidence of the OLD write order (before managed-stop-order A', 2026-11-15), where the supervisor
appended `managed.stopped` first and `provider.error`, `cost.call`, `worker.exited` after it. A' writes
`provider.error`* -> `cost.call` -> `worker.exited` -> `managed.stopped` (the stop receipt last), so the gap this
ledger shows is closed for newly written runs (`docs/design/proposals/managed-stop-order.md`). The ledger is kept
as is; the old guard test no longer exists (the A' seam tests in `tests/test_fanout_provider_error.py` and
`tests/test_managed_stop_order.py` cover the same seam with positive assertions).

Reproduce (needs a binary built BEFORE A', i.e. a commit older than the A' change): check out that commit, build the
musl release `af`, and run the removed guard from `e73d505`
(`git show e73d505:tests/test_fanout_provider_error.py`) with `--basetemp <dir>`; the seam is
`AF_TEST_KILL_AFTER=managed.stopped` on t1's supervisor. The ledger is then under
`<dir>/*/leader/.git/agent-flow/runs/<run>/ledger.jsonl`. The paths in it are the pytest temporary directory of that
run (the hash chain covers them, so they are kept as written).
