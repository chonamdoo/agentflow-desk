# Skills over MCP: 77-Skill Evaluation, Deduplication, and Migration Summary

- **Date:** 2026-12-02
- **Branch:** `feat/skills-over-mcp-migrate-77`
- **Source corpus:** `agentFlow/references/v1@b421c977/skills` (77 skills, read-only)
- **Target registry:** `skills/desk/<skill-id>/1.0.0/`, `skills/skills.lock.json`, `server-rs/crates/af-skills-mcp/publish.config.json`
- **Governing contracts:** ADR-0001 (coding & design principles), ADR-0010 (Skills over MCP publication gate: SEP-2640 ∩ Claude Code ∩ core)

## 1. Skill Inventory & Deduplication (77 → 71 migrated + 1 existing = 72 total)

| Metric | Count |
| --- | --- |
| Input skills (`agentFlow/references/v1@b421c977/skills`) | 77 |
| Dropped / merged duplicates & obsolete v1 wrappers | 6 |
| Migrated skills (`skills/desk/<id>/1.0.0`) | 71 |
| Pre-existing immutable skill preserved byte-for-byte (`qa-summary@1.0.0`) | 1 |
| **Total published Desk MCP skills (`publish.config.json`)** | **72** |
| **Total locked files across 72 releases (`skills/skills.lock.json`)** | **163** |

### Dropped / Merged Skills (6)

| Dropped Skill | Action | Rationale |
| --- | --- | --- |
| `agent-flow` | Dropped | Obsolete v1 Node CLI launcher (`agent-flow status`, `.agent-flow/bin`, `.omp/skills`) superseded by v2 `af` (`agentFlow/assets/skills/agent-flow`). Also blocked by `af-skill-bundle` `FORBIDDEN_PATH_SEGMENTS` (`"agent-flow"`). |
| `agent-flow-diagnosing-bugs` | Dropped (duplicate of `diagnosing-bugs`) | 22-line v1 wrapper delegating all diagnosis logic to `../diagnosing-bugs/SKILL.md`. |
| `grill-with-docs` | Merged into `grilling` | 1-line wrapper (`Run a /grilling session, using the /domain-modeling skill.`). Added explicit `## Capturing domain decisions` pairing guidance to `grilling`. |
| `comment-checker` | Merged into `comment-authoring-discipline` | 15-line hook wrapper referencing `comment-authoring-discipline` as its sole semantic policy. Folded the 5-bullet `## Hook Enforcement Contract` section into `comment-authoring-discipline`. |
| `full-feature-workflow` | Dropped | 15-line v1 runner routing wrapper (`agent-flow status` / `next_command`) with no standalone engineering criteria beyond `code-generation-discipline`. |
| `architecture-reviewer` | Dropped (superseded) | 20-line v1 full-feature two-reviewer artifact template with no independent architecture criteria; review dimensions are covered by `solid-architecture-review`, `clean-architecture-core`, `ddd-architecture`, and `code-review`. |

## 2. NVIDIA SkillEvaluator Tier 1 & Tier 2 Results (Offline / No Paid LLM Calls)

### Tier 1 (`skillevaluator tier1 --no-llm`)
- **Before (77 raw v1 skills):** 69 passed, 8 failed/incomplete:
  - `grill-with-docs`, `grilling`, `resolving-merge-conflicts`: missing `# Title` top-level heading (`Schema & Repository Governance`).
  - `backend-api-contract`: legacy frontmatter `taskTerms` contained `DELETE /,` (`Security Scan`).
  - `diagnosing-bugs`: `scripts/hitl-loop.template.sh:10` comment `show instruction` triggered false-positive `System Prompt Leakage`.
  - `react-tailwind-v4`: backticked JS template literals (`bg-${tone}-500`, `text-${tone}-600`) caused SkillSpector `static_parse_limit` (`incomplete`).
  - `react-tanstack-query`: `access tokens` wording in cache-key rule triggered false-positive `Privilege Escalation`.
  - `security-audit`: `upstream.json` SHA-256 triggered Gitleaks `generic-api-key`; `*.test.cjs` `/etc/passwd` fixtures, root artifact links (`reference_missing`), 3 defensive security-audit phrases, and JS template literals in `.cjs` validators caused SkillSpector `failed`/`partial`.
- **After (all 72 desk skills staged as `<skill-id>/`):** **72 / 72 PASS, 0 FAIL, 0 INCOMPLETE** (**58 Grade A, 14 Grade B**).
  - Note: Repository releases live under version-nested `skills/desk/<skill-id>/1.0.0/`; staging each release under `<skill-id>/` matches the Agent Skills directory-name convention enforced by both `skillevaluator` and `af-skill-bundle::store::intake`.

