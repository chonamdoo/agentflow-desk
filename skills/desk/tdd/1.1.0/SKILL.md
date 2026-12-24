---
name: tdd
description: "Use test-first red-green loops for pure domain cores, bug reproductions, and complex state machines; verify UI, wiring, CRUD, and config via real-server E2E journeys and static linters."
license: MIT
metadata:
  version: "1.1.0"
  author: "agentflow-desk"
---

# Test-Driven Development

TDD is the red → green loop for high-risk logic where tests directly protect domain contracts. Every section applies before and during each cycle — consult them before writing a single test.

When exploring the codebase, read `GLOSSARY.md` (if it exists) so test names and interface vocabulary match the project's domain language, and respect ADRs in the area you're touching.

## Scope — when TDD applies and when it does not

- **Use test-first unit/contract tests for:**
  - Pure domain cores and domain invariants (idempotency, authorization, state transitions, scheduling and recovery, data preservation, concurrency, security).
  - Bug reproductions (capture the failing case before fixing it).
  - Complex state machines, parsers, schedulers, or policy engines with clear `input -> output` contracts.
- **Do not use per-method or per-class TDD for:** UI screens, glue/wiring code, straightforward CRUD, DTOs, or configuration plumbing. Verify those with **one real-server E2E/journey test plus static linters and the type system**.
- **No Over-Testing gate:** Before adding any test, state in plain words the concrete defect it catches that existing E2E/journey tests, static linters, or the type system do not already catch. If you cannot name that defect, do not write the test.

## What a good test is

Tests verify behavior through public interfaces, not implementation details. Code can change entirely; tests shouldn't. A good test names the caller's action, relevant condition, and observable result, and survives refactors because it doesn't care about internal structure.

See [references/tests.md](references/tests.md) for examples and [references/mocking.md](references/mocking.md) for mocking guidelines.

## Seams — where tests go

A **seam** is the public boundary you test at: the interface where you observe behavior without reaching inside. Tests live at seams, never against internals.

**Test only at pre-agreed seams.** Record the seams under test and reuse approval already given for the same scope. Confirm new or materially changed seams with the user before writing their tests. You can't test everything — agreeing the seams up front is how testing effort lands on critical paths and complex logic instead of every edge case.

For an unresolved seam, ask: "What's the public interface, and which seams should we test?"

When the shape of that interface is itself in question — how deep the module is, where the seam belongs, what the interface should expose — use the `/codebase-design` skill for the vocabulary. It is the shared source of the module, interface, depth, seam, adapter, leverage and locality terms, and it is a reference to consult, not a session to run.

## Anti-patterns

- **Implementation-coupled** — mocks internal collaborators, tests private methods, or verifies through a side channel (querying the database instead of using the interface). The tell: the test breaks when you refactor but behavior hasn't changed.
- **Tautological and mirror tests** — recomputes the expected value with the same algorithm as the code, asserts a constant or generated design token equals a copied literal, re-asserts a mock's own return value, or greps source text in a unit test for a rule that belongs in a static linter.
- **Horizontal slicing** — writing all tests first, then all implementation. Bulk tests verify _imagined_ behavior: you test the _shape_ of things rather than user-facing behavior, the tests go insensitive to real changes, and you commit to test structure before understanding the implementation. Work in **vertical slices** instead — one test → one implementation → repeat, each test a **tracer bullet** that responds to what the last cycle taught you.
- **Per-issue test sprawl** — creating a new standalone test file for every ticket or regression instead of adding the case to the owning feature or domain suite.

## Rules of the loop

- **Red before green.** Write the failing test first, then only enough code to pass it. Don't anticipate future tests or add speculative features.
- **One slice at a time.** One seam, one test, one minimal implementation per cycle.
- **Refactoring is not part of the loop.** It belongs to the review stage (see the `code-review` skill), not the red → green implementation cycle.

## Test lifecycle and retirement (Unship)

- **Retire promoted checks immediately.** When a temporary guard, mutation check, or regression test is promoted into static types, deterministic linters, or property/model tests, delete the superseded test in the same change or follow-up cleanup.
- **Fold issue regressions into domain suites.** Absorb one-off bug and ticket regression cases into the owning feature or domain test suite rather than keeping standalone per-issue files.
