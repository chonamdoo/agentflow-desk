---
name: agent-flow-concise-output
description: "Use when writing concise Korean review findings, commit messages, phase artifacts, PR summaries, or compressed context while keeping technical markers intact; not for full prose drafting."
license: MIT
metadata:
  version: "1.0.0"
  author: "agentflow-desk"
---

# Agent Flow Concise Output

Use this skill to make agent-flow output concise and clear while preserving its
contracts.

## Rules

Read [`references/concise-output.md`](references/concise-output.md) and apply every section relevant to the current review, commit, artifact, or compression output. It is the detailed rule source; this file owns invocation only.

For PR descriptions and summaries, always read `write-for-work` and apply its PR descriptions mode, including when drafting rather than shortening. For other output, apply it when a trivial cut is insufficient. Preserve every parser-owned marker, verdict, status, and `next_command` value exactly as emitted by the active workflow.

## Source Note

Inspired by `juliusbrussee/caveman`, adapted for Korean agent-flow usage without importing its full skill set.
