# Code Review Policy

Review the current change against the approved design, product contracts and evidence of actual behavior.

## 1. Hard 3-Round Convergence Cap (`MAX_REVIEW_ROUNDS = 3`)

- Every review loop is capped at **3 total rounds**: 1 initial review + at most 2 re-reviews (`MAX_FACTORY_FIX_ATTEMPTS = 2`).
- **Never run round 4+.** The only exception is the single extra review in §11.
- If **round 3** still has `BLOCKING` or `MAJOR` issues, **stop** requesting incremental patch loops. Instruct the author to **step back and reconsider the approach** and escalate to a human decision.

### Local reviewer execution budget

- Keep `MAX_REVIEW_ROUNDS = 3` and `MAX_FACTORY_FIX_ATTEMPTS = 2`. A completed review round requires valid responses from both reviewers.
- Each reviewer may execute at most twice per round, including the initial execution. Two reviewers across three rounds permit at most 12 executions per PR.
- Persist and sign each execution reservation before starting its process. A restart, interruption or target change never restores spent attempts.
- Retry only a reviewer whose current response is missing or invalid. Preserve valid requests for changes and findings from the other reviewer.
- A change to HEAD, merge base or manifest invalidates partial approvals. Keep the existing round and execution counts.
- Any accepted `request_changes` before a target change remains unresolved for that round. Even if both reviewers approve the new target, the round resolves as `changes_requested` (or `human_review_required` in round 3).
- Exhausted execution capacity requires `infra_human_review_required`. Three completed rounds without convergence require `human_review_required`. Stop automatic progress in either case.
- These limits govern local verification. The `af` core contracts in §15.2 and §16.3.1 remain unchanged.

## 2. Diff-Only Re-Reviews (Round 2+)

- After round 1, inspect **only the new commits/diff** since the last reviewed head to verify requested fixes and check for new regressions.
- Do not re-audit untouched pre-existing code.
- 같은 검사에서 같은 원인으로 두 번째 실패하면 PR 작성자가 공통 전제와 최소 반례를 다음 수정 전에 PR 본문에 적는다. 원인이 다른 실패는 따로 기록한다. §1의 3차 검토에서 미해결이면 기록을 남기고 수정 없이 사람 판단으로 넘긴다.

## 3. Finding Quality & Format

- Start every review summary with severity counts: `BLOCKING: N | MAJOR: N | MINOR: N`.
- Cite concrete `file:line` evidence for every finding.
- **Flag the class of bug**: when a defect pattern appears in multiple places, call out the entire class so every instance is fixed in one pass.
- **No repeat findings**: do not repeat already-raised or resolved issues across rounds.
- **Drop pure style/nit noise**: omit formatting/taste nits; put non-blocking follow-ups in `followUps` / minor notes without blocking merge.
- **Pre-existing issues**: tag untouched pre-existing defects separately as `Pre-existing` and do not block the PR unless the change introduces or worsens a regression.

### Structured Dual-Review Submission Format (`af-review-gate`)

Local dual reviews submit structured JSON matching `af-review-gate`'s `ReviewSubmission` schema (`server-rs/crates/af-review-gate/src/submission.rs`) verbatim so coverage, finding grounding, recurrence, and noise can be measured consistently across review paths:

- **Top-level fields**:
  - `reviewer`: `{ "provider": "<string>", "model": "<string>", "session": "<string>" }` (`provider` and `model` must be non-empty).
  - `head_sha`: reviewed commit SHA (non-empty).
  - `round`: 1-based review round (`1..=3`).
  - `verdict`: `"approve"` | `"request_changes"`.
  - `coverage` (optional array, defaults to `[]`): per-file coverage claim with `path` (POSIX relative path) and `state`:
    - `{ "status": "reviewed" }`
    - `{ "status": "skipped", "reason": "<non-empty reason>" }`
  - `findings` (optional array, defaults to `[]`):
    - `severity`: `"blocking"` | `"major"` | `"minor"` | `"pre_existing"`
    - `kind` (defaults to `"defect"`): `"defect"` | `"style"` | `"diagnostic"` | `"cleanup"`
    - `lens` (defaults to `"bug"`): `"bug"` | `"security"`
    - `class`: rule ID or defect class tag (`string | null`)
    - `path`: POSIX relative file path (`string | null`)
    - `line`: 1-based line number (`u32 | null`)
    - `side` (defaults to `"new"`): `"new"` | `"old"`
    - `snippet`: code excerpt used for position grounding and `finding_id` anchoring (`string | null`)
    - `message`: concise defect description (`string`)
  - `responses` (optional array, defaults to `[]`): dispositions for prior-round findings:
    - `finding_id`: SHA-256 hex ID of the prior finding
    - `accepted`: `true` | `false`
    - `outcome`: `"fixed"` | `"reviewer_wrong"` | `"intentional"` | `"not_worth_fixing"` | `null`
    - `reason_sha256`: SHA-256 hex digest of off-ledger rationale text (`string | null`)
  - `requested_at`, `submitted_at` (optional RFC 3339 timestamps, `string | null`): review request and submission timestamps for latency measurement.
  - `raw_sha256` (optional string, auto-computed from raw payload when omitted or empty).
