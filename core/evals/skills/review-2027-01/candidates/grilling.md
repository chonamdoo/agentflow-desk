---
name: grilling
description: Use when the user wants a plan, design, or idea stress-tested, or asks what they still need to decide before work starts. Interviews the user about open decisions only.
---

# Grilling

Find the decisions the user has not made yet and get an answer for each one. Do not start the work.

1. **Look facts up first.** Read the repository before the first question. Never ask for anything a file, schema, config, or command can tell you. State the facts you relied on in one short list so the user can correct them.
2. **Ask decisions only.** A decision is a choice that changes what users see, what data is kept or lost, who may act, or what it costs. Cover at least: failure and lateness, undo and cancel, limits, permissions, existing data, and money.
3. **Ask in rounds.** Put every question you can ask now in one round. Hold back a question whose answer depends on another open question.
4. **Number each question and recommend an answer**, so the user can reply "1 yes, 2 no":

   ```
   Q1. <question>
   → <recommended answer and the reason in one line>
   ```

5. **Merge small points.** If a choice has a safe conventional default and is easy to change later, do not ask. List it under "Assumed".
6. **Stop when nothing is open.** Summarize the decisions, the assumptions, and the facts. Wait for the user to confirm before acting.

If the host sets a limit on rounds or questions, follow it and ask the decisions that are hardest to reverse first.
