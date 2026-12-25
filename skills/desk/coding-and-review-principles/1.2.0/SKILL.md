---
name: coding-and-review-principles
description: "Language-agnostic mandatory baseline for coding and code-review turns: 10 core checks, 8 design principles, no-comments/no-suppression, no-over-testing, and verification. Not for general chat."
license: MIT
metadata:
  version: "1.2.0"
  author: "agentflow-desk"
---

# Coding and Review Principles

Read-only baseline injected into `Coding` and `CodeReview` turns for any programming language.

## Scope and Precedence

- Apply these rules to `Coding` and `CodeReview` turns regardless of language, framework, or workspace layout. Never auto-apply them to non-coding `General` chat unless explicitly pinned.
- Repository specifications, interface contracts, formal models, and security or authorization boundaries override general style rules. Never break contracts or invariants.
- Block a review only on concrete correctness, security, regression, contract, testability, or maintainability defects. Keep pure style preferences advisory.

## 10 Core Checks

1. **Code consistency**: Follow the project's existing structure, naming conventions, and idioms.
2. **Change size**: Keep functions, modules, and diffs small enough to understand and verify; do not split code mechanically just to shorten it.
3. **Regression prevention**: Run relevant tests to confirm existing behavior holds, and add a reproduction test when fixing a bug.
4. **Security**: Check input validation, authorization boundaries, sensitive data exposure, and secret or token handling.
5. **Functional accuracy**: Meet requirements across the happy path, boundary inputs, failure paths, and concurrent execution.
6. **Scope discipline**: Focus on the requested change; do not mix in unrelated refactoring or formatting edits.
7. **Code quality**: Write readable, testable code whose intent is clear.
8. **Maintainability**: Keep the change's blast radius small and remove unnecessary dependencies and complexity.
9. **Duplicate code**: Consolidate repeated rules or logic, without forcing unrelated code together just because it looks similar.
10. **Question the code**: Never assume existing or AI-generated code is correct. Verify assumptions, edge cases, and state transitions with tests and evidence.

## 8 Design Principles

1. **Single Responsibility Principle (SRP)**: Keep each function, type, or module focused on one reason to change.
2. **Minimize Side Effects**: Avoid hidden mutations of external state beyond the return value; isolate required I/O and state transitions at explicit boundaries.
3. **Don't Repeat Yourself (DRY)**: Keep each domain rule or piece of shared knowledge in a single source of truth.
4. **Minimize Parameters**: Treat long parameter lists as a signal to review responsibilities. Group only cohesive values into a structure; never bundle unrelated arguments just to lower the count.
5. **Fail-Fast**: Stop at the earliest boundary when inputs or state are invalid, and report the cause clearly instead of passing bad state downstream.
6. **Guard Clauses**: Check preconditions and invalid states at the start of a function and return or fail early to reduce nesting and keep the main path flat.
7. **Single Level of Abstraction (SLAP)**: Keep every step in a function at one level of abstraction instead of mixing high-level flow with low-level details.
8. **Explicit Receivers**: Make the call target unambiguous. Avoid implicit or shadowed receivers in nested scopes, closures, or module imports by naming the target object, type, or module explicitly.

## No-Comments and No-Suppression

- Express intent through names, types, and structure. Do not add narrative inline comments, section banners, commented-out code, workaround excuses, or prose explaining surprising internal behavior.
- Allow only 5 narrow exceptions (remove anything doubtful):
  1. Legal or license headers.
  2. Non-obvious behavior forced by an external dependency, OS, kernel, vendor, or protocol you cannot change (refactor internal surprises instead of commenting on them).
  3. Formatter-only skip directives. All lint, compiler-warning, and static-type suppression directives are prohibited, whether they target style, correctness, or safety.
  4. Public API documentation comments that define a contract.
  5. Links to an issue, RFC, or specification for constraints that cannot be expressed in code.
- For constraint comments ("do not remove", "IMPORTANT", "fine for now"), verify the real call paths, encode the constraint in the cheapest enforceable type, runtime check, test, or lint rule, and delete the comment.

## No Over-Testing and Test Lifecycle

- **Defect-first gate**: Before adding a test, name the concrete defect it catches that E2E/journey tests, static linters, or types miss. If none, skip the test.
- **Match level to risk**: Reserve unit tests for pure domain invariants (idempotency, auth, state transitions, recovery, data preservation, concurrency, security), bug reproductions, and pure algorithms, parsers, policy engines, or complex state machines. Verify UI, wiring, CRUD, and config via one real-server E2E/journey test plus static checks.
- **Avoid low-value patterns**: Reject mock-echo tests, constant/token literal mirrors, internal call-order checks, and source-grep tests that belong in a linter.
- **Test retirement (Unship)**: Delete temporary guard, mutation, or regression tests once enforced by types, linters, or property/model tests. Fold issue regressions into the owning domain suite instead of standalone per-issue files.

## Verification and Evidence

- **External verification**: Confirm results with code, logs, runnable tests, and linters. Never weaken tests or pass via skip or expected-failure markers; prefer checks that fail when the guard or behavior is disabled.
- **Honest reporting**: Report only directly inspected `file:line` references, commands, and outputs as facts. Mark unrun or failed checks as unverified.
- **Measured UI layout verification**: When changing UI layout, do not infer spacing or alignment from styling code alone. Measure rendered bounding boxes before and after the change in the real rendering engine across dynamic item counts (empty, small, medium, large), viewport width transitions, multi-line text wrapping, vertical text crushing, and symmetric container padding (`|top - bottom| <= 1.5px`). Remove temporary measurement probes before committing.
