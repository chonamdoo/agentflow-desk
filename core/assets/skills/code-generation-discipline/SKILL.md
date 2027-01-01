---
name: code-generation-discipline
description: Use before, during, and after writing or changing code to enforce the 10 baseline quality criteria, 8 design principles, no-comments default, and evidence-backed verification.
---

# Code Generation Discipline

Apply this architecture-neutral checklist whenever writing or modifying code across any language or stack.

## 10 Baseline Check Criteria

1. **Code Consistency:** follow the repository's existing structure, naming, and idioms before inventing new ones.
2. **Right-Sizing:** keep functions, types, and diffs easy to understand and verify — never shrink code at the expense of clarity.
3. **Regression Prevention:** run relevant tests so existing behavior stays intact; add a reproduction test for every bug fix.
4. **Security:** validate untrusted inputs, enforce permissions, protect secrets, and prevent sensitive-data exposure.
5. **Functional Accuracy:** verify boundary inputs, failure paths, and concurrent execution — not only the happy path.
6. **Scope Control:** stay strictly inside the requested change; never mix unrelated refactors, formatting churn, or unsolicited docs.
7. **Code Quality:** write readable, testable code whose intent is obvious from names, types, and structure.
8. **Maintainability:** keep blast radius narrow and eliminate unnecessary coupling or complexity.
9. **Non-Coincidental Duplication:** consolidate repeated business rules or invariants, but never merge code that only looks superficially similar.
10. **Suspect the Code More:** never assume existing or AI-generated code is correct. Prove every assumption, error path, and state transition with executed tests and observed evidence.

## 8 Design & Writing Principles

1. **Single Responsibility (SRP):** give each function, type, or module one concrete reason to change.
2. **Avoid Side Effects:** keep computation pure where practical; isolate I/O, DB, and network mutations at explicit boundaries.
3. **DRY:** maintain one canonical source for shared business knowledge and invariants (not coincidental syntax).
4. **Minimize Parameters:** when parameter lists grow, check responsibility and group values that travel and change together; never bundle unrelated fields.
5. **Fail-Fast:** detect invalid inputs or state at the earliest boundary and surface the cause explicitly rather than hiding failures.
6. **Guard Clauses:** check invalid or early-exit conditions up front to flatten nesting and keep the main path obvious.
7. **Single Level of Abstraction (SLAP):** keep each function at one conceptual level; move low-level parsing or mechanics behind named helpers.
8. **Explicit Receivers:** make the target object or module unmistakable at call sites — Rust `self` and explicit module/type receivers, TypeScript explicit object references with zero scope shadowing, and Kotlin `this@label` or explicit object names in nested scopes.

## Before, During & After Implementation

- **Before:** inspect existing helpers and confirmed spec/plan decisions; choose the smallest clean path and define the exact verification command before editing.
- **During:** default to **no new comments** (express intent via names, types, and structure; apply `comment-authoring-discipline` only for warranted rationale/contract comments). Remove unused imports, variables, and temporary files. Treat style-only preferences as non-blocking; block only on real correctness, security, contract, testability, or maintainability defects.
- **After:** run authorized project build/test/lint gates; never claim completion without observed passing commands and exits. Summarize changed files, executed checks, and remaining risk concisely.
