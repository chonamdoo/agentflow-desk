# Astra independent decision review — intermediate, 2026-11-04

Scope: review/harness only; no product, integration, deployment, canonical or frozen-treatment changes. This file is an intermediate source/decision map. Actual experiment observations are pending.

## Source identities

| Identity | Commit | Role |
|---|---|---|
| Current main | `76653a015ca33abbc706f0d6d2e417d46ed17531` | Clean detached experimental checkout `main/` |
| #74 comparison snapshot | `2db5300ac565f9d5ceded549cbeb708ec8c3db86` | 2026-10-31 issue evidence, not current main |
| Frozen product | `4cb0eb9985d099eadcead62c6ab3f11fea13560c` | Stage C treatment; unchanged |
| Working branch | `2acf052623a0bf4988af75b94a6ea9d268c0a7a7` | `/workspace/agentFlow`, existing six T4 uncommitted files; not experimental binary source |

At inspection the six dirty paths were install.rs, canonical design, handoff TASKS, both v2-mapping files, test_install.py. Read-only inspection only. Between issue pin and current main, interp.rs/store.rs/af-core next.rs are byte-identical. Lifecycle differences concern status summary, verify-done, zombie liveness. Do not infer frozen or working-branch experimental results from main runs.

## Primary source map and decisions

- `sources/origin468.md:3,17,127-135,187-245`: agent-led workflow selection/decomposition/parallelism with deterministic controller; Temporal was a candidate, adoption not settled. Runtime safety alone does not prove whole-product value.
- `sources/origin468-comment-6431386165.md:35,38-55,206`: enterprise developer product is an original requirement; no-daemon default coexists with optional same-code supervise loop. Original stage-one non-adoption is not a perpetual ban.
- `sources/origin468-comment-6468720353.md:4`: team/project flexibility and token efficiency reaffirmed.
- `main/docs/design/agent-flow-v2-design.md:989`: approved 2026-10-29 reconsideration at Stage 6 external event/timer scheduler; ledger remains sole run authority; future Activity continue idempotence explicitly awaits confirmation.
- `main/docs/design/freeze-decisions-2026-10-30.md:3-14`: treatment freeze and publication decisions remain separate. Current P1 reports 2026-11-02 branch protection/required-check completion. #74's 2026-10-31 unprotected-main/CI-failure statements are historical, not current verdicts.
- `sources/issue74.md:30-39,190-205`: local profile versus multi-host/HA profile drives A/C evaluation. Enterprise use alone does not require HA/SSO/SaaS.
- `sources/issue74.md:244-251`: C Activity is ActionRef-bound dispatch/resolve, not blind whole-run replay. Provider/rework retry stays with af.
- `sources/issue74.md:424-445`: already warns whole-continue can execute the next transition; original command/ActionRef must be resolved. Identity-bound domain fact plus receipt, fresh reopen after rename/dirsync ambiguity, and managed entrypoint ownership are proposed release gates.
- `sources/comment-6539351720.md:18-30,60-71`: external effect unknown, split-store atomicity, retry amplification, versioning are adversarial proposal scenarios, not observed incidents.
- `sources/comment-6539833264.md`: original-purpose correction, profile-specific gates, same-workload/oracle/cost requirements; resolved document comments do not close implementation gates.
- `sources/comment-6539801830.md`, `comment-6539820473.md`, `comment-6539804835.md`: existing comparator source coverage and exceptions only; no re-audit or inferred executed tests.
- `sources/article-tool.json`, article lines 45-54: depth requires raw material, appropriate methods, assumptions challenged, outside judge; independent executable oracle must be stronger than a second prose review. No hardware/release choice follows from the essay.

## Proposed API versus actual code

Current-main search of crates and tests finds no `ActionRef`, `resolve_action`, `dispatch_id`, or `command.receipt`. This is a scoped name/contract check, not proof that no related primitive exists.

