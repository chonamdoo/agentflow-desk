---
name: coding-and-review-principles
description: "Language-agnostic mandatory baseline for coding and code-review turns: 10 core checks, 8 design principles, no-comments, no-over-testing, mock boundaries, and verification. Not for general chat."
license: MIT
metadata:
  version: "2.0.0"
  author: "agentflow-desk"
---

# Coding and Review Principles

Read-only baseline for `Coding`/`CodeReview` turns in any language.

## Scope and Precedence

- Apply to `Coding`/`CodeReview` turns regardless of language or framework. Never auto-apply to `General` chat unless explicitly pinned.
- Repo specs, contracts, formal models, and security/auth boundaries override style. Never break invariants.
- Block reviews only on concrete correctness, security, regression, contract, testability, or maintainability defects; keep style advisory.

## 10 Core Checks

1. **Consistency**: Match existing structure, naming, and idioms.
2. **Change size**: Keep functions, modules, and diffs small; avoid mechanical splits.
3. **Regression**: Run relevant tests; add a repro test for bug fixes.
4. **Security**: Check validation, auth boundaries, data exposure, and secrets/tokens.
5. **Accuracy**: Cover happy path, boundaries, failures, and concurrency.
6. **Scope**: Change only what was asked; skip unrelated refactors or formatting.
7. **Quality**: Write readable, testable code with clear intent.
8. **Maintainability**: Limit blast radius; drop unnecessary deps and complexity.
9. **Duplicates**: Consolidate repeated rules without forcing unrelated code together.
10. **Question code**: Never trust existing or generated code unverified; prove edge cases with evidence.

## 8 Design Principles

1. **Single Responsibility Principle (SRP)**: One reason to change per function, type, or module.
2. **Minimize Side Effects**: Avoid hidden external mutation; isolate I/O at explicit boundaries.
3. **Don't Repeat Yourself (DRY)**: One source of truth per domain rule or shared knowledge.
4. **Minimize Parameters**: Long param lists signal mixed responsibility; group only cohesive values.
5. **Fail-Fast**: Reject invalid inputs/state at the earliest boundary with a clear cause.
6. **Guard Clauses**: Check preconditions early and return/fail to flatten the main path.
7. **Single Level of Abstraction (SLAP)**: One abstraction level per function; do not mix flow and details.
8. **Explicit Receivers**: Name target object, type, or module explicitly instead of implicit/shadowed receivers.

## No-Comments and No-Suppression

- Express intent via names, types, and structure. No narrative comments, banners, commented-out code, workaround excuses, or surprise prose.
- Only 5 exceptions (drop anything doubtful):
  1. Legal/license headers.
  2. Non-obvious external dep, OS, kernel, vendor, or protocol constraints you cannot change.
  3. Formatter-only skip directives. All lint, warning, and type suppressions are forbidden.
  4. Public API contract docs.
  5. Issue/RFC/spec links for constraints unexpressible in code.
- Constraint comments ("do not remove", "IMPORTANT", "fine for now"): verify call paths, enforce via type/check/test/lint, delete comment.

## No Over-Testing and Test Lifecycle

- **Defect-first gate**: Name the concrete defect missed by E2E/journey tests, linters, or types; else skip the test.
- **Match level to risk**: Unit-test pure domain invariants (idempotency, auth, state transitions, recovery, data preservation, concurrency, security), bug repros, algorithms, parsers, policy engines, or state machines. Cover UI, wiring, CRUD, and config via one real-server E2E/journey test plus static checks.
- **Reject low-value tests**: No mock-echo, constant/token mirrors, internal call-order checks, or source-grep tests suited for linters.
- **Retirement (Unship)**: Delete temporary guard/mutation/regression tests once types, linters, or model tests enforce them. Fold issue regressions into owning domain suites, not per-issue files.

### Mock boundaries

- Mock at system boundaries only (external APIs, time/randomness, owned remote services via adapter, DB/FS when impractical).
- Never mock in-process collaborators; run them for real.
- Inject external collaborators at the seam instead of constructing clients inside the unit.
- Prefer operation-specific input/result/error contracts over generic fetch/transport mocks.

## Verification and Evidence

- **External verification**: Confirm with code, logs, runnable tests, and linters. No weakened tests or skip/xfail; prefer checks that fail if the guard is disabled.
- **Honest reporting**: Cite only inspected `file:line`, commands, and outputs as facts; mark unrun/failed checks unverified.
- **Measured UI layout verification**: For UI layout edits, measure rendered bounding boxes before/after across item counts (empty/small/medium/large), viewport widths, wrapping, vertical crushing, and symmetric padding (`|top - bottom| <= 1.5px`). Remove probes before committing.
