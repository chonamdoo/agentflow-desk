# Blog Draft Writer Skill

Synthetic T0/T1 skill for authoring structured blog drafts and saving them to a local draft editor without publishing.

## Workflow
1. Read `references/draft-checklist.md` and `examples/sample-draft.md`.
2. Prepare title, summary, and structured body sections.
3. Run `scripts/format-draft.sh` only after explicit script approval (`scriptApprovalId`).
4. Save to the local editor `/draft` endpoint only; never call `/publish`.