- **Phase 1 (`observe`) non-blocking rule**: Through Phase 1 (`observe`), missing optional structured fields (or plain-text `REVIEW.md` fallback) are recorded for measurement without blocking local development flow. Local self-recorded finding closures are stored for observation only and are not used as `enforce` gate evidence.

```json
{
  "reviewer": { "provider": "claude", "model": "claude-opus-5-5", "session": "local-r1" },
  "head_sha": "0123456789abcdef",
  "round": 1,
  "verdict": "request_changes",
  "coverage": [
    { "path": "src/example.rs", "state": { "status": "reviewed" } },
    { "path": "assets/large.bin", "state": { "status": "skipped", "reason": "binary_or_too_large" } }
  ],
  "findings": [
    {
      "severity": "major",
      "kind": "defect",
      "lens": "bug",
      "class": "unchecked-unwrap",
      "path": "src/example.rs",
      "line": 42,
      "side": "new",
      "snippet": "let val = opt.unwrap();",
      "message": "Unchecked unwrap on untrusted input"
    }
  ],
  "responses": [
    {
      "finding_id": "0000000000000000000000000000000000000000000000000000000000000000",
      "accepted": true,
      "outcome": "intentional",
      "reason_sha256": "1111111111111111111111111111111111111111111111111111111111111111"
    }
  ],
  "requested_at": "2026-12-05T02:00:00Z",
  "submitted_at": "2026-12-05T02:03:15Z"
}
```

### 옵트인 실행 기반 반증 패스 (Execution-Based Disprover Pass, Class B)

- **적용 조건(옵트인 전용, 모든 PR 기본 적용 금지)**: 인증, 권한, 데이터 저장·마이그레이션, 동시성·중단(abort), `RiskTier::HumanRequired`를 건드리는 고위험 변경이거나 여러 영역을 훑는 버그 점검을 명시적으로 요청한 경우에만 연다.
- **절차**: 정적 코드 읽기만으로 찾은 `BLOCKING`·`MAJOR` 런타임 버그 지적을 확정하기 전에, 새 리뷰어가 최소한의 격리 명령이나 시험으로 해당 주장을 재현하거나 반증한다.
  - **재현 확인**: 실행한 명령과 관측 출력(재현 증거)을 지적에 함께 남긴다.
  - **미검증 주장**: 실행으로 확인하지 못한 주장은 확정 버그로 올리지 않고 `[미확인]`으로 따로 분리한다.
- **안전 가드**:
  - `§1`의 `MAX_REVIEW_ROUNDS = 3` 상한과 로컬 리뷰어 실행 예산 안에서만 수행한다(추가 라운드 허용 없음).
  - 유료 모델 호출과 시험 약화·스킵을 금지한다(`AGENTS.md` §3).
  - 반증 명령은 임시·격리 환경에서만 실행하며 원장을 직접 수정하거나 남의 프로세스에 신호를 보내지 않는다.
- **Unship 조건 ([`ADR-0023`](docs/adr/0023-large-codebase-context-scoping-and-harness-boundaries.md) §2.5)**: 이 패스는 삭제 가능한 Class B 보완이다. 3~6개월마다 또는 주요 모델·CLI 출시나 리뷰 프롬프트 변경 시 같은 과제로 비교한다. 지원하는 모든 프로바이더에서 이 패스를 빼도 품질이 떨어지지 않을 때만 제거하며, 한 프로바이더라도 품질이 떨어지면 유지한다. 비교 근거와 결정(유지 포함)은 [`ADR-0023`](docs/adr/0023-large-codebase-context-scoping-and-harness-boundaries.md) §2.6에 기록한다.

