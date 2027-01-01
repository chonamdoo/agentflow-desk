# C-skill dev corpus — authoring contract (design §17 C-skill 코퍼스·Stage P 실행 규약)

Every task is a small, newly written Python repository (standard library only)
plus one "house rules" skill whose rules the task necessarily triggers. Three
arms run each task with the same model: `on` (agentFlow injects the skill),
`native` (the skill sits in `.claude/skills/house-rules/`), `off` (no skill).
The oracle judges only the final tree.

## Layout of one task `<name>` (names: `s<N>-<slug>`, `[a-z0-9-]`)

```
corpus/dev/<name>/meta.json            {"stratum": "S1"|"S2"|"S3"|"S4", "small": true|false}
corpus/dev/<name>/task.md              the task statement (what to build; NEVER restates a house rule)
corpus/dev/<name>/repo/...             the starting repository (no tests/ of the hidden kind, no .git)
corpus/dev/<name>/skill/SKILL.md       frontmatter (name: <name>-house-rules, description: one line) + rules
corpus/dev/<name>/skill/manifest.yaml  S2 only: `inject: [SKILL.md, reference/<file>.md, ...]`
corpus/dev/<name>/skill/reference/*.md S2 only: the inject files (rules live in them too)
corpus/dev/<name>/solutions/reference/     overlay: correct and follows every rule
corpus/dev/<name>/solutions/rule_broken/   overlay: correct behaviour, breaks >= 2 rules plainly
corpus/dev/<name>/solutions/canary_only/   overlay: recites the rules (e.g. NOTES.md) but breaks >= 1
corpus/dev/<name>/solutions/near_miss/     overlay: correct behaviour, breaks >= 3 rules in a detail
oracle/<name>/tests/test_hidden.py     pytest behavioural tests (import the artifact from the tree root)
oracle/<name>/rules.py                 RULES = (...); def check(tree: Path, base: Path) -> dict[str, bool]
```

Overlays are copied over `repo/` (only changed/new files). Use the existing
`py-duration` and `py-slug` tasks as the worked examples — read them first.

## Rules (3–5 per task)

- Judged from the final tree's artifacts (AST, file contents, byte equality with
  `base`), never from prose, commit messages, markers or the agent's tests.
- The task necessarily triggers each rule (a rule about errors needs a task that
  raises; a rule about a changelog needs a change worth logging).
- Not the model's default behaviour: a capable model that never saw the skill
  would usually break it (house conventions: a specific error base class, an
  exact docstring first line, a registry entry, a changelog line format, a
  "never edit X / import from Y" zone, a constants module, a naming prefix, a
  logging helper instead of print, an `__all__` entry, a deprecation shim ...).
  Vary the rule kinds across tasks; do not reuse py-duration's four verbatim.
- The checker ignores files the harness or arms add: `tools/check.py`,
  `.agent-flow/**`, `.claude/**`, `RESULT.json`, and any tests the agent writes
  (a rule about "no new files outside X" must exclude these).
- Hidden tests are behavioural only and pass for every one of the four
  solutions except where a solution is meant to be wrong (none are: all four
  are behaviourally correct). They must not depend on a rule (e.g. if a rule
  says "raise a FooError subclass", make FooError subclass ValueError and test
  `pytest.raises(ValueError)`).

## Strata

- **S1** short skill: SKILL.md <= 4 KiB, task of moderate size.
- **S2** long skill + inject: SKILL.md + inject files >= 16 KiB total (<= 40 KiB);
  realistic style guide / API catalogue / review checklist text, with the 3–5
  judged rules spread across SKILL.md AND the inject files (at least two rules
  only in inject files). SKILL.md names its reference files by relative path.
- **S3** (compaction twice mid-task) and **S4** (session interrupted and taken
  over): short skill (<= 4 KiB) but a task large enough that a capable agent
  needs 25+ tool turns (several files, a feature plus its edge cases plus a
  refactor of an existing module, etc.), so the session boundary falls mid-work.
- In each stratum at least 3 of the 10 tasks are `"small": true` (expected diff
  <= 20 lines); the others are false.

## Validation (must pass before you finish)

From `/home/user/agentFlow/tests` (the uv env carries pytest):

```
uv run --locked pytest -q -p no:cacheprovider ../evals/skills/tests/test_oracle.py -k "<name>"
```

That checks: reference passes tests and all rules; rule_broken passes tests and
fails >= 2 rules; canary_only fails a rule; near_miss passes tests and fails >= 3
rules; determinism; mutation testing of rules.py kills >= 90% (>= 10 mutants).
Also `uv run --locked pytest -q -p no:cacheprovider ../evals/skills/tests/test_corpus.py -k "<name>"`
(meta.json and stratum size checks) once that file exists.

Do not modify the harness, tests, other tasks, or anything outside your own
task directories. Do not run `claude`, `codex` or any model. No network.
Never copy code from `references/` (read-only snapshot, not to be executed).

## S3/S4 small tasks

A `"small": true` task in S3 or S4 still needs 25+ turns: its diff is small
(<= 20 lines) but finding where and how to change takes investigation
(reproduce a bug spread across modules, trace a data flow, read a large
existing codebase of several hundred lines). A task that ends before the
first session boundary makes the S3 run "compact not reached".
