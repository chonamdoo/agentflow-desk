---
name: project-review
description: "Use for read-only questions about the current project's stored review results, fixes after merge, and user-confirmed defects."
license: MIT
metadata:
  version: "1.0.1"
---

# Project review

## Instructions

1. Call `review_outcomes` with an empty object for the current project. If the connection or latest report is unavailable, say what is missing. Never substitute another project.
2. Separate completed observations, changes younger than 14 days, confirmed defects and false positives. Direct links and fixes included inside merges can overlap. Keep their counts separate.
3. Report a missing `review_score` as unmeasured. A follow-up fix rate cannot establish the defect rate or a model's detection rate.
4. When asked for examples, call `review_candidates` with an empty object. Pair each suspected cause with its fix commit. If a confirmed defect is absent from the examples, suggest adding an evaluation case.
5. Leave owner decisions, paid evaluations, file transfer, policy changes and merges outside this read-only task.

## Comparing models

Read `model_scores.models` for the same evaluation set. Report the supplied model and provider labels, detected defect locations and denominator, false positives on clean cases, and format compliance separately. A zero denominator means no measurement. Model names come from the runner. A location match alone cannot establish the accuracy of a defect explanation or rank models.