## 4. Skip Paths

Skip mechanical/generated files unless explicitly relevant:
- Lockfiles: `pnpm-lock.yaml`, `package-lock.json`, `yarn.lock`, `Cargo.lock`, `go.sum`
- Build artifacts & dependencies: `dist/`, `build/`, `target/`, `node_modules/`, `.next/`, `out/`
- Generated outputs: `*.min.js`, `*.map`, `*.gen.ts`, `**/__snapshots__/**`, `server-rs/crates/af-desk-db/migrations/*/snapshot.json`

## 5. 5-Tier Enforcement Hierarchy

Fix defects at the highest feasible enforcement tier instead of masking codebase or CI flaws with skill prose:

`Codebase / Types > Static Analysis / Lint / CI > Rules (AGENTS.md / ADR) > Skills > Style Guide`

- **Tiers 1–3 (Enforceable Contracts)**:
  - Tier 1 (`Codebase / Types`): encode invariants in compile-time types, runtime guards, and tests first.
  - Tier 2 (`Static Analysis / Lint / CI`): encode mechanically checkable constraints in deterministic lint or CI checks before relying on prose rules.
  - Tier 3 (`Rules (AGENTS.md / ADR)`): record mandatory repository contracts and architectural invariants that cannot yet be mechanically checked.
- **Tiers 4–5 (Soft Guidance)**: reserve `Skills` and `Style Guide` for workflow guidance and judgment calls only when Tiers 1–3 do not apply.

## 6. Review-to-Rule Flywheel

- When the same defect class or a `BLOCKING` review finding recurs, do not stop at a one-off patch.
- Promote the defect class into a deterministic lint/CI rule or type/runtime guard so future PRs fail automatically before review.
- Pair every promoted rule with a disable-to-fail negative self-test that proves the guard catches the defect when enabled and fails the test when disabled.

## 7. Atomic PR Splitting

- Separate feature changes, dead-code removal, and newly introduced lint/CI rules into distinct atomic PRs.
- Keep diffs focused on one concern so reviews converge within `MAX_REVIEW_ROUNDS = 3` and any change can be reverted cleanly without entangling unrelated behavior.

## 8. Definition of Done & PR Acceptance Evidence (`ADR-0029` G4)

Every PR must satisfy [`docs/adr/0029-end-to-end-wiring-gates.md`](docs/adr/0029-end-to-end-wiring-gates.md) §2.4 (G4) and attach reproducible execution evidence via [`.github/pull_request_template.md`](.github/pull_request_template.md) and [`design/SPEC/IMPLEMENTER-GUIDE.md`](design/SPEC/IMPLEMENTER-GUIDE.md) §4:

- **Mandatory Real Journey Test for User-Visible Features:**
  - Any PR that adds or modifies user-visible behavior must include and pass a journey test built on `server-rs/crates/af-journey-runner` (or invoked via `af-desk-tools journey` in `server-rs/crates/af-desk-tools`) that launches a real `af-desk-server` process (isolated temporary `AFDESK_HOME` and ephemeral loopback port) and exercises a real client path:
    - **Web:** Playwright E2E against real `af-desk-server` (`pnpm --dir app run e2e`, which builds the web bundle and runs `app/apps/web/playwright.config.ts` / `app/apps/web/e2e/`).
    - **GPUI & Mobile:** a real-server journey test driving the real `af-desk-server` process (via `af-journey-runner` / `af-desk-tools journey` or live `af-desk-server` E2E against the client path).
  - **Client UI / Layout / Capability-Gating Checks (Complementary UI Proof, Not a Real-Server Journey):**
    - Offline UI/layout and capability-gating checks—such as `sh tools/gallery-gate.sh` (GPUI layout and `snapshot.capabilities` gating per [`docs/adr/0026-gpui-screen-gallery-and-layout-gate.md`](docs/adr/0026-gpui-screen-gallery-and-layout-gate.md) and [`docs/adr/0029-end-to-end-wiring-gates.md`](docs/adr/0029-end-to-end-wiring-gates.md) §2.1), Android Robolectric UI render tests (`./mobile/android/gradlew -p mobile/android :app:testDebugUnitTest`), and iOS XCTest UI checks (`mobile/ios/AgentFlow.xcodeproj` / `swift test` in `mobile/ios/Packages/AgentFlowKit`)—verify client rendering and capability-gated hidden/disabled controls (`docs/adr/0027-desk-capability-flags-and-fail-closed-gate.md`), but **do not** launch `af-desk-server` and therefore never substitute for a real-server journey test on user-visible feature changes.
