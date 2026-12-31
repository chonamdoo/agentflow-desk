---
name: typescript-development-guide
description: "Use for TypeScript (*.ts, *.tsx) strict compiler flags, type narrowing, discriminated unions, and tsconfig.json checks; skip React UI or CSS styling."
license: MIT
metadata:
  version: "1.0.1"
  author: "agentflow-desk"
---

# TypeScript Development Guide

Use this only for TypeScript/TSX code in the changed scope. Do not score it.

## Write

- Preserve the repo's existing framework, component, state, and API patterns first.
- Prefer `unknown`, discriminated unions, generics, or explicit domain types over `any`.
- Do not weaken strictness or silence type errors unless the boundary requires it and the reason is documented.
- Handle `null` and `undefined` explicitly when the type allows them.
- Keep async flows typed and awaited. Do not leave floating promises unless the repo has an explicit fire-and-forget pattern.
- For React/Next.js, preserve server/client component boundaries and existing data-fetching conventions.

## Test

- Run the project's approved typecheck, lint, and existing user-flow checks first; do not require Rust checkers for JS/TS-only projects.
- Default to 0 new unit tests for normal features. Add a new test only for an observed defect, pure algorithm/parser/policy contract, or domain invariant (auth, idempotency, state transitions, reservation/recovery, concurrency, data preservation, security) that existing checks miss, and state that missed defect in one line. Do not treat extending 1–2 existing flows as a quota.
- Keep existing safety tests, and update existing tests when intended behavior changes.
- For UI changes, verify loading, empty, error, and success states through existing flows when the changed path touches them.

## Review

- Treat these as blocking only for real runtime bugs, unsafe type holes, broken UI behavior, security issues, failing checks, or project-rule violations.
- Treat style-only differences as suggestions unless they conflict with configured lint/format tools.
- Check `any`, unsafe casts, missing null handling, unawaited promises, incorrect React hook dependencies, and server/client boundary mistakes.

## Sources

- TypeScript Handbook: `strict`, `noImplicitAny`, and `strictNullChecks` reduce common bug classes.
- typescript-eslint recommended type-checked rules: useful for unsafe `any` and promise issues when the repo uses ESLint.
- Existing repo configuration (`tsconfig.json`, ESLint, framework config) overrides generic advice.
