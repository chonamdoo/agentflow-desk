---
name: grilling
description: "Use when stress-testing a plan, design, or idea through a relentless design-tree interview; pair with domain-modeling when also recording GLOSSARY.md or ADRs."
license: MIT
metadata:
  version: "1.0.0"
  author: "agentflow-desk"
---

# Grilling

Interview the user relentlessly until you reach a shared understanding. Map this as a **design tree**: every decision branches into the decisions that hang off it.

Work the tree in **rounds**. The **frontier** is every decision whose prerequisites are already settled — the questions you can ask _now_ without guessing at answers you haven't heard yet. Ask the whole frontier in one round: number each question and give your recommended answer. Then wait for the user's answers before the next round.

Format a round like so:

```
**Q1** — **<question title>**: <question body, might be multiple paragraphs, including multiple choices>

→ <your recommended answer>

---

**Q2** — **<question title>**: <question body, might be multiple paragraphs, including multiple choices>

→ <your recommended answer>
```

Each round the user answers reshapes the tree — settled decisions push the frontier outward and unblock questions that depended on them. Recompute the frontier and ask the next round. A question whose answer depends on another question still open in this round belongs to a _later_ round, not this one.

Finding _facts_ is your job, never the user's. When a frontier question needs a fact from the environment (filesystem, tools, etc.), find it yourself — read the repo, run the tool, or dispatch a read-only exploration sub-agent. Never ask the user for anything you could look up. Don't block on it: a running exploration is an unsettled prerequisite, so only the questions downstream of it wait for it to report — ask the rest of the frontier now. The _decisions_ are the user's — put each to them and wait.

The session is done when the frontier is empty: every branch of the design tree visited, nothing left silently assumed. Do not act on it until the user confirms you have reached a shared understanding.

## Capturing domain decisions

When the interview also settles shared domain terminology or architectural decisions (replacing the former standalone `grill-with-docs` wrapper), pair with `domain-modeling` to record confirmed terms in `GLOSSARY.md` and confirmed decisions as ADRs once editing is authorized.