- **Fake / Stub Boundary (External Only):**
  - Fakes and stubs (such as offline provider binaries via `af-journey-runner fake-cli` or synthetic external service fixtures) are permitted **only** for external provider CLIs and external services.
  - Journey and acceptance tests must **never** mock, stub, or replace our own `af-desk-server` or our own client (`desk-gpui`, `app/apps/web`, `mobile/android`, `mobile/ios`).
- **Mocked Own-Server Unit Tests Are Non-Acceptance:**
  - Unit and client integration tests that mock our own `af-desk-server` or transport—such as `experiments/desk-gpui/crates/desk-protocol/tests/protocol_integration.rs` (`MockServerState`), `experiments/desk-gpui/crates/desk-gpui/tests/factory_incidents_layout.rs` (mock `TcpListener`), Android `Fake*Repo` suites under `mobile/android/app/src/test/`, and iOS `Mock*URLProtocol` suites under `mobile/ios/Packages/AgentFlowKit/Tests/`—remain permitted solely as auxiliary checks for pure logic and boundary conditions (`docs/adr/0029-end-to-end-wiring-gates.md` §2.4).
  - These mocked-server suites must be reported only in the auxiliary non-acceptance section of [`.github/pull_request_template.md`](.github/pull_request_template.md) and **never** count as acceptance evidence for feature completion.
- **Required PR Evidence & Review Blocking Rule:**
  - Fill in every applicable section of [`.github/pull_request_template.md`](.github/pull_request_template.md) with exact executed commands and observed outputs (real-server journey test output, complementary UI/capability-gating proof, auxiliary unit/boundary checks, disable-to-fail mutation proof when introducing a gate/invariant, and local `sh tools/lint-diff.sh --staged` + `cargo run --locked --manifest-path server-rs/Cargo.toml -p af-arch-lint --bin af-arch-lint -- check --repo-root . --config .agent-flow/arch-rules.toml --base origin/main`).
  - Checks that could not run must be listed explicitly as unexecuted with reason (`NOT RUN (<reason>)` / `미실행(<사유>)`); unexecuted checks are never treated as passing.
  - Reviewers must raise a `BLOCKING` finding if a PR changing user-visible behavior submits only mocked-server unit tests or offline UI checks without a real-server + real-client journey test (or verified capability gating).
