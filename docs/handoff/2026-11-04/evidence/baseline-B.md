# Baseline B — same app, same 15 v1 skills, after #102 step 3 (no model calls)

- Date: 2026-11-04. af = `claude/friendly-maxwell-jg5b1z` @ `3ec31b5` (x86_64 musl release).
- App: lumi-app B0 `f133c98` + `e899c52` (project-skills tracked), **without** the budget raise
  commit (no team.yaml → default `render.max_tokens` 8000).
- Attach: the same 20 as baseline A (8 Android seeds incl. `android-code-review` → plan·work,
  4 review skills → review). Node totals plan·work 98,770 B, review 47,311 B (same as A).

| Step | Baseline A | Baseline B |
|---|---|---|
| `af start` at default budget | **refused V27** (work floor 26,238 est_tokens) | **rc 0**, no W-HOOK |
| skills form | inline (no other form) | `skills_form{plan: index, work: index}` |
| pinned skill files | SKILL.md only (15) | 38 files under `bundle/skills/` (344 KB), incl. android-guides 12 refs, sdui 8; 0 skipped |
| plan render via real Claude bind hook | 105,294 B → prefix moved to a file pointer (`scope: suffix`) | **6,935 B inline** (compact index; 9,940 B with full digests), 12 index blocks, no pointer; `render.submitted{scope: full}` |
| read of pinned files | not recorded | `skill.read` full ×2, partial ×1 (offset/limit); status `skills_read` shows full/partial/unobserved per skill |
| reviewer | SKILL.md only, no inject | inline 6 skills (4 + deps); inject parity covered by guard (these v1 skills have no manifest inject) |

## Caveats
- (Resolved by the compact index format: margin now ~3 KB.) Before it, margin to the 10,000 B hook limit was **60 B** on the first plan render here. The test path is
  long (~150 chars in `skill files:`); a Mac path is shorter, but the variable suffix grows
  during a run (decisions, rework). When it overflows, the hook falls back to pointer + suffix,
  and the suffix still carries the skill paths (S6), so the paths are never lost.
  Possible tightening: shorter P3 rule text, or dropping the per-skill digest from index lines.
- Reads above were simulated hook payloads (PostToolUse Read) — a real Claude session has not
  been run yet (step 0 probe still open: whether the Read payload shape matches `tool_input.file_path`).
