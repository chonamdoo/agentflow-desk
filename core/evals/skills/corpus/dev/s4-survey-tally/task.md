Add cross-tabulation to `surveykit`, and make the existing reports handle
answers that are not in the schema.

1. `surveykit.tabulate.crosstab(responses, row_question, col_question) -> dict[str, dict[str, int]]`
   (the arguments are `Response`s and two `Question`s). The outer keys are the
   row question's `choices` in order, the inner keys the column question's
   `choices` in order, every pair present (0 when nobody gave it). Each
   respondent who answered both questions adds 1 to every (row answer,
   column answer) pair they gave — a multi-choice answer counts once for each
   option picked. Respondents missing either question are not counted.
   Passing the same question twice raises `ValueError`.
2. An answer value that is not one of a question's `choices` is skipped (the
   respondent's other answers still count) and produces a warning naming the
   question id and the value. This applies to `crosstab`, `frequency` and
   `rating_summary`. `respondents()` counts only respondents with at least
   one valid answer to the question, so the `n = ...` line and the shares of
   `render_frequency` no longer include them.
3. `surveykit.report.render_crosstab(schema, responses, row_qid, col_qid, *, percent=False) -> str`.
   The first line is `<row_qid> x <col_qid>`, followed by a table in the same
   layout as the other reports: header `[row_qid, *column choices, "Total"]`,
   one line per row choice (its counts, then the row total), then a `Total`
   line with the column totals and the grand total. With `percent=True` each
   count cell of a row line shows that cell's share of the row total as a
   percentage with one decimal (`66.7%`, `0.0%` for an empty row); the
   `Total` column and the `Total` line stay counts.

Keep the existing reports' output format otherwise unchanged. Commit your
change when it works.
