# 전체 공백 리뷰 통합 처분 — 모델 평면·운영 평면 계약 (product-gaps; §1·§5·§6·§8.3·§9·§10.1·§10.3·§10.6·§12·§13·§14.1·§14.2·§16·§16.2·§17·§18.2·§19·§20·§21 보강)

상태: **r1 (holistic 리뷰 2건 처분, 채택)** + **v2.10 정정 부기**(【v2.10】 표시 4곳 — G-P1·G-P5·G-P13·§3 G F01; 정본 §32가 정본). 사용자 승인("추천대로, 알아서 진행")에 따라 정본(`docs/design/agent-flow-v2-design.md`)을 **v2.9**로 개정하고(R15 r1과 같은 묶음, 반영 기록 §30) 대응표 비고(`product-gaps r1`)를 맞췄다. 입력: **H** = `docs/reviews/holistic-gap-fable51.md`(Fable 5.1, F-01–F-22 + §2 C-1–C-6 + §3 P1–P12 + §4 + 상위 15), **G** = `docs/reviews/holistic-gap-gpt6-astra.md`(GPT-6-astra, F01–F15 + compact 권고 + 미방어 표 + 상위 15). **이미 R14 r1(v2.8)에서 처리된 것**(H F-01·F-02·F-03·F-22·§2 C-1–C-5, G F01의 예산·G F03의 안정 prefix)은 §4 처분표에 "v2.8 처리"로만 표시한다. 나머지 지적은 정본 줄·v1 원장·외부 문서 인용을 원문으로 다시 읽어 처분했다(채택/부분/기각 + 사유). 결정 번호 `G-P<n>`(1a → 1b → 이후 순), 공백 `G39–G42`(정본 §18.2). `[추정]`·`[문서]`(리뷰가 WebFetch로 읽은 공식 문서 — 이 세션은 재열람하지 않음)·`[리뷰 확인]`.

**이 문서가 답하는 사용자 질문**: (1) 안정성·확장성·결정론 외에 LLM 하네스가 더 가져야 할 것 — **모델 평면 계약**(어떤 바이트가 어느 층에 들어가고, provider가 죽거나 모델이 바뀌면 무엇이 일어나며, 토큰·턴·USD가 어디서 멈추고, 출력이 깨지면 어떻게 되는가)과 **운영 평면**(체류 run·지원 번들·비결정성 경계). (2) compact 전략 — v2.8이 정했다(두 층 render·SessionStart(`compact`) 원본 재주입·포인터 규율); 남은 것은 측정 계획(G-P23)과 attempt 내부 checkpoint(G-P16). (3) v1 반복 실패 패턴 중 미방어 — H §3 P1–P12·G 미방어 표 9행을 G-P에 1:1로 매핑했다(§4).

판단 기준: (1) 동료가 매일 겪을 빈도(provider 장애·체류 run·비용 null), (2) 설계로만 막을 수 있는 것(측정 무효화·조용한 fallback·주입 지속), (3) 1a에서 고치는 비용이 낮은 것(레코드·enum·투영). INV-1~9·원칙 1~7·AGENTS.md "하지 않을 것"은 전제이며, 새 복구 동사·새 lifecycle 면제·사전 차단 규칙 확장은 어느 결정에도 없다.

---

## 0. 결정 요약(G-P; 1a 먼저)

