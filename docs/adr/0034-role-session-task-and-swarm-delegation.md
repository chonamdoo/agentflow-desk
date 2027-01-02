# ADR-0034: 역할 세션의 task·swarm 위임 — 호스트 소유, 프로바이더 무관, 삭제 전제

- **상태**: 제안 (Proposed)
- **날짜**: 2026-12-09
- **기준 커밋**: `origin/main@ee2d396c`
- **적용 범위**: `server-rs/crates/af-desk-server/src/orchestration/`, `session_runner.rs`, `bot_chat_runner.rs`의 하위 에이전트 실행기, `design/SPEC/CONTRACTS.md` §18.4, `design/model/src/bin/swarm_board_model.rs`. 이 ADR은 설계 제안이며 코드·계약·모델을 고치지 않는다. 채택은 `IMPLEMENTER-GUIDE.md` §8 순서(모델 → SPEC → 코드)를 따른다.
- **관련 ADR**: [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0011`](0011-agy-routing-through-per-turn-desk-mcp-tools.md), [`ADR-0016`](0016-pm-readonly-briefing-mcp-and-codemode-experiments.md), [`ADR-0028`](0028-agy-first-class-provider-and-terms-boundary.md), [`ADR-0030`](0030-leader-delegation-bridge.md), [`ADR-0033`](0033-agent-shapes-measurement-first-adoption.md)

**결정 한 줄:** 홈과 PM 역할 세션의 위임을 두 가지로 나눈다. **task**는 같은 턴 안에서 끝나는 읽기 전용 하위 에이전트이고, **swarm**은 `af` run으로만 쓰고 `run.done`으로만 끝나는 워커 묶음이다. 둘 다 Desk 호스트가 실행하며, 부모 모델은 루프백 MCP 도구 호출로만 요청한다. 그래서 부모와 자식의 프로바이더(claude·codex·agy)에 상관없이 같은 경로를 탄다. 모델은 호출마다 부모가 고르고 호스트는 허용 여부만 검사한다. task는 Class B로 별도 서버(`afdesk_task`)에 격리해, 그 서버를 떼어 내면 남는 코드와 계약이 바뀌지 않게 한다.

---

## 1. 배경 — 확인한 사실 (`origin/main@ee2d396c`, 읽기 전용)

| # | 사실 | 근거 |
|---|---|---|
| F1 | PM의 `afdesk_pm` 도구는 5개이며 하위 에이전트 도구가 없다 | `orchestration/pm_mcp.rs:37-44`, `CONTRACTS.md` §18.4 |
| F2 | 위임 사다리 `DirectAnswer → ReadOnlySubagent → SingleWorker → ParallelBoard`가 있으나, 호출부가 모두 `code_change: true`로 불러 `ReadOnlySubagent`에 도달하지 않는다 | `orchestration/escalation.rs`, `pm_mcp.rs:1210`·`:1228`·`:1336`·`:1619` |
| F3 | 작성 시점(`ee2d396c`) 기준 역할 세션(orchestrator·pm)의 도구 프로필은 읽기 전용이었고 claude는 `Read,Grep,Glob`만, codex는 읽기 전용 샌드박스를 썼다. **`#5015` 이후** claude·codex·grok(및 agy 코드) 역할 세션 모두 읽기 전용 웹 검색·가져오기를 허용한다. 쓰기·편집·삭제와 외부 설치 MCP는 차단하고 서버가 붙이는 제품 MCP(`afdesk_pm`, 스킬 MCP 등)는 유지한다. 셸은 Claude·Grok·agy에서 막고 Codex는 `--sandbox read-only` 안에서 허용한다 | `session_runner.rs:211`, `providers/claude.rs:836-851`, `providers/codex.rs:255-258`, `#5015` |
| F4 | 봇에는 프로바이더 무관 하위 에이전트 실행기가 이미 있다. 슬롯마다 `harness`·`model`·`account_id`를 고르고, 최대 3개, 깊이 1, 읽기 전용이다 | `af-desk-db/src/read_bots.rs:195-215`, `bot_chat_runner.rs:3675`·`:5570`·`:5914` |
| F5 | agy 봇은 하위 에이전트 위임을 응답 글이 아니라 Desk MCP 도구 `delegate_subagents`로만 요청한다 | `agy_routing.rs:37`, ADR-0011, ADR-0028 T3 |
| F6 | agy PM 턴에는 `afdesk_pm`을 붙이지 않는다. agy 1.5.25가 읽기 전용 모드에서도 쓰기 도구를 실행해 도구 격리에 실패했다는 실측이 근거다 | `pm_runtime.rs:833`, ADR-0030 |
| F7 | agy 읽기 전용 턴은 macOS Seatbelt 샌드박스(`AFDESK_AGY_PM_SANDBOX=1`, 명시 옵트인)를 켜야 열린다. 켜지 않으면 `capability_unavailable`로 닫힌다 | #611, `providers/agy_sandbox_profile.rs`, `CapabilityId::ProvidersAgyReadOnly` |
| F8 | swarm 슬라이스는 이미 `provider`·`model`·`effort`를 슬라이스마다 고정한다. 단 `provider`는 `claude`·`codex`뿐이다 | `pm_mcp.rs:596-602`·`:655-661`, `migrations/20261208123000_pm_swarm_board/migration.sql`의 CHECK |
| F9 | agy를 `af` 워커로 쓰는 것은 2단계 범위(`HD-2 (나)`, `afdesk/7` 이후)이고, core는 아직 agy 워커를 띄우지 않는다 | `CONTRACTS.md` §18.4, core `crates/af-host/src/agy.rs:8` (`AGY_SPAWN_ENABLED = false`) |
| F10 | 단계 ④(`K >= 2`)의 사람 승인 CAS가 명세(`M2.md:136`)와 모델 17a(`design/model/README.md:328`)에는 있다. DB 함수(`pm_swarm.rs:903`·`:926`)도 있지만, 부르는 서버 경로가 없다 | `routes_batch3/sessions_inbox_orch.rs:2339-2420` |
| F11 | 홈 Orchestrator 프롬프트는 "PM에게 넘겨라"라고 지시하지만, 그런 도구가 없다. 계약은 `message_pm`(`noSpawn`)과 `get_all_status`(`afdesk.fleet-triage/1`)를 정의한다 | `session_runner.rs:548`, `CONTRACTS.md` §18.4 |
| F12 | 역할 세션에서 사용자가 친 슬래시 토큰은 이스케이프되지 않고 그대로 agy에 간다. 이스케이프는 사용자가 아닌 맥락에서만 한다 | `agy_acp.rs:1641-1657` |

[미확인] 봇 하위 에이전트 실행기(F4)를 `BotChatRuntime` 없이 역할 세션에서 부를 수 있는지는 확인하지 않았다. 결합도에 따라 공통 부분을 추출해야 할 수 있다.

## 2. 결정

### 2.1 두 기능의 정의

| | task | swarm |
|---|---|---|
| 목적 | 조사, 읽기, 비교, 리뷰. 부모 문맥 보호 | 코드 변경 |
| 쓰기 | 없음. 프로바이더별 읽기 전용 집행(F3·F7) | `af` run 안에서만. 선언한 `ownedPaths` 범위 |
| 도구 | `code` 또는 `research`(웹 포함) 프로필(§2.4a) | 프로바이더 워커 기본 |
| 완료 판정 | 없음. 결과는 정보이며 상태를 바꾸지 않는다 | `run.done`뿐 |
| 수명 | 부모 턴 안에서 끝난다. 부모 턴이 끝나거나 취소·정지(`host_boot_hold`·`scope_paused`·`project_paused`·개별 중단; 전역 E-Stop은 `#5237`·`ADR-0035 §11`으로 폐기)되면 같이 끝난다 | 턴과 무관하다. 보드 카드로 남는다 |
| 깊이 | 1. task는 task도 swarm도 띄우지 못한다 | 워커는 다른 워커를 띄우지 못한다 |
| 결과 전달 | 부모에게 요약 반환(상한 있음) | `read_worker_digest`, 보드 |
| 저장 | 새 테이블 없음. `events`에 `task.*` 기록만 | 기존 `pm_swarm_slices` |
| 실행기 | 봇 하위 에이전트 실행기 재사용(F4) | 기존 `af start` 경로 |
| ADR-0002 등급 | Class B | Class A(§18.4의 7대 가드) |

### 2.2 호스트 소유 원칙 — 프로바이더 무관의 근거

1. 부모 모델은 위임을 **MCP 도구 호출로만** 요청한다. 응답 글의 태그는 해석하지 않는다. 그래서 세 프로바이더가 같은 경로를 탄다(ADR-0011·ADR-0028 T3와 같은 규칙).
2. 역할 세션(홈·PM)에서는 프로바이더 내장 다중 에이전트 기능을 쓰지 않는다. agy의 `/swarm`·`/boost`·`/teamwork`와 `invoke_subagent`, claude의 내장 하위 에이전트 도구가 해당한다. 이유는 셋이다.
   - 호스트가 동시 실행 수·비용·취소·정지(`host_boot_hold`·`scope_paused`·`project_paused`·개별 중단)를 셀 수 없다. *(전역 E-Stop은 `#5237`·`ADR-0035 §11`으로 폐기.)*
   - 완료가 모델의 판단이 되어 `run.done` 규칙과 어긋난다.
   - 프로바이더마다 동작이 달라진다.
3. **사용자가 직접 친 팀 명령은 예외다(2027-01-01, `#4835`, 설계, 구현 전).** 서버가 작업 세션을 열어 원문 그대로 실행하고 추적한다(`CONTRACTS.md` §54.10). 2항의 세 이유는 이렇게 푼다: 동시 수와 사용량은 팀 카드와 환산 100만 상한으로, 완료는 사람의 확인과 `run.done`으로, 제공자 차이는 §33.3의 같은 상태로 푼다. 모델이 역할 세션 안에서 스스로 나누는 일은 2항 그대로 끈다. 끌 수 없는 제공자에서는 보인다.
4. 자식(task·워커)의 프로바이더도 호스트가 띄운다. 부모의 프로바이더는 자식의 프로바이더를 제한하지 않는다.

### 2.3 PM이 고르고 호스트가 상한을 건다

PM은 상황을 보고 도구를 고른다. 호스트는 `escalation::decide`(F2)를 **상한 판정기**로 써서, 고른 단계가 허용 범위 안인지 검사한다.

| 상황 | PM이 부를 도구 | 사다리 단계 | 호스트 상한 |
|---|---|---|---|
| 답이 바로 나온다 | 없음 | DirectAnswer | — |
| 여러 파일을 읽거나(`READ_FILES_PROMOTE = 4` 이상) 원시 출력이 클 것 같다(`RAW_OUTPUT_TOKENS_PROMOTE = 15,000` 이상). 조사·자료조사·리뷰·비교 | `run_task` | ReadOnlySubagent | 동시 3개, 사용자 턴당 합계 9개 `[제안]`. 순차 연결을 막지 않도록 호출 횟수가 아니라 항목 합계로 센다 |
| 코드 변경 1덩어리 | `start_session` | SingleWorker(단계 ③) | 사용자 턴당 1개(현행) |
| 경로가 겹치지 않는 코드 변경 2개 이상 | `plan_slices` → 사람 승인 | ParallelBoard(단계 ④) | 승인 CAS 1회 뒤 일괄 시작(현행 계약) |
| 변경 전에 조사가 필요하다 | `run_task` 다음 `plan_slices` | ③/④ | 둘 다 적용 |
| 시안이나 문구처럼 검사 명령이 없고 사람이 골라야 끝나는 일이 섞여 2개 이상(`#2631`, `CONTRACTS.md` §54, 표지 `sessions.pm_work_tasks`) | `plan_slices` → 사람 승인 | ParallelBoard(단계 ④) | 같은 승인 CAS. 작업마다 읽기 전용 Desk 세션 하나, 완료는 사람만 |

- 병렬은 기본값이 아니다(`#2631`, 2026-12-23 소유자). 소유자가 지시했거나 PM이 필요하다고 볼 때만 나눈다. 말, 명령, 스킬 어느 쪽이든 `plan_slices` 하나로 들어간다.
- `decide()`의 `code_change` 입력은 호출한 도구로 정한다. `run_task`면 거짓, `start_session`·`plan_slices`면 참이다. 이로써 F2의 도달 불가 단계가 열린다.
- PM이 상한을 넘는 단계를 부르면 도구 오류(`isError`)로 돌려준다. 거절 사유와 허용 단계를 함께 줘서 같은 턴에서 다시 고르게 한다.
- PM 프롬프트에 위 표를 넣는다. 지금 PM 프롬프트(`session_runner.rs:522`)는 `afdesk_pm` 도구와 단계를 언급하지 않는다.

### 2.4 모델 선택 자유

- `run_task`와 `start_session`·`plan_slices`는 항목마다 `{provider, model, effort}`를 받는다. swarm은 이미 받는다(F8). 빠지면 부모 세션의 프로바이더·모델을 쓴다.
- 호스트는 고르지 않고 **검사만** 한다.
  - 프로바이더가 켜져 있는가(`settings.providers.disabled`).
  - 소유자 계정으로 풀리는가(ADR-0028 T4, `subscription_owner_only_required`).
  - 그 역할에 필요한 능력이 있는가. agy task라면 `ProvidersAgyReadOnly`(F7)가 필요하다.
  - 워커라면 `af`가 받는 프로바이더인가(F8·F9).
- 자동 대체는 하지 않는다. 모델이나 계정이 없으면 오류를 PM에게 돌려주고, 다른 선택은 PM이 다시 부르는 것으로만 한다. 같은 종류 계정 자동 전환 금지(T4)와 core의 fallback 플래그 금지 규칙을 그대로 따른다.
- 요청 모델과 관측 모델을 따로 기록한다(`model_requested`·`model_observed`). task는 `task.finished` 이벤트에, 워커는 기존 카드 고정 모델 검사(모델 17a)에 기록한다.

### 2.4a 단계별 모델 조합

계획·구현·검토는 서로 다른 도구 호출이므로 단계마다 다른 모델을 쓸 수 있다. 모델은 호출 인자로 정할 뿐 고정된 파이프라인이 없으므로, 조합은 PM이 턴마다 새로 짠다.

| 단계 | 도구 | 모델을 정하는 곳 | 완료 판정 |
|---|---|---|---|
| 계획 | `run_task` (1–3개, 서로 다른 모델 가능) | task 항목의 `{provider, model}` | 없음. 결과는 PM이 `plan_slices`의 입력으로 쓴다 |
| 구현 | `start_session` / `plan_slices` | 슬라이스마다 `{provider, model, effort}` (F8) | `run.done` |
| 검토 | `af` 리뷰 게이트(core 계약), 추가로 `run_task` 읽기 리뷰 | core 리뷰어 설정 / task 항목 | 리뷰 게이트만 판정한다. task 리뷰는 참고 의견이고 완료를 바꾸지 않는다 |

시나리오는 열거하지 않는다. 아래 기본 동작을 PM이 턴 안에서 조합하며, 호스트는 조합의 모양이 아니라 각 호출의 한도만 검사한다.

| 기본 동작 | 도구로 표현하는 법 | 예 |
|---|---|---|
| 병렬 분산 | `run_task` 한 번에 항목 여러 개 | 자료조사 주제 3개를 동시에. 코드베이스의 서로 다른 모듈 3곳을 동시에 읽기 |
| 교차 검증 | 같은 질문을 서로 다른 `{provider, model}` 항목으로 | 같은 설계 질문을 Claude·codex·Neon에 동시에 묻고 PM이 차이를 정리 |
| 순차 연결 | `run_task` 결과를 다음 `run_task`나 `plan_slices`의 입력으로 | 웹 조사 → 비판 검토 → 계획. 조사 → 슬라이스 경로 선언 |
| 쓰기 위임 | `start_session`(1개) / `plan_slices`(2개 이상, 사람 승인) | 계획은 task로, 구현은 슬라이스마다 다른 모델로 |
| 검토 루프 | `run.done` 뒤 `run_task` 읽기 리뷰 → `message_session`으로 보완 지시 | 구현은 codex, 리뷰 의견은 Neon task. 완료 판정은 여전히 `run.done`과 리뷰 게이트 |

**task 도구 프로필.** 작성 시점(`ee2d396c`)에는 역할 세션 자신의 읽기 전용 도구에 웹이 없어(`claude.rs:836`, `Read,Grep,Glob`) task가 웹 조사의 유일한 통로였다. **`#5015` 이후**에는 역할 세션 자신도 읽기 전용 웹 검색·가져오기를 허용하므로(`ADR-0012`), `task`의 `research` 프로필은 병렬 분산·격리된 교차 모델 조사와 `task.finished` 질의·URL 감사 기록이 필요할 때 쓰는 경로로 역할이 좁혀진다.

| 프로필 | claude | codex | agy |
|---|---|---|---|
| `code` (파일 읽기) | `Read,Grep,Glob` | 읽기 전용 샌드박스 | `read`·`search`·`think` |
| `research` (파일 읽기 + 웹 검색·가져오기) | 봇 읽기 전용 목록 `Read,Grep,Glob,WebSearch,WebFetch`(`claude.rs:837`) | 읽기 전용 샌드박스 + `--search`(`codex.rs:518-524`) | 위에 `fetch`·`web` 추가(`agy_acp.rs:74`) |

- `research`는 외부로 질의가 나간다. 그래서 질의 문자열과 가져온 URL을 `task.finished`에 남긴다. 비밀 모양 검사(`secret_shaped()` 대응)를 통과한 경우에만 내보낸다 `[제안]`.
- [미확인] agy Seatbelt 샌드박스(#611)가 루프백 밖 외부 통신을 허용하는지는 확인하지 않았다. 허용하지 않으면 agy `research`는 `capability_unavailable`이다.

**조합이 넘지 못하는 선.** 아래는 기본 동작으로 표현되지 않는다. 열려면 새 계약이 필요하다.

| 안 되는 것 | 막는 것 | 결정 |
|---|---|---|
| 구현을 Neon(agy) 워커로 | core agy 워커 미배선(F9) | HD-T7 |
| 같은 경로를 두 모델이 경쟁 구현 | `ownedPaths` 임대 교집합 가드 | HD-T6 |
| 부모 턴보다 오래 걸리는 조사(백그라운드 task) | task 수명이 부모 턴에 묶임. 결과를 나중에 전하려면 새 깨움 출처가 필요한데, 출처는 `user`·`ledger`·`schedule`·`external`의 닫힌 집합이다 | HD-T8 |
| task가 task를 부르는 깊이 2 | 깊이 1 경계(`bot_chat_runner.rs:3675`) | 열지 않는다 |
| 사람 없이 깨어난 턴의 조사 | 유료 연쇄 방지(§2.5) | HD-T2 |

- **배정 프리셋.** 사용자는 `settings.orchestration.rolePresets`에 `{plan, code, review} → {provider, model, effort}`를 둘 수 있다 `[제안]`. PM이 모델을 빼고 부르면 프리셋을 쓰고, 프리셋도 없으면 부모 세션의 모델을 쓴다. 프리셋은 사용자가 정한 기본값일 뿐이며, 호스트가 측정 결과로 바꾸지 않는다. 조합을 기본값으로 승격하는 일은 core 규칙대로 사전등록 가설 통과로만 한다(core `AGENTS.md` 측정 절). 프리셋 키를 지우면 기능이 사라지고 다른 코드는 바뀌지 않는다(Class B).
- 단계마다 프로바이더가 달라도 비용은 호출마다 `model_requested`·`model_observed`로 남는다. core의 `af cost --by model|node`와 `task.finished` 이벤트로 조합별 비용을 볼 수 있다.

### 2.5 역할별 허용 범위

| 능력 | 홈 (Orchestrator) | PM (프로젝트) | task 자식 | swarm 워커 |
|---|---|---|---|---|
| 자기 작업 트리 쓰기 | 없음 | 없음(ADR-0033 H4) | 없음 | `af` run 안, `ownedPaths`만 |
| 읽기 범위 | 등록된 모든 프로젝트의 상태 요약 | 자기 프로젝트 | 부모가 준 프로젝트 checkout, 읽기 전용 | 자기 ws |
| 상태 조회 도구 | `afdesk_ro`, `get_all_status`(계약됨, 미구현) | `afdesk_ro`, `get_project_status`, `read_worker_digest` | 없음 | 없음 |
| `run_task` | 허용. 대상 `projectId` 하나(웹 `research`는 프로젝트 없이도), 동시 3·턴당 합계 6 `[제안]` | 허용. 동시 3·턴당 합계 9 `[제안]` | 금지(깊이 1) | 범위 밖(core) |
| swarm 시작 | **금지** | ③ 사용자 턴당 1개, ④ 사람 승인 뒤 | 금지 | 금지 |
| 메시지 | `message_pm`(`noSpawn`, 계약됨, 미구현) | `message_session`(자기 워커) | 부모에게 반환만 | — |
| 사용자가 아닌 출처로 깨었을 때(`ledger`·`schedule`·`external`) | 상태 조회만 | 상태 조회와 `message_session`만. task·시작 금지 | — | — |
| 프로바이더 내장 다중 에이전트 | 금지 | 모델이 스스로 쓰는 것은 금지. 사용자가 친 팀 명령은 작업 세션에서 실행(§2.2 3) | 금지 | core 계약을 따름 |

- 홈은 일을 시키지 않고 가리킨다. 프로젝트 선택은 지금처럼 사용자가 한다(`/pm`, `/project`, DC4 직접 전달). 홈 프롬프트(F11)를 실제 도구에 맞춘다.
- 사용자가 아닌 출처의 턴에서 task를 막는 이유: 사람이 보지 않는 깨움이 유료 호출을 연쇄로 만들지 않게 하려는 것이다(§5 HD-T2).

### 2.6 프로바이더 매트릭스 — 이 ADR로 되는 것과 의존하는 것

| 자리 | claude | codex | agy |
|---|---|---|---|
| 부모(홈·PM)로서 `afdesk_task` 사용 | 됨 | 됨 | macOS + `ProvidersAgyReadOnly`일 때 됨. 그 밖에서는 `capability_unavailable` |
| 부모(PM)로서 `afdesk_pm` 사용 | 됨 | 됨 | `ProvidersAgyReadOnly`가 켜지고 샌드박스가 턴별 MCP 포트를 허용할 때만 됨(§5 HD-T3) |
| task 자식 | 됨 | 됨 | macOS + `ProvidersAgyReadOnly`일 때 됨 |
| swarm 워커 | 됨 | 됨 | core `AGY_SPAWN_ENABLED`와 `afdesk/7`에 의존(F9). 이 ADR 범위 밖 |

agy가 부모일 때 `afdesk_task`를 여는 근거는 두 가지다. 하나는 Seatbelt가 OS 수준에서 쓰기를 막는다는 것(F7)이다. 다른 하나는 `afdesk_task`가 상태를 바꾸지 않는다는 것이다. [미확인] agy 내장 하위 에이전트가 같은 프로세스에서 돌아 샌드박스를 물려받는지는 실측하지 않았다. §2.2-3의 슬래시 이스케이프로 진입 자체를 막는다.

### 2.7 삭제 전제 경계 (ADR-0002 §2.3)

| 구성 요소 | 등급 | 경계 | 끄는 스위치 | 끈 뒤의 동작 |
|---|---|---|---|---|
| `afdesk_task` 루프백 MCP 서버, `run_task` 도구 1개 | Class B | 새 모듈 `orchestration/task/` 하나와 세션 부착 한 줄 | `AFDESK_TASK_OFF=1`. 기존 `is_class_b_off` 형식으로 정확히 `"1"`일 때만 | 서버를 붙이지 않는다. `decide()`의 `ReadOnlySubagent`는 `DirectAnswer`로 내려간다. `afdesk_pm` 5도구 계약은 그대로다 |
| `task.*` 이벤트 | Class B | 기존 `events` 테이블. 새 테이블·마이그레이션 없음 | 위와 같음 | 기록이 멈춘다. 7일 보관 정리(`storage_maintenance.rs`)로 사라진다 |
| 역할 세션 슬래시 이스케이프 | Class A | `agy_acp.rs`의 기존 함수 | 없음 | — |
| 단계 ④ 승인 경로와 UI | Class A(계약됨) | 새 라우트 하나 | 없음 | — |

**Unship 트리거 (task):**

- **U1 측정.** 도입 뒤 30일 또는 PM 턴 200개 중 먼저 오는 시점에 비교한다. 대상은 task를 쓴 턴과 쓰지 않은 턴의 PM 문맥 보호 상한(`CONTEXT_PROTECT_TOKENS = 54,000`) 도달률과 부모 원시 출력 토큰이다. 차이가 없으면 삭제 후보로 올린다. 집계는 ADR-0033 H3대로 파일로만 낸다 `[제안]`.
- **U2 대체.** 세 프로바이더가 모두 호스트가 관측할 수 있는 내장 읽기 전용 하위 에이전트를 공식 제공하면 교체를 검토한다. 호스트가 관측해야 할 것은 도구 제한, 취소, 비용이다.
- **U3 안전.** task 경로에서 쓰기 탈출이 1건이라도 관측되면 스위치를 끄고 재설계한다.
- **삭제 절차.** 모듈 디렉터리와 부착 한 줄을 지우고, 코어 빌드와 `pm_swarm_*` E2E를 다시 돌린다. DB는 건드리지 않는다. 사람 승인 뒤 실행한다(ADR-0016 §2.4-5와 같은 규율).

## 3. 대안 비교

| 안 | 닿는 범위 | 장점 | 단점 |
|---|---|---|---|
| A. 프로바이더 내장 다중 에이전트 사용 | 프롬프트만 | 구현이 거의 없다 | 프로바이더마다 동작이 다르다. codex는 대응 기능이 [미확인]이다. 비용·취소·정지를 호스트가 못 센다 *(전역 E-Stop은 `#5237`로 폐기)*. 완료가 모델 판단이 된다. agy는 도구 격리 실패 이력이 있다(F6) |
| B. `afdesk_pm`에 6번째 도구로 추가 | §18.4 Class A 계약 | 서버가 하나로 유지된다 | Class A 계약 안에 Class B 기능이 섞인다. 삭제할 때 Class A 계약을 다시 고쳐야 한다. agy PM은 `afdesk_pm`이 없어(F6) task도 못 쓴다 |
| **C. 별도 `afdesk_task` 서버 (채택)** | 새 모듈, §18.x 신설 | 삭제 경계가 하나다. 홈과 PM이 같이 쓴다. agy 부모도 샌드박스 조건으로 쓸 수 있다 | 루프백 서버가 하나 늘어난다. 7대 가드 가운데 (1)·(2)를 이 서버에도 구현해야 한다 |
| D. 지금대로 | 없음 | 변경 0 | PM이 조사를 직접 해 문맥을 쓴다. 사다리 2단계가 죽은 코드로 남는다 |

## 4. 계약·모델 영향 (`IMPLEMENTER-GUIDE.md` §8 순서)

1. **모델 먼저.** `swarm_board_model` 17a에 task를 넣는다.
   - task 수명은 PM 턴에 포함되고, 정지(`host_boot_hold`·`scope_paused`·`project_paused`·개별 중단; 전역 E-Stop은 `#5237`·`ADR-0035 §11`으로 폐기)가 PM 턴을 끊으면 task도 끝난다.
   - task는 슬롯(17b)을 쓰지 않는다.
   - task는 카드를 만들지 않는다.
   - 변이 3개를 남긴다: `task_outlives_pm_turn`, `task_consumes_swarm_slot`, `task_starts_card`.
   - 반례 0과 변이 검출을 보인 뒤 출력 파일을 갱신한다.
2. **SPEC.**
   - `CONTRACTS.md`에 `afdesk_task` 절을 새로 둔다. 도구 1개, 정직한 4-힌트(`readOnlyHint: true`), 단일 봉투, 루프백·토큰·연결 상한 가드, 사용자 출처 결속, 깊이 1, 요약 상한을 적는다.
   - 역할 세션 슬래시 이스케이프 규칙을 §18.4에 더한다.
   - `M2.md`·`M3.md`에 해당 행을 더하고, `DESIGN.md` §13 표에 한 줄을 더한다.
3. **설계 변경 없이 구현할 것.** 이미 계약된 기능이다.
   - 단계 ④ 승인 라우트와 UI(F10).
   - 홈 `get_all_status`·`message_pm(noSpawn)`과 프롬프트 정리(F11).
   - PM 프롬프트에 §2.3 표를 넣는다.
4. **[미확인]** `ownedPaths`를 `af start`에도 넘겨야 하는지는 계약 문구를 다시 확인해야 한다. 지금은 Desk 임대와 사후 `conflict` 검출로 막는다(`pm_runtime.rs:508-515`).

## 5. 사람 결정

| # | 질문 | 선택지 | 권고 |
|---|---|---|---|
| HD-T1 | task 한도 | (가) 동시 3·사용자 턴당 합계 9(홈 6)·전역 동시 6, swarm 슬롯과 별도 (나) swarm 전역 8 슬롯을 함께 씀 | (가). task가 swarm 대기열을 막지 않는다 |
| HD-T2 | 사용자가 아닌 출처의 턴에서 task를 허용할지 | (가) 금지 (나) 허용 | (가). 사람이 보지 않는 유료 연쇄 방지 |
| HD-T3 | agy PM에 `afdesk_pm`을 열지 | (가) 닫음 (나) `ProvidersAgyReadOnly` 조건으로 엶 | #754에서 (나) 적용. macOS 실서버 시험 `sandboxed_agy_parents_call_live_pm_and_home_tools`에서 PM 도구 5개·홈 도구 2개 호출과 샌드박스 밖 파일 쓰기 거절을 확인했다. `macos_real_server_g4_opt_in_runs_sandboxed_turn_and_class_b_off_blocks`가 기능을 끈 경우도 검증한다. |
| HD-T4 | 역할이 없는 일반 쓰기 세션에서 사용자가 친 agy `/swarm` | (가) 허용하되 `af` 밖 작업으로 표시 (나) 막음 | (가). 2027-01-01 소유자가 내장 팀도 추적해야 한다고 정했다. 같은 팀 카드(`CONTRACTS.md` §54.10)로 보이고 `run.done` 없는 쓰기라는 점을 드러낸다 |
| HD-T5 | 홈의 `run_task` 허용 | (가) 허용(읽기 전용, 대상 프로젝트 하나) (나) 금지 | (가) |
| HD-T6 | 같은 경로 경쟁 구현(best-of-N) | (가) 보류. ADR-0033 P5와 함께 측정 뒤 재개 (나) 경쟁 슬라이스 계약 신설. 슬라이스는 각자 run, 병합은 사람이 하나만 고름 | (가). 임대 가드(B1)와 모델 17a를 다시 짜야 하는 큰 변경이다 |
| HD-T7 | agy 워커(구현 Neon) 시점 | (가) core `HD-2 (나)` 2단계를 기다림 (나) 그 전에 Desk 쓰기 세션으로 우회 | (가). (나)는 `af` 밖 쓰기여서 `run.done`이 없다 |
| HD-T8 | 부모 턴보다 긴 조사(백그라운드 task) | (가) 1차는 턴 안에서만 (나) 새 깨움 출처 `task`를 두고 결과 도착 때 PM을 깨움 | (가). (나)는 §18.4 출처 닫힌 집합과 모델 17a를 바꾸는 변경이다. U1 측정에서 시간 초과로 끊긴 task 비율이 높으면 재개 |
| HD-T9 | `research` 프로필의 외부 질의 | (가) 허용하되 질의·URL 기록과 비밀 모양 검사 (나) 사용자 턴에서만 허용 (다) 금지 | (가)+(나). 사람 없는 턴은 HD-T2로 이미 막힌다 |

## 6. 검증 계획

- 실서버 E2E(`ADR-0029` G4). 실제 `af-desk-server`에 가짜 프로바이더 CLI를 붙이고, 유료 모델은 부르지 않는다. 확인할 것은 다섯 가지다.
  - 세 프로바이더 부모 각각에서 `run_task`가 같은 봉투를 돌려준다.
  - agy 자식은 능력이 없으면 `capability_unavailable`로 끝나고 프로세스를 띄우지 않는다.
  - 정지(`host_boot_hold`·`scope_paused`·`project_paused`·개별 중단; 전역 E-Stop은 `#5237`·`ADR-0035 §11`으로 폐기)와 부모 턴 취소에서 task 자식이 끝난다.
  - 사용자가 아닌 출처의 턴에서 `run_task`가 거절된다.
  - 깊이 2 시도가 거절된다.
- 변이 증명. 위 가드를 하나씩 끄면 해당 시험이 실패하는지 본다.
- `AFDESK_TASK_OFF=1`에서 `afdesk_pm` E2E(`pm_swarm_mcp_e2e`, `pm_swarm_home_routing_e2e`)가 그대로 통과하는지 본다. 삭제 경계를 증명하는 시험이다.

## 7. 구현 순서 (하위 이슈 1개 = 패키지 1개 = PR 1개)

1. 단계 ④ 승인 라우트와 UI. 계약된 기능이고 이 ADR과 독립이다.
2. 홈 `get_all_status`·`message_pm(noSpawn)`과 홈·PM 프롬프트 정리. 계약된 기능이다.
3. 역할 세션 슬래시 이스케이프. §4-2의 SPEC 개정 뒤 진행한다.
4. 모델 17a 확장(§4-1).
5. `afdesk_task` 서버와 `run_task`. §4-2 SPEC 뒤 진행하고, 4에 의존한다.
6. U1 측정 집계기. 5 뒤에 진행한다.
