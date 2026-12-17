# Verify behavior across an observable boundary

Use the existing QA report. Work in an authorized test environment with disposable data.
Use the project's existing controls. Leave production, the user's active desktop, product code,
tests and baselines untouched. This procedure grants no approval, completion or merge authority.

## Before execution

- Read the acceptance criteria and raw inputs before the implementer's diagnosis. State what
  should change, what must remain unchanged, and where an independent observer can see both.
- Identify the build, environment, target (such as window or job ID), initial state, inputs and
  event order. Use the specified deadline or synchronization event. If neither exists, bound
  the claim to the observed interval. Never infer permanent absence from a short wait.
- Select cases by risk, such as reconnect during delivery or cancellation during a queued write.
  Keep the same inputs and seed for comparisons. Use the project's repeat budget.

## Run and challenge the check

1. Run the normal path. Compare the producer's response to the receiving client's state,
   a persisted result or raw input events. Match the target and build. Save the first observation
   before reading explanations. Two reviewers repeating a claim supply no independent observation.
2. In an isolated fixture, vary one condition that should invalidate the claim. Apply the same
   success check. Record its actual rejection and reason. Confirm the fixture ran and the
   observer remained healthy. A crash, timeout alone or empty event log cannot prove rejection.
   For a prohibition, show the observer detects an allowed event before relying on silence.
3. If the normal path fails, retain the first failure and reproduce it under the same conditions.
   If the control passes unexpectedly, withhold green even when the normal path passes.
   Identify the check that missed the fault. Keep harness faults separate from product failures.
4. When a corrected build is available, rerun both cases with the same observer. Record the
   changed build and keep the original failure. Hand the smallest failing command and evidence
   to the implementer for regression coverage. Never repair the test during QA.

## Decide and report

Record the expected and observed outcomes for each case, commands, exits, counts, target IDs
and redacted artifact locations. Distinguish a live run from a replay. Label model agreement,
skill loading and a proposed command separately from actual observations. Report any missing
or mismatched evidence as unverified. Use the main rules for status. Missing environment is
`blocked`. A missing required check or a check that accepts a known bad outcome needs
`request-changes`. Never use the number of repetitions alone to decide success.

When comparing workflows, pair the same task, build, inputs and tools. Count only observed
human corrective instructions after the initial request. Exclude approvals, automatic retries
and reviewer rounds. Keep missing histories unknown. Report paired counts and sample size.
Do not claim a reduction from an absent or zero baseline.

## Example from the project

After approval in A, observe the pending item in B without refreshing and compare with the
server. Suppress the notification in the existing fixture. Even if the server persisted the
decision, a stale B must fail the delivery check. Preserve an unrelated pending item throughout.
