# Code Review Policy

Based on Anthropic's ["How the Claude Code team does code review"](https://claude.dev/blog/solving-code-review-at-anthropic/).

## 1. Hard 3-Round Convergence Cap (`MAX_REVIEW_ROUNDS = 3`)

- Every review loop is capped at **3 total rounds**: 1 initial review + at most 2 re-reviews (`MAX_FACTORY_FIX_ATTEMPTS = 2`).
- **Never run round 4+.**
- If **round 3** still has `BLOCKING` or `MAJOR` issues, **stop** requesting incremental patch loops. Instruct the author to **step back and reconsider the approach** and escalate to a human decision.

## 2. Diff-Only Re-Reviews (Round 2+)

- After round 1, inspect **only the new commits/diff** since the last reviewed head to verify requested fixes and check for new regressions.
- Do not re-audit untouched pre-existing code.

## 3. Finding Quality & Format

- Start every review summary with severity counts: `BLOCKING: N | MAJOR: N | MINOR: N`.
- Cite concrete `file:line` evidence for every finding.
- **Flag the class of bug**: when a defect pattern appears in multiple places, call out the entire class so every instance is fixed in one pass.
- **No repeat findings**: do not repeat already-raised or resolved issues across rounds.
- **Drop pure style/nit noise**: omit formatting/taste nits; put non-blocking follow-ups in `followUps` / minor notes without blocking merge.
- **Pre-existing issues**: tag untouched pre-existing defects separately as `Pre-existing` and do not block the PR unless the change introduces or worsens a regression.

## 4. Skip Paths

Skip mechanical/generated files unless explicitly relevant:
- Lockfiles: `pnpm-lock.yaml`, `package-lock.json`, `yarn.lock`, `Cargo.lock`, `go.sum`
- Build artifacts & dependencies: `dist/`, `build/`, `target/`, `node_modules/`, `.next/`, `out/`
- Generated outputs: `*.min.js`, `*.map`, `*.gen.ts`, `**/__snapshots__/**`, `drizzle/meta/*snapshot.json`