### Tier 2 (Deduplication & Overlap)
- `skillevaluator tier2 similarity-check` requires an external embedding API (`nv_build` / `openai`), which was intentionally skipped under the no-paid-LLM-API rule.
- Offline TF-IDF cosine similarity across all 77 descriptions and full bodies plus manual inspection identified the 6 exact/wrapper duplicates above while confirming that cross-platform adapters (e.g., `react-*` vs `react-native-*` vs `android-*` vs `ios-*` vs `flutter-*`) are distinct platform-specific skills.
- Post-deduplication check across the 72 final skills shows only one pair above 0.60 body cosine (`react-clean-presentation-architecture` ↔ `react-native-clean-presentation-architecture` at `0.712`, distinct Web vs React Native platforms).

## 3. `work-to-skill` & ADR-0010 §2.1 Publication Gate Updates

Applied uniformly across all 71 migrated skills (leaving `qa-summary@1.0.0` byte-for-byte untouched):
1. **Frontmatter & trigger tightening (71/71 skills):** Standardized to `af-skill-bundle` desk-tier schema (`name`, double-quoted `description` ≤ 220 bytes with trigger-first `Use when ...` and explicit non-triggers, `license: MIT`, `metadata.version: "1.0.0"`, `metadata.author: "agentflow-desk"`). Removed non-portable v1 frontmatter keys (`workflowPhases`, `taskTerms`, `pathGlobs`, `requires`, `delivery`, `disable-model-invocation`, `architecture_modes`).
2. **Safe-tree companion layout (ADR-0010 §2.1):** Removed `agents/openai.yaml` (disallowed `agents/` top-level dir), `upstream.json`, `LICENSE`, and `*.test.cjs`. Moved valid root companions into `references/` (`agent-flow-concise-output`, `codebase-design`, `domain-modeling`, `tdd`, `security-audit`) and `scripts/` (`security-audit` validators) and updated all internal links (including `validate-findings.cjs` schema path `../references/report-schema.json`).
3. **Surgical content fixes (10 skills):** `grilling`, `resolving-merge-conflicts`, `comment-authoring-discipline`, `push-watch`, `qa`, `diagnosing-bugs`, `react-tailwind-v4`, `react-tanstack-query`, `agent-flow-concise-output`, and `security-audit` (including template-literal-free `.cjs` validators verified against all 65 upstream Node unit tests: 65/65 pass).
4. **Multi-file embedded registry & DB support (`af-skill-bundle`, `af-skills-mcp`, `af-desk-db`):**
   - Added `af-skill-bundle/build.rs` with strict path validation (`skills/desk/<id>/<ver>`, safe-tree allowlist, no symlinks at any segment) generating compile-time `include_bytes!` bindings directly from `skills/skills.lock.json`.
   - Extended `lock.rs`, `fs_no_follow.rs`, `registry.rs`, `materialize.rs` (no-follow writes, stale file pruning, extra-file verification rejection), `af-skills-mcp` (`catalog.rs`, `beta_sep2640.rs`, `mcp_standard.rs` including companion resources in `resources/list` and `resources/read`), and `af-desk-db/src/skill_release.rs` (multi-file bot skill pinning, full-tree manifest & resolution verification) under the full ADR-0010 §2.1 gate without weakening any security, immutability, symlink, or tamper invariant.
   - Confirmed the migration itself wrote zero files to host `.claude/skills`, `.codex/skills`, or `.agents/skills` directories (`materialize_release` writes only under a caller-supplied `--cwd` when explicitly invoked via CLI or isolated temp-dir tests).

## 4. Verification Results

- `skillevaluator tier1 --no-llm` across all 72 desk skills: **72 passed, 0 failed** (58 Grade A, 14 Grade B).
- `af-skills verify --repo-root <wt> --lock <wt>/skills/skills.lock.json`: `{"ok":true,"verifiedSkills":72}`.
- `cargo fmt --check` on `af-skill-bundle`, `af-skills-mcp`, `af-desk-db`: **clean**.
- `cargo clippy -p af-skill-bundle -p af-skills-mcp -p af-skills-sync -p af-desk-db --tests -- -D warnings` (and `--no-default-features` for `af-skills-mcp`): **0 warnings, 0 errors**.
- `cargo test -p af-skill-bundle -p af-skills-mcp -p af-skills-sync -p af-desk-db`: **all passed** (including `SkillStore::add_release` ADR-0010 intake across all 72 desk releases, multi-file companion `resources/list` + `resources/read`, negative tamper/symlink/depth/traversal/gate tests, and `af-desk-db` multi-file `tdd@1.0.0` bot pin/resolve/tamper test).
- `cargo test -p af-desk-server --test skills_sync_e2e`: **5 passed, 0 failed**.
- `desk-skills` stdio binary smoke test: `skills/list` paginated cleanly across all 72 releases (`page1=50`, `nextCursor="50"`, `page2=22`, `nextCursor=None`); `skills/get` and `resources/read` served `security-audit` (18 resources including `references/HUNTING.md`) with verified SHA-256 digests.
