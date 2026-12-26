# ADR-0033: 장기 실행 에이전트 패턴 가설의 선별 도입 — 측정 장치를 먼저 둔다

- **상태**: 제안 (Proposed)
- **날짜**: 2026-12-08
- **기준 커밋**: `origin/main@aa8a52f4d`. 첫 판의 기준은 `main@6e07a862c`였고, 2026-12-08 개정에서 본문의 `path:line`을 새 기준의 값으로 옮겼다.
- **적용 범위**: `server-rs` (`af-desk-tools`, `af-desk-server`의 봇 권한 매핑), `.agent-flow/profiles/`. 이 ADR은 설계 제안이며 코드·계약·모델을 고치지 않는다.
- **관련 ADR**: [`ADR-0001`](0001-coding-and-design-principles.md), [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0008`](0008-design-system-ssot-and-shared-components.md), [`ADR-0014`](0014-declarative-architecture-ci-and-self-improvement-rules.md), [`ADR-0015`](0015-prompt-cache-and-context.md), [`ADR-0016`](0016-pm-readonly-briefing-mcp-and-codemode-experiments.md), [`ADR-0017`](0017-ops-hardening-cache-hygiene-and-eval-boundaries.md), [`ADR-0022`](0022-context-compaction-multisession-and-efficiency-gates.md), [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md), [`ADR-0024`](0024-scoped-bot-workspace-write.md), [`ADR-0025`](0025-room-reply-target-and-af-delegation.md), [`ADR-0027`](0027-desk-capability-flags-and-fail-closed-gate.md)
- **관련 문서**: `design/SPEC/CONTRACTS.md`, `design/SPEC/IMPLEMENTER-GUIDE.md`, `REVIEW.md`, `design/SPEC/notes/review-gate-rust-fable52.md`(이하 "리뷰 게이트 노트"), `design/model/README.md`, `design/SPEC/notes/adr-0033-implementation-plan.md`(이하 "구현 계획")
- **입력**: 발표 "Agent Shapes: From Long-Horizon to Open-Ended"(Yacine Mahdid)의 주장 41건을 출처와 대조한 1단계 근거 문서(세션 산출물 `agent-shapes-evidence.md`, 저장소 밖). 이 ADR에서 `A-#n`은 그 문서의 주장-근거 표 n행, `B §n`은 격차·위협 절, `C 행 n`은 실패 분류 표 n행이다.
- **리뷰 이력**: 1라운드(차단 3, 주요 5, 경미 2)에서 도입이던 D2·D3을 보류로 내렸고, D1을 줄였고, D5와 H4를 더했고, H1·H3을 다시 썼다. 2라운드(주요 2, 경미 2)에서 D5의 범위와 집행 자리를 고치고 H5를 더했고, D1의 입력과 분류를 계약의 출력 모양에 맞췄고, D4의 기준 커밋 서술을 바로잡았다. 3라운드(승인, 경미 2)에서 저장소 안에서 확인되는 사실을 `[미확인]`에서 빼고 D1의 수집 조건에 `intent_pending`을 더했다(`REVIEW.md` 상한 3라운드로 종료). 2026-12-08 개정이 바꾼 것: §4.1의 문맥 효율 지표, §4.5의 재개 조건 4번과 둘째 모양, P2의 재개 후보, H4의 후속 결정(AGY), 낡은 사실 정정, 새 기준 커밋에 맞춘 줄 번호. 개정 리뷰 1라운드(두 리뷰어, 차단 0)에서 다음을 고쳤다: H4 후속의 코드 서술(검사는 표지가 아니라 이름으로 분기하고, 봇 턴에서 검사가 도는 자리가 여섯이다), D1의 입력(`af-events/1`과 `af-cost/1`에 맞춤)과 문맥 급감의 정의, P2 후보의 선결 조건, 문맥 지표의 표본 관문. 같은 날 사람 결정 둘을 더 반영했다. 사람 중단 비율은 측정 불가로 낸다(§4.1). 위임 제출을 estop 시점에 묶는다(§5 H1). 개정 리뷰 2라운드(두 리뷰어, 차단 0)에서 다음을 고쳤다: AGY 거절이 두 겹이라는 사실과 다시 여는 조건(표지 전환과 AGY 집행 구현 둘 다), 문맥 급감 지표가 호스트 감지기의 신호 셋 가운데 하나만 센다는 범위, 비용 파일이 없는 run의 처리, `[미확인]`으로 남았던 사실 둘, request-id 순서 역전의 갈래 하나, §5.6 H1의 3번과 7번의 어긋남. 구현 계획의 WP-6·WP-8·WP-10·WP-11도 이 문서에 맞췄다. `REVIEW.md` 상한에 따라 개정 리뷰는 3라운드가 마지막이다.

**결정 한 줄:** 발표의 패턴은 가설 목록으로만 다룬다. 출처가 논문 측정이고 인용 수치가 출처와 일치하며 우리 데이터의 실패나 구체적 위협 경로에 대응하는 것만 후보로 올린다. 실패 표본이 run 1건이라 발표에서 온 후보는 차단 장치로 넣지 않고, 측정 장치 둘(D1, D4)만 관찰용으로 도입한다. 격차 조사에서 드러난 기존 계약 위반 하나(D5, 봇 쓰기 범위)는 발표 근거나 표본 수와 무관하게, 호스트가 집행을 확인할 수 있는 범위에서 고친다. 계약과 부딪히는 항목 다섯은 2026-12-08에 사람이 정했다. H1, H2, H3, H5는 (가), H4는 (나)이며 후속 의무를 §5.6에 적었다. 같은 날 H4의 후속으로, 읽기 전용 턴은 읽기 전용 집행을 알린 프로바이더에만 주기로 정했다. 저장소 트리의 AGY 봇 턴은 이유를 보이고 거절한다.

---

## 1. 배경과 근거의 한계

### 1.1 이 ADR이 직접 확인한 것 (2026-12-08, 읽기 전용)

| 사실 | 값 | 확인 방법 |
|---|---|---|
| 로컬 `af` run 수 | 1건. 레코드 20개: `run.created` 1, `attempt.reserved` 2(`initial`, `takeover`), `cost.call` 3(`incomplete` 2, `unobserved` 1, 모두 `kind: host`), `run.blocked` 2(`leader_status_drift`, `claim_missing`), `run.aborted` 1(사람, `via: command`), `run.done` 0, `evidence.*` 0 | `jq`로 `.git/agent-flow/runs/*/ledger.jsonl`의 `type`·payload 키 집계 |
| 제어 원장 | `start.requested` 7, `start.cancelled` 6 | `jq`로 `control.jsonl` 집계 |
| Desk DB | `sessions` 2행 모두 `af_run`·`af_task`·`af_attempt`가 `NULL`. `af_delegations` 0, `turns` 2(`completed` 1, `failed` 1), `usage_ledger` 1, `items` 4 | `sqlite3 -readonly ~/.agentflow-desk/agentflow.db` 집계 |
| `sessions.af_*` 열을 쓰는 코드 | 읽기(`af-desk-db/src/read.rs:31,86-88`)만 있고 운영 코드의 `INSERT`/`UPDATE`를 찾지 못했다. 워커를 `af scope exec`로 붙이는 호출은 첫 판 때 `af-desk-server/src`에 없었고 지금은 있다: 호출기 `af_cli/cli.rs:2017-2039,2068-2076`, 붙이기 루프 `af_cli/attach.rs:1643-1663`(커밋 `e2b221721`, `bd650630e`). 그 루프는 `sessions` 표를 읽거나 쓰지 않는다. 열을 채울 경로가 없다는 결론은 그대로다 | `rg 'af_run\b'`(`sessions`의 `af_run`을 갱신하는 문장은 시험 코드에만 있다(예: `af-desk-db/src/limit_resume.rs:869`, `af-desk-db/src/session_tool_approvals_tests.rs:210`)), `rg 'sessions\|af_run\|afRun\|af_attempt' af_cli/attach.rs` 0건 |
| 위임 완료 판정 | `status --board --run <id>`만 부른다(`--project` 없음). `desired == "done"`을 보고, 계약에 없는 필드 `run_done_event_sha256`을 board·summary 응답에서 찾는다. 없으면 `missing_run_done_event_sha256`으로 실패 처리한다. `--watch --events` 호출, `.summary.verify` 확인, 변조 판정, `bot_approvals` 소비는 이 파일에 없다 | `af_cli/delegation.rs:359,356-357,455-462,1331-1336,1416-1421,1480-1508`, `rg '"--watch"\|"--project"\|bot_approvals\|"verify"'` 0건 |
| 위임 제출 인자 | `--origin` 값은 `bot:af_delegate_<uuid>` 하나이고 `step_id`는 `af_delegate_<uuid>`다. 룸·대화 id는 영수증 필드로만 간다. `af start`에 `--host <id>`가 붙고, 호스트 id를 얻지 못하면 `host_id_unavailable`로 실패 처리한다. `request_id`는 UUIDv4다. 첫 판이 적은 `room:<id>:card:<id>`, `bot:<id>:conv:<id>`, `af_delegate:<uuid>`는 옛 기준 커밋의 값이다 | `delegation.rs:166-174,176-200,690-692,710-717,852-868`, `af_cli/cli.rs:849-859`, `af-desk-db/src/write.rs:95-97` |
| 봇 쓰기 범위 | 봇 턴이 저장소를 cwd로 받는 경우가 둘이다: 프로젝트에 바인딩된 1:1 봇, 그리고 쓰기 가능한 세션에서 `@봇`으로 넘겨받은 턴(미바인딩 봇 포함). `BotWorkspaceWrite`의 허용 규칙은 cwd 아래 전부이고 `.git`·`.agent-flow` 제외가 없다. Codex 매핑은 `sandbox_mode="workspace-write"` 등 세 설정만 넘기고 경로 규칙이 없다 | `bot_chat_runner.rs:4861-4885`, `session_runner.rs:5518-5525`, `providers/mod.rs:862-867,870-889`, `providers/claude.rs:1101-1109`, `providers/codex.rs:264-271`, `agy_acp.rs:959-969`, `rg '\.agent-flow\|\.git/'` 0건(`providers/`, `agy_acp.rs`) |
| AGY의 읽기 전용(2026-12-08 개정에서 더함) | AGY에 읽기 전용이나 무인 권한의 턴을 주면 `capability_unavailable`로 거절한다. 검사는 프로바이더 이름으로 분기한다. 기능 표지 `providers.agy_read_only`는 `disabled`로 고정된 행이고 검사가 그 상태를 읽지 않는다 | `providers/mod.rs:116-151`(분기는 `:145-148`), `capability/misc.rs:136-140`, `af-protocol/src/capabilities.rs:74`, 커밋 `705a84d21` |
| 원장 위치 | run 원장은 프로젝트의 `.git/agent-flow/runs/<run>/ledger.jsonl`이다 | `ls` |
| 리뷰 게이트 연결 | `GateMode`는 정의(`af-review-gate/src/policy.rs:65-69,105`)뿐이고 읽는 코드가 없다. `tools`, `.github`, `.agent-flow`에서 `af-review-gate` 참조 0건. 지표 입력(`MetricsInput`, `UnitMetricsRecord`)은 모르는 필드를 거절하고 리뷰어 쌍을 받는 칸이 없다 | `rg`, `af-review-gate/src/metrics.rs:96-101,275-283` |
| verify 게이트 | `.agent-flow/profiles/generic.yaml:15`가 `gates: []`이고 `generic.local.yaml`은 없다. kit 기능 표지는 `afdesk/1`–`afdesk/5`다 | 파일 열람, `.git/agent-flow/kit/kit.json:39-45` |
| 평가 자료의 형식 | 스킬 벤치마크 사례는 `trigger_positive`·`content_assertion`·`trace_replay`이고 정답 칸이 없다. 골든 과제도 `rubric`·`forbidden_tools`·`forbidden_patterns`뿐이다. 블라인드 팔 생성 함수는 시험에서만 불린다 | `tools/skill-eval-loop/fixtures/app-qa.benchmark.json:5-50`, `tools/eval-golden/tasks.json:5-28`, `rg materialize_blind_workspaces` |

2026-12-08 개정에서 이 표의 코드 근거를 `origin/main@aa8a52f4d`에서 다시 확인하고 줄 번호를 옮겼다. 사실이 바뀐 줄은 둘이다(워커를 붙이는 호출, 위임 제출 인자). 사용자 홈과 `.git/agent-flow`에서 읽은 값(위 세 줄, 원장 위치, `kit.json`)은 다시 읽지 않았다. `generic.yaml:15`는 다시 확인했다.

### 1.2 1단계 근거에서 그대로 받은 것

- 출처 41개의 수치 대조(A 표), 리뷰어 격리·샌드박스 누출 경로(B §2.1, §2.2), 실패 분류 29행(C)은 다시 계산하지 않았다. C 행 16–22, 26은 리뷰 게이트 노트의 E6–E40을 인용한 2차 자료이고 그 노트도 재계산되지 않았다.
- 실패 분류의 분포(긴 작업 5, 조기 포기 0, 숨은 규칙 2, 미검증 9, 기타 13)는 통계가 아니다. 런타임에서 온 것은 run 1건과 시작 거부 6건, 실패 turn 1건이고 나머지는 수정 커밋 제목과 문서에서 읽은 판독이다. "조기 포기 0"은 부재의 증거가 아니다.

### 1.3 이 한계가 설계에 주는 제약

1. **원장으로 세는 지표의 기준값은 대부분 "측정 불가"다.** 끝난 run이 1건(`run.aborted`)이고 `run.done`이 0건이라 성공과 실패를 같은 키로 비교할 표본이 없다.
2. **반영 경로의 대부분이 `af` 밖이다.** 리뷰 게이트 노트 E4는 반영 단위 571개 중 직접 커밋 300, 로컬 병합 172(v2 분류), PR 99로 센다(1단계 인용). 원장 기반 측정은 `af` run만 덮는다.
3. 그래서 발표에서 온 도입 항목(D1, D4)은 판정에 영향을 주지 않는 관찰 장치다. 차단으로 올리는 조건은 §6의 표본 관문을 따른다. D5는 발표가 아니라 계약에서 온 항목이라 표본 관문을 타지 않는다.

---

## 2. 승격 규칙

발표 항목은 아래 두 조건을 **모두** 채울 때만 도입 후보가 된다.

1. **근거 등급**: 1단계 등급이 "논문 측정"이고, 발표가 인용한 수치가 출처 본문과 일치한다. 기업 자체 보고, 제3자 리더보드, 발표자 의견, 수치를 출처에서 찾지 못한 항목은 여기서 탈락한다.
2. **우리 데이터 대응**: C 표의 실패 행 또는 B 절의 구체적 위협 경로(`path:line`이 있는 것)에 대응한다.

**규칙 1의 예외는 측정 장치 하나(D1)다.** 발표의 권고 "출력을 전부 남기고 결과를 그 옆에 적는다"는 발표자 의견이라 규칙 1을 채우지 못한다. 예외를 주는 조건은 셋이고 모두 채워야 한다: (i) 판정과 상태를 바꾸지 않는다, (ii) 새로 저장하는 것이 없고 계약을 고치지 않는다, (iii) 지워도 어떤 동작도 바뀌지 않는다. D1은 셋을 채운다. 같은 권고에서 나온 P8(원문 보존 연장)과 R6(원장에 새 레코드)은 (ii)를 채우지 못해 예외를 받지 못한다. 예외의 근거는 발표가 아니라 C §4의 내부 발견(끝 상태를 run 단위로 반복 계산할 도구가 없다)이다. D1의 스레드 단위 문맥 효율 지표는 구현 계획의 추천안을 사람이 일괄 승인해 더했다(2026-12-08). 이 부분도 조건 셋을 채운다. 이미 나가고 있는 사용량 CSV를 읽기만 한다. 다만 C §4는 run 단위 집계를 말하므로 이 지표의 근거가 아니다. 근거는 그 승인과, 지표에 쓰는 값이 사용량 CSV의 열로 이미 있다는 사실이다(`af-desk-db/src/read.rs:1852`). 사용량 쪽이 이미 내는 문맥 지표는 캐시 적중 비율 하나다. 공식은 §4.1과 같다. 묶는 단위는 보고서 합계, 세션, 프로젝트이고 스레드가 아니다(`af-desk-db/src/read.rs:2895-2907`, 부르는 자리 `:1625,2000,2067,2916,3300`). 웹 사용량 화면이 그 값을 보인다(`app/apps/web/src/components/usage/totals.tsx:86`, `session-cost.tsx:104`). 스레드 단위로 묶는 곳은 서버 쪽에서 찾지 못했다. 급감 판정 함수는 호스트의 컴팩션 감지에만 쓰이고 사용량 집계에는 쓰이지 않는다(`af-desk-server/src/work_items.rs:583,589`).

**자기 기준으로 다시 본 결과.** 1라운드 리뷰 뒤 도입 항목을 이 규칙에 다시 대 보았다.

| 항목 | 규칙 1 | 규칙 2 | 결론 |
|---|---|---|---|
| D2(리뷰 독립성 관측) | 94%·10개 모델만 일치한다. 발표가 든 행동("전체 로그 전송 중단", "무조건 승인")은 초록에서 확인하지 못했다(1단계 §6) | B §2.1 경로는 있다. C 행 16–18은 단일 봇 리뷰라 두 리뷰어의 상호 승인 자료가 아니다 | 규칙은 좁게 채우지만 지표를 받을 입력과 수집기가 없다. **보류로 내린다**(§4.4) |
| D3(평가 카나리) | `A-#15`는 수치가 일치하나 git 이력 경로는 `[미확인]`이다. `A-#16`은 단독 저자의 자사 루프 보고라 "기업 자체 보고 탈락"에 가깝다 | 이 저장소의 평가 자료에는 카나리를 심을 정답 칸이 없다(§1.1) | **보류로 내린다**(§4.4) |
| D4(관찰 게이트) | `A-#28`, `A-#29` 수치 일치 | C 행 20, 24 | 유지. 다만 D4는 논문의 기제(규칙을 재현하기 전에는 행동을 막음)를 옮긴 것이 아니라 위반 빈도를 세는 장치다(§4.2) |

논문 수치는 다른 과제에서 잰 값이다. 우리 저장소에서 같은 크기의 효과가 난다고 가정하지 않으며, 대응 관계는 전부 `[추정]`이다.

---

## 3. 도입 · 보류 · 거부 표

| 번호 | 항목 | 근거 등급과 수치 대조 | 우리 데이터 대응 | 판정 | 이유 |
|---|---|---|---|---|---|
| D1 | run 결과 집계기와 끝 상태 분류, 스레드 단위 문맥 효율 지표(파일 입출력) | 발표자 의견. 규칙 1 미충족 | C §4, §1.1. 문맥 지표는 사용량 CSV의 열(`af-desk-db/src/read.rs:1852`) | **도입(규칙 1 예외)** | §2의 예외 조건 셋을 채운다. 문맥 지표는 구현 계획의 추천안을 사람이 일괄 승인해 더했다(2026-12-08) |
| D4 | ADR diff 린트를 verify 게이트 `observe`로 등록 | `A-#28` 18/70·69/70 일치(단일 모델), `A-#29` 61.1→93.3 일치 | C 행 20, 24, `generic.yaml:15` | **도입(`observe`, 선결 확인 둘)** | `CONTRACTS.md` §22 범위 안. 등록은 사람이 한다 |
| D5 | 봇 쓰기에서 `.git`·`.agent-flow` 제외(호스트가 판정하는 경로) | 발표 근거 아님. 계약 준수 | `CONTRACTS.md:1351,1407` 대 §1.1의 봇 쓰기 범위. B §2.2 | **도입(차단, 표본 관문 예외)** | 기존 계약이 이미 요구한다. 원장이 `.git` 아래에 있다. Claude·Codex 쪽은 H5 |
| H1 | 코딩 위임의 제출·완료 검증 전체 | `A-#16`(단독 저자) — 근거는 계약이다 | `CONTRACTS.md:73,1362-1372` 대 `delegation.rs` | **사람 결정: (가), 2026-12-08** | 계약대로 구현한다. 모델이 코드보다 먼저다(§5.6) |
| H2 | 원장·호출 로그 쪽 결합 키 | 발표자 의견 | §1.1의 `kind: host` run | **사람 결정: (가), 2026-12-08** | 바꾸지 않는다. D1이 Desk 밖 워커 비율을 센다(§5.6) |
| H3 | 집계 결과를 Desk 쪽 DB에 보관 | — | C §4 | **사람 결정: (가), 2026-12-08** | 보관하지 않는다. 집계기는 파일로만 낸다(§5.6) |
| H4 | 봇이 `af` 관리 저장소의 작업 트리에 쓰는 것 자체 | 발표 근거 아님 | `CONTRACTS.md:1351` 대 ADR-0024 §2.2·§2.3 | **사람 결정: (나), 2026-12-08** | 계약을 유지하고 저장소 트리의 봇 턴에 쓰기를 주지 않는다. 저장소 변경은 `af` 위임으로만 한다. 같은 날의 후속 결정으로 읽기 전용 턴은 읽기 전용 집행을 알린 프로바이더에만 준다. AGY의 저장소 트리 턴은 이유를 보이고 거절한다(§5 H4) |
| H5 | 집행을 시험할 수 없는 프로바이더(Claude·Codex)의 저장소 쓰기 | 발표 근거 아님 | `CONTRACTS.md:1407`, `IMPLEMENTER-GUIDE.md:59` 대 ADR-0024 §2.4 | **사람 결정: (가), 2026-12-08** | 닫는다. ADR-0024 §2.4 개정은 별도 변경이다(§5.6) |
| D2→P1 | 리뷰 독립성 관측과 강제(교차 프로바이더, 1라운드 격리) | `A-#20` 94%·10개 일치, 세부 행동 미확인 | B §2.1 | 보류(1라운드에서 강등) | 입력·수집기·보관이 없다. 재개 조건은 §4.4 |
| D3→P12 | 평가 누출 카나리와 팔 격리 검사 | `A-#15` 일치(경로 일부 미확인), `A-#16` 단독 저자 | 정답 칸 없음(§1.1) | 보류(1라운드에서 강등) | 현재 평가 형식에 붙일 자리가 없다. 재개 조건은 §4.4 |
| P13 | Desk 세션을 (run, attempt)에 결속 | 발표자 의견 | `sessions.af_*` 0/2 | 보류(D1에서 분리) | 워커를 붙이는 루프는 들어왔으나 `sessions.af_*`를 채우는 경로가 없다(§1.1). 재개 조건은 §4.4 |
| P2 | 압축 개선(학습된 문맥 관리, 도구 응답 삭제 캐시 정책, 잦은 압축) | `A-#4`, `A-#5`, `A-#6` 일치 | C 행 8–12(모두 이미 수정 커밋이 있음) | 보류 | `A-#4`는 학습, `A-#5`는 서빙 엔진 제어, `A-#6`은 오픈 가중치 한정. ADR-0022 `R1-B`·`R1-C` 재개 조건 유지. 2026-12-08 개정에서 `R1-B`의 구체안인 재개 후보 하나를 §4.4에 적었다(호스트가 CLI 컴팩션을 거는 때를 정함). 구현 조각이 아니다. 2026-12-23 소유자 승인으로 유휴 시점의 호스트 재시드만 예외로 진행한다(ADR-0022 §6). 이 행의 보류는 그대로다 |
| P3 | 긴 입력에서의 감시 누락 대응 | `A-#1` 2–30배 일치. 과제는 위험 행동 분류기 | 직접 대응 없음. 대형 diff는 리뷰 게이트 노트 `B3`가 다룸 | 보류 | 90K 재시드는 agy 1:1 봇(ADR-0015 `C1`)과 PM·오케스트레이터 세션(`session_runner.rs:80,1373`)에만 걸린다. 쓰기 코딩 세션의 자동 재시드는 ADR-0022 `R1-C`로 보류 중이다(`:136`). 긴 코딩 세션은 지금 열려 있는 구간이고, 그 구간의 감시 누락을 잰 우리 자료가 없다 |
| P4 | 코드를 도구 인터페이스로 | `A-#9` 11/14 일치(단일 벤치마크), `A-#10` 26→41.5 일치 | 대응 실패 0행 | 보류 | ADR-0016 실험 경계 유지 |
| P5 | 오케스트레이터 + 새 워커 팬아웃 확대 | `A-#17` 일치. `A-#18`은 "100 서브에이전트" 못찾음. `A-#21`은 기업 보고 | 대응 실패 0행. 우리 측정값 없음 | 보류 | `FOLD`/`KEEP_SUBAGENT` 골든셋 결과와 작업 유형별 표본이 생기면 재개 |
| P6 | 스킬 대량 주입 | `A-#11` 31.11→72.89 일치 | 대응 실패 0행 | 보류 | ADR-0023 §2.5는 선제 스킬 덤프를 줄이는 방향이다. 반대 방향의 근거가 우리 데이터에 없다 |
| P7 | 조기 포기 대응 | `A-#2` 기업 보고, `A-#27` 제3자 리더보드 | 관측 0건(부재 증거 아님) | 보류 | 등급 미달. 워커 실행 흔적이 결과에 이어진 뒤(P13) 재판단 |
| P8 | 원문 trace 보존 연장과 모델을 쓴 trace 분석 | 발표자 의견 | `events`는 7일·10,000행 밖을 지운다(`server-rs/crates/af-desk-db-base/src/storage_maintenance.rs:25-26,1850`) | 보류 | §2 예외 조건 (ii) 미충족. 유료 호출과 ADR-0015 §2.3.5(원문 미저장)에 걸린다 |
| P9 | 운영 봇·워커의 웹 도구와 git 이력 **읽기** 차단 | `A-#15`, `A-#16`은 평가 점수 부풀림을 잰 것 | B §2.2. 운영 실패 행 없음 | 보류 | 웹 도구는 제품 기능이다(ADR-0024 §2.4). 워커 차단을 넓히려면 `CONTRACTS.md:484-492` 개정이 필요하다. **쓰기** 쪽은 D5·H4로 옮겼다 |
| P10 | 실행 중 하네스 자기 수정 | `A-#3`은 인용 수치 없음, `A-#12` 못찾음 | 대응 실패 0행 | 보류 | `CONTRACTS.md:44`가 `staged` 이상 승격을 M7 러너 격리 전까지 닫는다. 현행 `proposed` 상한(ADR-0014 §3.4) 유지 |
| P11 | 장시간 과제 완수율 | `A-#25` 일치(요약 방식 차이 1건) | — | 보류 | 패턴이 아니라 능력 관측이다. 설계 입력으로 쓸 것이 없다 |
| R1 | 가중치 학습 계열 | `A-#39` 단일 시드, `A-#34`·`A-#37`·`A-#40`·`A-#41` 자체 보고, `A-#35`·`A-#36` 학습 전제 | 학습 경로 없음(B §1.2 L0) | 거부 | Desk는 모델을 학습하지 않는다 |
| R2→P14 | 문맥 외부화 재귀 호출 | `A-#7`은 동료 심사 논문의 측정이고 초록 수치(26%·130%·13%)를 직접 확인했다. 발표가 인용한 `A-#8`의 0→0.9·0.56은 여전히 못찾음 | 한 번에 넣을 수 없는 입력으로 생긴 실패 0행. Desk에 끼울 모델 호출 자리가 없다 | 보류(거부에서 재평가) | 근거 등급은 채워졌고 규칙 2와 저장소 제약이 남는다. 재개 조건은 §4.5 |
| R3 | 대량 시도·선별형 자동 연구 | `A-#22` "9일" 불일치(본문 8.7일), `A-#23` 개인 보고 | — | 거부 | ADR-0017 `D5`가 상한 없는 자동 루프를 이미 기각했다 |
| R4 | 메모리 정제(백그라운드 재정리) | `A-#32` 기업 보고, 귀속 차이 | 대응 실패 0행 | 거부 | 등급 미달. 같은 출처에 손해 사례가 있다(1단계 인용) |
| R5 | 한 단계 되감기 동사 | 발표자 의견("150회"의 출처 미확인) | 원장은 추가 전용 | 거부 | 새 동사는 `CONTRACTS.md` §3·§16과 `abort_model`을 고쳐야 하는데 근거가 없다 |
| R6 | 원장에 프롬프트·도구 결과 레코드 추가 | 발표자 의견 | C §4 | 거부 | §2 예외 조건 (ii) 미충족. 새 레코드는 옛 판의 `af`가 읽지 못한다(`CONTRACTS.md:81-86`). 원문 저장은 ADR-0015 §2.3.5와 부딪힌다 |
| R7 | 출처와 어긋난 수치를 근거로 쓰는 것 | "5억 토큰 낭비", 원격 노동 지표 41.3%의 측정 주체, 62.7%(같은 글의 99.9% 누락) | — | 거부 | A §4의 불일치 목록 전부를 도입 근거에서 뺀다 |

---

## 4. 도입 후보 상세

### 4.1 D1 — run 결과 집계기와 끝 상태 분류

**무엇을 하는가.** `af-desk-tools`에 입출력이 파일뿐인 집계 명령 하나를 둔다. 집계기는 `af`를 실행하지 않고 `ledger.jsonl`과 Desk DB를 열지 않고 서버를 부르지 않는다(`IMPLEMENTER-GUIDE.md:56,63`, `CONTRACTS.md:1350`). 입력은 사람이 터미널에서 낸 `af` 읽기 출력 넷이다. 문맥 효율 지표에는 사람이 저장한 사용량 CSV 하나가 더 든다. run 단위 명령에는 `--project <id>`를 붙여 어느 디렉터리에서 떠도 같은 바이트가 나오게 한다(`CONTRACTS.md:1300`).

입력 표의 이벤트 줄과 비용 줄은 사람 결정으로 다시 썼다(2026-12-08, 구현 조각 WP-8의 리뷰 뒤 세 안 가운데 고름). 첫 개정문까지 이 표는 이벤트에서 `run.aborted`의 `cause`·`via`, `run.blocked.reason`, `attempt.reserved.cause`, `cost.call.kind`를 읽는다고 적었다. 읽을 수 없는 값이다. `--watch --events`가 내는 것은 원장 레코드가 아니라 `af-events/1` 줄이고, 그 속성은 id·열거값·seq의 닫힌 집합이라 payload의 값이 없다(`af:crates/af-cli/src/events.rs:8,82-130`). 그 결정은 `run.aborted`를 적은 행위자의 종류를 사람 중단의 대리값으로 쓰기로 했었다. 그 대리값이 성립하지 않아 같은 날 다시 정했다(아래의 "사람 중단 비율은 측정 불가다").

| 입력 | 쓰는 값 | 주의 |
|---|---|---|
| `af status --all --board` | `projects[].board` 아래의 `runs[]`(run·`desired`·`card_state`), `requests[]`(`state`·`refused`), `prs[]`(`run`·`merged`) | 받는 모양은 `--all`의 것 하나다(`CONTRACTS.md:1031`, 안쪽 객체는 `:249-263`). `requests[]`는 genesis가 없는 요청이다(`:260-261`, `:1140`). run 분모에 넣지 않고 따로 센다. `pr.opened`·`pr.merged`는 제어 원장의 레코드라(`:104-111`) run 이벤트에 나오지 않는다. 병합 여부는 `prs[].merged`로 읽는다(`:262`) |
| `af status --project <id> --run <run> --summary` | `.summary.observed[]`의 `gate`·`outcome`(`CONTRACTS.md:1245`, `af:crates/af-cli/src/summary.rs:178-187`), `.summary.verify` | 끝 상태 run에만. D4가 등록된 뒤에야 `observed[]`에 값이 있다 |
| `af status --project <id> --run <run> --watch --events` | 줄마다 둘만 읽는다: `name`(레코드 종류), `attributes["agent_flow.seq"]`. `name`으로 `run.aborted`·`run.done`·`evidence.review` 줄이 있는지를 본다. 행위자 종류(`attributes["agent_flow.actor.kind"]`)는 읽지 않는다(아래) | 출력은 `af-events/1`이다(`af:crates/af-cli/src/events.rs:17,122-130`). **끝 상태이고 `intent_pending`이 `false`인 run에만 부른다.** 끝 상태는 `desired`가 `aborted` 또는 `done`이다(`CONTRACTS.md:197,1022`). `:789`는 종결된 run만 밀린 이벤트를 내고 바로 종료 코드 0으로 끝난다고 정한다. 중단 표지만 있고 원장 기록을 기다리는 run은 `desired`가 이미 `aborted`지만(`:131`) 원장에 끝 레코드가 없다(`:138`의 `intent_pending`, `card_state`는 `ABORTING`, `:760`). 읽기 명령은 승격하지 않으므로 이런 run에서는 watch가 끝나지 않는다. `intent_pending`은 board의 `runs[]`에 있다(`:250,1173`). 1,000건 상한에 걸리면 `--after-seq`로 이어 받는다(`:789,1365`). 집계기는 run마다 seq가 끊김 없이 이어지는지 확인한다 |
| `af cost --run <run>`(`--project <id>`를 함께 준다) | `calls[].kind`. 값은 `worker`, `reviewer`, `router`, `host` 가운데 하나다 | 형식은 `af-cost/1`이다(`CONTRACTS.md:726`, `af:crates/af-cli/src/cost.rs:479-480`, 값의 집합은 `af:crates/af-core/src/record.rs:2257-2262`). Desk 밖 워커 비율에만 쓴다. 끝 상태 run에만 부른다. 끝 상태 run인데 이 파일이 없으면 분류는 그대로 두고 Desk 밖 워커 비율에서만 뺀다(아래 성공 지표). 파일은 있는데 run id가 키의 run과 다르거나 `calls[]`의 줄에 `kind`가 없으면 분류 2다 |
| 사용량 CSV. 사람이 `GET /api/usage/export.csv`의 응답을 파일로 저장한다(2026-12-08 개정에서 더함) | `threadId`, `inputTokens`, `cacheReadTokens`, `cacheWriteTokens`, `turnKind`, `lastContextTokens`, `peakContextTokens`, `prefixSha256`, `idleGapMs`, `ts` | 문맥 효율 지표에만 쓴다. 라우트는 `af-desk-server/src/features/read_api/usage.rs:67-104`, 머리줄은 `af-desk-db/src/read.rs:1852`다. 머리줄이 기대와 다르면 그 표를 "입력 불완전"으로 내고 종료 코드를 0이 아니게 한다. 저장할 때 `from`과 `to`를 명시한다(아래). CSV에는 run id가 없다 |

**분류.** 한 run은 위에서부터 처음 맞는 한 줄에만 든다. 보고 전용이며 어떤 판정도 읽지 않는다. `card_state`는 코어가 낸 값을 그대로 옮겨 적기만 한다(`CONTRACTS.md:752-770`).

| 순서 | 분류 | 조건 | 발표의 실패 유형 |
|---|---|---|---|
| 1 | 진행 중 | `desired`가 `aborted`도 `done`도 아니거나, `intent_pending`이 `true`다(중단 대기). board의 `card_state`별로 나눠 적는다(`ABORTING`, `BLOCKED`, `NEEDS_YOU`, `PAUSED`, `WORKING`, `IDLE` 등) | — (분모에서 뺌) |
| 2 | 입력 불완전 | 끝 상태 run인데 이벤트 파일이 없거나 seq가 이어지지 않음. 비용 파일이 깨진 run도 여기에 든다(run id가 다르거나 `kind`가 없음). 비용 파일이 아예 없는 run은 여기에 들지 않는다 | — (분모에서 빼고 따로 셈) |
| 3 | 중단 | `desired == aborted`. 사람 중단과 보류 중단으로는 나누지 않는다. 이 입력으로 가를 수 없다(아래). 세부 줄은 하나만 둔다. 이벤트에 `run.aborted` 줄이 없으면 "중단(레코드 없음)"으로 따로 적는다. 원장이 손상돼 `aborted.json`만 남은 run은 `run.aborted` 레코드 없이도 `desired`가 `aborted`다(`CONTRACTS.md:129,135,520`). 그런 run은 이벤트 파일이 온전하면 이 세부 줄에, 아니면 분류 2에 든다 | 가르지 못한다. 사람 중단은 실패 유형이 아니고 보류 중단은 기타인데, 이 분류는 둘을 합쳐 센다 |
| 4 | 규칙 위반 잔존 | `desired == done`이고 `.summary.observed[]`에 `outcome`이 `fail`인 게이트가 하나라도 있음 | 숨은 규칙 |
| 5 | 미검증 병합 | `desired == done`, `prs[]`에 그 run의 `merged: true`, 이벤트에 `name`이 `evidence.review`인 줄이 없음 | 미검증 |
| 6 | 완료 | `desired == done` | — |

끝 상태 run은 3–6 가운데 하나에 반드시 든다(`desired`가 `aborted`면 3, `done`이면 4–6). 이전 판은 사람의 `authorized_by`가 있는 `run.aborted`만 중단으로 받아, 보류 승격으로 끝난 run이 "진행 중"으로 떨어져 분모에서 빠졌다. `pr.merged`는 병합된 head가 `run.done`의 sha일 때만 적힌다(`CONTRACTS.md:1052-1053`). 그래서 `prs[]`에 `merged: true`인 run은 계약상 `desired == done`이다(`:130`). 집계기는 이것을 가정하지 않고, 어긋난 run이 나오면 분류 1에 두고 따로 센다. 이전 판이 속성으로 함께 내겠다고 한 `run.blocked.reason`과 `attempt.reserved.cause`의 분포는 내지 않는다. `af-events/1`에 그 값이 없다.

**사람 중단 비율은 측정 불가다(사람 결정, 2026-12-08, WP-8 2라운드 리뷰 뒤).** 계약이 사람 중단과 보류 중단을 가르는 값은 `run.aborted`의 `cause`다(`user`와 `hold`, `CONTRACTS.md:84,93,1075`). `af-events/1`은 그 값을 내지 않는다. 같은 날의 앞선 결정은 `run.aborted`를 적은 행위자의 종류(`attributes["agent_flow.actor.kind"]`)를 대리값으로 쓰기로 했다. 그 대리값은 성립하지 않는다. `af`는 `run.aborted`를 늘 행위자 종류 `controller`로 적는다. 명령으로 중단할 때도(`af:crates/af-cli/src/lifecycle.rs:4179-4200`, 행위자는 `:4186`), 중단 표지를 승격할 때도(`af:crates/af-cli/src/scope.rs:3449-3469`, 행위자는 `:3455`) 같다. `af` 저장소의 운영 코드에서 `run.aborted` 레코드를 만드는 자리는 이 둘만 찾았다. 사람과 보류의 구분은 payload의 `cause`와 `authorized_by`에만 있고, `af-events/1`은 payload를 내지 않는다. 그래서 대리값으로 세면 사람 중단이 늘 0으로 나온다. 결정은 둘이다. 보고서는 사람 중단 비율을 `-`(측정 불가)로 낸다. 분류 3을 사람과 그 밖으로 나누지 않는다. 다시 여는 조건: `af-events/1`이 `cause`를 열거값으로 내게 되면 분류 3을 `cause`로 나누고 비율을 낸다. Desk가 원장을 읽어 메우지 않는다.

"긴 작업"과 "조기 포기"는 `af` 읽기 출력만으로 셀 수 없다. 첫 판은 `cost.call.status == incomplete`를 긴 작업의 대리값으로 썼지만 뺐다. 그 값은 호출이 끝나지 않았다는 것만 말하고, 로컬 run에서는 사람 중단과 겹친다(§1.1). 두 유형은 워커 실행 흔적이 결과에 이어진 뒤(P13) 정의한다.

**문맥 효율 지표(2026-12-08 개정에서 더함. 구현 계획의 추천안을 사람이 일괄 승인, 2026-12-08).** run 분류와 따로 스레드 단위 표 하나를 낸다. 입력은 위 표의 사용량 CSV이고 단위는 CSV의 `threadId` 하나다. 내보내기는 줄을 `ts` 오름차순으로 낸다(`af-desk-db/src/read.rs:1819`). 집계기는 CSV에 나온 순서를 그대로 쓰고, 같은 `threadId`의 줄만 모아 이웃을 잡는다. 보고 전용이며 어떤 판정도 읽지 않는다. 서버 DB에 표나 열을 더하지 않는다(H3 (가)).

| 지표 | 정의(CSV 열) |
|---|---|
| 턴당 입력 토큰 | `inputTokens + cacheReadTokens + cacheWriteTokens`의 중앙값과 90분위. 보간하지 않는 순위법으로 낸다. 값 n개를 오름차순으로 놓고 ⌈p×n⌉번째 값을 고른다(1부터 세고, p는 0.5와 0.9) |
| 캐시 적중 비율 | `cacheReadTokens`의 합 ÷ 위 세 열의 합. 분모가 0이면 값 없음으로 낸다 |
| 컴팩션 횟수 | `turnKind`가 `compaction`인 줄의 수. 기본값은 `normal`이다(`af-desk-db-usage/src/write_usage.rs:620-621`). 지금은 0으로 나올 것이다(아래) |
| 문맥 급감 횟수 | `lastContextTokens`가 0인 줄은 미측정으로 보고 뺀다. 남은 줄에서 이웃한 두 값을 앞과 뒤라 할 때, 앞이 10,000 이상이고 뒤 × 100 ≤ 앞 × 65이면 급감 하나다. 문턱은 호스트가 CLI 자동 컴팩션을 알아챌 때 쓰는 함수와 같다(`af-desk-server/src/work_items.rs:37,39,356-361`, 시험 `:1640`, ADR-0022 `docs/adr/0022-context-compaction-multisession-and-efficiency-gates.md:122`). 같은 것은 문턱뿐이고 호스트의 감지 전체와 같지는 않다(표 아래 문단). 남은 줄이 없는 스레드는 "문맥 미측정"으로 따로 세고 급감을 내지 않는다 |
| 프리픽스 교체 횟수 | `prefixSha256`이 빈 줄을 뺀 뒤, 이웃한 두 줄에서 값이 바뀐 횟수 |
| 문맥 정점 | `peakContextTokens`의 최댓값. 모든 줄이 비어 있으면 값 없음으로 낸다 |
| 유휴 뒤 캐시 재기록 | `idleGapMs`가 있는 줄을 유휴 간격에 따라 세 구간으로 나누고 구간별 `cacheWriteTokens`의 합을 낸다. 구간은 5분 미만, 5분 이상 1시간 미만, 1시간 이상이다(경계는 300,000ms와 3,600,000ms). CSV가 캐시 쓰기를 5분용과 1시간용으로 나눠 적는 것(`cacheWrite5mTokens`, `cacheWrite1hTokens`)에 맞춘 경계다. 캐시가 식은 뒤 다시 쓰는 비용을 본다 |

재시드를 직접 세는 열은 CSV에 없다. 그래서 "재시드 횟수"를 따로 내지 않고 문맥 급감 횟수와 프리픽스 교체 횟수로 대신 본다. 사용량 CSV에는 run id가 없고 H2 (가)라 결합 키를 더하지 않으므로, 이 표는 run별이 아니라 스레드별로 따로 낸다.

문맥 급감 횟수가 호스트의 컴팩션 감지와 같은 범위는 좁다. 호스트는 신호 셋을 차례로 본다: `compact_boundary`, 직전 턴 대비 급감, 한 턴 안의 정점 대비 급감이다(`af-desk-server/src/work_items.rs:579-591`). 이 지표는 둘째 하나만 센다. 그래서 여러 단계를 도는 긴 턴 안에서 일어난 컴팩션과 `compact_boundary`로만 드러난 컴팩션은 이 수에 들지 않는다. 0을 다루는 법도 다르다. 호스트의 함수는 넘겨받은 직전 값이 10,000보다 작으면(0 포함) 급감으로 보지 않는다(`:356-361`). 이 지표는 0인 줄을 건너뛰고 그 앞의 측정된 값과 견준다. `[후속]` 후보: 같은 줄의 `peakContextTokens`와 `lastContextTokens`를 같은 문턱으로 견준 "턴 안 급감 횟수"를 둘째 열로 더한다. 두 값이 줄마다 CSV에 있어 새 입력은 필요 없다. 첫 판에는 넣지 않는다. 승인된 집계기(구현 계획 WP-8)는 이웃 줄 급감만 센다.

미측정이 0으로 적힌다. 값을 받지 못한 턴은 `lastContextTokens`가 0으로 저장되고(`af-desk-db-usage/src/write_usage.rs:623`) CSV에도 0으로 나간다(`af-desk-db/src/read.rs:1901`). 이 값을 채우는 곳은 Claude와 Codex의 사용량 파서 둘뿐이라(`providers/claude.rs:1609`, `providers/codex.rs:1060`) AGY 줄은 늘 0이다. ADR-0022도 Codex 5행이 전부 0이었다고 적는다(`:169`). 0을 값으로 읽으면 0으로 내려간 줄이 전부 급감으로 세진다. 그래서 위 표가 0인 줄을 뺀다.

`turnKind`에 `compaction`을 적는 운영 코드는 찾지 못했다. `af-desk-server/src`에서 이 칸을 채우는 곳은 한 군데이고 값이 `None`이라 `normal`로 적힌다(`session_runner.rs:5982`). `compaction`은 시험 자료에만 있다(`af-desk-db/tests/usage_cache_metrics.rs:181`). 호스트는 턴 안에서 컴팩션 경계를 직접 알아채지만(`providers/claude.rs:1716`, `providers/codex.rs:1116`) 그 값은 `turnKind`로 저장되지 않는다. 맞다면 지금 자료에서 컴팩션 횟수는 0으로 나오고, 컴팩션은 문맥 급감 횟수로만 보인다 `[추정]`.

내보내기 범위를 명시한다. 라우트의 기본 범위는 최근 30일이다(`features/read_api/usage.rs:218-221,239-241`). 범위를 주지 않고 저장하면 스레드의 앞부분이 잘리고, 턴 수로 거르는 판정이 범위에 따라 달라진다. 저장할 때 `from`과 `to`를 주고, 집계기는 CSV의 가장 이른 `ts`와 가장 늦은 `ts`를 보고서 머리에 적는다.

CSV는 따옴표를 처리해 읽는다. 내보내기는 쉼표·따옴표·개행이 든 칸을 따옴표로 감싸고 안의 따옴표를 겹쳐 적는다(`af-desk-db/src/read.rs:3616-3621`). 쉼표로 자르기만 해서는 읽을 수 없다. 길은 둘이다. 따옴표 처리기를 이 명령 안에 손으로 쓰면 새 의존이 없고 읽을 형식이 우리 서버가 내는 하나뿐이지만, 처리기의 시험을 우리가 진다. `csv` 크레이트를 더하면 처리기를 쓰지 않아도 되지만 의존이 하나 늘고 `Cargo.lock`이 바뀐다(지금 `server-rs/Cargo.lock`에 그 크레이트가 없다). 손으로 쓰는 쪽으로 한다.

**대안 비교.**

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| **(가) 파일만 받는 집계기(`af` 읽기 출력과 저장한 사용량 CSV) `[채택]`** | `af-desk-tools`의 새 bin 1개와 시험 자료. 새 의존 0개. JSON은 이미 있는 `serde_json`으로 읽고(`af-desk-tools/Cargo.toml:34-47`) CSV는 손으로 쓴 처리기로 읽는다 | 저장·계약·판정이 그대로다. 지워도 동작이 같다 | 실패 원인은 이벤트의 레코드 종류까지만 보인다. payload의 값(중단의 원인 포함)과 워커가 무엇을 했는지는 보지 못한다 |
| (나) Desk 세션 결속까지 함께(이전 판의 D1-b) | `af-desk-db` 쓰기 경로, 워커를 띄우는 `af-desk-server` 경로, 집계기의 SQLite 의존 | turn·토큰·오류 코드가 (run, attempt)에 이어진다 | 값을 채울 경로가 `server-rs`에 없다(§1.1). `turns`·`usage_ledger`·`items`에는 attempt 열이 없어 한 세션이 attempt 둘을 거치면 가를 수 없다. 로컬 run은 호스트 세션이 워커라 결속 대상이 아니다 |

(가)만 넣는다. (나)는 P13으로 보류한다.

**영향 범위.** `server-rs/crates/af-desk-tools`(새 bin, 시험 자료). `af` 코어, 원장 형식, Desk DB, `CONTRACTS.md`는 건드리지 않는다.

**장점(관측 근거).** 지금은 run의 끝 상태 분포를 내는 반복 가능한 명령이 없다. §1.1의 수치는 이번에 `jq`로 원장을 직접 읽어 낸 것이고, 그 방법은 구현 코드에 금지돼 있다(`CONTRACTS.md:1350`).

**단점(관측 근거).** 결함을 하나도 줄이지 않는다. 사람이 입력 넷을 떠 줘야 하고, 문맥 효율 지표까지 내려면 사용량 CSV도 떠 줘야 한다. 사람 중단과 보류 중단을 가르지 못해 사람 중단 비율을 내지 못한다. 로컬 run 1건처럼 호스트 세션이 워커인 run은 끝 상태만 보이고 그 안은 보이지 않는다(H2). 문맥 효율 지표는 run에 이어지지 않는다.

**Class.** 보고 전용 도구이고 수명은 Class B다. `af-desk-tools`는 지워도 런타임이 그대로인 크레이트다(ADR-0017 §5 제거 이음새 표, `:201`). 이전 판의 "Class A" 표기는 틀렸다. 판정·권한·원장에 닿지 않으므로 `AFDESK_B_OFF=1` 분기가 필요 없다(런타임에 연결되지 않는 오프라인 명령이다).

**Unship Trigger.** `af`가 끝 상태 분포를 읽기 동사로 직접 내놓으면 run 쪽을 지운다. 끝난 run 30건에서 한 분류가 80%를 넘는데 그 안을 더 가를 필드가 없으면 분류를 고친다. 문맥 효율 지표에는 삭제 조건이 따로 있다. 사용량 화면이나 라우트가 같은 문맥 지표를 직접 내면 문맥 쪽을 지운다. 이 조건은 지금 채워지지 않았다. 사용량 쪽이 내는 것은 보고서 합계·세션·프로젝트 단위의 캐시 적중 비율 하나다(`af-desk-db/src/read.rs:2895-2907`). 스레드 단위 표와 급감·프리픽스 교체 횟수까지 사용량 쪽이 내야 채워진다.

**모델 검사.** 필요 없다. 상태 전이, 게이트, 중단 절차를 바꾸지 않고 `af` 동사를 부르지 않는다.

**성공 지표와 기준값.** 전부 `af` 읽기 출력에서 센다. 기준값은 2026-12-08에 원장을 직접 읽어 낸 값이다.

| 지표 | 정의 | 기준값 |
|---|---|---|
| 완료 비율 | 끝 상태 run(분류 3–6) 중 분류 6 | 0/1 |
| 사람 중단 비율 | 측정 불가. 보고서에 `-`로 낸다. `af-events/1`이 `cause`를 내게 되면 "끝 상태 run 중 분류 3이고 `cause`가 `user`"로 센다 | 원장의 `cause`를 직접 읽어 센 값은 1/1이었다(`via: command`). 집계기로는 낼 수 없다 |
| Desk 밖 워커 비율 | 끝 상태 run 중 `af cost --run`의 `calls[]`가 한 건 이상이고 `kind`가 전부 `host`인 run. 분모는 비용 파일이 있고 `calls[]`가 한 건 이상인 끝 상태 run이다. 비용 파일이 없거나 `calls[]`가 빈 끝 상태 run은 0으로 세지 않는다. 그 run의 칸은 `-`이고 분모에서 빼며, 뺀 수를 비율 옆에 적는다 | 1/1(원장의 `cost.call.kind`를 직접 읽은 값. `af cost` 출력으로는 아직 세지 않음) |
| 미검증 병합 수 | 분류 5 | 0 (제어 원장에 `pr.merged` 0건) |
| 시작 거부 수 | `requests[]`에서 `refused`가 있는 요청. run 분모와 분리 | `start.cancelled` 6 / `start.requested` 7(제어 원장 직접 집계. `requests[]` 출력으로는 아직 세지 않음) |

문맥 효율 지표의 기준값은 없다. 이 개정은 사용량 CSV를 떠서 세지 않았다. 어느 값부터 낭비로 볼지는 표본을 본 뒤 사람이 정한다(§4.5의 재개 조건 4번).

### 4.2 D4 — ADR diff 린트를 verify 게이트 `observe`로 등록

**근거.** `A-#28`(arXiv 2608.12593)은 규칙을 숨기면 70개 중 18개, 알려 주면 69개를 풀었다고 보고한다(단일 모델, 게임 과제). `A-#29`(arXiv 2608.14490)는 규칙을 코드로 쓰고 관측을 전부 재현하기 전에는 행동하지 못하게 했을 때 61.1%가 93.3%가 됐다고 보고한다. **D4는 이 기제를 옮기지 않는다.** 관찰 게이트는 워커에게 결과를 돌려주지 않고 아무것도 막지 않는다. D4가 하는 일은 "`run.done` 전에 결정적 규칙 위반이 얼마나 자주 남아 있는가"를 원장에 남기는 것뿐이다. 논문의 기제에 해당하는 것은 `enforce`이고, 그것은 §6의 표본 관문 뒤에 사람이 정한다. 우리 쪽 대응: 같은 레이아웃 결함이 커밋 5개에 걸쳐 반복된 뒤에야 규칙이 됐다(C 행 24, `docs/adr/0001-coding-and-design-principles.md:73`). main push CI는 head 49개 중 36개가 red였다(C 행 20, 리뷰 게이트 노트 E36, 재측정 안 함, 실패 stage `[미확인]`). `af` run 안에서 워커가 `run.done` 전에 만나는 검사는 0개다(`generic.yaml:15`).

**무엇을 하는가.** 사람이 `.agent-flow/profiles/generic.local.yaml`에 ADR diff 린트 하나를 `mode: observe` 게이트로 등록한다. 결과는 `evidence.verify`와 `af status --run <run> --summary`의 `observed[]`에 남는다(`CONTRACTS.md:1243,1245`).

**등록 전에 풀어야 하는 것 둘.**

1. **기준 커밋.** 이전 판은 `--base "$(git merge-base HEAD <target_ref>)"`가 기준을 고정한다고 적었다. 두 가지로 틀렸다. 게이트 명령은 argv 배열이라(`CONTRACTS.md:1235-1239`) 셸 치환이 풀리지 않는다. 그리고 `af-adr-lint`는 `--base <ref>`를 받으면 안에서 `git merge-base <ref> HEAD`를 구하므로(`af-adr-lint/src/diff.rs:212-223`) 결과가 `--base <target_ref>`와 같다. 명령은 `[sh, tools/lint-diff.sh, --base, <target_ref>]`로 둔다. **이 기준은 고정이 아니다.** 대상 브랜치가 앞으로 나가기만 하면 같은 head의 merge-base는 그대로지만, 그 head가 대상에 병합된 뒤 다시 돌리면 merge-base가 head가 되어 diff가 비고 통과한다. 그래서 D4가 세는 것은 verify 시점에 원장에 적힌 결과(`evidence.verify`, `observed[]`)뿐이고, 게이트를 나중에 다시 돌린 값은 지표로 쓰지 않는다. run의 기준 커밋(`run.created.integration_base_oid`, §1.1의 원장에서 확인)을 게이트에 넘기는 수단은 §22에 없고(`CONTRACTS.md:1230-1247`) 코어 쪽은 `[미확인]`이다. **그 수단이 확인되기 전에는 이 게이트를 `enforce`로 올리지 않는다.** 등록 전에 사람이 run 하나에서 버리는 checkout이 `<target_ref>`를 풀 수 있는지 확인한다. 풀지 못하면 D4를 보류로 내린다.
2. **빌드 비용.** 관찰 게이트는 버리는 checkout에서 돈다(`CONTRACTS.md:1244`). `tools/lint-diff.sh:15`는 매번 `cargo build`를 부르고, 새 checkout에는 `target/`이 없다. `af-adr-lint`는 의존이 0개가 아니다. `proc-macro2`와 `syn`에 의존한다(`af-adr-lint/Cargo.toml`의 `[dependencies]`). 그래서 콜드 실행은 이 크레이트에 더해 두 크레이트와 그 의존을 더 짓는다. 첫 판의 "의존이 0개라 크레이트 하나만 새로 짓는다"는 옛 기준 커밋의 사실이다. `af-arch-lint`는 여기에 `serde`·`serde_json`·`sha2`까지 지어야 한다. 그래서 첫 등록은 ADR diff 린트 하나로 줄이고, 이전 판에 있던 `af-arch-lint` 등록은 뺀다. 등록 전에 사람이 새 checkout에서 콜드 실행 시간을 재고, 그 잰 값으로 `timeout_s`를 정한다. `lint-diff.sh:7-11`은 `CARGO_TARGET_DIR`을 따르지만 verify가 그 환경 변수를 게이트에 넘기는지는 `[미확인]`이다.

**대안 비교.**

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| **(가) `af` verify 게이트 `observe` `[채택]`** | 프로필 파일 1개(사람이 고침). 계약 변경 없음 | 원장에 남아 run 단위로 센다. 스택의 결과 계산에서 완전히 빠진다(`CONTRACTS.md:1243`) | `af` run만 덮는다. 표본이 run 1건이다. 위의 선결 둘이 풀려야 한다 |
| (나) 모든 반영 경로에 git pre-push 검사 | 저장소 훅 설정, 개발자·에이전트의 push 흐름 | 직접 push(E36의 red 36개 중 26개, 1단계 인용)까지 덮는다 | 원장 증거가 아니다. 훅은 건너뛸 수 있다. red의 원인 stage를 모른 채 넣으면 무엇을 막는지 알 수 없다 |

(가)를 넣는다. (나)는 E36의 실패 stage 분포를 다시 잰 뒤 따로 판단한다.

**영향 범위.** `.agent-flow/profiles/generic.local.yaml`(새 파일). `.agent-flow/**`는 리뷰 게이트의 정책 경로라 사람 검토 대상이다(`af-review-gate/src/policy.rs:49-61`). `mode` 필드는 kit에 `afdesk/4`가 있어야 읽히고(`CONTRACTS.md:1247`), 이 저장소 kit에는 있다(`.git/agent-flow/kit/kit.json:39-45`).

**장점.** 새 코드가 없다. `run.done` 전에 규칙 위반이 드러난 횟수가 원장에 남는다.

**단점.** 위반을 줄이지 않는다. 게이트 실행 시간이 run에 더해진다(측정값 `[미확인]`). `af-adr-lint`는 삭제된 파일의 내용 규칙을 건너뛴다(`af-adr-lint/src/rules.rs:31-33`). 테스트 파일 삭제는 이 게이트로 세지 못한다.

**Class.** 프로필 값의 변경이다. 게이트는 판정기(`IMPLEMENTER-GUIDE.md:69`의 J)에 속하지만 `observe` 동안에는 판정에 영향이 없다.

**Unship Trigger.** 끝난 run 30건에서 관찰 게이트 `fail`이 0건이고 같은 검사가 CI 단계와 겹치면 사람이 그 게이트를 지운다. 올리는 것(`enforce`)과 내리는 것 모두 사람이 프로필을 고쳐서 한다(`CONTRACTS.md:1246`).

**모델 검사.** 필요 없다. verify 게이트는 `gates_model`이 다루는 실행 게이트와 다른 것이다(`IMPLEMENTER-GUIDE.md:112`). 등록과 승격은 §22가 정한 프로필 값의 변경이다. §22의 실행 순서를 바꿔야 할 것 같으면 `IMPLEMENTER-GUIDE.md` §8의 설계 변경 절차를 탄다.

**성공 지표와 기준값.**

| 지표 | 정의 | 기준값 |
|---|---|---|
| 관찰 `fail` run 비율 | 끝난 run 중 `observed[]`에 `fail`이 한 번이라도 있는 run | 측정 불가. 게이트 0개, `evidence.verify` 0건 |
| `run.done` 시점 잔존 위반 | D1의 분류 4 | 측정 불가. `run.done` 0건 |

### 4.3 D5 — 봇 쓰기에서 `.git`·`.agent-flow` 제외(호스트가 판정하는 경로)

**근거.** 발표가 아니라 계약이다. `CONTRACTS.md:1351`은 봇 런타임과 봇 샌드박스가 `.agent-flow/`에 쓰기 파일 디스크립터를 열지 않는다고 정한다. `:1407`은 중첩된 `.git`·`.agent-flow` 쓰기 차단을 전 플랫폼에서 동등하게 집행한다고 정한다. 구현은 다르다. 봇 턴이 저장소를 cwd로 받는 경우가 둘이다. 하나는 프로젝트에 바인딩된 1:1 봇이다(`bot_chat_runner.rs:4861-4879`, ADR-0024 §2.2). 다른 하나는 쓰기 가능한 코딩 세션에서 `@봇`으로 넘겨받은 턴이고(`bot_chat_runner.rs:4880-4884`, `session_runner.rs:5518-5525`, ADR-0024 §2.3), 이때는 미바인딩 봇도 세션의 cwd에서 돈다. 이전 판은 앞의 경우만 적었다. 두 경우 모두 `BotWorkspaceWrite` 정책이 붙을 수 있다(`providers/mod.rs:862-867,870-889`). Claude 매핑은 `Edit(//<cwd>/**)`, `Write(//<cwd>/**)`를 허용하고 제외 규칙이 없다(`providers/claude.rs:1101-1109`). Codex 매핑은 `sandbox_mode="workspace-write"` 등 세 설정만 넘기고 경로 규칙을 넘기지 않는다(`providers/codex.rs:264-271`). AGY 매핑은 대상 경로가 cwd 안인지만 본다(`agy_acp.rs:959-969`). 프로바이더 CLI가 자체로 이 경로를 막는지는 `[미확인]`이다.

**위협 경로.** 쓰기 모드의 봇 턴은 다음을 고칠 수 있다: 게이트 정의(`.agent-flow/profiles/*.yaml`), 결정적 검사(`.agent-flow/checks/**`), git 훅(`.git/hooks/*`), 그리고 `af` 원장(`.git/agent-flow/runs/<run>/ledger.jsonl`, §1.1). 마지막은 "원장 파일을 직접 고치지 않는다"는 절대 규칙을 봇 권한 수준에서 열어 둔 것이다. 첫 판은 이것을 P9("웹·git 이력 차단")에 묶어 표본 30건 뒤로 미뤘다. 읽기 누출과 쓰기 권한은 다른 문제이고, 쓰기 쪽은 계약이 이미 답을 정했다.

**집행을 확인할 수 있는 곳과 없는 곳.** 이 항목의 설계를 정하는 제약이다.

- AGY는 도구 호출마다 호스트가 허용과 거부를 정한다(`agy_acp.rs:952-969`). 판정 함수가 Desk 안에 있으므로 제외를 넣고 실제 판정을 시험할 수 있다.
- Claude와 Codex는 Desk가 문자열 인자만 넘기고 집행은 외부 CLI가 한다. 생성된 인자 문자열을 확인하는 시험은 CLI가 실제로 막는지를 보여 주지 못한다. 장치가 없어도 통과하는 시험이다(`IMPLEMENTER-GUIDE.md:59`). 실제 집행을 보려면 CLI가 모델의 도구 호출을 받아야 하고, 그것은 유료 모델 호출이라 이 저장소의 시험으로 둘 수 없다. 이전 판의 "문자열 시험으로 확인되면 열고 아니면 닫는다"는 성립하지 않는다. 문자열 시험은 항상 통과한다.

**무엇을 하는가.** 셋이다.

1. **경로 규칙.** 쓰기 대상 경로의 구성 요소 가운데 하나라도 이름이 `.git` 또는 `.agent-flow`면 거부한다. 글자 그대로의 경로와 심볼릭 링크를 푼 경로 둘 다에 적용한다. 이름으로 보므로 `.git`이 디렉터리든 파일(git worktree의 `gitdir:` 파일)이든 같고, 중첩 저장소(`sub/.git/…`)도 같다.
2. **AGY에 집행한다.** `BotWorkspaceWrite`의 편집 종류 판정(`agy_acp.rs:959-969`)에 1번을 넣는다. 바인딩 여부가 아니라 경로로 판정하므로 1:1 턴과 세션 핸드오프 턴이 함께 덮인다.
3. **Claude와 Codex는 H5의 결정을 따른다.** 설계 담당 의견은 닫는 쪽이다: cwd가 저장소 트리(cwd나 그 조상에 `.git` 항목이 있거나 cwd에 `.agent-flow`가 있음)인 `BotWorkspaceWrite` 턴을 읽기 전용 인자로 내린다. 내리는 자리는 `ResolvedPermission::for_bot_turn`이 아니다. 그 함수는 프로바이더도 cwd도 받지 않고(`providers/mod.rs:803-817,852-856`) 호출처가 여럿이다. 운영 호출처는 여덟이다(`bot_chat_runner.rs:924,2301,2759,3801,5998`, `room_runner.rs:1736,2382`, `session_runner.rs:5518`). 이전 판의 "변경이 한 곳"은 틀렸다. 자리는 프로바이더와 요청의 cwd를 함께 아는 어댑터의 `launch`다. 두 어댑터 모두 `TurnRequest`로 `cwd`를 받는다(`providers/mod.rs:1497`, 채우는 곳은 `bot_chat_runner.rs:2875`). Codex는 `CodexAdapter::launch`(`providers/codex.rs:492-493`)가 `BotWorkspaceWrite` 분기(`:519-526`)와 권한 인자(`:568-571`, 내용은 `:264-271`)를 만든다. Claude는 `permission_plan_for_scope` 호출(`providers/claude.rs:1051`, 분기는 `:880-886`)과 허용 규칙 생성(`:1101-1109`)이 같은 자리다. 프로바이더가 failover로 바뀌어도(`bot_chat_runner.rs:3641-3651,4244-4258`) 어댑터마다 다시 판정된다. 유효 권한이 요청된 권한과 달라지므로 재개 결속 해시(ADR-0024 §2.4)와 화면 표시가 유효 권한을 따라야 한다. 이 부분은 구현 설계에서 정한다.

   **2026-12-08 개정: 위의 자리는 쓰지 않는다.** H4 (나)와 그 후속 결정 뒤로 강등은 어댑터의 `launch`가 아니라 봇 턴 권한을 정하는 단일 입구에 둔다(§5.6 H4의 1번). 프로바이더 지원 검사가 `launch`보다 먼저 돌므로(`providers/mod.rs:65-69`) 어댑터에서 내리면 검사가 내리기 전 권한을 보고, AGY 거절이 성립하지 않는다. 위 문단은 H5를 정하던 때의 설계 의견으로 남긴다.

**대안 비교.**

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| **(가) 호스트가 판정하는 곳에서만 저장소 쓰기를 연다 `[채택. Claude·Codex 부분은 H5 사람 결정 (가)로 확정]`** | `agy_acp.rs`의 판정 함수, Claude·Codex 어댑터의 인자 생성 층, 재개 결속 해시, 화면 문구 | 남는 집행은 전부 Desk 안의 장치라 시험이 실제 장치를 본다. 프로바이더 CLI의 표현력에 기대지 않는다 | ADR-0024가 연 기능이 Claude·Codex 봇의 저장소 턴에서 꺼진다(격리 작업 공간 쓰기는 그대로). 같은 설정이 프로바이더에 따라 다르게 동작한다 |
| (나) 세 프로바이더 모두 CLI 규칙으로 제외를 넘긴다 | `providers/claude.rs`·`providers/codex.rs`·`agy_acp.rs`의 `BotWorkspaceWrite` 분기 | 기능이 그대로다 | Claude·Codex의 집행을 자동 시험으로 보일 수 없다. Codex는 경로 규칙을 넘길 자리가 지금 없다. CLI 판이 바뀌면 조용히 열릴 수 있다 |

H5가 (가), H4가 (나)로 정해져 2번과 3번은 "cwd가 저장소 트리인 봇 턴은 프로바이더와 무관하게 읽기 전용" 하나로 줄었다. 1번의 경로 규칙은 격리 작업 공간에 중첩 저장소가 생기는 경우와 심볼릭 링크 우회를 막는 바닥으로 남긴다. 같은 날의 후속 결정으로 이 한 줄은 "읽기 전용 턴은 읽기 전용 집행을 알린 프로바이더에만 준다"가 됐다. AGY는 읽기 전용을 집행하지 못해 저장소 트리 턴이 거절된다(§5 H4). 그래서 2번의 AGY 집행이 지키는 것도 저장소 트리 턴이 아니라 격리 작업 공간 안의 중첩 저장소와 심볼릭 링크 우회다.

**같은 구조의 제품에서 본 것(2026-12-08 개정, 후보 하나와 미확인 하나).** `leonvanzyl/codeden`의 `docs/security.md`(`fd7492fd1`, 2026-12-08 열람)에서 둘을 봤다. 첫째, 그 문서는 에이전트가 자기 CLI의 허용 목록 파일을 써서 호스트의 승인을 끌 수 있다고 보고, 그 파일을 만들거나 바꾸는 일은 모든 권한 수준에서 사람에게 묻는다(`:116-130`). 우리 쪽에서 이것은 D5의 후보다. AGY가 읽는 설정·정책 파일이 어느 것인지 확인하지 못해 `[미확인]` 아직 D5의 보호 이름에 넣지 않는다. 확인되면 그 경로를 1번의 경로 규칙에 더할지 정한다. 둘째, 그 문서는 Codex의 workspace-write 샌드박스가 `.git`을 읽기 전용으로 둔다고 적는다(`:106`). 우리가 쓰는 Codex 판에서 그런지는 확인하지 않았다 `[미확인]`. 이 문장은 H5의 전제(유료 호출 없이 집행을 확인할 수 없다)를 바꾸지 않는다.

**영향 범위.** `af-desk-server`의 봇 권한 매핑과 그 시험. `af` 코어, 원장, `af` 워커의 권한(`CONTRACTS.md:484-492`)은 건드리지 않는다. 코딩 세션 자신(봇이 아닌 세션 턴)의 쓰기 권한은 이 항목의 범위가 아니다.

**Class.** A(권한·격리). 삭제 조건이 없다. 프로바이더 CLI가 같은 차단을 기본으로 제공하고 그 집행을 유료 호출 없이 확인할 수단이 생기면 ADR-0023 §2.3에 따라 집행을 CLI에 넘기되 거부 시험은 남긴다.

**표본 관문.** 타지 않는다. 근거가 측정이 아니라 계약이다.

**모델 검사.** 상태 전이가 없는 순수 경로 판정이라 `design/model`의 모델로 나타낼 것이 없다. 이것은 "기준과의 어긋남"이어서 `IMPLEMENTER-GUIDE.md:167`의 예외가 맞는 경우다. 사유를 이슈에 적고 아래 거부 시험으로 대신한다. ADR-0002 §2.4 Lane 1의 나머지(적대적 리뷰, 부정 시험)는 그대로 요구된다.

**성공 지표와 기준값.**

| 지표 | 정의 | 기준값 |
|---|---|---|
| AGY 거부 시험 | 실제 판정 함수에 경로 5종(`.git/hooks/x`, `.agent-flow/profiles/x`, `sub/.git/config`, `.git`을 가리키는 심볼릭 링크, worktree의 `.git` 파일) × 맥락 2(1:1, 세션 핸드오프)를 넣어 전부 거부되는가 | 제외 규칙 0개(`rg` 0건). 해당 거부 시험을 찾지 못했다 |
| Claude·Codex 강등 시험(H5가 닫는 쪽일 때) | 저장소 트리 cwd의 `BotWorkspaceWrite` 턴에서 어댑터가 읽기 전용 인자를 내는가. 격리 작업 공간 cwd에서는 쓰기 인자가 그대로인가 | 강등 없음 |
| 봇 턴 뒤 보호 경로 변경 | `BotWorkspaceWrite` 턴 전후로 `.agent-flow/**`의 내용 해시가 달라진 턴 수 | 측정 불가. 세는 자리가 없다. `.git/agent-flow/**`는 `af` 자신이 같은 시간에 쓰므로 이 방식으로 세면 오탐이 난다 |

### 4.4 1라운드에서 보류로 내린 항목과 재개 조건

**D2 → P1. 리뷰 독립성 관측과 강제.**

- 내린 이유. 지표 입력이 리뷰어 쌍을 받지 못한다. `MetricsInput`과 `UnitMetricsRecord`는 모르는 필드를 거절하고 `units`·`extra_findings`·`clean_change_samples`만 받는다(`af-review-gate/src/metrics.rs:96-101,275-283`). 수집기가 없고, 로컬 듀얼 리뷰 제출은 어디에도 보관되지 않는다(리뷰 게이트 노트 §1.4, Desk DB에 리뷰 이름의 표 0개). H3을 (가)로 두는 한 관측 가능 단위는 계속 0이다. 이전 판이 근거로 든 C 행 16–18은 단일 봇 리뷰여서 두 리뷰어의 상호 승인 자료가 아니다.
- 이전 판의 재개·삭제 조건은 스스로 눈을 가렸다. "같은 프로바이더 쌍과 다른 프로바이더 쌍의 차이"만 봤기 때문에, 두 쌍이 똑같이 빈 승인을 내면 조건이 걸리지 않고 관측값까지 지워졌다. 고친다.
- 재개 조건. 리뷰 게이트 노트의 1단계(shadow 판정 보관)가 제출을 보관하게 될 때, 그 단계의 요구 사항으로 다음을 넘긴다.
  1. 지표 입력에 `reviewer_pair_kind`(`reviewer.provider`가 같은지)와 `empty_approve`(`approve`, 지적 0건, 전 경로 `reviewed`)를 더한다. 제출자가 적는 시각으로 만든 `round1_overlap`은 넣지 않는다. 자기 신고 값이다(`REVIEW.md:54`).
  2. 격리는 쌍 간 차이를 기다리지 않는다. 리뷰 실행기가 생기면 각 리뷰어에게 상대의 출력을 넘기지 않고 출력 파일을 나누는 것을 실행기의 요구로 둔다. `A-#20`의 초록이 상호작용 이력을 줄이면 위반이 준다고 적은 것에 대응한다.
  3. 교차 프로바이더 필수는 닫힌 단위 50건 이상에서 판단한다. 빈 승인 뒤 14일 내 수정 비율이 **어느 쌍 종류에서든** 0.29(E15 대리값 38/65의 절반, `[추정: 임의 기준이며 사람이 확정한다]`)를 넘으면 리뷰 절차 강화를 다시 묻는다. 쌍 간 차이는 "교차 필수"의 근거로만 쓴다. 차이가 작다는 이유로 `empty_approve` 관측을 지우지 않는다.
- 강제를 열 때의 모델 의무. 코드보다 먼저 `design/model/src/bin/review_gate_model.rs`에 "같은 프로바이더의 제출 둘로 승인 수를 채움"을 변이로 넣어 반례를 보고 설계에서 반례 0을 확인한다. `REVIEW.md`와 `af-review-gate/**`는 정책 경로라 사람 승인이 필요하다(`policy.rs:49-61`).

**D3 → P12. 평가 누출 카나리와 팔 격리 검사.**

- 내린 이유. 이전 판의 세 검사는 현재 형식에 붙지 않는다.
  1. 카나리를 심을 정답 칸이 없다. 스킬 벤치마크는 SKILL.md 본문에 대한 문자열·제목 단언과 기록 trace의 금지 도구 검사다(`fixtures/app-qa.benchmark.json:5-50`). 골든 과제에도 정답 칸이 없다(`tools/eval-golden/tasks.json:5-28`).
  2. 팔 사본의 SHA 대조는 팔을 만드는 곳이 있어야 한다. `materialize_blind_workspaces`는 시험에서만 불린다(`af-desk-tools/tests/skill_eval_loop.rs:713`). 표식이 든 텍스트 파일은 사본에서 내용이 바뀌어(`skill_eval/blind.rs:29-37,117-122`) SHA가 달라진다.
  3. 리뷰어 평가의 기록 형식(`af-review-gate/src/eval.rs:124-141,219-230`)에는 도구 호출 trace가 없다.
- 지표도 셀 수 없었다. Layer-2 영수증은 통과했을 때만 총점과 검사 수를 적고(`skill_eval/sealed.rs:687-708`), 라운드 기록은 네 필드다(`runner.rs:212-217`).
- 정답 파일이 있는 평가는 저장소 밖의 비공개 평가 저장소에 있고, 그 측정은 격리 스모크 절차를 이미 갖고 있다(`docs/handoff/174/MEASUREMENT.md:32`와 §2, 1단계 인용).
- 재개 조건. 이 저장소에 정답(오라클) 파일을 가진 평가가 들어오거나, 평가 trace 형식이 도구 인자와 결과를 담게 될 때. 그때 카나리는 그 형식에 맞춰 다시 설계한다.

**P13. Desk 세션을 (run, attempt)에 결속(이전 판의 D1-b).**

- 내린 이유. `sessions.af_run`·`af_task`·`af_attempt`(`CONTRACTS.md:1190`)를 채울 경로가 없다. 첫 판은 "`server-rs`에서 워커를 `af scope exec`로 붙이는 호출을 찾지 못했다"고 적었다. 지금은 그 호출이 있다(`af_cli/attach.rs:1643-1663`, §1.1). 그러나 붙이기 루프는 `sessions` 표를 읽거나 쓰지 않는다(`rg 'sessions\|af_run\|afRun\|af_attempt' af_cli/attach.rs` 0건). 그래서 결론은 그대로다. 위임 행에도 attempt나 워커 세션을 가리키는 열이 없다. `AfDelegationRecord`에는 `af_run_id`만 있다(`af-desk-db/src/af_delegations.rs:21-37`). 로컬 run의 워커는 호스트 세션이었다.
- 재개 조건. 첫 판의 조건은 "`CONTRACTS.md` §7.3의 붙이기 루프가 `server-rs`에 구현될 때"였다. 루프는 들어왔으므로 조건을 고친다. 붙이기 루프가 띄운 워커의 실행을 Desk 세션에 잇는 변경이 나올 때 그 변경의 요구 사항으로 넣는다. 그때 한 세션이 attempt 하나에만 묶이는지를 먼저 확인한다. 아니면 `turns` 수준의 attempt 구분이 필요하고 그것은 `CONTRACTS.md:1190`("`sessions`에 더하는 af 투영 표시용 열은 셋뿐이다")의 개정이다.

**P2. 압축 개선 — 재개 후보 하나(2026-12-08 개정에서 더함).**

- 후보. 호스트가 CLI 자체의 컴팩션을 거는 때를 정한다. 같은 구조의 제품 하나는 문맥 창의 80%에서 걸고, 10만 토큰이 넘는 스레드는 캐시 수명(60분 이상일 때)의 90%가 지난 유휴 시점에 한 번 더 걸며, 효과 없거나 실패한 컴팩션이 두 번이면 멈춘다(`nightly-labs/openbot`의 `src/backend/agent/context-compaction.ts:40-80`, `cache-expiry-compaction.ts:1-4,26-31,56-60`, `daeb5071d`, 2026-12-08 열람). 그 구현은 유휴 타이머를 쥔 상주 프로세스가 스레드 컴팩션을 직접 거는 구조다.
- 새 항목이 아니라 ADR-0022 `R1-B`(프로바이더 네이티브 압축 연동)의 구체안이다. Desk는 one-shot CLI를 부르고, ADR-0022의 `G6`은 그 CLI에 필요할 때 거는 압축이 없다고 확정했다(`docs/adr/0022-context-compaction-multisession-and-efficiency-gates.md:174`). `R1-B`는 그 이유로 보류 중이다(`:135`).
- 우리 쪽에 지금 있는 것은 CLI 컴팩션이 아니라 호스트 재시드다. 1:1 봇은 마지막 입력 토큰이 min(90,000, 모델 창의 50%) 이상이면 체크포인트로 다시 시드하고(`bot_chat_runner.rs:1396,1536-1545`), 요약은 호스트가 만든다(`:1549`). 이 개정의 첫 판이 그 상수를 "대응 자리"라고 적은 것은 틀렸다. 후보가 들어온다면 이 재시드가 견줄 기준선이다.
- 재개 조건. 둘을 모두 채운다. 하나는 `R1-B`의 재개 조건 셋이다(`:135`). 그 첫째가 업스트림 CLI의 one-shot 압축 공식 지원 또는 상주 스트림·app-server RPC 전환 결정이다. 다른 하나는 D1의 문맥 효율 지표(문맥 급감 횟수, 유휴 뒤 캐시 재기록, §4.1)가 §6의 스레드 단위 표본 관문을 채운 뒤 낭비를 보이는 것이다. 컴팩션 횟수는 지금 0으로 나올 것이므로(§4.1, `[추정]`) 값이 채워지기 전에는 이 조건에 쓰지 않는다.
- Class와 삭제 조건. `R1-B` 행의 분류(Class B, 어댑터)를 따른다. 들어온다면 `AFDESK_B_OFF=1`로 끈다. 프로바이더 CLI가 컴팩션 시점을 스스로 정해 같은 낭비가 지표에서 사라지면 지운다.
- 구현 조각이 아니다. 코드는 들여오지 않는다. **2026-12-23 소유자 승인으로 예외:** `쉬는 대화 미리 압축`은 이 후보와 목적이 같지만 방법이 다르다. 유휴 타이머도 CLI 컴팩션도 쓰지 않고, 다음 메시지가 올 때 호스트가 재시드한다. 위 재개 조건 둘은 채워지지 않은 채로 승인됐다. 절약 효과는 아직 재지 않았다. D1 지표의 표본 관문도 다시 재지 않았다. 범위, 남은 위험, 삭제 조건은 ADR-0022 §6에 있다.

### 4.5 R2 재평가 — 문맥 외부화 재귀 호출(거부 → 보류 P14)

이 절과 §5의 결정 기록은 3라운드 리뷰가 끝난 뒤에 더했다. 리뷰를 거치지 않았다. 2026-12-08 개정에서 재개 조건 4번, "재개할 때의 모양"의 둘째 모양, 참고 표를 더했다. 이 개정도 리뷰 대기 중이다.

**다시 본 이유.** 첫 판은 "규칙 1, 2 모두 미충족"으로 거부했다. 사람이 논문 저자들의 공개 구현을 짚었다. 이번에 직접 연 것은 둘이다: arXiv 2512.24601의 초록과 `github.com/alexzhang13/rlm`의 README(2026-12-08 열람).

**확인한 사실.**

- 논문 초록. 긴 프롬프트를 외부 환경의 일부로 두고, 모델이 코드로 그것을 살피고 쪼개고 자기 자신을 재귀 호출한다. 모델 창의 100배 규모 입력까지 처리했다고 보고한다. GPT-5에서 평가 벤치마크 중앙값 기준으로 컴팩션 대비 26%, 서브콜이 있는 CodeAct 대비 130%, Claude Code 대비 13% 높고 비용은 비슷하다고 적는다. 과제는 긴 문맥 과제 넷이다. 1단계 `A-#7`이 옮긴 초록 수치와 같다.
- README. Python 3.11 이상이고 `pip install rlms`로 깐다. 기본 REPL(`local`)은 호스트 프로세스 안에서 `exec`로 돌며 production 설정에는 쓰지 말라고 적혀 있다. 격리 환경은 `docker`와 클라우드 샌드박스(`modal`, `prime`, `daytona`, `e2b`)다. 모델은 API 클라이언트(OpenAI, Anthropic, 라우터 OpenRouter·Portkey)로 부른다. 인용 서지는 NeurIPS 2026이다. `training/` 폴더는 학습 하네스다. 라이선스 파일은 열지 않았다(사람이 MIT라고 전했다).
- 발표 슬라이드의 수치(MRCRv2 0→0.9, 0.56)는 여전히 출처에서 찾지 못했다(`A-#8`). 근거로 쓰지 않는다.

**규칙에 다시 대 본 결과.**

- 규칙 1. 발표가 이 논문에서 인용한 수치가 없어 글자대로는 "인용 수치 일치"를 판정할 대상이 없다. 그러나 출처는 동료 심사 논문의 측정이고 초록 수치를 직접 확인했다. 근거 등급은 채운다. 첫 판의 "규칙 1 미충족"은 `A-#8`의 못 찾은 수치를 `A-#7`에까지 씌운 판정이었다.
- 규칙 2. 여전히 채우지 못한다. 우리 실패 자료에 "한 번에 넣을 수 없는 긴 입력" 행이 없다. "긴 작업" 5행(C 행 8–12)은 세션이 쌓여 커진 문맥이고 모두 수정 커밋이 있다(1단계 인용).
- 열려 있는 구간은 있다. 쓰기 코딩 세션은 자동 재시드가 없고(ADR-0022 `R1-C` 보류, `:136`), `last_ctx=187,500`인 코딩 turn이 기록돼 있다(`:169`). 그러나 이것은 프로바이더 CLI의 루프 안에서 쌓인 문맥이다. 이 기제는 모델 호출 자체를 바꾸는 방식인데(README: `llm.completion`을 `rlm.completion`으로 바꾼다), Desk는 모델 API를 부르지 않고 프로바이더 CLI를 띄운다(`providers/drivers.rs:345-392`). Desk가 끼워 넣을 호출 자리가 없다. 그 구간에 맞는 처방은 ADR-0022 `R1-C`다.

**이 저장소의 제약.**

- 스택. 제품 Python은 금지고 개발·시험용 `.py`만 정확한 경로로 허용한다(`docs/adr/0019-platform-stack-rust-gpui-web-native-mobile-zero-python.md:36`). 도구와 오프라인 평가 하네스는 Rust다(`:9,17`). 공개 구현을 저장소에 넣을 수 없다.
- 시험. 효과는 모델을 불러야만 보인다. 유료 모델 호출 시험은 금지라 저장소의 시험으로 둘 수 없고, 사람이 수동으로만 돌릴 수 있다(ADR-0017 `D5`의 라이브 평가와 같은 취급).
- 비밀. 구현은 API 키로 모델을 부른다. Desk는 프로바이더 CLI의 로그인을 쓰고, 에이전트는 키를 읽거나 옮기지 않는다. 클라우드 샌드박스는 문맥을 제3자에게 보낸다.
- 실험 경계. 코드 실행형 도구 인터페이스는 `experiments/`에 격리하고, 정확도와 권한 시험을 통과한 뒤에만 `afdesk_ro` 뒤의 단일 도구로 올린다(ADR-0016 §2.3, `:65-74`). 이 기제는 같은 계열(코드 환경과 서브콜)이라 이 경계를 따른다.

**대안 비교.**

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| **(가) 보류하고 재개 조건을 건다 `[채택]`** | 없음 | 위 제약 넷과 부딪히지 않는다. 규칙 2가 채워질 때만 비용을 쓴다 | 긴 입력에서의 효과를 우리 자료로 모르는 채 남는다 |
| (나) 지금 저장소 밖에서 공개 구현으로 실험한다 | 별도 저장소와 실행 환경, 사람의 API 키와 호출 비용, `docker` 격리 | 우리 자료에서의 효과를 직접 본다 | 견줄 실패 사례가 없어 무엇을 이겨야 하는지 정할 수 없다. 사람 시간과 호출 비용이 든다. 결과가 좋아도 Desk에는 끼울 호출 자리가 없다 |

패턴만 Rust로 옮기는 안은 (나)의 결과가 있어야 판단할 수 있어 비교에 넣지 않았다.

**판정.** 거부에서 보류(P14)로 옮긴다. 거부 사유였던 근거 등급은 채워졌다. 남은 것은 우리 데이터 대응과 구조적 적합성이고, 둘 다 바뀔 수 있는 조건이다.

**재개 조건.** 아래 가운데 하나.

1. Desk가 소유한 단계에서 한 번에 넣을 수 없는 입력 때문에 생긴 실패가 측정된다. 첫 후보는 리뷰다: 리뷰 게이트 1단계 지표에서 대형 diff 단위(리뷰 게이트 노트 `B3`)의 이후 수정 비율이 나머지보다 높게 나온다(닫힌 단위 50건 이상).
2. Desk가 모델 API를 직접 부르는 경로가 계약에 생긴다. 지금은 없다.
3. 프로바이더 CLI가 같은 기제를 기본 기능으로 낸다. 이 경우 호스트에 구현하지 않고 CLI에 맡긴다(ADR-0023 §2.3).
4. D1의 문맥 효율 지표(§4.1)가 긴 세션의 낭비를 보인다(2026-12-08 개정에서 더함). 1번과 달리 대상은 Desk가 소유한 단계의 입력이 아니라 프로바이더 CLI의 루프 안에서 쌓인 문맥이다. 표본은 §6의 스레드 단위 표본 관문을 따른다. 정의 초안: 그 관문이 세는 스레드들에서, 문맥 급감이 두 번 이상 난 스레드에 쓰인 입력 토큰이 전체 입력 토큰에서 차지하는 비율을 본다. 문맥이 측정되지 않은 스레드는 분자와 분모 모두에서 빠진다. 문맥 급감과 미측정의 정의는 §4.1의 표를 따른다. 입력 토큰은 그 표의 턴당 입력 토큰과 같은 세 열의 합이다. 그 비율이 얼마를 넘으면 낭비로 볼지는 정하지 않았다. 표본을 본 뒤 사람이 정한다.

**재개할 때의 모양.** 둘이다. 어느 것을 쓸지는 걸린 재개 조건이 정한다.

첫째 모양은 공개 구현을 그대로 견주는 것이고 두 단계다. 재개 조건 1번과 2번에 맞는다. 먼저 저장소 밖 실험이다. 사람이 별도 환경에서 공개 구현을 돌린다. REPL은 격리 환경을 쓰고(`local` 금지), 입력은 비밀이 없는 자료로 하고, 키는 사람이 Desk 밖에서 쥔다. 팔은 셋이다: 프로바이더 CLI 단일 턴, CLI의 컴팩션, 이 기제. 정확도를 먼저 보고 그다음 토큰과 비용을 본다. 이긴 경우에만 둘째 단계로 가서 패턴만 Rust로 옮기고, ADR-0016 §2.3처럼 `experiments/`에 격리해 단일 도구 이음새 뒤에 둔다.

둘째 모양은 읽기 전용 "문맥 저장소" 도구를 Rust로 만드는 Lane 2 실험이다(2026-12-08 개정에서 더함). 재개 조건 4번에 맞는다. 큰 입력을 호스트가 한 번 싣고 모델에는 손잡이(id)만 준다. 도구가 내는 동사는 셋뿐이다: 구간 보기, 정규식 찾기, id로 조각 꺼내기. 도구는 모델을 부르지 않고 재귀 호출도 하지 않는다. 나눠 맡기는 일은 이미 있는 프로바이더 CLI의 서브에이전트에게 조각 id를 나눠 주는 방식으로 한다. 그래서 Desk가 모델 API를 부르지 않는다는 위의 제약과 부딪히지 않는다. 들어온다면 `afdesk_ro` 뒤의 단일 도구로 둔다(ADR-0016 §2.3 `:65`, 제거 이음새 표 `:84`). 효과는 모델을 불러야 보이므로 측정은 저장소 시험이 아니라 사람이 손으로 한다. 이 개정은 실험을 시작하지 않는다. 모양과 조건만 적는다.

둘째 모양을 정하며 본 참고는 넷이다. 모두 README만 읽었고(2026-12-08 열람, 괄호 안은 그때의 기본 브랜치 커밋) 코드는 들여오지 않는다.

| 참고 | 무엇을 봤나 | 판정 |
|---|---|---|
| `github.com/zircote/rlm-rs`(`3e83255df`, README는 MIT라고 적는다) | Rust CLI다. id로 조각 꺼내기(`chunk get`), 정규식 찾기(`grep`), 구간 보기(`peek`), 조각을 서브에이전트용 묶음으로 나누고 결과를 모으는 명령(`dispatch`, `aggregate`), SQLite 보관, 싣는 때 임베딩(BGE-M3)을 만드는 의미 검색 | 도구의 모양(세 동사와 나눠 주기)만 참고한다. 임베딩 검색은 넣지 않는다. 임베딩 모델에 기대는 기능이라 의존이 는다 `[추정]` |
| `github.com/NarendraPatwardhan/lua-rlm`(`cd43f8441`) | Luau 샌드박스를 바이너리에 넣고 모델이 쓴 코드를 돌린다. 그 안에서 `llm_query`로 모델을 다시 부른다 | 맞지 않는다. 도구가 모델을 직접 부르는 구조다. Desk에는 그 호출 자리가 없다 |
| `github.com/stable-release/rlm-rs`(`91894dd7d`, `master`) | Rhai 스크립트 환경에서 모델이 쓴 스크립트를 돌리고, 스크립트가 서브콜로 모델을 다시 부른다. OpenAI 호환 추론 서버에 붙는다 | 맞지 않는다. 이유는 바로 위와 같다 |
| `github.com/kubet/azdaja`(`0ac5f0de0`) | 같은 과제를 두 번 돌린 시연 한 건에서 205단계·3,940만 토큰이 71단계·570만 토큰이 됐다고 적는다. 스스로 낸 시연이다. 입력을 Python 계열 평가기에 두고 `llm`·`llm_batch`로 모델을 부른다. 설치할 때 붙일 CLI(Claude, Codex 등)를 고른다 | 효과의 근거로 쓰지 않는다(승격 규칙 1의 자체 보고). 이미 있는 CLI에 붙이는 방식이 가능하다는 참고로만 적는다 |

**Class.** 실험은 Lane 2다. 들어온다면 Class B다(문맥 보완 하네스, ADR-0002 §2.3). 코어 상태 기계·원장·권한에 닿지 않게 하고 `AFDESK_B_OFF=1`로 끌 수 있어야 한다. 두 모양 모두 같다.

**Unship Trigger.** 프로바이더 CLI가 같은 기제를 기본으로 내거나, 대상 입력이 모델 창에 한 턴으로 들어가게 되거나, 실험에서 CLI 기준선을 정확도로 이기지 못하면 지운다. 두 모양에 그대로 적용한다.

**모델 검사.** 보류라 필요 없다. 들어오더라도 읽기 전용 도구여야 하고 `af` 상태를 바꾸지 않는다.

---

## 5. 사람 결정 — 다섯 항목 모두 결정됨

계약과 부딪히거나 계약 문구를 고쳐야 하는 항목이다. 2026-12-08에 사람이 H1, H2, H3, H5를 (가)로, H4를 (나)로 정했다. 결정에 따른 후속 의무는 §5.6에 모았다. 아래 각 항의 비교 표는 결정의 근거로 남긴다. 같은 날 사람이 H4의 후속 결정 하나를 더 정했다. 읽기 전용을 집행하지 못하는 프로바이더의 저장소 트리 턴은 거절한다는 것이고, H4 항 끝에 적었다.

### H1. 코딩 위임의 제출·완료 검증 전체

- **하려던 것.** 봇이 위임한 코딩 run의 완료를 자기 신고가 아니라 계약이 정한 증거로 판정한다.
- **막는 것.** 이전 판은 "구현이 세 조건 중 앞의 둘만 확인한다"고 적었다. 틀렸다. `CONTRACTS.md:1362-1372`와 `delegation.rs`를 다시 대조한 결과는 아래와 같다. 2026-12-08 개정에서 `origin/main@aa8a52f4d`로 한 번 더 대조했고, 그 사이 일치로 바뀐 줄은 표에 그렇게 적었다.

| 계약 | 구현 | 위치 |
|---|---|---|
| 조건 1: `--project <repoId>`로 board와 summary를 불러 `project.id` 일치, `desired == "done"`, `.summary.sha`, `.summary.verify` 존재 확인(`:1364`) | `--project` 없이 부른다. `desired == "done"`만 본다. `.summary.verify`를 읽는 코드가 없다 | `delegation.rs:1331-1336,359,1416-1421` |
| 조건 2: `--watch --events`로 `run.done` 줄 원문을 뽑아 해시(`:1365`) | 그 호출이 없다. board·summary 응답에서 계약에 없는 필드 `run_done_event_sha256`을 찾는다. ADR-0016의 관측 표는 board가 그 값을 주지 않는다고 적는다(`:25`) | `delegation.rs:356-357,455-462` |
| 조건 3: 변조 판정 `passed === true`(`:1366`) | 없다. `tamper_verdict_sha256`은 모든 경로에서 `None` | `rg tamper`(`delegation.rs:838,956,1028,1192,1212,1371,1391,1644,1672`) |
| 영수증 8필드와 `type = 'af_run'` 산출물 봉인(`:1367-1372`) | 영수증은 `afRunId`·`terminalStatus`·`runDoneVerified`·`summarySha` 등 다른 모양이다. `af_run` 산출물은 읽는 코드만 찾았다 | `delegation.rs:1459-1469`, `af-desk-db-base/src/project_brief_read.rs:550,640` |
| `origin`은 `^[a-z]+:[A-Za-z0-9_-]{1,64}$`이고 봇 위임은 `bot:<stepId>`(`:73`, `:1362`) | **일치(2026-12-08 개정에서 확인).** `bot:af_delegate_<uuid>` 하나를 넘긴다. 룸·대화 id는 영수증 필드로만 간다. 첫 판이 적은 `room:<id>:card:<id>`, `bot:<id>:conv:<id>`는 옛 기준 커밋의 값이다 | `delegation.rs:166-174,176-200,692,713`, 시험 `:1739-1748` |
| `--request-id`는 `botRunId + ":" + stepId`의 결정적 UUIDv5, `stepId`는 `^[A-Za-z0-9_-]{1,64}$`(`:1362`) | **`stepId`의 글자 형식만 일치한다.** `stepId`는 `af_delegate_<uuid>`로 콜론이 없다. request-id는 여전히 새로 뽑은 UUIDv4다. 남은 일은 UUIDv5 하나가 아니다. `stepId`가 request-id에서 만들어지고(`delegation.rs:690-691`), run 키(`run_id`)도 두 갈래에서 request-id를 품는다. 카드가 없는 룸 위임(`:701`)과 봇 출처(`:705-707`)다. 계약은 그 두 값에서 request-id를 만들라고 하므로 만드는 순서가 거꾸로다. 두 값을 request-id 없이 먼저 정하도록 바꿔야 한다. `uuid` 크레이트는 `v4` 기능만 켜져 있다 | `delegation.rs:166-170,690-691,701,705-707`, `af-desk-db/src/write.rs:95-97`, `af-desk-server/Cargo.toml:44` |
| `bot_approvals`의 `af_delegate` 승인 소비 결속(`:1362`) | 이 파일에 `bot_approvals` 참조가 없다 | `rg bot_approvals` 0건 |

  조건 2의 결과로, 계약대로 동작하는 `af`가 그 필드를 주지 않으면 끝난 run이 `missing_run_done_event_sha256` 실패로 기록된다(`delegation.rs:1480-1508`). 이 실패 경로를 고정하는 시험이 있다(`tests/s8_bundle_3/af_delegation_and_room_reply_target_e2e.rs:1345-1442`). 실제 `af` 출력으로 재현하지는 않았다 `[추정]`. 맞다면 지금의 어긋남은 "검증 없이 통과"보다 "완료를 실패로 적음" 쪽이다. 변조 판정이 없다는 것은 어느 쪽이든 그대로다. 계약의 TS 파일 표기는 호출기 쪽이 Rust 경로로 바뀌었고(`CONTRACTS.md:1362-1363`, 커밋 `7b741403e`), `test-tamper-gate.ts`만 "Rust 판정기 [미확인]"이라는 말과 함께 남았다(`:1366,1369`). 계약이 옛 기준 커밋 뒤에 더한 `--host <호스트 id>`와 `host_id_unavailable` 실패(`:1362`)는 구현이 이미 채운다(`delegation.rs:852-868`). ADR-0025 §2.1도 완료 판정을 `desired == "done"`으로만 적는다(`:32`).
- **고를 수 있는 길.**

| 길 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| (가) §26.2를 `server-rs`에 그대로 구현하고, 계약의 TS 파일 표기만 Rust 쪽으로 고친다 | `af-desk-server`의 위임 제출·종결 경로, `af_delegations`, `bot_deliverables`, `CONTRACTS.md` §26.2의 파일 이름 | 세 조건·영수증·멱등 키가 실제로 성립한다. 위 표의 일곱 줄이 닫힌다 | 변조 규칙과 오탐 관리, base·head diff를 읽는 경로, 승인 CAS가 새로 필요하다. 작업량이 크다 |
| (나) §26.2를 구현 수준으로 내리고 상태 이름을 바꾼다(`DONE_VERIFIED`를 쓰지 않는다) | `CONTRACTS.md` §26.2 전체, `af_delegations` 상태 값, 화면 문구 | 지금 상태를 정직하게 드러낸다. 구현이 작다 | 계약이 약해진다. 조건 2의 비계약 필드 의존과 `origin` 형식은 이 길에서도 고쳐야 한다 |

- **사람 결정: (가), 2026-12-08.** §26.2를 `server-rs`에 계약대로 구현한다. 설계 담당 의견도 (가)였다. 위임 엔드포인트가 살아 있으므로 표본 수(`af_delegations` 0행)와 무관하게 진행한다. 구현이 끝나기 전까지는 위임 완료 표시를 "검증됨"으로 읽지 않는다.
- **후속 결정(사람, 2026-12-08): 제출을 estop 시점에 묶는다.** 승인 CAS 때의 `estop_epoch`와 `af start`를 부르는 때의 `estop_epoch`가 다르면 제출하지 않고 사유 `estop`으로 실패 처리한다. 사람이 이 조건을 `CONTRACTS.md:1362`에 더하는 것을 승인했다. 계약 문구는 구현 계획의 WP-10이 고친다. 이 ADR은 계약을 고치지 않았다. `estop_epoch`는 이미 있는 값이다(`af-desk-db/src/write_bots.rs:228`, `CONTRACTS.md:1377`). 승인과 제출 사이에 긴급 정지가 걸렸으면 그 승인으로 run을 시작하지 않는다는 뜻이다. 계약에 이미 있는 `desk_flags.estop` 깃발 재확인(`CONTRACTS.md:1362`)을 대신하지 않고 그 옆에 더한다. 깃발만 보면 긴급 정지가 걸렸다 풀린 경우를 놓친다. 의무는 §5.6 H1의 7번이다.
- **모델 의무.** 위임 종결은 승인 CAS, 멱등 제출, 세 조건의 논리곱, estop·취소 경합이 얽힌 Class A 상태 기계다. ADR-0002 §2.4의 Lane 1은 형식 모델을 강제한다(`:47`). 이전 판은 `IMPLEMENTER-GUIDE.md:167`의 예외를 끌어 "시험으로 대신한다"고 적었는데, 그 예외는 모델로 나타낼 수 없는 종류(문서 불일치, 기준 코드와의 어긋남)에만 해당한다. 위임 FSM은 나타낼 수 있다. (가)를 택하면 **코드보다 먼저** `design/model/src/bin/`에 위임 종결 모델을 새로 둔다(제안 이름 `delegation_model.rs`. 지금은 없다). 변이: 조건 하나를 빼고 완료, `run.done` 해시 없는 완료, 승인 재사용, estop 뒤 제출. 설계에서 반례 0, 변이마다 반례를 본 뒤에 구현한다.

### H2. 원장·호출 로그 쪽 결합 키

- **하려던 것.** 호스트 세션이 워커인 run(§1.1의 run이 그렇다)의 실행 흔적을 결과에 잇는다. P13이 열려도 이 경우는 덮지 못한다.
- **막는 것.** `CONTRACTS.md:466`은 원장과 제어 원장의 `by`에 주체의 종류만 담고 "어느 세션인지는 담지 않는다"고 정한다. 그 정보는 `af-calls.jsonl`에만 남긴다고 하는데, `CONTRACTS.md:626`이 그 형식을 `{"seq","kind","argv","exe","code","human"}` 여섯 키로 고정한다. `IMPLEMENTER-GUIDE.md:68`은 세션 id를 넣으면 같은 조작의 바이트가 달라진다고 금지한다. 한편 코어의 레코드에는 `session_id`, `turn_ref` 자리가 `null`로 이미 있다(원장 seq 17, 20에서 확인).
- **고를 수 있는 길.**

| 길 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| (가) 바꾸지 않는다. 호스트 세션 run은 "Desk 밖 워커"로 따로 센다(D1) | 없음 | 계약과 "같은 동작"(§7.5) 그대로 | 터미널에서 돈 run의 실패 원인은 계속 볼 수 없다 |
| (나) `af-calls.jsonl`에 선택 키(세션, run)를 더한다 | `CONTRACTS.md:626` 개정, 호출기 1곳 | 원장 바이트에 영향이 없다 | Desk 호출기를 거친 호출만 덮는다. 호스트 세션이 직접 부른 `af`는 여전히 빠진다 |

  원장의 `session_id`·`turn_ref` 자리를 채우는 길은 비교에서 뺐다. 앱과 터미널의 원장 바이트가 달라져 `CONTRACTS.md:466`과 §7.5의 핵심 요구를 다시 정의해야 한다.
- **사람 결정: (가), 2026-12-08.** 바꾸지 않는다. D1의 "Desk 밖 워커 비율"을 먼저 본다. 끝난 run 30건에서 그 비율이 절반을 넘으면 (나)를 다시 묻는다.

### H3. 집계 결과를 Desk 쪽 DB에 보관

- **하려던 것.** D1의 run별 결과 행이나 P1의 리뷰 판정을 표에 두어 화면과 주기 보고가 다시 계산하지 않게 한다.
- **막는 것.** 넷이다.
  1. `CONTRACTS.md:781`: 서버 DB는 "어떤 경우에도 `af` 코딩 상태를 저장하지 않는다". 같은 줄이 스키마 이름 검사를 건다.
  2. `CONTRACTS.md:1190`: 서버 DB에 더하는 것은 `sessions`의 표시용 열 셋뿐이다.
  3. `CONTRACTS.md:1194`: "코딩 상태·승인 답·완료의 사본을 두지 않는다". 이전 판은 이 문장의 줄 번호를 한 줄 틀리게 적었다. 같은 경계가 `:1355`, `:1386`에도 있다.
  4. `CONTRACTS.md:1177-1186`: run 상태의 사본이 있을 곳은 투영 DB이고, 표는 넷으로 고정이며 채우는 법은 `af status --all --board` 스냅숏 하나다. 이전 판은 이 절을 보지 않았다.

  리뷰 게이트 노트 부록 C의 Q2는 "지울 수 있는 캐시 표는 계약 변경 없음으로 본다"고 소유자 결정을 적었지만 그 해석이 `CONTRACTS.md` 본문에는 없다.
- **고를 수 있는 길.**

| 길 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| (가) 보관하지 않는다. 집계기는 파일로만 낸다 | 없음 | 계약 해석 문제가 없다. D1의 기본값이다 | 화면에 올리려면 매번 계산한다. P1의 관측 단위는 리뷰 제출이 다른 곳에 보관되기 전까지 0이다 |
| (나) "지워도 동작이 같고 어떤 판정도 읽지 않는 파생 표"를 허용하는 문장을 계약에 더한다 | `CONTRACTS.md:781`(이름 검사 허용 목록), `:1190`, `:1194`, 그리고 run 결과라면 §20.1의 고정 표 목록(`:1177-1186`) | 리뷰 게이트 노트의 Q2 결정과 계약이 일치한다 | 고칠 곳이 네 군데다. 파생 표가 판정 입력으로 새는 것을 시험으로 막아야 한다. 투영 DB에 두면 "채우는 법은 하나" 문장도 고쳐야 한다 |

- **사람 결정: (가), 2026-12-08.** 보관하지 않는다. 리뷰 게이트 1단계가 제출 보관을 실제로 설계할 때 (나)를 그 변경과 함께 다시 올린다. 그때 보관 위치(서버 DB인지 투영 DB인지 별도 파일인지)를 함께 정한다.

### H4. 봇이 `af` 관리 저장소의 작업 트리에 쓰는 것 자체

- **하려던 것.** D5로 `.git`·`.agent-flow`를 빼더라도, 봇 턴(바인딩된 1:1 봇, 세션에서 넘겨받은 `@봇`)이 사용자 저장소의 나머지 파일을 고칠 수 있는지 정한다.
- **막는 것.** `CONTRACTS.md:1351`은 "`af`가 관리하는 저장소 작업 트리를 봇 워크스페이스에 쓰기 가능으로 마운트하지 않는다"고 정한다. 채택된 ADR-0024는 바인딩된 1:1 봇의 cwd를 프로젝트 디렉터리로 두고(§2.2, `:38`) 쓰기 가능한 세션의 `@봇` 핸드오프에도 쓰기를 허용한다(§2.3, `:52`). 계약 문구는 샌드박스에 마운트하는 구성을 말하고 ADR-0024는 봇을 저장소에서 직접 돌리는 구성이라 글자는 다르지만, 절의 제목은 "저장소 비접촉 경계"다. 어느 쪽이 의도인지는 문서로 정해져 있지 않다 `[미확인]`.
- **고를 수 있는 길.**

| 길 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| (가) ADR-0024를 유지하고 `CONTRACTS.md:1351`에 "봇 턴은 `.git`·`.agent-flow`를 뺀 작업 트리에 쓸 수 있다. 쓰기는 cwd 단위 잠금으로 직렬화한다"를 더한다 | 계약 문구 한 줄. D5의 경로 규칙이 전제다. 어느 프로바이더까지 여는지는 H5 | 이미 나간 기능과 계약이 일치한다 | 봇의 변경은 `af` run·게이트·원장을 거치지 않고 저장소에 들어간다. 테스트·체커 파일(`.agent-flow` 밖)의 수정은 막지 않는다 |
| (나) 계약을 유지하고 봇의 저장소 쓰기를 전부 닫는다. 저장소 변경은 `af` 위임으로만 한다 | ADR-0024 §2.2·§2.3 개정, 화면의 "작업 폴더 수정" 선택지의 뜻. D5는 "저장소 트리의 봇 턴은 읽기 전용" 하나로 줄어든다 | 저장소를 바꾸는 길이 `af` 하나로 모인다. H5가 사라진다 | 나간 기능을 거둔다. 위임 경로(H1)가 계약대로 서기 전에는 봇이 저장소를 바꿀 길이 없다 |

- **사람 결정: (나), 2026-12-08.** 계약을 유지하고 봇의 저장소 쓰기를 닫는다. 결정 전 코드베이스를 읽기 전용으로 다시 확인한 근거는 아래와 같다.

| 확인한 사실 | 근거 |
|---|---|
| 바인딩된 1:1 봇은 프로젝트 디렉터리를, 세션 `@봇` 턴은 세션 cwd를 그대로 쓴다 | `bot_chat_runner.rs:1186-1190,4861-4885`, `server-rs/crates/af-desk-db-bots/src/read_bots.rs:883-912` |
| 권한 판정 `for_bot_turn`은 cwd를 받지 않는다 | `providers/mod.rs:852-856` |
| 봇의 저장소 코딩 경로로 `af` 위임이 이미 있다 | `routes_batch3/bots_platform.rs:2814,4620`(룸, 봇) |
| 격리 worktree 표 `bot_worktrees`(`mirror_repo_path` 포함)와 조회·삭제 경로는 있으나 행을 넣는 코드는 시험에만 있다 | `server-rs/crates/af-desk-db-bots/src/write_bots.rs:4932-4961`, `tests/gap_closure_integration.rs:606` |
| failover 후보는 harness+account+model로만 중복을 거른다. (가)였다면 failover가 harness를 바꿀 때 같은 봇의 쓰기 권한이 달라질 수 있었다 `[추정]` | `bot_chat_runner.rs:4244-4259` |
| (2026-12-08 개정에서 더함) 턴마다 failover 후보를 프로바이더 지원 검사로 한 번 더 거른다. 이 거름은 cwd 없이 `for_bot_turn`으로 권한을 다시 계산한다. 그래서 cwd를 보고 내린 권한은 지금 이 거름에 닿지 않는다 | `bot_chat_runner.rs:3793-3818`(계산은 `:3801-3805`), `providers/mod.rs:141-151,852-856` |
| 로컬 사용량: 활성 봇 1개(Claude, `workspace_write`), `bot_project_id` 바인딩 0건, `bot_worktrees` 0행 | `sqlite3 -readonly ~/.agentflow-desk/agentflow.db` (2026-12-08). 다른 기기 사용량은 `[미확인]` |

  이유는 셋이다. 첫째, 저장소 코딩에는 `run.done`까지 가는 계약 경로(위임)가 이미 있고 직접 쓰기는 그 우회로다. 둘째, (가)는 `.agent-flow` 밖의 테스트·체커 수정이 어떤 검사도 거치지 않고 사람의 미커밋 변경과 섞이는 경로를 남긴다. D5는 원장만 지킨다. 셋째, H5와 합치면 규칙이 프로바이더와 무관한 한 줄이 되어 프로바이더별 표와 failover 경계 문제가 사라진다.

  대가는 둘이다. 바인딩된 봇의 "작업 폴더 수정"이 저장소 턴에서 동작하지 않으므로 화면 문구가 바뀐다. H1 구현 전까지 위임 완료는 "검증됨"으로 읽지 않는다. 위임 자체는 동작하므로 봇이 저장소를 바꿀 길이 없어지지는 않는다(이전 판의 "길이 없다"는 고친다).

  **다시 여는 조건.** `bot_worktrees`에 미러 기반 격리 worktree가 실제로 들어오면(ADR-0024 §2.2의 Batch 2) 그 worktree에 한해 봇 쓰기를 다시 연다. 반영은 사람이 검토해 병합한다.

- **후속 결정(사람, 2026-12-08): 읽기 전용 턴은 읽기 전용 집행을 알린 프로바이더에만 준다.** 위 결정의 "프로바이더와 무관하게 읽기 전용"은 AGY에서 성립하지 않는다. AGY는 읽기 전용과 무인 권한을 집행하지 못해 그런 턴을 `capability_unavailable`로 거절한다(`providers/mod.rs:116-151`, 커밋 `705a84d21`). 기능 표지 `providers.agy_read_only`는 `disabled`다(`capability/misc.rs:136-140`, `af-protocol/src/capabilities.rs:74`). 그래서 저장소 트리의 AGY 봇 턴은 읽기 전용으로 내려 돌리지 않고, 화면에 이유를 보이고 거절한다. **지금 코드에서 이 거절은 표지를 읽는 규칙이 아니다.** 검사 `ensure_provider_supports_permission`은 프로바이더 이름으로 분기한다(`providers/mod.rs:145-148`). 표지 행은 경로가 없는 고정값이고(`capability/misc.rs:136-140`), 검사 쪽에 그 행의 상태를 읽는 코드가 없다. `rg ProvidersAgyReadOnly`로 찾은 곳은 오류 객체와 거절 응답을 만드는 자리뿐이다(`providers/mod.rs:135,302`). 표지를 `available`로 바꿔도 거절은 그대로다. 사람 결정의 문구가 코드와 맞으려면 검사가 표지 행의 상태를 읽어야 하고, 그 전환을 §5.6 H4의 7번에 의무로 적었다. 같은 구조의 다른 제품도 같은 규칙을 문서에 적는다. 읽기 전용은 그 능력을 알린 프로바이더에만 주고 나머지는 서버가 거절한다는 것이다(`leonvanzyl/codeden`의 `docs/security.md:132`, `fd7492fd1`, 2026-12-08 열람).

| 견준 길 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| **(가) 이유를 보이고 거절한다 `[사람 결정]`** | 권한을 정하는 단일 입구가 내린 권한을, 봇 턴에서 프로바이더 지원 검사가 도는 여섯 자리에 그대로 넘긴다(§5.6 H4의 6번). 거절 문구 | 읽기 전용이라고 보인 턴은 읽기 전용이 실제로 집행되는 프로바이더에서만 돈다. 새 코드에 프로바이더 이름 분기를 더하지 않는다 | 저장소에 연결된 AGY 봇의 1:1 턴과 쓰기 가능 세션의 AGY `@봇` 턴이 돌지 않는다. 검사 여섯 자리 가운데 다섯이 지금은 cwd 없이 권한을 다시 계산하므로, 고치지 않으면 저장소 트리의 AGY 턴이 통과한다. failover 후보 거름이 그 가운데 하나다(`bot_chat_runner.rs:3801-3805`) |
| (나) AGY에 한해 D5의 경로 규칙 아래에서 쓰게 둔다(H5 (가)의 처음 문구) | `agy_acp.rs`의 판정 함수 | AGY 봇이 저장소에서 계속 돈다 | H4 (나)와 어긋난다. 봇의 변경이 `af` run을 거치지 않고 저장소에 들어가는 길이 한 프로바이더에 남는다. 같은 설정이 프로바이더에 따라 쓰기와 읽기 전용으로 갈린다 |
| (다) AGY 봇을 저장소에 연결하지 못하게 설정 단계에서 막는다 | 봇 설정 검증과 화면 | 턴을 보낸 뒤에 실패하는 일이 준다 | 세션 `@봇` 턴은 봇의 연결과 무관하게 세션 cwd에서 돈다(`bot_chat_runner.rs:4880-4884`). 설정 단계만으로는 막지 못하고 턴 시점의 거절이 어차피 필요하다 |

  **다시 여는 조건.** 둘이 다 있어야 한다. (1) §5.6 H4의 7번(검사를 표지 행의 상태로 판정)이 끝나 있고 `providers.agy_read_only`가 `available`이 된다. (2) AGY 어댑터가 읽기 전용·무인 권한을 실제로 집행하게 하는 변경이 들어오고, 그 같은 변경이 아래의 둘째 거절을 지우거나 같은 표지로 판정하게 바꾼다. 거절은 두 겹이기 때문이다. 첫 겹은 `ensure_provider_supports_permission`이다. 둘째 겹은 AGY 전송 첫머리의 검사다(`agy_acp.rs:3447-3455`, 들어가는 자리는 `providers/drivers.rs:524-525`). 둘째 겹은 권한 값만 보고 표지를 읽지 않는다. 표지 id를 쓰지 않아 위의 `rg ProvidersAgyReadOnly` 목록에도 잡히지 않는다. 그래서 7번을 끝내고 표지만 바꿔서는 실제 턴이 여전히 거절된다. 둘째 겹을 지금 표지 판정으로 바꾸지 않는 까닭은 집행이 생기기 전에 표지가 잘못 켜져도 한 겹이 남게 하려는 것이다. 7번 전에는 `providers/mod.rs:145-148`의 이름 분기도 함께 고쳐야 한다. 거절 문구는 지금 영어 상수 하나다(`providers/mod.rs:118`). 저장소 트리 턴에 보일 문구는 구현 조각이 사람 승인을 받는다.

### H5. 집행을 시험할 수 없는 프로바이더(Claude·Codex)의 저장소 쓰기

- **하려던 것.** D5의 제외를 세 프로바이더에 똑같이 건다.
- **막는 것.** 셋이다.
  1. Claude와 Codex의 집행은 외부 CLI 안에 있다. Desk가 만든 인자 문자열을 보는 시험은 CLI가 막는지를 보여 주지 못하고(`IMPLEMENTER-GUIDE.md:59`), 실제 집행을 보는 시험은 유료 모델 호출이라 둘 수 없다.
  2. Codex 매핑이 넘기는 것은 `sandbox_mode="workspace-write"` 등 세 설정뿐이고 경로 규칙이 없다(`providers/codex.rs:264-271`). Codex CLI에 경로 제외 설정이 있는지, Claude CLI가 허용 규칙 위에 경로 거부 규칙을 얹을 수 있는지, 두 CLI가 심볼릭 링크를 어떻게 푸는지는 `[미확인]`이다.
  3. `CONTRACTS.md:1407`은 차단 수단을 OS 샌드박스(Seatbelt, `bwrap`, AppContainer)로 적는다. `server-rs`에는 그 수단이 없다. 프로바이더 실행 파일을 감싸는 것 없이 바로 띄우고(`providers/drivers.rs:345-392`), `rg 'sandbox-exec\|seatbelt\|bwrap\|AppContainer\|Landlock'`는 `server-rs/crates/af-desk-server/src`에서 0건이다. `server-rs/crates` 전체에서 걸리는 두 줄은 린트의 문자열 목록(`af-arch-lint/src/agy_terms/patterns.rs:43`)과 시험 메시지(`af-desk-server/tests/claude_session_isolation.rs:900`)다. 한편 채택된 ADR-0024 §2.4는 Claude와 Codex의 작업 폴더 쓰기를 CLI 인자로 연다.
- **고를 수 있는 길.**

| 길 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| (가) 닫는다. 저장소 트리에서 Claude·Codex 봇 턴은 읽기 전용이고, AGY만 D5의 경로 규칙 아래에서 쓴다 | ADR-0024 §2.4 개정, 두 어댑터의 인자 생성 층, 재개 결속 해시, 화면 문구 | 남는 집행이 전부 시험되는 장치다. `CONTRACTS.md:1351,1407`을 시험으로 지킨다 | 나간 기능을 두 프로바이더에서 거둔다. 같은 설정이 프로바이더에 따라 다르게 동작한다 |
| (나) 연다. CLI 규칙으로 제외를 넘기고, CLI 판마다 사람이 수동으로 한 번 확인한 기록을 남긴다 | 두 어댑터의 규칙 문자열, 수동 확인 절차와 기록 위치, CLI 판 고정 | 기능이 그대로다 | 자동 회귀 시험이 없다. CLI가 바뀌면 조용히 열릴 수 있다. Codex CLI가 경로 제외를 받는지부터 확인해야 한다. 수동 확인 자체가 모델 호출을 쓴다 |

- **사람 결정: (가), 2026-12-08.** 닫는다. 설계 담당 의견도 (가)였다. H4가 (나)로 정해져 이 항목은 H4에 흡수됐다. 저장소 트리의 봇 턴에는 어느 프로바이더에도 쓰기를 주지 않는다. Claude와 Codex는 읽기 전용으로 돌고, AGY는 H4의 후속 결정에 따라 거절된다.

### 5.6 결정에 따른 후속 의무

이 ADR은 아래 어느 것도 수행하지 않았다. 각 줄은 별도 이슈·브랜치·PR의 일이다.

**H1 (가) — 위임 제출·완료 검증을 계약대로.**

1. `IMPLEMENTER-GUIDE.md` §8의 설계 변경 절차로 이슈를 연다.
2. **코드보다 먼저** `design/model/src/bin/delegation_model.rs`를 새로 만든다(ADR-0002 §2.4 Lane 1, `:47`). 다루는 것: 승인 CAS의 1회 소비, 멱등 제출, 세 조건의 논리곱으로만 `DONE_VERIFIED`, estop·취소와의 경합, 영수증 봉인 1회. 변이 넷(조건 하나를 빼고 완료, `run.done` 해시 없는 완료, 승인 재사용, estop 뒤 제출)마다 반례를 보고 설계에서 반례 0을 본 뒤에 구현한다.
3. `CONTRACTS.md` §26.2가 TS 파일 이름으로 가리키는 자리를 Rust 쪽으로 고치는 계약 개정을 사람 검토로 올린다. 조건·필드·해시 정의는 바꾸지 않는다. 예외는 7번 하나다. 사람이 승인한 `estop_epoch` 조건을 `:1362`에 더한다. 2026-12-08 개정 시점에 호출기 표기는 이미 Rust 경로다(`CONTRACTS.md:1362-1363`, 커밋 `7b741403e`). 표기로 남은 곳은 `test-tamper-gate.ts`를 적은 두 줄이다(`:1366,1369`).
4. §5 H1 표의 일곱 줄을 구현한다: `--project`와 `project.id`·`.summary.sha`·`.summary.verify` 확인, `--watch --events`의 `run.done` 줄 원문 해시(`--after-seq` 이어 받기 포함), 변조 판정과 `tamperVerdictSha256`, 영수증 8필드와 `af_run` 산출물 봉인, `origin` 형식, 결정적 `--request-id`와 `stepId` 형식, `bot_approvals` 소비 결속. 줄마다 "끄면 실패" 시험을 둔다. 2026-12-08 개정 시점에 `origin` 형식과 `stepId`의 글자 형식은 이미 일치한다. `--request-id`는 UUIDv5로 바꾸는 것에 더해, `stepId`와 run 키를 request-id보다 먼저 정하도록 만드는 순서를 바꿔야 한다. run 키는 봇 출처와 카드 없는 룸 위임 두 갈래 모두다(`delegation.rs:701,705-707`, §5 H1 표).
5. 변조 판정은 삭제된 테스트 파일을 직접 봐야 한다. `af-adr-lint`는 삭제 파일의 내용 규칙을 건너뛰므로(`af-adr-lint/src/rules.rs:31-33`) 그대로 재사용할 수 없다.
6. Desk는 `af`의 읽기 동사만 부른다. 원장 파일을 열지 않는다. 유료 모델 호출 시험을 쓰지 않는다.
7. 제출을 estop 시점에 묶는다(사람 승인, 2026-12-08. §5 H1의 후속 결정). 승인 CAS 때 읽은 `estop_epoch`를 제출까지 들고 가서 `af start`를 부르기 직전의 값과 견준다. 다르면 `af start`를 부르지 않고 사유 `estop`으로 실패 처리한다. 계약 문구(`CONTRACTS.md:1362`)는 구현 계획의 WP-10에서 고친다. 3번의 "바꾸지 않는다"에 둔 예외가 이것이다. 계약에 이미 있는 `desk_flags.estop` 깃발 재확인은 그대로 두고 그 옆에 더한다. 2번의 모델에서는 성질 둘이 이 자리를 본다. 깃발 재확인은 E1이고 변이 `submit_after_estop`이 본다. 이 비교는 E3이다. E3은 변이가 아니라 계약 문구 그대로의 설정(깃발만 봄)이 반례를 낸다: 승인 소비, estop 켬, estop 끔, `af start`의 순서다(구현 계획 WP-9 브랜치의 커밋 `9459b2fc5`, `design/model/README.md:275,283,285,290`). 시험: 승인과 제출 사이에 긴급 정지를 켰다가 끈 경우 `af start`가 불리지 않는가. 비교를 끄고 깃발만 보면 실패해야 한다.

**H2 (가) — 결합 키를 바꾸지 않는다.**

1. D1이 "Desk 밖 워커 비율"을 낸다.
2. 끝난 run 30건에서 그 비율이 절반을 넘으면 (나)(`af-calls.jsonl`의 선택 키, `CONTRACTS.md:626` 개정)를 다시 묻는다. 그 전에는 `af-calls.jsonl`과 원장의 형식을 건드리지 않는다.

**H3 (가) — 집계 결과를 보관하지 않는다.**

1. D1은 파일로만 낸다. 서버 DB와 투영 DB에 표나 열을 더하지 않는다.
2. P1의 관측 단위는 리뷰 제출이 보관될 때까지 0이다. 이것은 이 결정의 알려진 결과다.
3. 리뷰 게이트 1단계가 보관을 설계하면 그 변경이 계약 개정(`CONTRACTS.md:781,1190,1194`, 필요하면 `:1177-1186`)을 함께 올린다.

**H5 (가) — Claude·Codex 봇의 저장소 쓰기를 닫는다.**

1. D5의 3번을 구현한다. 두 어댑터의 `launch`에서 cwd가 저장소 트리인 `BotWorkspaceWrite` 턴을 읽기 전용 인자로 내린다(`providers/claude.rs:1051,1101-1109`, `providers/codex.rs:492-493,519-526,568-571`). 격리 작업 공간 cwd의 쓰기는 그대로 둔다. **H4 (나)의 1번이 이 줄을 대체한다.** 프로바이더 지원 검사가 어댑터의 `launch`보다 먼저 돌므로(`providers/mod.rs:65-69`) 어댑터에서 내리면 검사가 내리기 전 권한을 본다.
2. D5의 1·2번(경로 규칙과 AGY 집행)을 같은 변경에 넣는다. 닫는 범위와 남는 범위가 한 번에 맞아야 한다.
3. 재개 결속 해시와 화면 문구가 유효 권한을 따르게 한다. "작업 폴더 수정"을 고른 Claude·Codex 봇이 저장소 턴에서 읽기 전용으로 돈다는 것이 화면에 보여야 한다.
4. **ADR-0024 §2.4의 개정은 별도 변경으로 한다.** 이 ADR은 ADR-0024를 고치지 않았다. 개정 전까지 두 문서가 다르며, 저장소 트리의 봇 턴에 대해서는 이 결정이 뒤의 것이다. 개정문은 이 절을 가리킨다.
5. 시험은 §6의 "D5 경로 규칙(AGY)"과 "D5 강등" 두 줄이다. `docs/qa/regression-scenarios.md`에 봇 쓰기 시나리오를 더한다.
6. 다시 여는 조건은 §5 H5에 따로 적지 않았다. 이전 판의 "§5 H5에 적은 둘"은 가리키는 곳이 없는 참조였다. H5는 H4에 흡수됐으므로 §5 H4의 다시 여는 조건(격리 worktree)을 따른다. 집행을 CLI에 넘기는 조건은 §4.3의 Class 문단에 있다.

**H4 (나) — 봇의 저장소 쓰기를 닫는다.**

1. 강등을 프로바이더 어댑터가 아니라 봇 턴 권한을 정하는 단일 입구 한 곳에 둔다. 입구가 cwd의 종류를 입력으로 받는다. cwd가 저장소 트리(cwd나 그 조상에 `.git` 항목이 있거나 cwd에 `.agent-flow`가 있음)이면 `BotWorkspaceWrite`를 `ReadOnly`로 내린다. H5의 1번(어댑터별 강등)은 이 입구로 대체한다. 입구의 모양은 둘을 견줬다. (ㄱ) 권한 계산이 cwd 종류를 필수 입력으로 받는다. 운영 호출처 여덟(§4.3의 3번)이 값을 주지 않으면 컴파일되지 않아 빠뜨릴 수 없다. 대신 여덟 곳을 모두 고친다. (ㄴ) cwd를 받는 래퍼를 따로 둔다. 기존 함수의 모양이 그대로다. 대신 기존 함수를 직접 부르는 곳이 남으면 강등을 건너뛰고, 그것을 막을 린트나 시험이 따로 든다. (ㄱ)으로 한다. 권한 규칙에서는 빠뜨린 호출처가 조용히 열리는 쪽이 더 나쁘다.
2. 재개 결속 해시와 화면 문구가 유효 권한을 따르게 한다. 저장소에 바인딩된 봇에서 "작업 폴더 수정"이 저장소 턴에 적용되지 않음을 화면에 보인다.
3. ADR-0024 §2.2·§2.3·§2.4 개정은 별도 변경으로 한다. 개정문은 이 절을 가리킨다.
4. 시험: `resolved_permission_for_bot_turn_enforces_fail_closed_b_plus_matrix`에 "저장소 트리 cwd × 쓰기 가능 맥락 3종(Direct, Session, Room) → 읽기 전용"을 더하고, 격리 작업 공간 cwd의 쓰기는 그대로인지 함께 본다. 강등을 끄면 실패해야 한다. `docs/qa/regression-scenarios.md`에 봇 쓰기 시나리오를 더한다.
5. 다시 여는 조건은 §5 H4에 적었다.
6. 내린 권한을 프로바이더 지원 검사 `ensure_provider_supports_permission`(`providers/mod.rs:141-151`)이 봇 턴에서 도는 모든 자리에 넘긴다(§5 H4의 후속 결정). 읽기 전용 집행을 알리지 않은 프로바이더(지금은 AGY)의 저장소 트리 턴은 `capability_unavailable`로 거절되고, 화면에 이유가 보여야 한다. 새 코드에 프로바이더 이름 분기를 두지 않는다. 시험은 셋이다: 저장소 트리 cwd의 AGY 봇 턴이 프로바이더 프로세스를 띄우지 않고 거절되는가, 요청 시점에 HTTP 거절이 돌아오는가, failover 후보에서 AGY가 빠지는가. 내린 권한을 넘기는 것을 끄면 각각 실패해야 한다. 지금 봇 턴에서 검사가 도는 자리는 여섯이다. 앞의 다섯은 cwd 없이 `for_bot_turn`으로 권한을 다시 계산하고, 여섯째는 요청에 실린 권한을 본다. 하나라도 내리기 전 권한을 보면 저장소 트리의 AGY 턴이 `BotWorkspaceWrite`로 통과한다. 개정 리뷰 1라운드는 이 자리를 다섯으로 셌고 그룹 룸의 패스가 빠져 있었다. 같은 검사가 봇 턴이 아닌 곳에서도 돈다. 세션 자신의 턴(`session_runner.rs:6294-6298`)과 삼각 검증(`triangulation/runtime.rs:125,443`)이다. 그 셋은 `for_bot_turn`을 쓰지 않아 이 의무의 대상이 아니다.
   - 요청 시점의 사전 검사(`bot_chat_runner.rs:924-929`). 라우트가 이 결과로 HTTP 거절을 바로 돌려준다(`routes_batch3/bots_platform.rs:4300,6125`). "이유를 보인다"가 성립하는 경로다.
   - `resolve_with_spec`(`bot_chat_runner.rs:2301-2310`).
   - 패스 실행(`bot_chat_runner.rs:2758-2765`).
   - failover 후보 거름(`bot_chat_runner.rs:3801-3806`).
   - 그룹 룸의 패스 실행(`room_runner.rs:1736-1743`).
   - `try_launch`(`providers/mod.rs:65-66`). 검사가 어댑터의 `launch`보다 먼저 돈다. 요청을 채우는 자리가 내린 권한을 실어야 한다. 봇 쪽에서 확인한 호출처는 `bot_chat_runner.rs:1991,2854`와 `room_runner.rs:1822`다. `routes_batch3/bot_genui_skills.rs:445`의 호출은 이 의무의 대상이 아니다. `for_bot_turn`(`providers/mod.rs:852`)을 거치지 않고 `ResolvedPermission::from_parts(NoTools, UnattendedReject, true)`로 값을 고정해 싣는다(`routes_batch3/bot_genui_skills.rs:439-443`).
7. 프로바이더 지원 검사를 프로바이더 이름 분기에서 표지 판정으로 바꾼다(구현 계획의 WP-6에 넣는다). 지금은 `provider == SupportedProvider::Agy`로 분기하고(`providers/mod.rs:145-148`) `providers.agy_read_only` 행(`capability/misc.rs:136-140`)의 상태를 읽지 않는다. 바꾼 뒤에는 검사가 그 행의 상태를 읽고, 상태가 `available`이 아니면 그 프로바이더에 읽기 전용·무인 권한의 턴을 주지 않는다. `af.worker.agy`가 핸들러에서 행의 상태를 읽는 것과 같은 배선이다(ADR-0027 `:68`). 이것만으로 실제 AGY 턴이 풀리지는 않는다. AGY 전송 첫머리의 둘째 거절(`agy_acp.rs:3447-3455`)이 표지를 읽지 않고 남아 있기 때문이다. 둘째 거절은 이 의무에서 건드리지 않는다. AGY 집행을 구현하는 변경이 같은 변경 안에서 지우거나 같은 표지로 판정하게 바꾼다(§5 H4의 다시 여는 조건). 7번이 하는 일은 그때 `ensure_provider_supports_permission` 쪽을 다시 고치지 않게 하는 것이다. 시험은 둘이다. 지금 두는 시험은 단위 수준이다: 표지 행의 상태를 `available`로 둔 구성에서 검사 함수가 같은 권한을 거절하지 않는가. 검사가 표지를 읽지 않게 되돌리면 실패해야 한다. 다시 열 때 두는 시험은 실서버 턴 수준이다: 표지가 `available`인 서버에서 저장소 트리의 AGY 봇 턴이 `capability_unavailable` 없이 전송 시작까지 가는가. 둘째 거절을 남겨 두면 실패해야 한다.

---

## 6. 검증 계획

유료 모델 호출은 없다. 전부 합성 입력 재생이나 원장 집계다.

| 대상 | 방법 | 끄면 실패 |
|---|---|---|
| D1 집계기 | 합성한 `af` 읽기 출력 넷(board, summary, events, cost)을 입력으로 기대 보고서와 바이트 비교. 사례: 완료 run, 명령으로 중단된 run과 보류 승격으로 중단된 run(둘 다 분류 3 하나에 들고 사람 중단 비율은 `-`로 나와야 한다), 이벤트가 온전한데 `run.aborted` 줄이 없는 중단 run(분류 3의 "중단(레코드 없음)" 줄로 가야 한다), `desired == aborted`인데 `intent_pending == true`인 run(이벤트 파일 없이 "진행 중"으로 가야 한다), `run.blocked` 뒤 `takeover`를 거친 run, 호스트 세션 run(`calls[].kind`가 전부 `host`), 비용 호출이 0건인 run과 비용 파일이 없는 끝 상태 run(둘 다 분류는 그대로이고 Desk 밖 워커 비율의 분모에서 빠져야 한다), 비용 파일의 run id가 키의 run과 다른 run(분류 2로 가야 한다), 1,000건을 넘어 `--after-seq`로 이어 받은 run, seq가 빠진 run, `prs[]`에 `merged: true`인데 `evidence.review`가 없는 run, 관찰 게이트 하나가 `fail`인 run, 끝나지 않은 `BLOCKED` run, 거부된 시작 요청, 프로젝트가 둘인 board | 분류 순서를 바꾸면 중단 사례가 다른 줄로 간다. 사람 중단 비율을 행위자 종류로 세게 바꾸면 `-`가 아닌 값이 나와 실패한다. `run.aborted` 줄이 있는지 보는 것을 끄면 레코드 없는 중단이 세부 줄 없이 세져 실패한다. `intent_pending` 검사를 끄면 중단 대기 run이 "입력 불완전"으로 간다. seq 검사를 끄면 빠진 run이 분모에 들어간다. `requests[]` 분리를 끄면 run 분모가 늘어난다. `prs[]` 읽기를 끄면 미검증 병합이 0이 된다. `observed[]` 읽기를 끄면 규칙 위반 잔존이 0이 된다. `af cost` 읽기를 끄면 Desk 밖 워커 비율을 내지 못한다. 비용 파일이 없는 run을 "Desk 워커"로 세게 바꾸면 그 비율의 분모가 늘어 실패한다 |
| D1 문맥 효율 지표 | 합성한 사용량 CSV를 입력으로 기대 표와 바이트 비교. 사례: 급감이 없는 스레드, 급감이 두 번 난 스레드, 정확히 65%로 내려간 줄(급감), 앞 값이 10,000보다 작은 감소(급감 아님), `lastContextTokens`가 0인 줄이 섞인 스레드, 모든 줄이 0인 스레드, 프리픽스가 바뀐 스레드, 유휴 간격이 구간 경계에 걸친 줄, 줄이 섞여 들어온 두 스레드, 따옴표로 감싼 셀이 있는 줄, 머리줄이 다른 CSV | 캐시 적중 비율의 분모에서 `cacheWriteTokens`를 빼면 기대값이 달라진다. 급감 기준을 끄면 급감이 0이 된다. 0인 줄을 빼는 것을 끄면 0으로 내려간 줄이 급감으로 세진다. 앞 값 하한을 끄면 작은 문맥의 감소가 급감으로 세진다. 스레드를 가리지 않고 이웃을 잡으면 급감이 늘어난다. 따옴표 처리를 끄면 열이 밀린다. 머리줄 검사를 끄면 다른 CSV가 통과한다 |
| D4 등록 | 등록 전: 새 checkout에서 게이트 명령의 콜드 실행 시간과 `<target_ref>`가 풀리는지를 사람이 run 하나로 확인. 등록 후: 끝난 run의 `af status --project <id> --run <run> --summary`에서 `observed[]` 집계. 게이트를 다시 돌린 값은 쓰지 않는다 | 해당 없음(설정 변경) |
| D5 경로 규칙(AGY) | `agy_acp.rs`의 실제 판정 함수에 경로 5종 × 맥락 2를 넣는 단위 시험. cwd 안의 보통 파일과 격리 작업 공간 쓰기가 그대로 허용되는지 함께 확인 | 제외를 끄면 열 사례의 쓰기가 허용으로 바뀐다 |
| D5 강등(H4 (나)의 단일 입구) | 저장소 트리 cwd와 격리 작업 공간 cwd 각각에서 권한 입구가 내는 유효 권한을 비교하고, Claude·Codex 어댑터가 그 권한으로 내는 인자를 함께 본다. 이 시험이 보는 장치는 Desk 안의 강등 분기다. CLI의 집행을 본다고 주장하지 않는다 | 강등을 끄면 저장소 트리 cwd에서 쓰기 권한과 쓰기 인자가 나온다 |
| H4 후속(AGY 거절) | 저장소 트리 cwd의 AGY 봇 턴에서 셋을 본다: `capability_unavailable`로 거절되고 프로바이더 프로세스가 뜨지 않는가, 요청 시점에 HTTP 거절이 돌아오는가, failover 후보에서 AGY가 빠지는가. 읽기 전용 설정의 AGY 턴에 대해 첫째를 보는 시험이 이미 있다(`tests/s8_bundle_1/agy_ro_failclosed_e2e.rs:210,616`). 표지 판정(§5.6 H4의 7번)은 표지 행의 상태를 `available`로 둔 구성에서 거절이 풀리는지를 본다 | 여섯 자리 가운데 하나에서 내린 권한을 넘기지 않으면 그 자리의 사례가 통과한다. 검사가 표지를 읽지 않으면 표지를 바꿔도 거절이 그대로다 |
| 공통 | `sh tools/lint-diff.sh --staged` 위반 0, `sh tools/check-adr-ci.sh` 종료 코드 0 | — |

**표본 관문.** D1과 D4에만 적용한다. 아래를 채우기 전에는 두 항목의 어떤 값도 차단·승격·자동 조치의 근거로 쓰지 않는다. D5와 H1은 근거가 계약이라 이 관문을 타지 않는다. 관문은 둘이고 단위가 다르다.

run 단위 관문은 D1의 run 쪽 지표와 D4에 쓴다.

1. 끝 상태에 이른 `af` run 30건 이상 또는 14일 중 늦은 쪽(리뷰 게이트 노트 §6.2의 1번과 같은 기준).
2. 그 30건에서 D1의 완료 비율과 Desk 밖 워커 비율이 기록돼 있다.
3. 미실행과 입력 불완전은 통과로 세지 않는다.

스레드 단위 관문은 D1의 문맥 효율 지표에 쓴다(2026-12-08 개정에서 더함). 사용량 CSV에는 run id가 없어 run 단위 관문으로는 이 지표의 표본을 잴 수 없다. P2의 재개 후보(§4.4)와 P14의 재개 조건 4번(§4.5)은 이 관문을 가리킨다. 수는 초안이고 사람이 확정한다.

1. 내보낸 범위 안에서 턴이 20개 이상이고 문맥이 측정된 스레드(§4.1의 정의)가 30개 이상이다.
2. 내보낼 때 `from`과 `to`를 명시했고, 보고서에 그 범위가 적혀 있다.
3. 문맥 미측정 스레드와 입력 불완전은 표본으로 세지 않는다.

**형식 모델.** 이번 작업에서 모델은 실행하지 않았다.

| 항목 | 모델 의무 |
|---|---|
| D1, D4 | 없다. 전이를 바꾸지 않는다 |
| D5 | 순수 경로 판정과 인자 강등이라 모델 대상이 아니다. `IMPLEMENTER-GUIDE.md:167`의 예외로 사유를 이슈에 적고 거부 시험으로 대신한다 |
| H1 (가, 결정됨) | **있다.** 코드보다 먼저 `delegation_model.rs`를 새로 만든다(§5.6) |
| P1 강제를 열 때 | **있다.** `review_gate_model.rs`에 변이를 먼저 넣는다(§4.4) |
| H2 (가), H3 (가) | 없다. 아무것도 바꾸지 않는 결정이다 |
| H5 (가), H4 (나) | ADR 문구 개정과 권한 강등이고 전이를 바꾸지 않는다. `IMPLEMENTER-GUIDE.md` §8의 설계 변경 절차를 탄다 |
| P14(R2)를 재개할 때 | 없다. 읽기 전용 도구여야 한다(§4.5) |

---

## 7. 결과

- 발표의 여덟 형태·네 실패 유형·네 메모리 계층·세 권고 가운데 이 저장소에 새로 들어오는 것은 관찰 장치 둘(D1, D4)이다. 발표에서 온 차단 장치는 0개다.
- 발표와 별개로, 격차 조사에서 드러난 계약 위반 하나(D5)를 호스트가 판정하는 경로에서 차단 장치로 고친다. 사람이 2026-12-08에 H1·H2·H3·H5를 (가), H4를 (나)로 정했다: 위임 검증은 계약대로 구현하고, 결합 키와 집계 보관은 바꾸지 않고, 저장소 트리의 봇 턴에는 쓰기를 주지 않으며 저장소 변경은 `af` 위임으로만 한다. 같은 날의 후속 결정으로 읽기 전용 턴은 읽기 전용 집행을 알린 프로바이더에만 준다. Claude와 Codex는 읽기 전용으로 돌고, AGY는 이유를 보이고 거절된다(§5 H4).
- 문맥 외부화 재귀 호출(R2)은 거부에서 보류(P14)로 옮겼다. 근거 등급은 채워졌고, 우리 데이터 대응과 끼울 호출 자리가 없다는 점이 남는다(§4.5). 2026-12-08 개정에서 재개 조건 하나(D1의 문맥 효율 지표가 긴 세션의 낭비를 보임)와 재개할 때의 둘째 모양(`afdesk_ro` 뒤의 읽기 전용 문맥 저장소 도구)을 더했다. 실험은 시작하지 않았다.
- 압축 개선(P2)에는 재개 후보 하나를 적었다. 호스트가 CLI 자체의 컴팩션을 거는 때를 정하는 방식이고, ADR-0022 `R1-B`의 구체안이다(§4.4). `R1-B`의 선결 조건이 그대로 걸려 있다. 구현 조각이 아니다.
- 보류 항목은 ADR-0023 §2.5와 ADR-0022 §5.3의 정기 점검(메이저 모델·CLI 출시 시 또는 3–6개월) 때 §3 표와 §4.4의 재개 조건으로 다시 본다.
- 상태를 바꾸는 것은 여전히 `af` 동사뿐이다. D1은 `af`의 읽기 출력과 사람이 저장한 사용량 CSV만 읽는다. D4는 사람이 고치는 프로필 파일만 쓴다. D5는 봇 권한을 좁히기만 한다. TypeScript 쪽에 새 코드를 두지 않는다.

## 8. 확인하지 못한 것

- `af` 코어 쪽 사실: `evidence.review`·`evidence.integrity`의 동작, 리뷰어 독립 단위 판정, verify가 게이트에 넘기는 환경 변수와 기준 커밋.
- 프로바이더 CLI가 `.git`·`.agent-flow` 쓰기를 자체로 막는지, 거부 규칙으로 경로 제외를 표현할 수 있는지, 심볼릭 링크를 어떻게 푸는지. 이것은 CLI 안의 동작이라 저장소에서 확인할 수 없다. 다른 제품의 문서는 Codex의 workspace-write 샌드박스가 `.git`을 읽기 전용으로 둔다고 적는다(§4.3). 우리가 쓰는 Codex 판에서 그런지는 확인하지 않았다.
- AGY가 읽는 설정·정책 파일이 어느 것인지. 확인되기 전에는 "에이전트가 자기 CLI의 허용 목록 파일을 쓰는 것"을 D5의 보호 대상에 넣지 않는다(§4.3).
- 계약대로 동작하는 `af`의 board·summary 응답에 `run_done_event_sha256`이 실제로 없는지(H1의 `[추정]`).
- `items`·`turns`의 보존. `storage_maintenance.rs`의 `DELETE FROM`은 열 곳이다: `events` 기한 삭제(`:468`), `blob_pin`(`:510,563`), 룸·봇 대화 메시지와 그 부속(`:645,648,658,698,702,714`), 임시 blob(`:904`). `items`나 `turns`를 지우는 문장은 이 파일에 없다. 이전 판의 "`:468` 한 곳"과 "이력 삭제 큐가 `items`·`turns`를 지울 수 있다"는 틀렸다. 다른 파일(세션 삭제 등)의 삭제 경로는 보지 않았다.
- 리뷰 게이트 노트의 E6–E46 수치(재계산하지 않음), main CI red의 실패 stage 분포.
- 발표 영상의 발표일, 슬라이드 이미지 안에만 있을 수 있는 수치, 인용 논문의 동료 심사 여부(1단계 근거 문서 A §6).
- 2026-12-08 개정에서 다시 읽지 않은 것: §1.1의 런타임 값(run 원장, 제어 원장, Desk DB 집계, `kit.json`)과 §5 H4 표의 로컬 사용량. 첫 판이 읽은 값 그대로다.
- `af` 쪽 사실은 `af` 저장소의 `main@7860e265`에서 읽었다(2026-12-08): `af-events/1`의 속성 집합, `af-cost/1`의 `calls[].kind`, `.summary.observed[]`, `run.aborted`를 `controller`로 적는 두 자리. 이 저장소의 kit에 고정된 `af` 판이 같은지는 확인하지 않았다. 실제 원장의 `run.aborted` 줄로 행위자 종류를 확인하지도 않았다.
- 사용량 쪽이 §4.1의 문맥 효율 지표와 같은 값을 이미 내는지는 서버 쪽에서 확인해 §2의 규칙 1 예외 문단에 적었다. 웹 화면이 받은 값을 다시 스레드 단위로 묶는지는 보지 않았다.