Actual `main/crates/af-cli/src/lifecycle.rs:327,687,1009,1034,1100,1157,1260`: ContinueOpts/continue_cmd observe canonical ledger and current state, then collect/advance; no stable transport command identifier or original-action receipt. `main/crates/af-cli/src/interp.rs:1346-1375`: open-tail repair skips already-written pieces of an unfinished transition. Once a transition closes, a later continue computes current work; it is not resolution of a completed earlier logical command. `main/crates/af-cli/src/store.rs:524-548`: single-record tail-CAS append; no atomic domain-facts-plus-command-receipt batch contract. Existing receipt_ref in node adoption has a different meaning.

Consequently raw-continue redelivery is a valid negative-control/common-adapter blocker test, not a newly found undocumented defect, not a test of implemented ActionRef, and not evidence A defeats C or C defeats A.

## Decision-changing assumptions, ranked

1. **Availability contract:** can accepted jobs wait for the same host/disk and operator recovery? If yes, bounded local remains a reasonable first prototype. If worker-host loss must meet automatic RTO without waiting for that host, A's premise fails; compare actual C first. A task/workspace physical single-owner invariant still requires old-worker termination/fencing evidence; Temporal alone cannot prove process death.
2. **Logical effect boundary:** can every retry resolve the same original action from durable evidence and distinguish Applied/InFlight/Unknown? Counterexample is one stable delivery causing a later legitimate action or new attempt. Failure blocks managed automatic redelivery in both A and C until the adapter contract changes.
3. **Effect observability:** external operation identity, query/idempotency TTL and payload match must outlive retries. If no query or dedupe proof exists after ambiguous completion, preserve Unknown and account for manual reconciliation. Neither history nor a local transaction creates external exactly-once.
4. **Boundedness:** supported workload, job concurrency, wait horizon, schema/version support and restore requirements remain bounded. Requirement expansion to HA/partition recovery/long-lived versions changes ownership and cost assumptions; B is a separate distributed system investment, not A's automatic continuation.
5. **Measured total cost:** include failed runs, retries, validation, reconciliation/human work, setup, maintenance, operations and exit cost. A synthetic no-model run measures no model economics or successful-task productivity. Unknown costs remain null/unmeasured.
6. **Platform/support:** local Linux success cannot close macOS operational validation. Real host/CLI behavior, auth, dependencies and process containment must match promised profile.

## Single-boundary oracle and mutation requirements

Observe actual subprocess command/return, authoritative before/after ledger identities and effect count outside the Activity's self-report. Persist seeds, binary/source hashes, fixture and invocation args. Independent oracle should reject changed command IDs, changed payload under same ID, duplicated logical effects/new attempts, falsely claimed receipts and missing/unknown evidence. Include legitimate new command as a positive control so a blanket no-op cannot pass. If using synthetic identity/receipt shim, label it a model rather than product implementation.

ACK loss after durable action completion is high-value because both SQLite outbox and Temporal Activities must tolerate it and it isolates transport retry from provider/rework retry. It does not cover process termination, power loss, live partition, RPO/RTO, throughput or business task correctness. A rejected illegal request is not the same as a successful recovered operation.

## Conditional recommendation and minimum comparator

- **Local / host recovery acceptable:** proceed with isolated bounded contract experiments; revise the controller/adapter design for stable action resolution before any managed product implementation. Keep current foreground capabilities separate.
- **HA / multi-host automatic failover required:** hold architecture adoption pending actual Temporal+same-af comparator and ownership/restore tests. A's convenient local proof is insufficient; a production Temporal deployment is also unproven.
- **Self-built distributed B:** hold absent concrete unmet requirements and operational/cost evidence that outweigh C integration. No result of this boundary alone selects B.
- **Minimum actual Temporal experiment:** local dev server plus pinned Python SDK, one Activity wrapping the exact same af invocation; durable effect then simulated completion-response loss; SDK retry of the same Activity; retain history and before/after af ledger. This tests real retry delivery and common unsafe adapter consequence, not native Rust SDK, HA, production restore or end-to-end C integration. If unavailable, report unverified, never pass.

Completed update: see astra-final-audit.md for 9 independent local scenarios, actual Temporal comparison, 12/12 checker mutants, and the corrected 29+4 finite-model traces. This notes file preserves the pre-experiment decision map. Current af continue_receipt output exists (main.rs:262-287) but is not a stable logical-command/ActionRef receipt.
