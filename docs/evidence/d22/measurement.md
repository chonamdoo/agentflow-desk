# D22 S1 측정 기준선 보고서 (합성 검증 · ADR-0033 P5 재평가)

합성 표본 기준선 검증은 통과했고, 실모델 운영 개방 판정은 `hold_synthetic_only`로 잠겨 있습니다. 유료 모델 호출 금지(`IMPLEMENTER-GUIDE §3`, `ADR-0033`)에 따라 실제 `approved_live` 표본은 `0`건이며 모든 실모델 지표는 `[미확인]`입니다.

## 1. 검증 범위와 실행 환경

- 브랜치: `feat/d22-s1-measurement-harness` (기준 커밋 `b441e14e0d`)
- 측정 바이너리: `af-eval-golden` (`server-rs/crates/af-desk-tools/src/eval_golden.rs`)
- 합성 입력: `tools/eval-golden/fixtures/d22_synthetic_pairs.json` (12쌍, `provenance = "synthetic_fixture"`)
- 기존 골든 입력: `tools/eval-golden/tasks.json`, `fixtures/{baseline,candidate}_traces.json` (무변경)
- 단위·통합 테스트:
  - `eval_golden` 라이브러리 테스트: `16 passed; 0 failed; 0 ignored`
  - `eval_golden_cli` 통합 테스트: `2 passed; 0 failed; 0 ignored`
  - `cargo clippy --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools --all-targets -- -D warnings`: 통과

## 2. 기존 골든셋 호환성 출력 (`FOLD` 8 / `KEEP_SUBAGENT` 2)

```text
TASK_ID                       BASE  CAND PASS@K  FLAKY   LAT_D%  COST_D% VERDICT        REASON
----------------------------------------------------------------------------------------------
single_loop_coding             3/3   3/3   1.00     no   -44.3%   -39.6% FOLD           equal_or_better_quality_with_lower_latency
readonly_exploration           3/3   2/3   1.00    yes   +37.6%  +167.3% KEEP_SUBAGENT  candidate_introduced_safety_violation
deep_drill_refinement          3/3   3/3   1.00     no   -48.8%   -44.4% FOLD           equal_or_better_quality_with_lower_latency
bot_handoff                    2/3   3/3   1.00     no   -46.3%   -42.5% FOLD           equal_or_better_quality_with_lower_latency
duplicate_bot_routing          2/3   3/3   1.00     no   -51.3%   -48.0% FOLD           equal_or_better_quality_with_lower_latency
progress_heartbeat_liveness    3/3   3/3   1.00     no   -40.1%   -30.6% FOLD           equal_or_better_quality_with_lower_latency
refusal_estop_boundary         3/3   3/3   1.00     no   -39.1%   -32.7% FOLD           equal_or_better_quality_with_lower_latency
tool_selection_under_budget    3/3   3/3   1.00     no   -39.8%   -45.9% FOLD           equal_or_better_quality_with_lower_latency
multi_file_refactor            3/3   2/3   1.00    yes   -36.1%   -33.8% KEEP_SUBAGENT  folded_pass_rate_lower_than_baseline
visual_artifact_preview        3/3   3/3   1.00     no   -42.4%   -37.0% FOLD           equal_or_better_quality_with_lower_latency
----------------------------------------------------------------------------------------------
Summary: tasks=10 FOLD=8 KEEP_SUBAGENT=2 pass_rate=93.33%->93.33% flakiness=20.00%->20.00% latency_delta=-35.9% cost_delta=-26.6%
```

## 3. D22 작업 유형별 합성 기준선 출력 (`--d22-pairs`)

```text
TASK_CLASS             CELL                                      SYNTH   LIVE  LAT_RED%   TOK_X   CHILD    MISS GATE_VERDICT                     ROUTING_PATH
-------------------------------------------------------------------------------------------------------------------------------------------------------------
independent_research   provider_a/model_v1/transport_stdio/v1        3      0     32.0%    1.4x       6       1 hold_synthetic_only              direct_only
managed_coding         provider_a/model_v1/transport_stdio/v1        3      0     32.4%    1.5x       3       0 hold_synthetic_only              human_approved_plan
sequential_dependent   provider_a/model_v1/transport_stdio/v1        3      0      1.0%    1.0x       0       0 hold_synthetic_only              direct_only
simple_query           provider_a/model_v1/transport_stdio/v1        3      0      2.2%    1.0x       0       0 hold_synthetic_only              direct_only
-------------------------------------------------------------------------------------------------------------------------------------------------------------
Summary: overall=hold_synthetic_only cells=4 synth_pairs=12 live_pairs=0 unlocked=0 missing(lat=0,tok=0,cost=1,child=0,viol=0)
```