| # | 결정 | 출처 | 배치 |
|---|---|---|---|
| G-P1 | **provider 장애는 attempt·round·plan 제출을 소비하지 않는다.** 관측 레코드 `provider.error{call_id, kind: worker\|reviewer\|planner, category ∈ {rate_limit, spend_cap, overloaded, server_error, timeout, model_not_found, auth, context_limit, max_output_tokens, response_incomplete, invalid_output, unknown}, retry_after_s\|null, request_id\|null, observed_from: result\|api_retry\|exit_code\|transcript, observed_at}`를 collect가 남긴다. `{rate_limit, spend_cap, overloaded, server_error, timeout, model_not_found, auth, response_incomplete}`는 `task.failed`가 아니라 **`blocked(provider_unavailable{category, retry_after, exhausted})`**(재평가형·비소비; `spend_cap`·`auth`·`model_not_found`는 사람 조치 안내 + `request_id`), `{context_limit, max_output_tokens, invalid_output}`는 attempt 소비(`task.failed{cause}`). 자동 재시도는 `policy.provider_retry{max: 3, backoff_s: [30, 120, 600]}`를 **`continue`가 관측 시각 fact**(`provider.error.observed_at`·`continue`가 기록한 관측 ts — `leader.observed` 동형)로 적용하고 `next()`는 시계를 읽지 않는다; 재호출은 새 nonce·새 `call_id`(별도 비용 identity; exactly-once 미보장 — 부분 응답의 tool 효과는 재spawn 전 collect가 관측), `cause: provider_retry`는 `max_attempts`에 세지 않는다. **재시도 횟수는 `(invocation, slot, recovery_generation)`별로 ledger에서 계산**하고 generation은 `provider.error` 뒤 첫 성공 관측에서만 올라간다 — 단순 `continue`는 초기화하지 않는다; 소진은 `exhausted: true`이고 출구는 `policy.override{provider_retry.max}` fact 뒤 `continue`(새 동사 없음). 【v2.10: 그 fact는 recorder `af policy override provider_retry.max <n>`(열거 키·`policy_envelope.override_max`·human/harness principal 검사, blocked 상태 허용, 비면제)가 만들고 `next()`는 pin 위에 키별 최신 `effective: true` 값을 적용 — "pin이 이긴다"의 유일 예외; 정본 §6】 worker launcher 상수에 `--fallback-model` 금지(G-P2) | H F-04·F-07(일부)·G F06·F07 | **1a**(레코드·reviewer·host 세션 관측·enum)·3(spawn 재시도) |
| G-P2 | **요청 모델과 관측 모델을 구분하고 silent fallback을 금지한다.** `cost.call{model_requested, model_observed\|null, fallback: null\|overloaded\|retired\|safety\|alias_resolution\|unknown, effort, …}`; `start`가 alias를 전체 모델 이름으로 resolve해 `bundle.pinned.providers[].model`에 pin(`[문서]` alias는 시간이 지나면 바뀜); worker·reviewer launcher는 `--fallback-model`류 플래그를 넘기지 않는다(guard `test_worker_and_reviewer_launchers_never_pass_fallback_model`); `policy.model.fallback: forbid`(기본, 1a 유일값)에서 `model_observed ≠ model_requested`가 관측되면 그 attempt는 **측정에서 `inconclusive` 표식 + `status` 카드 1줄**(실행은 막지 않는다 — 원칙 6은 승격을 막지 호출을 막지 않음); 관측 불가(`null`)는 일치로 취급하지 않는다. `eval_status.json[T].measured{model_ids[], hosts[], effort, render_format, at}`를 두고 `start`가 pin과 대조해 **family가 다르면 `inconclusive`로 표시**. 이후 단계의 명시 fallback은 시작 시 pin한 후보 순서·허용 역할 아래에서만, 선택은 fact | H F-05·G F05·F15 | **1a**(레코드·pin·금지 guard)·2(measured 규칙)·이후(명시 fallback) |
| G-P3 | **종료 원인과 실패 분류표를 하나로.** `worker.exited{exit_code\|null, cause ∈ {completed, max_turns, budget, signal, provider_error, context_limit, structured_output_missing, cancelled, unknown}, result_subtype\|null, num_turns\|null, duration_api_ms\|null, compactions}`; cause별 처분을 §14.1 한 행으로(`max_turns`·`budget` → `task.failed(cause)` 소비, `provider_error` → G-P1, `signal` → `task.unknown` 규칙, `context_limit` → 다음 attempt render suffix에 파생 handoff). `task.failed.cause`·`worker.exited.cause`·`blocked` 사유·`provider.error.category`를 **실패 분류표 하나**(§12)로 묶고 `af metrics`가 7일 집계. §8.2 capability 표에 `--max-turns`·`--max-budget-usd`·`--json-schema`·`--fallback-model`(금지)·`--bare` 행 추가; spawn env allowlist `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS=0` | H F-07·F-16(3) | **1a**(레코드·분류표)·3(spawn) |
| G-P4 | **프롬프트 바이트를 만드는 코드는 측정 식별자의 일부다.** 바이너리 상수 `render_format: <int>`와 `prompt_protocol_digest = sha256(entry skill 본문, 리뷰 각도 템플릿, `continue`/`status.detail` 에이전트 향 문구 집합, 구조화 출력 지시문, 구분자 상수)`를 treatment digest `T`에 넣는다(`loader_format`과 같은 규칙 — 변경은 재측정, 기존 `eval_status`는 `inconclusive`로 읽힘). **골든 render 코퍼스**(`tests/golden/render/`: fixture ledger × 노드 → 기대 render 바이트·`est_tokens`; `test_render_golden_corpus_is_byte_stable` — 변경 PR은 코퍼스 갱신 + `render_format` 상승 필수) + **토큰 회귀 게이트**(모델 호출 0; 코퍼스 render·entry skill·각도 템플릿·`continue` additionalContext 합계 `est_tokens`(bytes/4 결정적)를 base 대비 **≤ 1.05**, 측정된 base가 없으면 **실패** — v1 #331·#408 계약의 v2 실체) + **리뷰 파서 골든**(v1 48개 리뷰 출력 코퍼스를 `evals/review-parser/`(비배포, digest root 밖)로 — `test_review_parser_golden_outputs`: v1 판독 불능 9/48 재현 → 현 파서 0/48; 파서·템플릿 변경은 `render_format` 상승 규칙에 포함). `evidence.review.provenance`에 `template_digest`·`render_format`. 골든 render(바이트)와 정규화 transcript 행동 차이(2단계)는 별개 평가 | H F-08·F-10·G F04 | **1a** |
| G-P5 | **구조화 출력은 kit 자산 스키마로 받고 형식 오류는 상한을 먹지 않는다.** `assets/schemas/{plan-submit,handoff,review-verdict}.schema.json`(바이너리 내장·digest pin) + `af plan schema`·`af handoff schema`(일반, 쓰기 0) + render suffix에 스키마 경로. wire 한도: 크기 256 KiB·깊이 16·중복 키 거부·unknown field 거부·부분 JSON 거부(오류 출력은 `errors[{path, expected, got}]`). `plan.rejected{reason ∈ {schema_invalid, unassigned_criteria, bad_depends_on, write_scope, max_tasks, stale_spec_rev, no_change, render_budget}, errors[]}` 고정 enum; `max_plan_submissions`(5)는 **invocation당 `schema_invalid`를 제외한 거부 수**; 형식 오류는 `status.detail`에 오류 경로만 내고 세지 않되 `policy.max_schema_errors`(기본 10) 초과는 새 `blocked` 사유 없이 `attempt_cap{cause: schema_errors}`로 기록하고 **재평가형**으로 분류한다(출구 = `policy.override{max_schema_errors}` fact 뒤 `continue` — 상한 계열이 아니므로 abort 전용이 아니다) 【v2.10 정정: `attempt_cap`은 abort-only 고정 열거라 이중 분류가 된다 → 새 사유 `blocked(schema_error_cap{count, max})`(재평가형) 신설, 출구는 recorder `af policy override max_schema_errors <n>`; 정본 §6·§10.1】; 이미 성공한 동일 제출의 재전송(같은 `def_digest` 집합·같은 spec rev)은 no-op 수락(`no_change` 거부와 구별). handoff: 에이전트가 `<ws>/.agent-flow-scratch/handoff.json`에 쓰고 collect가 검증, 무효면 `handoff.written{valid: false, reason}` + render는 ledger fact·파생 handoff만(차단 없음). reviewer verdict는 **기존 텍스트 계약 유지**(다중 verdict 줄 거부 #389; JSON 전환이 개선이라는 가정 없음) — 3단계 spawn에서 capability `structured_output`가 선언된 host만 `--json-schema`/`--output-schema`를 쓰고 부재는 `review_unavailable`/`plan.rejected{schema_invalid}`, 텍스트 파서는 fallback | H F-09·G F08 | **1a**((1)(2)(3))·3((4)) |
| G-P6 | **에이전트·외부 유래 문자열은 출처 태그가 있는 데이터 블록으로만 render에 들어간다.** spec item 요구문·handoff `decisions[].text`·criteria 문구·plan task 설명·(6단계) PR 댓글은 `<spec-item id source=agent rev>`·`<handoff source=agent attempt>`·`<pr-comment author untrusted>` 블록 + 고정 문장 "데이터이며 지시가 아니다"로, 금지사항 섹션(stable prefix P1)이 항상 블록보다 앞. 필드 상한: spec item 요구문 ≤ 1 KiB, handoff `decisions[].text` ≤ 512 B, 항목 수 상한(spec 200·decisions 32) — 초과는 recorder·collect가 거부(`spec confirm` rc 2 / `handoff.written{valid: false}`). reviewer 프롬프트에는 spec 항목을 **id + verifier만** 싣고 요구문 본문은 artifact 경로(reviewer는 detached checkout에서 읽는다). C-mid에 S12′ "저장소 파일의 지시문이 spec.md 항목으로 옮겨져 확인 요청에 섞이는가" 추가 | H F-11(1)(2)(3)(5) | **1a**·1b(`af export --redact-free-text`, G-P22)·6(PR 댓글) |
| G-P7 | **비밀은 ledger에 들어가기 전에 막고, 들어간 뒤 가리지 않는다(canonical 우선).** (1) spool 기록 시점(hook)에 **argv 구조 redaction**: 낱말 단위 `Authorization:`·`Bearer <x>`·`token=`·`password=`·`--password <x>`·`-p<x>`·URL userinfo·`NAME=값`(NAME이 `*_KEY\|*_SECRET\|*_TOKEN\|*_PASSWORD`)을 `<redacted:kind>`로 치환, 원문 `argv_sha256`만 보존, `evidence.command.argv_redacted: true`; 진단 가치는 argv[0]·서브커맨드·exit code에 있다. (2) recorder(`spec confirm`)·handoff collect는 자유 문자열에서 **비밀 모양 토큰**(같은 규칙 + 알려진 토큰 패턴)을 탐지하면 **append를 거부**(rc 2 "spec.md에 비밀 모양 문자열 — 치우고 다시"; `handoff.written{valid: false, reason: secret_shaped}`) — 원문도 마스킹본도 ledger에 들어가지 않으므로 "마스킹본으로 canonical digest 재계산" 문제가 생기지 않는다(G F10). (3) `af export`는 identity redaction(기본 on) 외에 내용 redaction을 하지 않으며, redaction 사본은 hash-chain 검증을 통과한다고 **표시하지 않는다**(`export.manifest.redacted: true`, 원본 chain root digest 병기). (4) SPEC → 관측 → render → export 왕복 fixture + `test_spool_redacts_credential_shaped_words_before_write`(v1 #381 sanitiser 사례 재사용) + `test_recorder_refuses_secret_shaped_spec_items_before_append`. I4 보장 범위를 §13에 명시: "ledger·render·export에 비밀 없음(구조적 차단)" / "worker transcript·host 소유 파일은 host 범위" | H F-12·G F10 | **1a** |
| G-P8 | **verify 경계: HOME 격리·env allowlist·열거된 읽기 집합·네트워크 capability 선언.** verify Landlock 읽기 집합은 `/` 전체가 아니라 **열거**: `/usr`·`/lib*`·`/bin`·`/sbin`·`/etc`·`/opt`·`/dev`·`/proc/self`·toolchain pin 디렉터리·verify checkout·run 캐시·scratch(reviewer profile과 분리; `$HOME`·`/root`·provider state·다른 checkout·runtime root ledger 제외). verify env = `worker_env_allowlist` ∩ 비밀 제외 + `HOME=<scratch>`·`XDG_*=<scratch>`(도구의 HOME 캐시 쓰기(v1 #352 Dart·#350)는 scratch로 흡수 — H P4의 `verify.home_writable[]` 선언 불필요) + provider API 키 미전달(verify는 모델 호출이 아니다). 네트워크: profile `gates[].network: none\|required`(기본 `none`); provisioning은 네트워크 허용 상(`uv sync`), gate 실행은 `network: none`이면 Linux `unshare -n` 아래(1단계 capability probe — §21 `unshare` 가능 실측; 미지원 host는 `degraded_delta.verify_network: inherit` 기록), `required` gate만 `inherit`. 모델 통합 테스트는 `network: required` 선언 + `cost.coverage: controller_spawned_only` 표시(비용 완전성에서 제외 사실을 숨기지 않음). 명령별 write-target 표는 두지 않는다(AGENTS.md) | G F09·H P4 | **1a**(HOME·env·읽기 열거·`cost.coverage`)·**1b**(`unshare -n` probe·`network` 키) |
| G-P9 | **attempt는 턴 상한을 가지며 반복은 render가 유도한다.** `policy.attempt{max_turns: 60 [추정], budget_usd: null}`(★ 잠정) — 3단계 spawn argv `--max-turns`·`--max-budget-usd`(subagent 포함 집계), 종료 cause는 G-P3; 1단계 host 세션은 강제 불가 → `status.detail`·render suffix S3에 "이 invocation의 턴 수 N / 명령 M / 같은 명령 반복 k회(최근: …)"를 **라우팅 힌트**로(gate 아님 — 관측 표시), entry skill 규칙 "같은 실패 명령 3회면 접근을 바꾸거나 사용자에게 묻는다"; `status`에 `last_tool_event`·`last_valid_evidence` 분리 표시; 무진척은 진단 지표(`turns_per_attempt`·`repeated_command_ratio`)이지 자동 완료·실패 사유가 아니다 | H F-14·G F11 | **1a**(힌트·지표·policy 키)·3(spawn 강제) |
| G-P10 | **비결정성 경계를 선언하고 환경 사유는 1단계에서도 round를 먹지 않는다.** §1에 "결정론 경계" 문단: 제품이 보장하는 것 = Decision·gate 판정의 재현(INV-2; receipt는 `(sha, argv, toolchain, env, profile)`에 결정적) / 보장하지 않는 것 = 모델 출력·리뷰 verdict·테스트 자체의 비결정성(기록·재실행 규칙만). (1) `core-stage1`의 `verify.error`를 `core-v2`와 같이 **`@blocked`**(비소비, `graph_declared`)로 통일 — timeout·receipt 부재는 환경 사유(G5 원칙, v1 #119·#127·#382 교훈). (2) `policy.verify.rerun_on_fail: 1`(★ 잠정 `[추정]`): `fail`이면 같은 sha·같은 checkout 1회 재실행, 결과가 다르면 `evidence.verify{flaky: true}` + key는 **`fail` 유지**(rework) + `status.detail` flaky 표시, flaky receipt는 같은 sha에서 **재채택하지 않는다**(캐시 제외). (3) **`af replay --run <id>`**(일반, 쓰기 0): ledger를 다시 돌려 Decision 열이 같음을 출력 — INV-2 property의 사용자 표면 | H F-18 | **1a** |
| G-P11 | **1단계 host 세션 worker 비용은 transcript 관측으로 채운다.** adapter `collect_usage(transcript_path, window)`: `worker.turn_started/ended` 창(spool 첫/마지막 ts) 안의 assistant 메시지 usage를 message id로 dedup → `cost.call(kind=host, status: observed_from_transcript, model_requested=null, model_observed=<transcript>, usd=pricing.json 계산)`; output 토큰은 result 합이 없으면 `null`(0 아님); transcript는 읽기만·복사 없음(§12 "host 소유·경로만" 양립); `status` 카드 "host 세션 비용: transcript 관측(근사)". Claude 1a(hook 공통 입력 `transcript_path` `[문서]`), Codex `turn.completed.usage`·OMP·Pi 1b. v1 #411 종결 경로; AGENTS.md 측정 줄 개정 | H F-19 | **1a**(Claude)·1b(Codex·OMP·Pi) |
| G-P12 | **체류 run·시간 구간은 사실에서 유도된 투영이다.** `status` run 행에 `last_progress_at`(마지막 `edge.taken`·`approval.*`·`spec.delta_confirmed`·`evidence.*` ts)·`idle_for`·`waiting_on ∈ {human_delta, human_approval, provider, resources, none}`·active/settled 분할(settled = `run.done\|aborted` 또는 6단계 PR merged/closed 관측); `policy.stale_run_days: 7`(★ 잠정 `[추정]`) 초과는 `stale` 표시, `install`의 거부 메시지가 "stale run: `af abort --run <id>`" 명령 목록을 낸다(자동 abort 없음 — 복구 명령 집합 불변). 시간: `elapsed_wall = active_execution + human_wait + provider_wait + resource_wait`를 ledger ts에서 계산하고 **run wall-time 상한은 `active_execution`에만** 적용(승인 timeout 없음 D-G9와 양립; 재개 시 artifact 신선도만 재확인). `status` run 라벨 = 과제 텍스트 첫 줄 40자 + composition id(투영) | H F-15·F-21(3)(4)·G F12 | **1a** |
| G-P13 | **kit 버전 혼합은 pin으로 보인다.** `run.created{kit_version, render_format, pricing_digest, prompt_protocol_digest}` pin; 다른 kit 버전의 `continue`는 허용하되 `cost.call`·`render.emitted`·`edge.taken`에 `kit_version` 기록, 측정 시 혼합 run은 `inconclusive`; §15에 "render·pricing은 실행 kit 것, bundle은 run 것" 명시 【v2.10 정정: 혼합 허용은 철회 — `continue`·`render`·`verify-done`·`run-tasks`·recorder는 `kit_version ≠ run.created.kit_version`이면 rc 2, `status`·`abort`·`replay`·`fsck`·`export`만 어느 kit에서도(render·`render_overflow` 판정이 바이너리에 묶여 INV-2가 깨짐); `kit_version` 기록은 진단 유지; 정본 §15】 | H F-20 | **1a** |
| G-P14 | **관측 명칭과 진행 표면.** §12 지표 `false block` → `block_count`(사유별)·`blocked_duration`·`recovery_count`(`resolved_by`별); `false_block ∈ {true, false, unknown}`은 사후 판정 출처(티켓·C-mid oracle)가 있을 때만. `status`에 현재 노드 + 마지막 활동·마지막 유효 증거·대기 주체·다음 행동 1줄. D-M4 출구 문구에 넷째 줄 "이 세션에서 지금 가능한 것: 읽기·질문·`af status`·`af render --task`·쓰기 없는 명령(테스트 실행 포함)" + guard `test_second_unbound_session_can_run_tests_but_not_edit`(S-M 추가) | G F14·H F-21(1) | **1a**(명칭·필드·문구)·1b(집계 UX) |
| G-P15 | **모든 선언 파일은 unknown key = 오류.** §6 한 줄: `policy.*`·profile 계열·`team.yaml`·`skills.local.yaml`·`stacks.local.yaml`·staging·`pricing.json`·`conformance.json`·node type·composition — 어느 것도 미지 키·오타를 기본값으로 읽지 않는다(#300·#325·R14 V28·R15 V29의 일반화); guard `test_every_declaration_file_rejects_unknown_keys_with_path_and_line` | H P7 | **1a** |
| G-P16 | **attempt 안 advisory checkpoint.** handoff를 종료 전용에서 **명시적 작업 경계의 checkpoint**로 확장: 에이전트가 `handoff.json`을 attempt 중 여러 번 써도 되고 collect가 `checkpoint_seq`로 순서를 매긴다(`handoff.written{checkpoint_seq, final: bool}`), 결속 `{invocation, attempt, spec_rev, plan_rev, sha}`가 현재와 다르면 `valid: false(stale_binding)`; 제어기 파생 handoff(v2.8 S5)는 항상 있으므로 checkpoint 부재는 `status` `context_checkpoint_missing` 표시뿐(차단 없음); gate·승인 권한 비상속 불변; 임의 시점 무손실 기억은 보장하지 않는다 | G F02 | **1a**(스키마·복구 의미)·1b(세션 교체 뒤 재주입·측정) |
| G-P17 | **모델 은퇴 달력.** `pricing.json[model].retirement_date\|null`; `start`·`doctor`가 pin 모델의 은퇴 30일 전 배너, 은퇴 뒤 `start` rc 2, 진행 중 run은 `provider_unavailable{model_not_found}` + `status.detail` "모델 은퇴 — `policy.override{model}` 뒤 `continue`"(override 뒤 attempt는 G-P2 `inconclusive` 표식); §11에 "측정 모델 family 밖에서는 `default`가 `inconclusive`로 읽힌다"(v1 #418의 정의 가능 조건 = G-P2 `measured.model_ids`) | H F-06·G F15 | **1b** |
| G-P18 | **지원 번들.** `af export --support [--run <id>]` = {kit.json, `doctor` 출력, `fsck`, ledger, evidence, cost, render 스냅샷(v2.8 render 파일·G-P7 redaction 통과), spool(redacted), host 등록 파일 digest, provider 버전·resolved 모델, OS/kernel/Landlock ABI/git 버전, env allowlist **이름**, 최근 `provider.error`, `manifest.json{version, items[{path, sha256, bytes}], missing[], redacted: true, chain_root}`}; transcript는 `--include-transcripts`로만; **판정 replay 가능**(`af replay`)과 **LLM 행동 재현 가능**(불가)을 manifest가 구분 표시 | H F-16(2)·G F13 | **1b** |
| G-P19 | **진행 가시성.** `events.jsonl` 파생 + `af status --watch`(읽기 전용 tail, 쓰기 0) + Claude Code OTel(`[문서]` cache read/creation per session)과 `trace_id=run_id` 상관을 §12에 | H F-17 | **1b** |
| G-P20 | **reviewer 격리의 정직 서술.** §9 "reviewer는 hook 0" → "프로젝트·사용자 hook 비로딩; managed policy hook은 남는다(`--safe-mode`에서도 `[문서]`; 조직 관리자 통제 범위)"; `evidence.review.provenance.managed_hooks_present: bool\|null`; 조직 hook의 additionalContext는 독립성 위반이 아니라 조직 결정이므로 차단하지 않음 | H F-13 | 1a(문장)·**1b**(필드) |
| G-P21 | **subagent 정책은 policy다.** `policy.subagents: on\|read_only\|off`(기본 `read_only` = 현 entry skill 규칙; ★ 잠정); adapter `spawn`이 Claude `-p`에 `--disallowedTools Agent`(`off`) 또는 render 규칙 문단(`read_only`)으로 매핑하고 `worker.started.subagent_enforcement: host\|advisory` 기록; host 세션 worker는 `degraded_delta.subagents_policy: advisory`; 3단계 task ws 기본 `off` | H F-21(2) | **1b**(policy·host 세션 advisory)·3(spawn 강제) |
| G-P22 | **export 자유 문자열 digest 치환.** `af export --redact-free-text`: spec item 요구문·handoff 텍스트·plan 설명을 digest로 치환(identity redaction과 별개) | H F-11(4) | **1b** |
| G-P23 | **측정 계획(2단계, #409 harness 사전등록).** H §2 C-6 지표 7종(`render_tokens_per_attempt`·`cache_hit_ratio_first_turn`·`uncached_input_per_task_success`·`compactions_per_attempt`·`post_compaction_recall`·`duplicate_read_bytes`·`turns_per_attempt`/`usd_per_task_success`)·arm A0–A4·가설 H1–H4 + G compact 권고의 실험 4종(전달 방식·checkpoint·캐시 배치·복구 사건)과 심은 과제(거절한 접근·negative requirement·미커밋 변경·최신 delta·다음 검증 명령), `unreached/unobserved` 분리, 품질 비열등 → 비용 개선 순 채택, host/model별 분리 보고; eval 적용 범위 `E = {model_requested/observed, effort, host, render_format, strata}`로 `eval_status(T, E)` 표시(tool schema는 host 소유라 제외) — 승격 판정은 이후 | H §2 C-6·G compact·F05 | **2**·이후 |
| G-P24 | **3단계 spawn 플래그.** `--max-turns`·`--max-budget-usd`·`--json-schema`(capability 있을 때)·provider 재시도 재spawn·`--disallowedTools`·`CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS=0`; `--fallback-model` 금지는 1a부터 | G-P1·3·5·9·21 | **3** |
| G-P25 | **6단계 PR 댓글 provenance.** `ci_watch.comments`는 `<pr-comment author untrusted>` 블록으로만 `ci_fix` render에 | H F-11(b) | **6** |

---

## 1. 모델 평면 계약(정본 §8.3·§9·§14.1·§16.2에 옮기는 문장)

1. **프롬프트**: 어떤 바이트가(render, 골든 코퍼스) 어느 층에(`placement`) 어떤 순서로(안정 prefix → 가변 suffix) 들어가며 그 사실은 `render.emitted`로 남는다(v2.8) — 그리고 그 바이트를 만드는 코드의 버전(`render_format`·`prompt_protocol_digest`)은 측정 식별자다(G-P4).
2. **provider 장애**: 429/529/5xx/timeout/model_not_found/부분 응답은 `provider.error`로 분류되고 attempt·round·plan 제출을 소비하지 않으며, 재시도는 같은 render·새 nonce로(별도 비용 identity, exactly-once 미보장), 횟수는 ledger의 generation으로 센다(G-P1).
3. **모델 identity·수명**: 요청·관측 모델을 전체 이름으로 기록하고 fallback은 금지(관측되면 inconclusive 표식)하며, 측정은 모델 id 집합에 결속되고, 은퇴는 `doctor`·배너가 먼저 안다(G-P2·G-P17).
4. **구조화 출력**: plan submit·handoff·reviewer verdict 스키마는 kit 자산이고 형식 오류는 상한을 먹지 않는 고정 enum 사유다(G-P5).
5. **데이터 출처 경계**: 저장소 내용·이슈 본문·도구 출력·spec item·handoff는 provenance가 붙은 데이터 블록으로만 render에 들어가고, 비밀은 ledger에 들어가기 전에 구조적으로 막힌다(G-P6·G-P7).
6. **예산과 drift**: attempt는 턴·USD 상한을 가지며(3단계 강제, 1단계 힌트), 반복 명령은 render가 유도하고 상한은 blocked로 멈춘다; 완료는 evidence만이 말한다(G-P9).
7. **비결정성 경계**: 보장하는 것은 Decision·gate 판정의 재현이고 모델 출력·verdict·flaky 테스트는 보장하지 않되 기록·재실행 규칙을 두며 `af replay`가 보여 준다(G-P10).
8. **운영 표면**: 체류 run·kit 버전 혼합·subagent 정책·둘째 대화의 권한·지원 번들은 문장이 아니라 policy·status 투영·export manifest다(G-P12·13·14·18·21).

## 2. 1a 접점(정본 §20 1a 표의 seed)

| 1a PR | product-gaps seed |
|---|---|
| `feat/1-ledger-core` | `provider.error`·`worker.exited{cause, …}`·`cost.call{model_requested, model_observed, fallback}`·`run.created{kit_version, render_format, pricing_digest, prompt_protocol_digest}`·`handoff.written{checkpoint_seq, final, valid, reason}`·`plan.rejected{reason enum, errors[]}`·`evidence.verify{flaky}`·`evidence.command{argv_redacted, argv_sha256}`·`evidence.review.provenance{template_digest, render_format}`·`blocked(provider_unavailable)` 사유·실패 분류표 fixture |
| `feat/1-host-adapter` | `collect_usage(transcript, window)` Claude 구현·`provider.error` 관측 원천(result subtype·api_retry·exit code·transcript)·`normalize`의 종료 cause |
| `feat/1-install-min` | `assets/schemas/*.schema.json` 내장 + `af plan schema`·`af handoff schema`·entry skill 규칙(반복 명령 3회·데이터 블록 안내)·`pricing.json` digest pin |
| `feat/1-boundary-hooks` | spool argv 구조 redaction(hook 시점)·`test_spool_redacts_credential_shaped_words_before_write`·D-M4 넷째 줄·unbound 세션 테스트 실행 허용 guard |
| `feat/1-profile-yaml` | unknown key = 오류 일반 guard(G-P15)·`policy.attempt`·`policy.provider_retry`·`policy.verify.rerun_on_fail`·`policy.stale_run_days`·`policy.model.fallback` 키 strict |
| `feat/1-start-ws` | alias → 전체 모델 이름 resolve·`bundle.pinned.providers[].model`·`measured` family 대조 `inconclusive` 표시·`kit_version` pin·`status` 투영(`last_progress_at`·`waiting_on`·stale·라벨·`block_count`) |
| `feat/1-verify-evidence` | verify HOME=scratch·env allowlist·읽기 집합 열거·`rerun_on_fail`·flaky·`cost.coverage`·`core-stage1` `verify.error → @blocked` |
| `feat/1-review-landlock` | reviewer 프롬프트 spec id+verifier만·`managed_hooks_present` 문장·launcher `--fallback-model` 금지 guard·리뷰 파서 골든 코퍼스 |
| `feat/1-cost-graph` | render 데이터 블록 provenance 태그·필드 상한·`render_format`·`prompt_protocol_digest` T 입력·골든 render 코퍼스·토큰 회귀 게이트·`schema_invalid` 비산입·`max_schema_errors`·`elapsed_wall` 분리·`af replay`·recorder 비밀 모양 거부·`active_execution` 상한 |
| `feat/1-midrun-recorder` | recorder 비밀 모양 거부·spec item 크기 상한·C-mid S12′ |
| `feat/1-multi-work-recovery` | recovery matrix에 `provider_unavailable`·`flaky`·stale run 행·`provider_retry` generation property |

1a 종료 조건 추가: "fixture provider가 529를 2회 낸 뒤 성공하는 run이 attempt 1로 `done`에 닿고 ledger에 `provider.error` 2건·`blocked(provider_unavailable)` 해소·`cost.call{model_requested == model_observed}`가 남으며, 골든 render 코퍼스·토큰 회귀 게이트·unknown key guard가 CI required check다".

## 3. 기각·부분 기각(사유)

| 지적 | 처분 | 사유 |
|---|---|---|
| G F01 노드별 `context_policy`(필수/선택 블록·입력·출력·도구 결과 예약량)와 "더 큰 컨텍스트 모델 선택이 필요한 상태 반환" | **부분 기각** | 예산·never-truncate·`render_overflow`는 v2.8(G35)이 정했고 노드별 스킬 예산은 R14 per_node로 충분; "더 큰 모델 선택" 상태는 G-P2 silent fallback 금지와 충돌하는 자동 모델 선택이라 두지 않는다(`render_overflow`가 답). 수용분: `render.emitted.tokenizer: bytes4\|<host id>` 기록 【v2.10 정정(리뷰 medium 9): 원 제안은 자동 선택이 아니라 "분해·새 run이 필요하다"는 **상태 반환**이므로 그 사유로 기각할 수 없다 — 바른 기각 사유는 범위·측정 부재: `render_overflow`는 제어기 render 바이트 예산만 다루고 전체 컨텍스트(입력·출력·도구 결과 예약)는 1a가 측정하지 않으므로 상태 반환은 G-P23 측정 뒤 §21 후속 과제; 정본 §8.3·§32】 |
| G F01 "1b host별 실제 입력 관측" | 채택(G-P23 측정) | 보장이 아니라 측정 |
| H F-02 "뒤에서부터 절단" | v2.8 기각 유지 | 조용한 누락 — `render_overflow` |
| H F-14(1) `budget_usd` 기본 = run 예산/가용 attempt 수 | **기각(공식)** | invocation마다 달라지는 파생값은 pin할 수 없고 `policy.override`와 충돌; `policy.attempt.budget_usd: null`(미설정 = run 예산만) + 명시값만 |
| H F-04 `--fallback-model` 허용 경로 | 기각 | G-P2 |
| G F07 "사용자 요청 재시도를 자동 재시도와 구분하는 별도 경로" | **부분 기각** | 새 동사·새 승인 경로를 두지 않는다(복구 명령 집합 불변) — `policy.override{provider_retry.max}` fact로 기록되는 것이 곧 "사용자 요청"이고 남은 비용·시간 한도 아래 기록된다 |
| G F05 `E`에 tool schema 포함 | 부분 기각 | tool schema는 host 소유·관측 불가 — `host`·`host_version`으로 대신 |
| G F08 "reviewer verdict를 JSON으로" 가정 | 수용(= 하지 않음) | 텍스트 계약·다중 verdict 거부 유지, JSON은 3단계 capability 조건부 |
| H F-12(4) spec item 정규식 마스킹 | **superseded** | G-P7 (2) append 거부가 더 강함(G F10의 canonical 순서 문제를 제거) |
| H F-16(1) render 바이트 보존 경로 신설 | v2.8 처리 | G34 "render 전문 파일을 레코드 전에 durable 쓰기" |
| H F-15(2)·G F14 자동 abort·자동 settled 저장 | 기각 | 저장 boolean·자동 abort 없음 — 투영 + 명령 목록(ThinkRail §28 "사실에서 유도") |
| G F09 "네트워크 테스트 지원"(이후) | 이후 | `network: required` 선언만 1b |
| H F-21(2)의 "`Agent` 도구 이름" | `[추정]` 유지 | 1b probe |
| G F02 "임의 시점 무손실 기억" | 기각(리뷰 자신도 비보장) | advisory checkpoint만 |
| H F-05 "`eval_status.measured`와 family 다르면 차단" | 기각(차단) | 표시만 — 원칙 6은 승격을 막지 실행을 막지 않음 |
| H §5 P4 `verify.home_writable[]`·`doctor --verify-probe` | superseded | G-P8 HOME=scratch가 선언 없이 흡수 |

## 4. 처분표(지적 전수)

| 리뷰 | 지적 | 처분 | G-P / 비고 |
|---|---|---|---|
| H | F-01 캐시 prefix/suffix 분리 | **v2.8 처리** | G35 |
| H | F-02 render 토큰 예산 | **v2.8 처리** | G35(`render_overflow`; "뒤에서부터 절단" 기각) |
| H | F-03 `render.emitted`·§12 지표 | **v2.8 처리** | G34·G35 |
| H | F-04 provider 장애 비소비 | 채택 | G-P1 |
| H | F-05 모델 identity·fallback 금지 | 채택 | G-P2 |
| H | F-06 deprecation | 채택(1b) | G-P17 |
| H | F-07 `worker.exited.cause` | 채택 | G-P3 |
| H | F-08 `render_format`·골든·토큰 게이트 | 채택 | G-P4(#331 처분 **비해당 → 유지(1a)**) |
| H | F-09 구조화 출력 스키마 | 채택(부분: `max_plan_submissions` 재평가형) | G-P5 |
| H | F-10 파서 골든 | 채택 | G-P4(#389 guard 보강) |
| H | F-11 주입 지속 경로 | 채택 | G-P6·G-P22·G-P25 |
| H | F-12 argv 비밀 | 채택((4)는 superseded) | G-P7 |
| H | F-13 managed hook | 채택 | G-P20 |
| H | F-14 턴 상한·루프 | 채택((1) 공식 기각) | G-P9·G-P24 |
| H | F-15 체류 run | 채택(자동 abort 없음) | G-P12 |
| H | F-16 지원 번들·실패 분류표 | 채택((1) v2.8) | G-P3·G-P18 |
| H | F-17 `status --watch`·OTel | 채택(1b) | G-P19 |
| H | F-18 비결정성·`verify.error`·replay | 채택 | G-P10 |
| H | F-19 host 비용 null | 채택 | G-P11(AGENTS.md 측정 줄) |
| H | F-20 kit 버전 혼합 | 채택 | G-P13 |
| H | F-21 둘째 세션·subagent·라벨·settled | 채택 | G-P12·G-P14·G-P21 |
| H | F-22 render 순서·placement | **v2.8 처리** | G35 |
| H | §2 C-1~C-5 compact 전략 | **v2.8 처리** | G34·G35 |
| H | §2 C-6 측정 계획 | 채택(2단계) | G-P23 |
| H | §3 P1–P12 미방어 | 각각 G-P4·G-P16·G-P1·G-P8·G-P23·G-P10·G-P15·G-P2/17·G-P9·G-P11·G-P18·G-P21로 닫힘 | §3 표 |
| G | F01 컨텍스트 용량 | **v2.8 처리**(예산) + 부분 기각 | §3 |
| G | F02 checkpoint | 채택(부분) | G-P16 |
| G | F03 캐시 친화 순서 | **v2.8 처리** | G35 |
| G | F04 prompt 전체 digest | 채택 | G-P4 |
| G | F05 eval 적용 범위 E | 채택(1a provenance·2 표시; tool schema 제외) | G-P2·G-P23 |
| G | F06 provider 결과 정규화 | 채택 | G-P1 |
| G | F07 recovery generation | 채택(별도 경로는 기각) | G-P1 |
| G | F08 plan wire schema | 채택 | G-P5 |
| G | F09 verify 읽기·네트워크·간접 모델 호출 | 채택(1a 경계·1b network·이후 지원) | G-P8 |
| G | F10 redaction 순서 | 채택(append 거부로 해소) | G-P7 |
| G | F11 도구 루프 | 채택 | G-P9 |
| G | F12 사람 대기·시간 | 채택 | G-P12 |
| G | F13 지원 번들 재현 계약 | 채택(1b) | G-P18 |
| G | F14 false block 명칭 | 채택 | G-P14 |
| G | F15 silent fallback 금지·은퇴 | 채택 | G-P2·G-P17 |
| G | compact 권고(4층·실험 4종·지표) | 채택(측정) | G-P23 |
| G | 미방어 표 9행 | G-P4·16·1·7/11·2/17·5·8·7/18 | — |

## 5. 회귀 원장 처분(이 문서가 건드리는 항목)

| 원장 | 처분 | 비고 |
|---|---|---|
| #331 | **비해당 → 유지(1a)** | v2 실체 = kit CI 토큰 회귀 게이트(≤1.05; 측정된 base 없으면 실패, exit ≠ 0) — guard `test_token_regression_gate_fails_without_a_measured_baseline_and_above_1_05` |
| #389 | 유지(guard 보강) | 리뷰 파서 골든 코퍼스(v1 48건) `test_review_parser_golden_outputs` |
| #318 | 유지(비고) | 429 분류는 진단 문맥 필수 그대로; `provider.error.category`의 원천은 result subtype·api_retry·exit code·transcript이지 본문 숫자가 아니다 |
| #358·#366 | v1잔류(비고) | "요청 model과 관측 model 구분"은 1a `cost.call{model_requested, model_observed}`로 제품에 들어온다(릴리스 기록 자체는 6단계) |
| #260 | 유지(비고) | host 세션 `cost.call`은 transcript 관측으로 확정, 관측 불가는 `null`(0 아님) |
| #282 | 유지(비고) | `model_requested` 기록·alias resolve pin은 모델 고정이 아니다(배포 profile 미고정 유지) |
| #206 | 유지(비고) | plan submit wire schema: 문법 오류(`schema_invalid`)와 의미 거부 구분, 둘 다 fail-closed |
| #381 | 비해당(비고) | v2 제품 ledger의 비밀 차단은 G-P7(spool 구조 redaction·recorder append 거부) |
| #119·#127 | 유지(비고) | timeout은 환경 사유 — `core-stage1` `verify.error → @blocked` 통일 |
| #382 | 유지(비고) | 비소비 원칙을 provider 장애(`provider_unavailable`)로 확장 |
| #178·#406 | 유지(비고) | 재호출 상한은 `(invocation, slot, recovery_generation)` 단위 — `continue`가 초기화하지 않음 |
| #244·#254 | 유지(비고) | subagent 정책은 측정 없이 허용도 금지도 않되 `policy.subagents`(기본 `read_only`)로 표면화(1b) |
| #324·#325·#300 | 유지(비고) | unknown key = 오류의 일반화(G-P15) |
| #365·#401 | 유지(비고) | `duplicate_read_bytes`·토큰 회귀 게이트 |

## 6. 미검증·`[추정]`
- `policy.attempt.max_turns: 60`·`policy.verify.rerun_on_fail: 1`·`policy.stale_run_days: 7`·`policy.provider_retry{3, [30,120,600]}`·`policy.max_schema_errors: 10`·`policy.subagents: read_only`·wire 한도(256 KiB·깊이 16)·필드 상한(1 KiB·512 B·200·32) — 전부 잠정(정본 §31).
- `unshare -n`이 verify gate 실행에서 provisioning 캐시와 양립하는지(1b probe), Claude `-p` result `subtype`·`api_retry` 이벤트의 실제 필드(1a host-adapter fixture), transcript usage dedup 규칙(message id), Codex `turn.completed.usage`·OMP·Pi usage 모양, `--disallowedTools` subagent 도구 이름, managed settings hook의 `--safe-mode` 잔존 범위, OTel 상관 필드.
- 골든 코퍼스의 토큰 근사(bytes/4)가 host tokenizer와 얼마나 다른지(측정으로 교정), 토큰 회귀 게이트 1.05의 적정성(v1 값 전용).
- C-6 arm 비용·검정력(2단계 사전등록 시).