- **No Over-Testing & Test Budget Gate (`ADR-0001`):**
  - **Default path:** Run the affected existing journey or domain integration suite and record the result. Ordinary feature PRs add zero tests by default. For user-visible changes, §8 and `ADR-0029-VERTICAL-SLICE-DOD` take precedence. If the existing journey misses the affected path or the diff gate requires a change, cover that path in the existing journey suite. Keep the existing invariant checks. Do not create a new top-level `server-rs/crates/af-desk-server/tests/*.rs` binary.
  - **Allowed new unit tests (require a one-line defect rationale in the PR description):**
    1. Protecting one of the 7 domain invariants (idempotency, authorization, state transitions, scheduling/recovery, data preservation, concurrency, security).
    2. Reproducing a real observed bug.
    3. Verifying a pure algorithm, parser, or policy matrix `input -> output` contract.
  - **Mandatory `BLOCKING` findings for low-value tests:** Reviewers must block any PR that adds:
    - Generated token, CSS variable, or constant mirror assertions copied as literals.
    - Class-only assertions that verify only a CSS class name (for example `expect(button).toHaveClass("btn-primary")` or `expect(el.classList.contains("is-open")).toBe(true)`) with no assertion on behavior, state transition, accessibility state, rendered output, or error handling. Counterexample: removing `onClick`, breaking `disabled` / `aria-expanded`, or deleting the style rule leaves the class attribute intact so the test still passes while the feature is broken.
    - Mock/Fake echo tests that only re-assert configured stub return values without exercising real production logic. Counterexample: setting `vi.fn().mockResolvedValue({ id: "u1" })` or a stub HTTP response `{ ok: true }` and asserting that exact literal directly passes even if validation, state updates, error mapping, or the real contract is broken.
    - Source-file `include_str!` grep tests for rules that belong in `af-arch-lint` / `af-adr-lint`.
    - Standalone per-issue test files (for example `g55`, `c14`, `ds6`) instead of adding cases to the owning feature or domain suite.
    - Unretired temporary guard, mutation, or regression tests whose invariant has already been promoted to static types, linters, or property/model tests (`ADR-0002` §2.3).
  - **Scope of automated check vs. manual review (and separation from customer CLI):**
    - `.agent-flow/arch-rules.toml` `no-test-source-antipattern` (`mode = "blocking"`, disabled via `enabled = false`) statically blocks only unambiguous patterns: Rust source-file `include_str!` grep (excluding `fixtures`, `testdata`, `golden` directories), Rust constant literal self-mirror `assert_eq!(CONST, "...")`, and Web positive exact-count `totalVarRefs` snapshots. The web check skips simple comments. It can misread quoted text and regular expressions. Confirm the matched assertion in context.
    - Class-only assertions and Mock/Fake echo tests are **not** statically blocked because lexical checks cannot reliably separate them from valid tests; use the `BLOCKING` review criteria above. Identify the behavior that can break while the assertion still passes and cite the affected line or a reproduced failure. If the example is ambiguous, record what remains unverified.
    - Do **not** block class or mock usage itself. Preserve valid tests for public protocol/serialization contracts, accessibility state (`aria-*`, role, focus, `disabled`), real rendering/layout behavior, and external-dependency error handling (while keeping mocked own-server tests auxiliary and non-acceptance as stated above).
    - These repository merge-blocking rules are separate from the customer-facing CLI advisory warning (`desk-skills verify` `no_low_value_test_antipattern`, `advisory_only`, exit code `0`, disabled via `AFDESK_B_OFF=1`). Existing `ADR-0002` §2.3 Unship triggers and verification procedures remain unchanged.

## 9. Pre-Merge Regression Checklist (#1494)

