//! Reviewer launcher, pool and provenance (design §9 `evidence.review`,
//! §20.2 PR 12).
//!
//! - [`parse`]: the reviewer output contract — exactly one unfenced
//!   `verdict: approve|request-changes` line (#28·#389), an unfenced
//!   `<key>: fail` marker overrides approve (#34), anything else is
//!   unreadable and never an approval (#33·#206).
//! - [`launch`]: the `multi_review` launcher constants per provider CLI
//!   (isolation flags, no fallback or sandbox-bypass flag — G-P2, #232·#344)
//!   and the pool (#179: a declaration narrows, it never expands).
//! - [`prompt`]: the reviewer's two-layer prompt (R14: prefix = rules, angle
//!   template, attached skills; suffix = the reviewed sha, diff range, spec
//!   ids and verifiers only — G-P6).
//! - [`usage`]: the reviewer's cost as the provider reports it — Claude's
//!   JSON result envelope, Codex's `tokens used` line (§21 2026-10-29).
//!
//! Pure: no IO. The caller (`af continue`) materializes the checkout, runs
//! the provider under the Landlock reviewer profile and records the facts.

pub mod diff_index;
pub mod grounding;
pub mod launch;
pub mod parse;
pub mod prompt;
pub mod schema;
pub mod usage;
