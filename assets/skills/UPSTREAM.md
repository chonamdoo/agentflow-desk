# Embedded Core-Kit Skill Provenance & Licenses

This file records the provenance and license notices for the **18 embedded kit skills** shipped inside `assets/skills/` (`agent-flow` entry skill + 17 Core-Kit node skills).

## Summary

| Skill | Origin | Upstream / License | Notes |
|---|---|---|---|
| `agent-flow` | AgentFlow Core | MIT | Host entry skill (`role: entry`). |
| `ideation-partner` | AgentFlow Core | MIT | Everyday / non-dev anti-sycophancy brainstorming & convergence skill (`<= 4 KiB` inline, enabled in `general`/`doc`/`code` modes). |
| `app-shell-error-contract` | AgentFlow Core | MIT | Consolidated cross-platform AppShell error contract with `references/{android,ios,react,react-native}.md`. |
| `clean-architecture-core` | AgentFlow Core | MIT | Platform-neutral Clean Architecture contract with shared presentation invariants. |
| `code-generation-discipline` | AgentFlow Core | MIT | Slimmed architecture-neutral implementation discipline (`<= 4 KiB` inline). |
| `comment-authoring-discipline` | AgentFlow Core | MIT | Semantic code-comment discipline. |
| `ddd-architecture` | AgentFlow Core | MIT | Bounded-context, aggregate, and domain-invariant modeling skill. |
| `qa` | AgentFlow Core | MIT | Evidence-based user-facing verification discipline with 6 surface references. |
| `solid-architecture-review` | AgentFlow Core | MIT | SOLID boundary review checklist. |
| `code-review` | Adapted from `mattpocock/skills` (`engineering/code-review`) + `alibaba/open-code-review` (Apache-2.0) | MIT / Apache-2.0 | Two-axis (Standards + Spec) review reinforced with deterministic `(path, status)` coverage accounting, line verification, and Behavior Impact separation. |
| `codebase-design` | Adapted from `mattpocock/skills` (`engineering/codebase-design`) | MIT | Deep-module design vocabulary with `references/{DEEPENING,DESIGN-IT-TWICE}.md`. |
| `diagnosing-bugs` | Adapted from `mattpocock/skills` (`engineering/diagnosing-bugs`) | MIT | Root-cause diagnosis workflow with `scripts/hitl-loop.template.sh`. |
| `domain-modeling` | Adapted from `mattpocock/skills` (`engineering/domain-modeling`) | MIT | Active glossary & ADR modeling with `references/{ADR-FORMAT,GLOSSARY-FORMAT}.md`. |
| `grilling` | Adapted from `mattpocock/skills` (`productivity/grilling`) | MIT | Frontier-by-frontier design interview protocol. |
| `resolving-merge-conflicts` | Rewritten from `mattpocock/skills` (`engineering/resolving-merge-conflicts`) | MIT | Intent-preserving git merge/rebase conflict resolution. |
| `tdd` | Adapted from `mattpocock/skills` (`engineering/tdd`) | MIT | Vertical-slice red-green-refactor TDD with `references/{mocking,tests}.md`. |
| `to-prd` | Adapted from `mattpocock/skills` (`engineering/to-spec`) | MIT | Conversation-to-PRD/spec synthesis with folded `references/product-brief.md` forcing questions. |
| `security-audit` | Adapted from `cloudflare/security-audit-skill` (`c1c8a8c1`) | MIT (Cloudflare, Inc.) | Source-first defensive vulnerability review; companions relocated under `references/` and JSON validators under `scripts/` for `safe_tree` compliance. |

## Third-Party License Notice: `security-audit` (`cloudflare/security-audit-skill`)

Upstream commit: `c1c8a8c1`. Relocated here from `security-audit/LICENSE` to keep `assets/skills/security-audit/` compliant with the `af` `safe_tree` allowlist.

```text
MIT License

Copyright (c) 2025-2026 Cloudflare, Inc.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