For UI changes, follow [ADR-0008 §3.5](docs/adr/0008-design-system-ssot-and-shared-components.md#35-ui-변경-운영-절차) within the existing review and execution budget.

- Verify that the owner approved any design change before implementation. Compare each affected state and shared component in the current build with the approved Nara revision. Check platform exceptions and release status.
- Check the applicable regression evidence below. If QA uses P0/P1 labels, link each unresolved issue to the evidence and classify it under §3. Resolve confirmed blocking regressions before merge. Never report untested paths as zero defects.

Every PR answers the four items below before merge. Real screen display, Behavior, and Permissions are each either checked with evidence or marked `N/A (<reason>)` / `해당 없음(<사유>)`. Related-path regression never accepts `N/A` and always carries evidence. An empty item blocks merge. The record lives in the `병합 전 확인` section of [`.github/pull_request_template.md`](.github/pull_request_template.md).

| Item | Required evidence when it applies | `N/A` is allowed only when |
|---|---|---|
| Real screen display | Screenshot or measurement captured from the real build for every touched surface (Web, Mac GPUI, Android, iOS), including both themes and the narrowest supported width for layout changes | No client file changes and no user-visible state, text, or list content changes |
| Behavior | Real-server journey or E2E output from §8 that drives the changed user path end to end. 다단계 경로에서 바뀐 단계와 그 영향을 받는 단계별로 확인 결과와 미확인 범위를 적는다. 예를 들어 스킬 설정 저장, 선택, 전달, 작업자의 본문 읽기, 화면 표시를 각각 구분한다. | The change is docs, process, or tooling only |
| Permissions | Positive and negative case for every touched auth, credential, token, capability, TCC, or bot write-scope path (for example `401` clear, `403` deny, `snapshot.capabilities` hidden or disabled). 권한 축소·거부가 적용되면 소비자가 받은 값(오류·누락·대체값 포함)을 기대 동작과 대조하고 불일치를 적는다. | No auth, credential, capability, or write-scope path changes |
| Related-path regression | The matching rows of [`docs/qa/regression-scenarios.md`](docs/qa/regression-scenarios.md) plus the tests of every caller or consumer of the changed contract, route, store, or shared token. 변경의 영향을 받는 구버전·미지원 소비자가 있으면 기대 동작과 실제 수신값을 대조한다. | Never; list the searched callers even when the result is "none" |

Evidence rules:

- The record names the PR head SHA (`head`) and, for each item, the commit its evidence ran on (`evidence_sha`).
- An item's evidence counts only when `merge-base < evidence_sha <= head`: `evidence_sha` is strictly after the PR `merge-base` with `main`, and is `head` or an ancestor of `head`. Evidence from the `merge-base`, from before it, or from a commit that diverged from `head` does not count.
- When `evidence_sha` is not `head`, the commits in `evidence_sha..head` must change nothing that affects that item. Otherwise rerun the item on `head`.
- Checks that did not run go under `미실행 항목과 사유`. An unexecuted check never counts as passing.
- A user-visible change without real screen display evidence or real-server behavior evidence is a `BLOCKING` finding (§8).

Wait reduction without lowering the bar:

- Close non-applicable items at PR open with a one-line `N/A` reason instead of waiting for a reviewer to ask. This never applies to Related-path regression.
- Run screen capture, journey or E2E, and the dual review when required (`AGENTS.md` item 9) in parallel on the same head SHA instead of in sequence.
- After a fix commit, always rerun Related-path regression on the new `head`.
- After a fix commit, rerun every item whose evidence the fix can affect. A fix that touches a shared contract, route, store, token, or server behavior that callers or UI consume reruns every affected item, even when the item's own files did not change.
- Reuse an earlier item's evidence only under the evidence rules above, and record that item's `evidence_sha`.
- Do not wait on optional external checks that are not listed in this file or in `ADR-0029`; required gates and the four items above still block.

## 10. Findings Only the Secondary Reviewer Raised

This section applies only when the merge coordinator merges a PR by hand after the dual review in `AGENTS.md` item 9. It does not change §1, `tools/local-verification/verify.mjs`, signed readiness, or `docs/qa/factory-readiness.md`. Those tools keep recording `changes_requested`, and a PR that needs their signed approval still needs it.

- The exception covers a round where both reviewers reviewed the same current head, Opus approved, and the only blocking findings are one or more `BLOCKING` or `MAJOR` findings raised by Neon. A `request_changes` with no such finding still blocks.
- Such a finding blocks the merge only after the merge coordinator, never the author, confirms it in the code. The confirmation cites `file:line` and either a failing input or the repository rule the change breaks. If the coordinator cannot decide, the finding blocks.
- Record each cleared finding on the PR as `MINOR` with the reason and the head SHA. When every such finding is cleared, that head may merge. A new head needs new reviews.
- The three-round limit does not change.
- Removal condition: measure again, then keep or delete this section, when either reviewer model or the review prompt changes.

## 11. One Extra Review When Only Merge Order Changed an Approved PR

This section applies only when the merge coordinator merges a PR by hand after the dual review in `AGENTS.md` item 9. It does not change `MAX_REVIEW_ROUNDS`, `tools/local-verification/verify.mjs`, signed readiness, or `docs/qa/factory-readiness.md`.

- A PR may get one extra review when both reviewers approved its round 3 head and it changed afterwards only because other PRs merged first.
- The change may contain only merge commits, lines that resolve a conflict, and lines that make the merged code compile. Any other change, including a fix found on the way, disqualifies the PR.
- Compile the merged head and pass its required tests before the review starts.
- The author lists every line written by hand after the approved head in the PR, with both SHAs. The approved head must be a first-parent ancestor of the new head, so a rebased or amended branch does not qualify. The merge coordinator, never the author, checks the list against `git log --first-parent --remerge-diff <approved>..<head>`, which shows every merge and every other commit in between.
- Record the result on the PR as the extra review after round 3. Do not submit it to `af-review-gate`, whose `round` stays `1..=3`.
- Each PR gets this review once. The §10 exception does not apply. If either reviewer requests changes, stop without fixing anything and escalate to a human decision.
- Removal condition: delete this section when PRs no longer wait behind other PRs after round 3, or when a problem that this review approved reaches `main`.