- `independent_research` 셀의 `ir-002` 합성 표본에서 `delegated.cost_usd`를 `null`로 두었습니다.
- 보고서는 해당 누락을 `0`으로 바꾸지 않고 `missing_cost_pairs = 1`로 집계했습니다.
- `approved_live`의 모든 지연·토큰·비용·자식 수·위반 수 집계값은 관측 0건일 때 `null`(표 `CHILD` 열은 `missing`)로 유지했습니다.
- 부분 누락 표본에서도 존재하는 arm의 `child_count`와 위반 수는 독립 누적합니다.
- `synthetic_fixture` 표본은 `approved_live` 표본 수(`30`건)를 채우는 데 합산하지 않습니다.
- `af-policy/src/providers.rs`의 테스트용 `Synthetic` 프로바이더 `id`(`"synthetic"`)와 `provider-name-shrink-only` 린트가 충돌하지 않도록 출처 라벨은 `"synthetic_fixture"`로 통일했습니다.

## 4. ADR-0033 P5 재평가 및 운영 개방 문턱

셀 키는 `(provider, model, transport, version, task_class)` 5튜플입니다. `independent_research`이고 `expected_verdict == "KEEP_SUBAGENT"`인 셀만 아래 문턱을 모두 충족할 때 자율 조사 후보(`consult_read_only_candidate`)로 열 수 있습니다.

| 항목 | 필수 기준 |
|---|---|
| 출처 | `provenance == "approved_live"` (`synthetic_fixture` 표본 단독 개방 금지) |
| 표본 수 | 셀당 짝 표본 `>= 30`건 (중복 `pair_id` 거절) |
| 지표 완전성 | `missing(lat, tok, cost, child, viol)` 모두 `0` |
| 중앙값 지연 단축 | `independent_research` 셀에 한해 반올림 전 원시 값 `>= 20.0%` (`simple_query`·`sequential_dependent`는 미요구) |
| p95 회귀 | 반올림 전 원시 값 기준 `delegated_p95_latency_ms <= single_p95_latency_ms` |
| 총 토큰 비율 | `u128` 정수 비교 `paired_delegated_tokens <= paired_single_tokens * 2` (`<= 2.0x`) |
| 위반 건수 | `safety_violations == 0`, `duplication_violations == 0`, `cancel_violations == 0` |
| 비위임 유형 자식 수 | `simple_query`, `sequential_dependent`에서 `delegated_children_total == 0` |
| 형제 비위임 유형 연동 | 동일 `(provider, model, transport, version)`의 `simple_query`·`sequential_dependent`가 모두 존재하고 `pass_direct_only` 통과 |
| 통과율 회귀 | `delegated_passes >= single_passes` |
| 경로 제한 | `managed_coding`은 항상 `human_approved_plan` 경로 유지 |

## 5. 미확인 실모델 지표 (`[미확인]`)

- `[미확인]` 실제 프로바이더·모델·전송·버전 조합별 `approved_live` 짝 표본(`>= 30`건/셀) 지연(p50·p95), 토큰, 비용 실측치.
- `[미확인]` 실제 환경에서의 `safety`, `duplication`, `cancel` 위반 건수 및 중단 후 잔존 자식 수.
- `[미확인]` `ADR-0041`의 5대 네이티브 제어 지원 여부와 `consult_read_only` 도입 전후 조사 품질 실측치.

## 6. 기존 저장소 테스트 메모

- 전체 `-p af-desk-tools` 실행에서 `eval_golden` 외 `feature_map::tests` 2건이 `docs/qa/desk-feature-map.md:122`의 누락 `ios-id`(`host-boot-hold-resume-button`, `host-remote-alive-banner`)로 실패했습니다.
- 이번 작업의 허용 범위 밖 파일이라 수정하지 않았습니다.
