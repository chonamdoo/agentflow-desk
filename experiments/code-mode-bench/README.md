# Issue #211 Code Mode Benchmark & P1 Codex Probe

AgentFlow Desk Issue #211의 P1 Codex 네이티브 `code_mode` 프로브와 실험 지표·루브릭 집계 도구입니다. 유료 LLM 호출 없이 로컬 오프라인 검증만 수행합니다.

## Modules

- `src/metrics.ts`: Canonical Issue #211 benchmark record validator (`cached_input_tokens: number | null` distinct from `0`), fixed-fixture rubric evaluator (`android_pass`, `ios_not_pass`, `incomplete_1`, `run_unverified`, `no_new_work`), JSONL serializer/parser, and Markdown/JSON aggregator separating same-model comparisons from cross-model comparisons.
- `src/codex-probe.ts`: Read-only local probe running `codex --version` and `codex features list` to record `code_mode`, `code_mode_only`, and `code_mode_host` availability and flags.

## Usage

```bash
cd experiments/code-mode-bench
npm run typecheck
npm test
npm run probe:codex
```
