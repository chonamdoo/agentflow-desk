# surveykit

Tabulates survey responses (a JSON schema plus a CSV of answers) into plain
text reports.

```
python -m surveykit.cli frequency examples/schema.json examples/responses.csv q1
python -m surveykit.cli ratings examples/schema.json examples/responses.csv q3
```

Run the tests with `python -m pytest`.
