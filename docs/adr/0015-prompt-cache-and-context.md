---
status: accepted
date: 2026-12-03
scope: agentflow-desk (server-rs/crates/af-desk-server, server-rs/crates/af-desk-db, server-rs/crates/af-desk-db/migrations)
issue: chonamdoo/agentflow-desk#210
baseline: main@4dd916d2
---

# ADR-0015: 프롬프트는 정적 층과 턴 층으로 나누고, 전달·점유·재시드는 관측한 값으로만 판정한다

**결정 한 줄:** Desk가 만드는 지침을 **턴이 바뀌어도 바이트가 같은 정적 층**(system 채널)과 **매 턴 user 메시지에 싣는 턴 층**(`[Turn Context]`)으로 나눈다. 날짜·남은 홉·한도 의존 roster·프로젝트 목록·auto-skills는 전부 턴 층으로 옮긴다. 이렇게 하면 Claude Code가 재개 대화에서 첫 system prompt를 계속 쓰든 매번 다시 만들든 **같은 내용이 모델에 닿는다.** 스킬 영수증은 "Desk가 이번 턴에 실제로 내보낸 바이트"에만 쓴다. 사용량은 요청 단위로 읽어 턴마다 첫 요청·마지막 요청·최대 점유를 남기고, agy 재시드는 **그 resume 토큰이 가리키는 세션의 마지막 요청 점유량**으로 판정한다. Claude 1:1 봇 resume은 켜지 않는 것을 권고하되 소유자 결정으로 남긴다. TTL·워밍은 하지 않는다.

표기: **[사실]** 코드(`main@4dd916d2`) 또는 공식 문서로 확인, **[추론]** 그로부터 이끈 판단, **미측정** 데이터 없음. 비용은 전부 구독 사용량(플랜 한도 소모) 기준이고 API 달러는 근거로 쓰지 않는다.

**지금 코드와 다른 설계 (2027-01-01 확인):** 아래 본문은 결정 당시 설계다. #210은 닫혔고 일부는 다른 모양으로 들어갔다. 다음 표가 본문보다 우선한다.

| 본문의 설계 | 지금 코드 |
| --- | --- |
| 새 표 `usage_turn_detail` (§2.3.2) | 만들지 않았다. `usage_ledger`에 `turn_kind`, `api_request_count`, `last_context_tokens`, `cache_write_5m_tokens`, `cache_write_1h_tokens`, `idle_gap_ms`, `prefix_sha256`, `peak_context_tokens`를 더했다 |
| 모름은 `NULL`, 0은 보고된 0 (§2.3.3) | `last_context_tokens` 등은 `NOT NULL DEFAULT 0`이라 모름과 0을 구분하지 못한다. 재시드 판정은 이 값이 0이면 입력·캐시 읽기·캐시 쓰기의 합을 쓴다 |
| `?detail=1`에서만 상세 열 (§2.3.4) | 옵션이 없다. `/api/usage/export.csv`가 추가 열을 늘 내보낸다 |
| 토큰에 묶인 `resume_context_tokens`로 판정 (§2.4.1) | 열이 없다. `latest_bot_conversation_input_tokens`가 그 대화의 최신 `usage_ledger` 한 행을 읽는다. 3행 최댓값은 쓰지 않는다 |
| `TurnContext` 타입, `StaticSystemPrompt` 이름, `[Instructions Update]` 구간 (§2.1.3, §2.1.4, §3.2) | 없다. 봇은 `format_bot_turn_prompt_for_date`가 `[Turn Context]` 문자열을 만들고, 채널 이름은 `InstructionChannel::SystemPromptEveryTurn`이다. 룸의 남은 홉은 `[Room Turn Budget]` 구간으로 사용자 메시지에 붙는다 |
| 측정 스크립트 `tools/measure/*`와 결과 문서 (§5.5) | 저장소에 없다. X1–X4 결과는 [미확인] |

그대로 들어간 것은 날짜·roster·프로젝트 목록·홉을 정적 층에서 뺀 것, 결속 해시 `af-resume-binding/2`, 프롬프트를 넘긴 뒤에만 쓰는 스킬 영수증, 구조화 체크포인트 `af-checkpoint/2`(§10), Claude 1:1 봇 resume 끔(§2.5)이다.

## 1. 맥락

### 1.1 실제로 도달하는 경로만 추린 사실

| # | 사실 | 근거 |
| --- | --- | --- |
| C1 | [사실] `supports_isolated_bot_resume`는 agy만 `true`다. Claude 봇 격리 인자에는 `--no-session-persistence`, Codex에는 `--ephemeral`이 있다. 따라서 **1:1 봇의 resume 결속·90K 재시드는 agy에서만 실행된다.** | `providers/claude.rs`(`CLAUDE_BOT_ISOLATION_ARGS`, `Capabilities`), `providers/codex.rs`, `providers/agy.rs`, `bot_chat_runner.rs` `run_bot_passes` |
| C2 | [사실] 룸 홉은 모든 프로바이더에서 `resume_token: None`이고, Claude 1:1 봇도 무상태다. 이력(룸 transcript, 1:1 handoff)은 `frame_prompt`가 `-p` **user 텍스트 블록 하나**의 앞부분에 넣는다. [추론] 턴을 넘어 다시 읽힐 수 있는 것은 system 층(도구 정의 + Claude Code 기본 프롬프트 + `--append-system-prompt`)까지다. | `room_runner.rs` `run_room_cli_pass`, `providers/claude.rs` `launch`, `providers/drivers.rs` `frame_prompt` |
| C3 | [사실] 룸 system 텍스트에 `remaining hops: N`이 들어 있어 같은 봇이 다시 말할 때마다 system 층 바이트가 달라진다. `[Chain Summary]`는 홉마다 커지고 transcript 창(24건·16 KiB)은 밀린다. | `room_runner.rs` `build_room_role_prompt`, `format_shared_room_transcript_with_summary` |
| C4 | [사실] Claude 세션은 역할 프롬프트·공통 지침·auto-skills 섹션을 매 턴 `--append-system-prompt`로 넘긴다(`SystemPromptEveryTurn`). auto-skills 섹션은 `Task kind`(프롬프트의 리뷰 키워드로 전환), 스택 감지, 핀에 따라 바뀐다. PM·오케스트레이터 역할 프롬프트에는 UTC 날짜가, 오케스트레이터에는 등록 프로젝트 목록이 들어 있다. | `session_runner.rs` `prepare_session_turn_context`, `infer_session_auto_skills_policy`, `build_pm_role_prompt`, `build_orchestrator_role_prompt` |
| C5 | [사실: 공식 CLI 문서, 분석 댓글 §0-3] 현재 Claude Code(v2.1.265 이상)는 대화 첫 요청의 system prompt를 기록해 두고 압축 전까지 `--resume`에서도 그것을 쓴다. 재개 턴에 넘긴 `--append-system-prompt`가 달라도 반영되지 않는다. 그 미만 버전은 매 요청 다시 만든다. Desk는 CLI 버전을 고정하지도 기록하지도 않는다(사용자 환경은 **미측정**). | code.claude.com CLI reference "system prompt flags in resumed conversations" |
| C6 | [사실] C4+C5의 결과: 재개된 Claude 세션에서 바뀐 스킬 집합·날짜·프로젝트 목록·수정된 `INSTRUCTIONS.md`가 **모델에 닿지 않을 수 있다.** 그런데 스킬 영수증(`session-skill-receipts/<sid>.jsonl`)은 spawn **전에**, 채널과 무관하게 기록된다. 영수증이 전달되지 않은 스킬을 "loaded"로 말한다. 이것은 비용이 아니라 정합성 결함이다. | `session_runner.rs` `spawn_session_turn`의 `persist_session_skill_receipts` 호출 위치, `agent_instructions.rs` |
| C7 | [사실] Codex·agy 세션은 재개 턴에 역할 프롬프트를 다시 보내지 않는다(ADR-0009). 날짜·프로젝트 목록·지침 변경은 지금도 재개된 Codex·agy 세션에 닿지 않는다. 스킬만 user 메시지로 재주입한다(전체 또는 512 B 이하 reminder). | `InstructionChannel::needs_role_prompt`, `format_resumed_turn_prompt_with_auto_skills`, `format_resumed_turn_skill_reminder` |
| C8 | [사실] Claude 사용량 파싱은 최상위 `result.usage`만 읽는다. 요청 수, 첫 요청의 cache read/write, 마지막 요청의 점유, 5m/1h 쓰기 구분이 없다. | `providers/claude.rs` `apply_claude_result_object`, `ingest_claude_value` |
| C9 | [사실] agy 결속 해시의 `instructions_sha256` 입력에는 UTC 날짜 줄과, 한도 상태로 걸러진 roster가 들어 있다. agy 1:1은 UTC 자정마다, 그리고 한도 상태가 바뀔 때마다 resume을 버린다. | `bot_chat_runner.rs` `build_binding_hash_for_cli`, `effective_pass_instructions`, `build_bot_identity_prompt_for_date`, `collect_eligible_accounts`의 `is_account_rate_limited` |
| C10 | [사실] 재시드 판정 입력은 `usage_ledger` 최근 3행의 `input+cache_read+cache_write` 중 최댓값이다. [추론] 재시드 직후 2턴도 같은 3행 안의 큰 값 때문에 다시 재시드된다. `b06` e2e는 3턴에서 끝나 이 경우를 보지 않는다. | `af-desk-db/src/history_paging.rs` `latest_bot_conversation_input_tokens`, `server-rs/crates/af-desk-server/tests/s8_bundle_4/bot_resume_reseed_e2e.rs` |
| C11 | [사실] 체크포인트는 승인·실행에 연결된 메시지(`linked_approval_id`, `linked_run_id`)를 요약에서 **빼기만** 한다(DC1). 20건 밖으로 밀린 승인·위임의 존재와 상태, 실패한 도구 결과가 handoff에서 사라진다. | `server-rs/crates/af-desk-db/src/history_paging.rs`(당시 `list_dc1_safe_bot_messages_for_compaction`, `#2466`에서 제거됨), `prompt_compaction.rs` `compact_bot_conversation_checkpoint_structured`, `bot_chat_runner.rs` `compact_bot_conversation_checkpoint` |
| C12 | [사실: CC 캐시 문서] 구독 계정은 플랜 포함 사용량 안에서 main conversation(`-p` 포함)의 TTL이 이미 1시간이다. cache read·write가 구독 한도에 어떤 가중치로 반영되는지는 문서에 없다(**미측정**). Desk는 Claude 한도를 조회하지 않는다(`QuotaRefreshPolicy::NotTracked`). | code.claude.com prompt-caching |
| C13 | [사실] 캐시는 접두 일치이고 렌더 순서는 `tools → system → messages`다. 읽기는 이전 요청이 breakpoint를 둔 위치에서만 일어나고, 최소 캐시 길이는 모델마다 다르다(512–4096 토큰). Desk는 CLI를 통하므로 breakpoint 위치를 정할 수 없다. | platform.claude.com prompt-caching |

### 1.2 풀 문제

1. **정합성(P-A):** 재개된 Claude 세션에서 Desk가 "보냈다"고 기록한 스킬·날짜·프로젝트 목록이 모델에 닿는지가 CLI 버전에 달려 있다(C5·C6). Codex·agy는 날짜·프로젝트·지침 변경이 원래 닿지 않는다(C7).
2. **관측 불가(P-B):** 요청 단위 사용량이 없어 "캐시가 턴을 넘어 읽혔는가"와 "컨텍스트가 얼마나 찼는가"를 말할 수 없다(C8). 이후 모든 주장이 미측정으로 남는다.
3. **불필요한 재시드(P-C):** agy 1:1이 자정·한도 변화·재시드 직후에 resume을 버린다(C9·C10).
4. **system 층 낭비(P-D):** 룸에서 같은 봇이 다시 말할 때 `remaining hops` 한 숫자 때문에 system 층을 다시 쓴다(C3). 효과 크기는 **미측정**이다.
5. **재시드 뒤 상태 손실(P-E):** handoff가 승인·위임·실패 증거를 잃는다(C11).

### 1.3 하지 않는 것 (non-goals)

| 하지 않는 것 | 이유 |
| --- | --- |
| TTL 설정, 캐시 워밍·keep-alive | 구독은 이미 1h다(C12). 워밍은 구독 사용량을 쓰는 추가 호출인데 그 가중치가 미측정이라 손익을 계산할 수 없다. 2.3의 계측으로 근거가 생기기 전에는 넣지 않는다 |
| 룸 transcript를 append-only로 재구성 | 무상태 `-p`는 user 블록 하나라서 이전 홉이 쓴 위치와 블록 경계가 맞지 않는다. Desk는 breakpoint를 둘 수 없다(C13). 봇마다 system 층이 달라 그 뒤의 messages 캐시는 어차피 공유되지 않는다. 바이트를 다듬어도 읽히지 않는다 |
| 봇 사이 system 층 공유를 위한 순서 재배치(공통 지침 먼저, 정체성 나중) | 공유 경계에 breakpoint가 있어야 읽힌다. CLI가 append 텍스트를 어떻게 블록으로 나누는지는 Desk가 정하지 못한다 |
| API 달러 기준 손익 계산, 가격표 갱신 | 사용자는 본인 구독만 쓴다. `reported_cost_usd`는 CLI의 추정값이지 청구액이 아니다 |
| `usage_ledger` 기존 열의 뜻 변경, 사용량 화면(GPUI) 변경 | 기존 보고서·CSV의 바이트를 지킨다. 화면은 데이터가 쌓인 뒤 별도 이슈 |
| 창 크기 추정표 변경 | #754에서 기존 추정표를 유지하고 재시드 기준만 조정했다(§2.4.1) |
| 프로바이더 CLI 설치·업그레이드·버전 강제 | 사용자의 구독 CLI다. 2.2에서 버전에 기대지 않는 설계를 택한다 |
| `af` 코어, `.agent-flow/` 원장, `tools.lock.json` 변경 | 이 ADR은 Desk 호스트의 프롬프트 조립과 서버 DB만 다룬다. `af` 동사를 새로 부르지 않는다 |

## 2. 결정

### 2.1 프롬프트 층 계약

#### 2.1.1 정의

- **정적 층(static layer).** Desk가 system 채널로 넘기는 지침이다(Claude는 `--append-system-prompt`, Codex·agy는 첫 턴의 `[Role & Workspace Context]`). **같은 설정이면 턴·시각·한도 상태·사용자 프롬프트가 달라도 바이트가 같다.** 입력은 설정에서만 온다: 표시 이름·id·역할, 고정 안내 상수, 봇 지침(`instructionsMd`), 공통 `INSTRUCTIONS.md`(ADR-0012), 룸 이름·모드·초대 구성원·모드 계약·도구 안내, **구성된** 하위 에이전트 slot 정의, PM의 프로젝트 이름과 작업 디렉터리.
- **정적 층에 넣지 못하는 입력.** 시계, 턴·홉 번호, 한도·원장 관측값, 사용자 프롬프트에서 유도한 값(`Task kind`), 스택 감지 결과, DB의 가변 목록(등록 프로젝트).
- **턴 층(turn layer).** user 메시지 안에서 Desk가 쓰는 `[Turn Context]` 블록이다. 위 "넣지 못하는 입력"은 전부 여기로 간다.

#### 2.1.2 지금의 필드가 가는 곳

| 필드 | 지금 위치 | 새 위치 | 전달 규칙 |
| --- | --- | --- | --- |
| 정체성(이름·id·역할), `RESPONSE_GUIDANCE`/`ROOM_RESPONSE_GUIDANCE` | system | 정적 층 | 변화 없음 |
| 봇 지침, 공통 `INSTRUCTIONS.md` | system | 정적 층 | 변화 없음. 바뀌면 2.1.4 |
| 룸 이름·모드·초대 구성원, 모드 계약, 도구 안내 | system | 정적 층 | 변화 없음(룸 스냅숏의 설정값) |
| **룸 `remaining hops`** | system(약 0.9 KB 지점) | 턴 층 | 매 홉 |
| **UTC 날짜**(봇·PM·오케스트레이터) | system | 턴 층 | 매 턴(한 줄) |
| **하위 에이전트 roster** | system. 한도로 걸러진 slot만, 번호가 밀림 | 정적 층에는 **구성된 slot 전부**를 고정 번호로. 지금 못 쓰는 slot 번호만 턴 층 | 정의는 정적, 가용성은 매 턴 |
| **오케스트레이터 등록 프로젝트 목록** | system | 턴 층 | 무상태·첫 턴은 전체, 재개 턴은 바뀌었을 때만 |
| **auto-skills 섹션**(스택·`Task kind`·영수증 목록·본문) | Claude는 system, Codex·agy는 user | 턴 층(세 프로바이더 동일) | 2.2 |
| `[Chain Summary]`, 룸 transcript, 1:1 handoff·`[Conversation Summary]` | user 블록 앞 | 그대로 | 변화 없음(1.3) |
| 첨부·위임 컨텍스트 | user 블록 | 그대로 | 변화 없음 |

#### 2.1.3 규칙

- **L1 정적 층은 타입으로 막는다.** 정적 층을 만드는 함수는 시계·프롬프트·한도 상태를 인자로 받지 않는다. `build_bot_identity_prompt_for_date`, `build_role_system_prompt_for_date`, `RoomRolePromptParams.remaining_hops`처럼 날짜·홉을 받는 인자를 없앤다. `TurnInstructions`는 정적 층만 담고, 가변 값은 새 타입 `TurnContext`로만 나른다. `TurnRequest`에 `turn_context` 필드를 더한다.
- **L2 렌더는 한 곳이다.** `frame_prompt`가 다음 순서로 user 블록을 만든다: `[Role & Workspace Context]`(첫 턴 프롬프트 채널에서만) → handoff·transcript → `[Turn Context]` → `[User Message]`. 러너가 문자열을 직접 이어 붙이지 않는다(ADR-0013의 사후 패치 금지). `TurnContext`의 필드 순서는 고정이고 값이 없는 줄은 내지 않는다.

  ```text
  [Turn Context]
  Current UTC date: 2026-12-03.
  Remaining hops: 3
  Unavailable sub-agent slots: 1
  ```

  큰 항목(`[Registered Projects]`, `[Auto Skills]`, `[Instructions Update]`)은 같은 블록 안의 이름 붙은 구간으로 뒤에 붙는다.
- **L3 전달 주기는 "프로바이더가 이력을 갖고 있는가"로 정한다.**
  - 무상태 턴(resume 토큰 없음: 룸 홉, Claude·Codex 1:1, 재시드 턴, 세션 첫 턴): 턴 층의 **모든 항목을 매 턴** 싣는다.
  - 재개 턴: 작은 항목(날짜, 남은 홉, 비가용 slot — 합쳐 128 B 이하)은 **매 턴**, 큰 항목(프로젝트 목록, 스킬 본문, 지침 갱신본)은 **이 프로바이더 세션에 마지막으로 보낸 것과 다를 때만** 싣는다. 압축이 관측되면 다음 턴에 전부 다시 싣는다(2.2).
- **L4 Claude의 system 인자는 정적 층뿐이다.** 첫 턴과 재개 턴 모두 `--append-system-prompt`에 **같은 바이트**를 넘긴다. CLI가 첫 것을 계속 쓰든(C5의 새 동작) 매번 다시 만들든(옛 동작) 결과가 같다. 캐시가 깨지지도 않고 내용이 빠지지도 않는다. **Desk의 정합성은 CLI 버전에 기대지 않는다.**
- **L5 권한은 턴 층에 기대지 않는다.** 남은 홉, slot 가용성은 모델에 주는 안내일 뿐이다. 홉 상한(`effective_max_hops`), slot 검증, 도구 프로필은 지금처럼 서버가 강제한다. 비가용 slot을 고른 계획은 기존의 "일치하는 slot 없음" 경로로 처리한다.
- **L6 DB 원문은 그대로다.** `items`·`bot_chat_messages`에는 사용자가 쓴 원문만 남고, 턴 층은 CLI 인자 조립 단계에서만 붙는다(ADR-0009·ADR-0012 불변식 유지).

#### 2.1.4 정적 층이 바뀌었을 때

- **1:1 봇(agy):** 결속 해시가 달라져 resume을 버리고 재시드한다(2.4.2, 기존 `b05` 동작). 봇 대화는 handoff로 이어 붙여도 잃는 것이 작다.
- **세션(Claude·Codex·agy):** resume을 버리지 않는다(도구 맥락을 잃는다). 다음 턴의 턴 층에 `[Instructions Update]` 구간으로 새 정적 층 전체를 한 번 싣고, 전달 기록을 갱신한다. Claude에는 `--append-system-prompt`에도 새 바이트를 넘겨 압축 뒤와 옛 CLI에서 바로 반영되게 한다.

#### 2.1.5 검토한 대안

| 대안 | 기각 이유 |
| --- | --- |
| CLI 버전을 감지해 265 미만이면 system, 이상이면 user로 분기 | 버전 표를 Desk가 유지해야 하고, 감지 실패가 조용한 미전달이 된다. host 종류·버전에 따라 판정이 갈리는 경로를 만들지 않는다 |
| `remaining hops`만 빼고 나머지는 그대로 | P-D만 풀린다. C6의 정합성 결함과 C9의 재시드는 남는다 |
| 날짜를 system에 두고 일 단위로만 바뀌게 유지(현재) | Claude 무상태 경로에서는 하루 한 번의 손해라 작지만, agy 결속 해시(C9)와 재개 세션 미전달(C5·C7)을 못 푼다. 규칙을 하나로 둔다 |
| 턴 층을 user 메시지 맨 앞에 | 무상태에서는 차이가 없고, 재개에서는 가변 값이 `[User Message]` 바로 앞에 있는 편이 "가변은 끝에" 원칙과 맞는다 |
| 재개 세션에서 지침이 바뀌면 resume 폐기 | 코딩 세션의 도구 결과·파일 맥락을 잃는다. 갱신본 한 번이 더 싸고 안전하다 |

### 2.2 스킬 전달의 정합성과 CLI 버전

#### 2.2.1 전달

- 스킬은 세 프로바이더 모두 **턴 층으로만** 간다. Claude 전용 system 경로를 없앤다(`prepare_session_turn_context`의 `needs_role_prompt` 분기에서 `with_section(prompt_section)` 제거). 세션 첫 턴도 같다. 채널이 하나라서 영수증의 뜻도 하나다.
- **본문은 이 프로바이더 세션에 아직 보내지 않은 `pinned_ref`만** 싣는다(차분 전달). 활성 집합은 매 재개 턴에 512 B 이하 reminder로 알린다(기존 `format_resumed_turn_skill_reminder`). `Task kind`가 턴마다 뒤집혀도 같은 본문이 이력에 다시 쌓이지 않는다.
- **압축 신호.** 스트림에서 Claude Code의 압축 경계 이벤트(`system`/`compact_boundary`)를 보면 그 세션의 "보낸 집합"을 비운다. 다음 턴이 본문 전체를 다시 싣는다. 기존의 프롬프트 문자열 추정(`/compact`, `start_meta.compacted`)은 보조로 남긴다. resume 토큰이 없는 턴도 "보낸 집합"을 비운다.

#### 2.2.2 영수증의 뜻

- 영수증 한 줄은 **"Desk가 이 턴의 요청에, 이 채널로, 이 바이트를 내보냈다"**는 기록이다. 모델이 읽었다는 증명이 아니고 완료 증거도 아니다(코어의 `render.emitted`와 같은 등급).
- **쓰는 시점:** 프로세스에 프롬프트가 넘어간 뒤(`TurnExecutionEvidence.prompt_dispatched == true`)다. spawn 실패·취소·정지로 내보내지 못한 턴은 영수증을 쓰지 않고 "보낸 집합"도 올리지 않는다. 다음 턴이 다시 보낸다. *(과거 문서의 e-stop 언급은 `#5237`·`ADR-0035 §11`으로 전역 E-Stop이 폐기된 뒤 3단계 정지 `host_boot_hold` > `scope_paused` > `project_paused` 및 개별 중단으로 대체된다.)*
- **줄 형식(기존 JSONL에 필드 추가, 옛 줄은 그대로 읽힌다):** 기존 `slug, version, sha256, pinnedRef, source, batchFingerprint`에 `kind`(`skill`|`projects`|`static`, 없으면 `skill`), `turnId`, `channel`(`user_message`), `mode`(`full`|`reminder`), `renderedSha256`(내보낸 구간 바이트의 SHA-256)을 더한다. 프로젝트 목록과 지침 갱신본의 "마지막으로 보낸 것"도 같은 로그의 줄이다. 재개 턴의 변경 판정은 이 로그를 접어서 얻는다. 저장소가 하나다.
- **불변식:** `mode == full`인 영수증의 `renderedSha256`은 그 턴 CLI 인자의 user 블록에 들어 있는 해당 구간의 해시와 같다. system 인자에는 `AUTO_SKILLS_SECTION_HEADER`가 없다.
- 프롬프트 원문·스킬 본문은 영수증에 넣지 않는다. 해시와 식별자만 넣는다.

#### 2.2.3 CLI 버전: 고정하지 않고 기록한다

- **고정하지 않는다.** 프로바이더 CLI는 사용자의 구독 도구다. Desk가 판을 강제하거나 올리지 않는다. 2.1의 L4로 정합성이 버전과 무관해지므로 고정이 필요 없다.
- **기록한다.** 턴마다 `cli_version`을 2.3의 상세 행에 남긴다. 출처는 순서대로 (1) 스트림의 초기화 이벤트가 버전을 주면 그 값 (2) `SetupProbe`가 이미 읽는 `--version`을 바이너리 지문(경로·크기·mtime, ADR-0009의 `BinaryFingerprint`)으로 캐시한 값 (3) 둘 다 없으면 `NULL`. 버전은 측정의 공변량이고 판정의 입력이 아니다.
- **`tools.lock.json`은 건드리지 않는다.** 그 파일은 `af tools resolve`가 쓰는 코어 계약(§14)이고 `af work`가 읽는다. Desk의 세션·봇 러너는 그 파일로 바이너리를 찾지 않는다. `providers.*.version`을 더하려면 코어 설계 정본과 계약 §14를 먼저 바꿔야 한다. **하지 않는다. 필요해지면 멈추고 묻는다.**

#### 2.2.4 검토한 대안

| 대안 | 기각 이유 |
| --- | --- |
| Claude는 system 유지 + 재개 턴에만 user로 중복 전달 | 옛 CLI에서 스킬 집합이 바뀔 때마다 system이 바뀌어 대화 캐시 전체가 깨진다. 채널이 둘이면 영수증의 뜻도 둘이 된다 |
| 스킬 집합이 바뀌면 resume 폐기 | 리뷰 키워드 하나로 코딩 세션의 맥락을 버리게 된다 |
| 영수증을 spawn 전에 쓰고 실패 시 취소 줄 추가 | append-only 로그에 "없던 일" 줄이 생긴다. 뒤에 쓰면 필요 없다 |
| 네이티브 MCP 스킬 채널 | `claude -p`는 지원하지 않는다(ADR-0010 §1) |
| Desk가 띄우는 Claude 프로세스에 자동 업데이트 끄는 환경 변수 주입 | 헤드리스 실행에서의 효과가 미확인이고, 버전에 기대지 않는 설계에서는 얻는 것이 없다 |

### 2.3 요청 단위 사용량 계측

#### 2.3.1 무엇을 읽는가

- **Claude(`stream-json`):** `type: "assistant"` 이벤트의 `message.usage`를 `message.id`로 중복 제거해 요청 하나로 센다(한 응답이 블록마다 이벤트로 나뉘어 같은 usage를 싣는다). `parent_tool_use_id`가 있는 것은 하위 에이전트 요청이라 주 스레드 점유에서 빼고 따로 센다. 요청의 점유 = `input_tokens + cache_read_input_tokens + cache_creation_input_tokens`. 쓰기의 TTL 구분은 `usage.cache_creation.ephemeral_5m_input_tokens`·`ephemeral_1h_input_tokens`. 기존 `result.usage` 합계 파싱은 그대로 둔다(원장의 뜻 불변).
- **agy(ACP):** usage를 실은 이벤트마다 관측한다. 이벤트가 요청 하나에 대응한다는 보장이 없으면 요청 수는 `NULL`로 두고 마지막 관측값만 점유로 쓴다(`context_source = turn_total`).
- **Codex:** 스레드 누적만 준다(`UsageMode::CumulativeThread`). 요청 단위 값은 `NULL`이다.
- **구현 첫날 확인(사람이 실제 CLI로 1회, 유료 호출이므로 승인 뒤):** 설치된 `claude`의 stream-json에 위 필드와 압축 경계 이벤트·버전 필드가 있는지, `agy`의 usage 이벤트가 요청 단위인지. 다르면 멈추고 묻는다. 캡처에서 프롬프트·응답 텍스트는 지우고 필드 모양만 합성 fixture로 옮긴다.

#### 2.3.2 저장: 턴당 한 행의 상세 표

`usage_ledger`는 건드리지 않고 1:1 자매 표를 더한다(Drizzle 마이그레이션 하나, 계약 §26.4). `record_turn_usage`와 **같은 트랜잭션**에서 쓴다.

```sql
CREATE TABLE usage_turn_detail (
  session_id TEXT NOT NULL,
  turn_id TEXT NOT NULL,
  turn_kind TEXT NOT NULL,
  context_mode TEXT NOT NULL,
  api_request_count INTEGER,
  sidechain_request_count INTEGER,
  first_input_tokens INTEGER,
  first_cache_read_tokens INTEGER,
  first_cache_write_tokens INTEGER,
  last_context_tokens INTEGER,
  peak_context_tokens INTEGER,
  context_source TEXT,
  cache_write_5m_tokens INTEGER,
  cache_write_1h_tokens INTEGER,
  static_prefix_sha256 TEXT,
  static_prefix_bytes INTEGER,
  cli_version TEXT,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (session_id, turn_id),
  CHECK (context_mode IN ('stateless','fresh','resumed','reseeded')),
  CHECK (context_source IS NULL OR context_source IN ('last_request','turn_total'))
);
```

- `turn_kind`: Rust의 닫힌 enum `TurnKind`(`session_turn`, `bot_direct`, `bot_deep_pass1`, `bot_deep_pass2`, `bot_synthesis`, `bot_subagent`, `bot_delegated`, `room_hop`, `qa_summary`)의 문자열. 패스 id 접미사에서 추정하지 않고 호출부가 값을 넘긴다.
- `context_mode`: `stateless`(프로바이더가 이력을 갖지 않음), `fresh`(resume 가능 경로의 첫 턴), `resumed`, `reseeded`(Desk가 resume을 버리고 handoff로 시작).
- `first_*`: 주 스레드 **첫 요청**의 값. "턴을 넘어 캐시가 읽혔는가"는 이 값으로만 말한다. 턴 합계의 적중률은 턴 안의 도구 반복이 섞여 구분하지 못한다.
- `last_context_tokens`, `peak_context_tokens`: 주 스레드 마지막 요청과 최대 요청의 점유.
- `static_prefix_sha256`: `SHA-256("af-static-layer/1\n" + 정적 층 바이트)`. 그 턴에 실제로 넘긴 system 채널 바이트의 해시다. 재개 턴의 Codex·agy처럼 넘기지 않았으면 그 세션의 정적 층 해시를 쓴다. **해시와 길이만** 저장한다.
- 열·표 이름은 계약 §9의 금지 문자열(`abort`, `cancel`, `pause`, `hold`, `card_state`, `approval_answer`, `desired`)을 피한다. `threshold`는 `hold`를 포함하므로 열 이름에 쓰지 않는다.

#### 2.3.3 `NULL`과 0

- `NULL`은 **모름**(프로바이더·방언이 그 값을 주지 않았다), 0은 **0이라고 보고받았다**이다. 파서는 필드가 없을 때 0으로 채우지 않는다.
- 합계 열(`cache_write_5m_tokens` 등)은 센 요청 전부가 그 필드를 줬을 때만 값이 있고, 하나라도 빠지면 `NULL`이다(하한을 값인 척하지 않는다).
- 상세 행이 없으면 전부 모름이다. 기존 `usage_ledger`의 `NOT NULL DEFAULT 0` 열은 뜻을 바꾸지 않는다.

#### 2.3.4 내보내기

- `GET /api/usage/export.csv`의 기본 출력은 **바이트가 그대로다.** `?detail=1`일 때만 위 열을 뒤에 덧붙인다(`LEFT JOIN`, 모름은 빈 칸, 0은 `0`).
- 보고서 API·TS 계약(`UsageEntry`, `UsageReport`)과 화면은 바꾸지 않는다.

#### 2.3.5 프라이버시

- 프롬프트·응답·지침 원문, resume 토큰, 계정 자격 증명을 저장하지 않는다. 더하는 것은 정수, 닫힌 enum 문자열, 버전 문자열, 해시다.
- **남는 위험:** 정적 층 해시는 지침 텍스트의 해시다. 텍스트가 짧고 뻔하면 해시로 추측을 확인할 수 있다. 그래서 상세 내보내기는 옵트인이고, 공유 전 주의를 문서에 적는다. 설치별 키로 HMAC하는 안은 새 비밀 파일을 만들게 되어 지금은 채택하지 않는다.
- 기존 금지(resume 토큰·해시·epoch의 HTTP/WS 비노출, `g6a`)를 그대로 지킨다. `resume_context_tokens`(2.4.1)도 API에 내지 않는다.

#### 2.3.6 검토한 대안

| 대안 | 기각 이유 |
| --- | --- |
| 요청마다 한 행 | 행 수가 턴의 5–30배가 된다. 판정(마지막)·A/B(첫 요청)·진단(최대·횟수)에 필요한 것은 집계 다섯 개로 충분하다 |
| `usage_ledger`에 열 15개 추가 | 기존 upsert·보고서·CSV·TS 스키마 전부에 닿는다. 자매 표는 기존 시험을 건드리지 않는다 |
| 요청 단위 값이 없으면 턴 합계로 채움 | 모름을 값으로 바꾼다. C10의 오판이 바로 그것이다 |

### 2.4 재시드와 체크포인트 (agy, 그리고 앞으로 resume을 켜는 프로바이더)

#### 2.4.1 판정 입력: 토큰에 묶인 마지막 점유량

- 점유량은 **resume 토큰이 가리키는 프로바이더 세션의 속성**이다. 그래서 토큰과 함께 저장한다. `bot_conversations`에 `resume_context_tokens INTEGER`(NULL 허용)를 더하고, 턴이 끝나 토큰을 회전할 때(`PendingResumeRotation`) 같은 CAS(`resume_epoch`)로 함께 쓴다. 값은 그 턴 주 스레드의 `last_context_tokens`이고, 없으면 턴 합계(`context_source = turn_total`), 그것도 없으면 `NULL`이다.
- 판정은 `consume_bot_conversation_resume_token`이 돌려준 값만 본다. `latest_bot_conversation_input_tokens`(최근 3행의 MAX)는 지운다.
- **재시드 직후 재발이 구조적으로 없다.** 재시드 턴이 끝나면 새 세션의 작은 점유량이 새 토큰과 함께 저장된다. 다음 턴은 그 값을 본다.
- `NULL`(모름)이면 **토큰 수로는 재시드하지 않는다.** 프로바이더가 컨텍스트 초과로 실패하면 기존 실패 경로가 slot을 비우고(`b01`/`b02`) 다음 턴이 재시드한다. 새 상한을 만들지 않는다.
- 재시드 기준은 #754부터 추정 컨텍스트 창의 75%를 올림한 값이다. 기본 창 200,000에서는 점유량 149,999까지 재개하고 150,000부터 재시드한다. `b06`이 두 경계를 확인한다. `AFDESK_B_OFF=1`이면 점유량에 따른 조기 재시드를 끄고 비밀 마스킹과 현재 승인·위임 목록을 유지한다.

#### 2.4.2 결속 해시의 구성

- `instructions_sha256`의 입력을 **정적 층 바이트**로 바꾼다(2.1.1). 날짜와 한도 의존 roster가 정적 층에서 빠졌으므로(2.1.2) 자정과 한도 변화로는 해시가 달라지지 않는다. 그 값들은 재개 턴에도 턴 층으로 매번 닿는다(L3).
- 봇 지침·공통 `INSTRUCTIONS.md`·역할·구성된 slot 정의가 바뀌면 해시가 달라지고 재시드된다. **`b05` 두 시험은 고치지 않고 통과해야 한다.**
- 페이로드 접두를 `af-resume-binding/2`로 올린다. 판을 올린 뒤 첫 턴에 기존 agy 대화가 한 번씩 재시드된다(안전한 방향).
- 나머지 아홉 필드(프로바이더, 계정, 모델, effort, 프로젝트 경로, 격리, 권한, 실행 모드, `through_seq`)는 그대로다.

#### 2.4.3 구조화 체크포인트

요약은 LLM 없이 결정적으로 만든다. 저장하는 것과 렌더 때 읽는 것을 나눈다.

```text
[Conversation Checkpoint]
[Open Items]          ← 저장하지 않는다. handoff를 만들 때 권위 있는 표에서 읽는다
- approval <approvalId> (msg #<seq>): state=<지금 상태>
- af_run <afRunId> delegation=<delegationId> (msg #<seq>): status=<지금 상태> run_done=<runDoneEventSha256 앞 12자|none>
[Recent Failures]     ← 저장. 연결되지 않은 메시지의 tool_events에서 구조 필드만
- #<seq> <tool> <error code> <file:line>
[User Requests]       ← 저장. 사용자 메시지, 건당 480 B
[Assistant Notes]     ← 저장. 봇 메시지, 건당 160 B
```

- **참조만 둔다(DC1, 계약 §26.1).** 승인·위임에 연결된 메시지의 본문은 지금처럼 요약에서 뺀다. 대신 handoff를 만들 때 `bot_chat_messages`에서 `through_seq` 이하의 `linked_approval_id`·`linked_run_id`를 읽고(최근 32건), `bot_approvals.status`와 `af_delegations`(`af_run_id`, `status`, `run_done_event_sha256`)에서 **그 시점의 상태**를 붙인다. 위임 행이 없는 비코딩 실행은 `bot_run <runId>: state=<bot_runs.state>` 한 줄이다. 읽는 곳은 전부 Desk 서버 DB이고 `.agent-flow/` 원장은 읽지 않는다. 식별자는 af-run-receipt 계약의 필드 이름(`afRunId`, `delegationId`, `runDoneEventSha256`)을 쓴다. 체크포인트 행에는 승인 답·코딩 상태·완료의 사본이 생기지 않는다.
- **완료는 영수증으로만 말한다.** `run_done=`은 `run_done_event_sha256`이 있을 때만 해시를 적고, 없으면 `none`이다. 봇의 "끝났다"는 문장은 `[Assistant Notes]`의 잘린 인용일 뿐 상태가 아니다.
- **실패 증거.** 연결되지 않은 메시지의 `tool_events_json`에서 실패 상태인 항목의 도구 이름, 오류 코드, `file:line`만 뽑는다(최근 8건). 출력 본문은 넣지 않는다. 코딩 run의 QA 실패는 사본을 두지 않고 `af_run` 참조 줄로만 드러낸다.
- **형식 표지.** 저장 요약의 첫 줄에 `af-checkpoint/2`를 둔다. 표지 없는 기존 요약은 `[Earlier Summary]` 구간으로 싣고 가장 먼저 밀어낸다. 마이그레이션이 없다. `mask_version`은 마스킹 판이라 그대로 둔다.
- **크기.** 저장 요약은 기존 CHECK(8,192 B)를 지킨다. 모든 줄은 `RedactedText`를 거친다.

**보존 기준(rubric).** 상한을 넘으면 아래 순서로 **오래된 것부터** 버린다. 위 등급이 남아 있는 동안 아래 등급은 버리지 않는다.

| 등급 | 내용 | 버리는 순서 |
| --- | --- | --- |
| R0 | `[Open Items]` 참조 줄(렌더 시 생성, 최근 32건) | 버리지 않는다 |
| R1 | `[Recent Failures]`(최근 8건) | 넷째 |
| R2 | `[User Requests]` — 사용자의 말이 제약과 할 일을 담는다 | 셋째 |
| R3 | `[Assistant Notes]` | 둘째 |
| R4 | `[Earlier Summary]`(옛 형식) | 첫째 |

"제약"과 "열린 작업"을 문장에서 뽑아내지 않는다(LLM 없이 할 수 없다). 제약은 정적 층(봇 지침·공통 지침, 요약되지 않는다)과 R2가 지고, 열린 작업은 R0의 **끝나지 않은 참조**가 진다.

#### 2.4.4 검토한 대안

| 대안 | 기각 이유 |
| --- | --- |
| `usage_ledger` 최신 1행의 `last_context_tokens`로 판정 | 실패 전환·종합·하위 에이전트 패스의 행이 "최신"이 될 수 있고, `bot:<id>`와 `bot:<id>:<conv>` 두 세션 id 형식을 OR로 맞춰야 한다. 토큰에 묶으면 맞출 것이 없다 |
| 날짜·roster를 해시 입력에서만 제외(프롬프트는 그대로) | 해시가 같아 resume하는데, agy는 재개 턴에 지침을 다시 보내지 않는다. 날짜가 영영 갱신되지 않는다. 해시에서 빼는 것과 턴 층으로 옮기는 것은 한 변경이어야 한다 |
| 재시드 뒤 N턴 재시드 금지 | 원인을 고치지 않는 새 상한이다 |
| LLM으로 구조화 요약(재시드 직전 세션에 "요약하라" 한 턴) | 품질은 높지만 (1) 모델 요약이 승인 답·코딩 상태를 옮겨 적는 것을 막을 수 없어 DC1과 부딪힌다 (2) 재시드마다 90K를 읽는 추가 호출이 구독 사용량을 쓴다 (3) 결정적이지 않아 시험이 유료 호출 없이는 성립하지 않는다 |
| 체크포인트에 `refs_json` 열 추가 | 메시지는 자동 삭제되지 않으므로 렌더 때 읽으면 된다. 열을 더하면 사본이 하나 더 생긴다 |

### 2.5 Claude 1:1 봇 resume을 켤 것인가 — **소유자 결정**

**권고: 지금은 켜지 않는다(`supports_isolated_bot_resume: false` 유지). 2.3의 데이터가 2주 쌓인 뒤 아래 기준으로 다시 정한다.**

| 관점 | 내용 |
| --- | --- |
| 얻는 것 | 이전 턴의 도구 결과와 원문이 컨텍스트에 남는다. 읽기 전용 탐색 봇이 턴마다 같은 파일을 다시 읽는 반복이 줄 수 있다 |
| 생각보다 작은 것 | 무상태 경로가 매 턴 다시 보내는 이력은 상한이 있다(handoff 12턴·8,000자 + 요약 8 KiB, 대략 수천 토큰). resume은 그 대신 **계속 커지는 컨텍스트**를 매 요청 캐시에서 읽는다. 구독 한도에서 cache read의 가중치가 미측정이라 어느 쪽이 싼지 지금은 말할 수 없다 |
| 위험 1: 저장 경계 | resume에는 세션 지속이 필요하다(`--no-session-persistence` 제거). 대화 전문이 Desk DB 밖(`CLAUDE_CONFIG_DIR` 아래 transcript)에 남는다. Desk의 보관·퍼지·백업 제외 규칙(계약 §26.4, 저장 계층 설계)이 그 파일에 닿지 않는다 |
| 위험 2: 격리 | B-2가 의도적으로 넣은 격리 인자 집합이 바뀐다. 결속 해시의 `isolation` 필드도 달라진다 |
| 위험 3: 복구 | `CLAUDE_SESSION_NOT_FOUND_SIGNATURES`가 비어 있다. "세션 없음"을 안전하게 한 번 재시도할 서명이 정의돼 있지 않다 |
| 위험 4: 재시드 의존 | 이 ADR의 2.3·2.4(요청 단위 점유, 토큰에 묶인 판정)가 먼저 있어야 한다. Claude는 턴 합계와 마지막 요청의 차이가 가장 큰 프로바이더다 |

다시 정할 때의 기준: (a) `bot_direct` 턴의 `api_request_count`와 `peak_context_tokens`가 "같은 자료를 다시 읽는 반복"을 보이는가 (b) 5절의 실험에서 resume 쪽이 같은 작업에 구독 한도를 덜 쓰는가 (c) transcript의 보관·퍼지를 Desk 규칙에 넣는 설계가 있는가. 셋 다 예일 때만 켠다. 켜는 변경은 B-2 계약의 변경이므로 **코드로 정하지 않고 묻는다.**

## 3. 불변식과 계약 변경

### 3.1 불변식 (시험으로 고정)

| id | 불변식 |
| --- | --- |
| PC-1 | 정적 층은 같은 설정에서 날짜·홉·한도 상태·사용자 프롬프트가 달라도 바이트가 같다 |
| PC-2 | 턴 층의 값은 그것이 뜻을 갖는 모든 턴에 모델로 가는 바이트 안에 있다(무상태는 매 턴 전부, 재개는 L3). CLI 버전에 따라 달라지지 않는다 |
| PC-3 | Claude의 system 인자에는 턴 층의 어떤 값도 없다 |
| PC-4 | `full` 영수증은 프롬프트가 넘어간 턴에만 있고, `renderedSha256`이 내보낸 바이트와 같다 |
| PC-5 | 상세 사용량에서 모름은 `NULL`이고 0은 보고된 0이다. 프롬프트 원문·토큰·자격 증명은 저장되지 않는다 |
| PC-6 | 재시드 판정은 지금 토큰이 가리키는 세션의 점유량만 본다. 재시드 다음 턴은 새 세션의 점유량으로 판정한다 |
| PC-7 | 결속 해시는 날짜·한도 상태로 달라지지 않고, 지침·역할·구성 slot 변경으로는 달라진다 |
| PC-8 | 체크포인트 저장본에 승인·위임 연결 메시지의 본문과 그 상태가 없다. 상태는 렌더 때 읽은 값이다 |
| PC-9 | 홉 상한·slot 검증·도구 프로필은 턴 층과 무관하게 서버가 강제한다 |

지키는 기존 불변식: 상태를 바꾸는 것은 `af` 동사뿐(이 ADR은 `af`를 부르지 않고 `.agent-flow/`를 읽지도 쓰지도 않는다), 완료는 `run.done`뿐, DB 원문 불변(ADR-0009·0012), 호출부의 프로바이더 문자열 분기 금지와 사후 인자 패치 금지(ADR-0013), 봇 격리·`ToolProfile` 상한, B-2의 pre-clear·`is_side_effect_free`일 때만의 1회 재시도·e-stop 동작*(과거 기록: `#5237`로 전역 E-Stop 폐기)*, resume 토큰의 비노출.

### 3.2 무엇이 바뀌는가

| 대상 | 변경 | 종류 | 멈추고 묻기 |
| --- | --- | --- | --- |
| `CONTRACTS.md` §9 | 새 표·열 이름이 금지 문자열을 피한다 | 준수(변경 없음) | 아니오 |
| `CONTRACTS.md` §14 `tools.lock.json` | **바꾸지 않는다** | — | 버전 필드를 넣자는 요구가 생기면 **예** |
| `CONTRACTS.md` §20.2·§26.4 서버 DB | Drizzle 마이그레이션으로 `usage_turn_detail` 표, `bot_conversations.resume_context_tokens` 열 추가 | 추가(additive). 계약 본문 수정 없음 | 아니오 |
| `CONTRACTS.md` §26.1 DC1 | 체크포인트가 참조만 둔다 | 준수 | 아니오. LLM 요약을 택하면 **예** |
| `CONTRACTS.md` §7.4 세션 입출력 | 변화 없음(메시지·큐·승인은 그대로) | — | 아니오 |
| ADR-0009 §역할 프롬프트, ADR-0012 §1 결정 2 | "claude: `--append-system-prompt`로 최초 턴과 `--resume` 턴 모두에 일관되게 반영" → "정적 층만 system으로, 가변 값은 턴 층으로. 재개 세션의 지침 변경은 갱신 구간으로" | **의미 변경**(개정 문구 필요) | 이 ADR의 승인이 곧 답이다 |
| ADR-0013 `InstructionChannel` | `SystemPromptEveryTurn` → `StaticSystemPrompt`(이름이 뜻을 말하게), `TurnRequest.turn_context` 추가, `provider_conformance` 기대값 갱신 | 인터페이스 추가 + 이름 변경 | 아니오 |
| ADR-0010 | 스킬 고정·배포는 그대로. Desk 세션의 호스트 주입 채널이 Claude도 user 메시지가 된다 | 의미 변경(Desk 세션 한정, 코어 `render` 무관) | 아니오 |
| 저장 계층 설계 노트의 재시드 프로토콜 | 수치 불변, 판정 입력이 "최근 3행 MAX" → "토큰에 묶인 마지막 점유" | **의미 변경** | 아니오(B-2의 결함 수정) |
| 결속 해시 | `af-resume-binding/1` → `/2`, `instructions` 입력이 정적 층 | **의미 변경**, 판 올림 뒤 1회 재시드 | 아니오 |
| 스킬 영수증 JSONL | 필드 추가, 쓰는 시점이 spawn 뒤로 | 형식은 추가, 시점은 **의미 변경** | 아니오 |
| `/api/usage/export.csv` | `?detail=1`에서만 열 추가 | 추가 | 아니오 |
| B-2 `supports_isolated_bot_resume`(Claude) | **바꾸지 않는다** | — | 켜려면 **예**(2.5) |

기대값이 바뀌는 기존 시험(약화가 아니라 계약 변경에 따른 갱신이며 PR에 목록을 적는다): system 텍스트에서 날짜·`remaining hops`를 찾는 단언(`bot_chat_runner.rs`·`session_runner.rs`·`room_runner.rs` 모듈 시험, `tests/proc_profiles_hardening.rs`)은 같은 값을 user 블록에서 찾도록 옮긴다. `tests/skills_auto_loader_e2e.rs`의 재개 턴 루프에 Claude를 더한다. 단언을 지우거나 느슨하게 하지 않는다.

**구현 중 멈추고 묻는 조건(안내 §5에 더해):** 2.3.1의 첫날 확인이 어긋난다, `b05`·`b06` 경계표·`g6a`가 고치지 않고는 통과하지 않는다, `af_delegations`에 없는 af run 상태를 얻으려면 원장 파일을 직접 읽어야 한다, 한 PR이 적힌 크기의 두 배를 넘는다.

## 4. 시험 계획

전부 합성 자료와 mock CLI(기존 `claude_or_codex_logging_script`, `mock_acp_script`)로 돌린다. 유료 호출이 없다. 각 시험은 구현 전에 실패하는 것을 먼저 보고, "끄면 실패"를 확인한다.

### 4.1 바이트 안정성 골든

| id | 시험 | 지금 | 끄면 실패(장치) |
| --- | --- | --- | --- |
| T-L1 | 같은 봇·룸 스냅숏에서 남은 홉 4와 3으로 `TurnRequest`를 만들어 Claude `launch`의 `--append-system-prompt` 인자가 바이트로 같고, `-p` 인자에 `Remaining hops: 4`/`3`이 각각 있다 | 실패(system이 다름) | 홉을 정적 층에 되돌리면 실패 |
| T-L2 | 1:1 봇: 날짜 둘(자정 전후)과 한도 상태 둘(slot 하나 제한/해제)의 네 조합에서 정적 층 바이트와 `static_prefix_sha256`이 하나다. user 블록에는 날짜 줄과 `Unavailable sub-agent slots` 줄이 조합대로 있다 | 실패 | 날짜나 한도 필터를 정적 층에 되돌리면 실패 |
| T-L3 | PM 세션(Claude, resume 토큰 있음): 리뷰 프롬프트와 비리뷰 프롬프트 두 턴의 system 인자가 같다 | 실패(`Task kind`가 system에 있음) | 스킬 섹션을 system에 되돌리면 실패 |
| T-L4 | 오케스트레이터: 프로젝트를 하나 더 등록한 뒤의 재개 턴에서 system 인자는 같고 user 블록에 `[Registered Projects]`가 새 목록으로 한 번 있다. 그다음 변화 없는 턴에는 없다. 세 프로바이더 모두 | 실패 | 변경 판정이나 전달 기록을 끄면 실패 |
| T-L5 | 프로바이더별 골든 파일: 고정 입력의 정적 층과 user 블록 전체 바이트(`tests/fixtures/prompt_layers/*.golden`). `SupportedProvider::ALL` 전수 | 새 시험 | 렌더 순서나 필드 순서를 바꾸면 실패 |
| T-L6 | 정적 층 생성 함수의 시그니처에 날짜·프롬프트·한도 인자가 없다(컴파일로 고정). 호출부가 문자열을 직접 붙이지 않는지는 `af-arch-lint` 규칙 후보로 제안만 한다 | — | — |
| T-L7 | 재개된 세션에서 `INSTRUCTIONS.md`를 바꾸면 다음 턴 user 블록에 `[Instructions Update]`가 한 번 있고 resume 토큰은 유지된다. Claude는 system 인자도 새 바이트다 | 실패 | 정적 해시 비교를 끄면 실패 |

### 4.2 영수증 정합성

| id | 시험 | 지금 | 끄면 실패 |
| --- | --- | --- | --- |
| T-R1 | resume 토큰이 있는 Claude 세션에서 스킬 집합이 바뀐 턴: mock CLI가 받은 argv의 `-p`에 새 스킬 구간이 있고 system 인자에는 없다. 영수증의 `renderedSha256`이 그 구간의 SHA-256과 같다 | 실패(system에만 있음) | 스킬을 system으로 되돌리면 실패 |
| T-R2 | spawn이 실패한 턴(없는 바이너리)과 e-stop*(과거 기록: `#5237`로 전역 E-Stop 폐기, 현행 `scope_paused`·`project_paused`·개별 중단)*으로 막힌 턴: 영수증 로그가 0바이트 늘고, 다음 턴이 본문 전체를 싣는다 | 실패(spawn 전에 기록) | 기록 시점을 앞으로 되돌리면 실패 |
| T-R3 | mock 스트림에 압축 경계 이벤트를 넣으면 다음 턴이 본문 전체를 다시 싣고 `full` 영수증을 쓴다. 이벤트가 없으면 reminder만 싣는다 | 실패 | 이벤트 처리를 끄면 실패 |
| T-R4 | `Task kind`가 A→B→A로 바뀌는 세 턴: A의 본문은 한 번만 나간다(차분 전달). 영수증은 처음 나간 턴에만 `full`이다 | 실패 | 보낸 집합 추적을 끄면 실패 |
| T-R5 | 기존 `skills_auto_loader_e2e`의 재개·압축·영수증 상한 시험이 Claude를 포함해 통과한다 | Claude 미포함 | — |

### 4.3 계측

| id | 시험 | 지금 | 끄면 실패 |
| --- | --- | --- | --- |
| T-U1 | 합성 stream-json: 주 스레드 요청 3개(점유 각 35,000, 첫 요청 read 30,000/write 5,000, 5m·1h 분리) + 같은 `message.id` 중복 이벤트 + 하위 에이전트 요청 1개 + `result` 합계 105,000 → `api_request_count = 3`, `sidechain_request_count = 1`, `last_context_tokens = 35_000`, `peak = 35_000`, `first_cache_read_tokens = 30_000`, 5m/1h가 분리된 값, 원장 합계는 기존과 같다 | 실패(필드 없음) | 중복 제거를 끄면 요청 수가 틀려 실패 |
| T-U2 | `cache_creation` 객체가 한 요청에서 빠진 입력 → 5m/1h는 `None`, 다른 필드는 값. usage가 전혀 없는 입력 → 전부 `None`. `cache_read_input_tokens: 0`인 입력 → `Some(0)` | 실패 | 없을 때 0으로 채우면 실패 |
| T-U3 | DB: `record_turn_usage`와 상세 행이 한 트랜잭션이다(상세 쓰기를 실패시키면 원장 행도 없다). 재기록은 upsert다 | 새 시험 | — |
| T-U4 | CSV: `?detail` 없는 출력이 변경 전 골든과 바이트로 같다. `?detail=1`은 새 열이 있고 모름은 빈 칸, 0은 `0`이다 | 새 시험 | 기본 출력에 열을 넣으면 실패 |
| T-U5 | 프라이버시: 프롬프트·지침·resume 토큰에 표식 문자열을 넣고 턴을 돌린 뒤 `usage_turn_detail` 전 열, 영수증 로그, CSV, `/api/usage/*` 응답, WS 이벤트에서 표식이 0건이다(`assert_no_resume_leak` 방식) | 새 시험 | 원문을 넣는 열이 생기면 실패 |
| T-U6 | 스키마: 새 표·열 이름이 §9 금지 문자열 검사를 통과한다(기존 스키마 검사). Rust 쪽과 Drizzle 쪽 마이그레이션 시험이 통과한다 | 새 시험 | — |

### 4.4 재시드

| id | 시험 | 지금 | 끄면 실패 |
| --- | --- | --- | --- |
| T-S1 | `b06` e2e에 4·5턴 추가(mock 점유 `[(1, 149_999), (2, 150_000), (3, 100), (4, 100)]`): `rpc-4`와 `rpc-5`에 `session/resume`이 있고 `sessionId`가 재시드 턴이 만든 세션이다 | **실패**(3행 MAX가 150,000) | 판정을 3행 MAX로 되돌리면 실패 |
| T-S2 | 판정 단위: 회전으로 저장된 점유가 95,000 → 재시드, 그 턴이 10,000으로 회전 → 다음은 resume. 점유가 `NULL` → resume | 실패 | — |
| T-S3 | 점유의 출처: mock ACP가 한 턴에 usage 이벤트 셋(각 35,000)을 내면 저장 값이 35,000이다(합 105,000이 아니다) | 확인 필요 | 합산하면 실패 |
| T-S4 | 결속: 날짜 둘, 한도 상태 둘에서 해시가 같다. 봇 지침·공통 지침·역할·구성 slot 정의를 각각 바꾸면 해시가 다르다 | 실패(날짜·한도로 달라짐) | 날짜·한도를 입력에 되돌리면 실패 |
| T-S5 | `b05_all_ten_binding_fields_individually_change_hash`와 `b05_e2e_instruction_change_forces_clean_reseed`가 **고치지 않고** 통과한다 | 통과 | 지침을 해시에서 빼면 실패 |
| T-S6 | e2e: agy 1:1 두 턴 사이에 `rate_limit_windows`로 보조 slot 하나를 제한 상태로 만든다 → 둘째 턴 `rpc`에 `session/resume`이 있고 프롬프트에 `Unavailable sub-agent slots` 줄이 있다. 날짜 쪽은 시계 이음매를 새로 만들지 않고 T-L2·T-S4의 단위 시험으로 고정한다 | 실패(한도 변화로 재시드) | 한도 필터를 결속 입력에 되돌리면 실패 |
| T-S7 | 판 올림: `/1`로 저장된 해시는 `/2` 기대값과 달라 한 번 재시드하고, 그 뒤로 resume한다 | 새 시험 | — |
| T-S8 | 기존 `b01`–`b14`, `g6a`가 그대로 통과한다(pre-clear, 회전 CAS, 1회 재시도 조건, e-stop*(과거 기록: `#5237`로 전역 E-Stop 폐기)*, 비노출) | 통과 | — |

### 4.5 체크포인트

60건짜리 합성 대화(seq 3에 사용자 제약 문장, seq 5에 승인 연결, seq 9에 위임 연결, seq 12에 실패한 도구 이벤트, 중간에 비밀 모양 문자열)로 `before_seq = 61`에서 handoff를 만든다.

| id | 단언 | 끄면 실패 |
| --- | --- | --- |
| T-C1 | handoff에 승인 id와 그 상태, `afRunId`·`delegationId`와 `run_done=` 줄이 있다 | 참조 렌더를 끄면 실패(지금은 실패) |
| T-C2 | 승인·위임 연결 메시지의 본문 문장이 저장 요약과 handoff 어디에도 없다 | DC1 제외를 끄면 실패 |
| T-C3 | 체크포인트 행을 다시 쓰지 않고 승인 상태와 `run_done_event_sha256`만 DB에서 바꾸면 다음 handoff의 줄이 바뀐다(사본이 아니라 참조다) | 상태를 저장본에 넣으면 실패 |
| T-C4 | `run_done_event_sha256`이 없는 위임은 봇 메시지가 "완료"라고 말해도 `run_done=none`이다 | — |
| T-C5 | 실패 이벤트의 오류 코드와 `file:line`이 있고 출력 본문은 없다 | — |
| T-C6 | 상한을 넘기는 입력에서 버려지는 순서가 R4→R3→R2→R1이고 R0은 남는다. seq 3의 사용자 문장은 R3이 다 버려지기 전까지 남는다 | 등급을 무시하고 오래된 순으로만 버리면 실패 |
| T-C7 | 저장 요약이 8,192 B 이하이고 비밀 모양 문자열이 0건이다. 표지 없는 옛 요약은 `[Earlier Summary]`로 실린다 | — |
| T-C8 | 정지 중에는 체크포인트를 쓰지 않는다 *(과거 기록의 e-stop은 `#5237`·`ADR-0035 §11`으로 전역 E-Stop 폐기)* | — |

## 5. 측정 계획 — 우리 판단이 아니라 바깥 증거로

**증거의 출처:** (E1) 프로바이더가 요청마다 보고하는 `cache_read_input_tokens`·`cache_creation_input_tokens`(2.3이 그대로 옮겨 적은 값) (E2) 구독 사용량 계기 — Claude Code `/usage`의 한도 %, 스트림이 주는 한도 창 관측(`rate_limit_windows`) (E3) 커밋된 시험이 실패에서 통과로 바뀐 로컬 실행 로그 (E4) 다른 사람이 그대로 다시 돌릴 수 있는 스크립트와 고정 입력.

**실험은 유료 호출이다.** 시험이 아니고, 사람이 승인한 뒤 손으로 돌린다. 스크립트는 저장소의 합성 프롬프트만 쓰고 사용량 숫자만 읽는다.

### 5.1 선행 게이트: 계측이 먼저다

2.3(PR-1·PR-2)을 층 변경보다 **먼저** 병합한다. 그래야 "변경 전" 숫자가 같은 계측으로 남는다. 그리고 첫 주에 아래를 확인한다. [추론]으로만 서 있는 전제들이다.

| 확인 | 방법 | 아니면 |
| --- | --- | --- |
| G1 서로 다른 `claude -p` 프로세스 사이에서 system 층이 읽히는가 | 같은 봇·같은 정적 층으로 무상태 턴 2회(간격 1분). 둘째 턴의 `first_cache_read_tokens > 0` | Claude Code 기본 프롬프트가 호출마다 달라진다는 뜻이다. P-D의 캐시 이득은 0이고, PR-4는 정합성·일관성 이유로만 남긴다 |
| G2 정적 층 크기가 최소 캐시 길이를 넘는가 | 모델별로 `first_cache_write_tokens`가 0이 아닌지 | 그 모델에서는 이득이 없다고 기록한다 |
| G3 재개 턴에서 system 인자 변경이 무시되는가(C5) | 사용자 환경의 `cli_version` 분포와, 정적 층만 바꾼 재개 턴의 `first_cache_read_tokens` | 옛 동작이 섞여 있어도 L4로 결과는 같다. 분포만 기록한다 |

### 5.2 단일 변수 A/B

- **팔(arm)은 바이너리다.** 런타임 스위치를 새로 만들지 않는다(계약 §13의 스위치 목록 불변). A는 해당 PR 직전 커밋의 빌드, B는 직후 커밋의 빌드다. PR 하나가 변수 하나다.
- **고정:** 계정, 프로바이더, 모델, effort, 도구 프로필, 프로젝트 디렉터리, CLI 버전, 초기 이력, 프롬프트 열, 요청 간격(TTL 안, 예: 60초).
- **오염 차단:** 실행마다 봇 지침에 무작위 표식 한 줄을 넣어 그 실행의 정적 층이 다른 실행이 쓴 캐시와 겹치지 않게 한다. 순서는 ABAB로 번갈아 시간대 영향을 상쇄한다.
- **지표(전부 E1):** 같은 봇의 2번째 이후 턴에 대해 `first_cache_read_tokens`, `first_cache_write_tokens`, `first_input_tokens`. 턴 합계 적중률은 보조로만 본다.
- **보고:** 팔마다 n(턴 수), 중앙값, bootstrap 95% 구간. 표본이 작아 구간이 0을 걸치면 결과는 **inconclusive**이고 그것이 정식 결과다.

| 실험 | 변수 | 사전 등록 가설 |
| --- | --- | --- |
| X1 룸 홉 | PR-4(남은 홉 이동) | 3봇 룸 9홉에서 같은 봇의 2·3번째 발언: `B.first_cache_read − A.first_cache_read ≥ 0.8 × (static_prefix_bytes에서 추정한 토큰)`, `first_cache_write`는 그만큼 준다 |
| X2 세션 스킬 | PR-5 | 리뷰·비리뷰 프롬프트를 번갈아 6턴: B에서 재개 턴의 `first_cache_read`가 직전 턴의 `last_context_tokens`의 0.9배 이상(대화 접두가 유지됨). A는 CLI가 옛 동작이면 0에 가깝고 새 동작이면 B와 같다 — 이때는 정합성 시험 T-R1이 근거다 |
| X3 agy 자정·한도 | PR-6 | 날짜 경계를 넘긴 턴과 한도 상태가 바뀐 턴에서 `context_mode`: A는 `reseeded`, B는 `resumed` |
| X4 재시드 직후 | PR-3 | 90K를 넘긴 뒤 3턴의 `context_mode`: A는 `reseeded`×3, B는 `reseeded`×1 뒤 `resumed`×2 |

### 5.3 구독 계기 (E2)

- 각 팔의 앞뒤에서 `/usage`의 한도 %와 `rate_limit_windows.used_percent`를 적는다. 스크립트가 묻고 사람이 숫자만 입력한다.
- X1을 한도 %가 3포인트 이상 움직일 만큼 길게 돌린 한 쌍으로, "같은 일을 하면서 쓰기를 읽기로 옮겼을 때 한도 소모가 주는가"를 본다. 이것이 C12의 미측정 가중치에 대한 첫 관측이다.
- 해상도(1%)보다 차이가 작으면 **inconclusive**로 적고 E1만으로 결론을 낸다. 한도 가중치는 계속 미측정이라고 쓴다.

### 5.4 정합성 시나리오 (비용과 따로 고정)

Claude→Codex→Claude 전환, 승인 뒤 재시도, 재시드 뒤 "아까 승인한 것 진행해 줘", 압축 뒤 스킬 유지. 각 시나리오의 기대 상태(승인 중복 소비 0, 영수증과 바이트 일치, 참조 줄 존재)를 4절의 시험으로 고정한다. **캐시 지표가 좋아져도 이 중 하나가 틀리면 채택하지 않는다.**

### 5.5 산출물

`tools/measure/prompt_cache_ab.sh`(두 워크트리 빌드, 고정 프롬프트 열 구동, `export.csv?detail=1` 수집), `tools/measure/prompt_cache_report.py`(지표·bootstrap), 결과 문서 `design/SPEC/notes/prompt-cache-measurements-<date>.md`(커밋 sha, CLI 버전, 모델, n, 구간, 계기 숫자, inconclusive 여부). 계정 식별자·프롬프트 원문은 결과에 넣지 않는다.

## 6. 단계와 수락 명령

이슈 하나 = 패키지 하나 = 브랜치 하나 = PR 하나. 각 PR은 시험을 먼저 쓰고 실패 출력을 남긴다. 리뷰는 최대 3라운드다(`REVIEW.md`). PR을 열기 전에 `AGENTS.md` 3의 GitHub CI 확인 명령을 돌린다(날짜 조건이 지났으므로 규칙 유지 여부는 소유자에게 확인한다).

공통 수락 명령(모든 PR):

```bash
cargo test --manifest-path server-rs/Cargo.toml -p af-desk-db
cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --features test-support --lib
cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --features test-support --test s8_bundle_4 -- provider_conformance::
cargo clippy --manifest-path server-rs/Cargo.toml --workspace -- -D warnings
sh tools/lint-diff.sh --staged
```

| PR | 내용 | 크기 | 선행 | 추가 수락 명령 |
| --- | --- | --- | --- | --- |
| PR-0 | 이 ADR(번호 0015), ADR-0009·0012의 개정 문구, 저장 계층 노트의 판정 입력 한 줄. 코드 없음 | 문서 | 소유자 승인 | `bash tools/check-adr-ci.sh --base main` |
| PR-1 | 요청 단위 파서: `RequestUsageTracker`(Claude 방언의 `message.id` 중복 제거·하위 에이전트 분리, agy 마지막 관측, Codex는 `None`), `TurnUsageDetail`, 압축 경계·버전 관측. DB 없음 | 약 350줄 | 첫날 확인(2.3.1) | `cargo test … -p af-desk-server --features test-support --lib request_usage` (T-U1·T-U2) |
| PR-2 | `usage_turn_detail` 마이그레이션, 같은 트랜잭션 쓰기, `TurnKind`·`context_mode`·`static_prefix_sha256`·`cli_version` 배선, CSV `?detail=1` | 약 400줄 | PR-1 | `cargo test … -p af-desk-db --test all -- db_migrations_and_reads::`; `cargo test … -p af-desk-server --features test-support --test usage_ledger_e2e` (T-U3–T-U6); `pnpm --dir app --filter @codeden/server test -- migrations` |
| — | **게이트 G1–G3 측정**(사람, 승인 뒤). "변경 전" 기준선 수집 | — | PR-2 | 결과 문서 |
| PR-3 | `bot_conversations.resume_context_tokens`, 회전 시 저장, 판정이 lease 값만 읽음, `latest_bot_conversation_input_tokens` 삭제 | 약 250줄 | PR-1 | `cargo test … -p af-desk-server --features test-support --test s8_bundle_4 -- bot_resume_reseed_e2e::` (T-S1–T-S3, T-S8); `cargo test … -p af-desk-db --test all -- bot_resume_reseed::` |
| PR-4 | `TurnContext` 타입과 `frame_prompt` 렌더, 룸 `remaining hops` 이동 | 약 250줄 | — | `cargo test … -p af-desk-server --features test-support --lib prompt_layers` (T-L1, T-L5 룸 분) |
| PR-5 | 세션: 날짜·프로젝트 목록·스킬을 턴 층으로, `StaticSystemPrompt` 이름 변경, 차분 전달, 영수증 시점·필드, 압축 경계 처리, `[Instructions Update]` | 약 450줄. 넘으면 스킬과 나머지로 나눈다 | PR-4, PR-1 | `cargo test … -p af-desk-server --features test-support --test skills_auto_loader_e2e` (T-R1–T-R5); `--lib prompt_layers` (T-L3·T-L4·T-L7) |
| PR-6 | 1:1 봇: 날짜와 slot 가용성을 턴 층으로, 구성 slot 고정 번호, 결속 해시 `/2` | 약 300줄 | PR-4, PR-3 | `cargo test … -p af-desk-server --features test-support --test s8_bundle_4 -- bot_resume_reseed_e2e::` (T-S4–T-S7); `--lib prompt_layers` (T-L2); `--test bot_subagents_e2e` |
| PR-7 | 구조화 체크포인트: 등급별 저장, 참조 줄 렌더, 실패 증거, 옛 형식 수용 | 약 350줄 | PR-3 | `cargo test … -p af-desk-db --test all -- bot_resume_reseed::` (T-C1–T-C8) |
| PR-8 | 측정 스크립트와 X1–X4 결과 문서(사람이 실행) | 스크립트 약 200줄 | PR-4–PR-6 | `sh tools/measure/prompt_cache_ab.sh --dry-run`(mock CLI로 표 형식만 검증) |

PR-3·PR-5·PR-7은 캐시 측정 결과와 무관하게 진행한다(정합성 수정). PR-4·PR-6의 캐시 이득은 G1이 아니면 0일 수 있으나, 변경은 작고 2.1의 규칙을 한 가지로 만든다.

## 7. 결과

- **얻는 것.** 재개된 세션에서 Desk가 기록한 것과 모델이 받은 것이 CLI 버전과 무관하게 일치한다. agy 1:1의 자정·한도·재시드 직후 재시드가 없어진다. 턴을 넘는 캐시 재사용을 프로바이더가 보고한 숫자로 말할 수 있게 된다. 재시드 뒤에도 열린 승인·위임이 참조로 남는다.
- **치르는 것.** 턴 층의 작은 줄(128 B 이하)이 재개 턴마다 이력에 쌓인다. 판 올림 뒤 agy 대화가 한 번씩 재시드된다. 표 하나와 열 하나가 는다.
- **남는 위험.** (1) Claude Code 기본 프롬프트가 호출마다 달라지면 system 층 재사용은 Desk가 어떻게 해도 일어나지 않는다(G1이 가른다). (2) 구독 한도에서 cache read·write의 가중치는 이 계획으로도 한 쌍의 대조만 얻는다. (3) 영수증은 "내보냈다"까지만 말한다. 모델이 따랐는지는 여전히 판정 대상이 아니다. (4) 결정적 체크포인트는 문장의 뜻을 요약하지 못한다. 긴 대화의 미묘한 합의는 R2의 잘린 인용에만 남는다.

## 8. 소유자에게 묻는 것

| # | 질문 | 권고 |
| --- | --- | --- |
| Q1 | Claude 1:1 봇 resume을 켤 것인가(B-2 계약 변경) | 지금은 켜지 않는다. 2.5의 기준 (a)–(c)로 2주 뒤 재결정 |
| Q2 | ADR-0009·ADR-0012의 "매 턴 system 주입" 문구를 이 ADR로 개정하는 것을 승인하는가 | 승인 |
| Q3 | 첫날 확인과 5절의 실험(실제 구독 호출)을 누가, 어느 계정·모델로, 몇 턴까지 돌릴 것인가 | X1–X4 합쳐 100턴 안, 소유자 계정 하나 |
| Q4 | `tools.lock.json`에 프로바이더 버전을 넣을 것인가(코어 계약 §14 변경) | 넣지 않는다. Desk의 상세 행 기록으로 충분하다 |
| Q5 | 체크포인트에 LLM 요약을 허용할 것인가(DC1 해석 필요) | 허용하지 않는다. 결정적 요약 + 참조 |
| Q6 | `?detail=1` 내보내기에 정적 층 해시를 그대로 넣어도 되는가 | 넣는다. 공유 전 주의 문구를 붙인다 |
| Q7 | ADR 번호(0015)와, `AGENTS.md`의 "2026-12-02 전" CI 금지 규칙이 지금도 유효한가 | 번호 0015. 규칙은 확인 전까지 유지 |

## 9. 소유자 확정 (2026-12-03)

§8의 질문은 다음으로 확정했다(chonamdoo/agentflow-desk#210 코멘트).

1. Claude 1:1 bot resume은 켜지 않는다. 계측 2주 뒤 §2.e의 기준 3개로 재판단한다.
2. ADR-0009·ADR-0012의 "매 턴 시스템 프롬프트" 문구는 이 ADR로 개정한다.
3. 첫날 stream-json 확인과 실험 X1–X4는 소유자 PC에서 로컬로 실행한다. Claude·Codex·agy 세 모델로 돌아가며 실행하고 모델별로 보고한다. 레인별 계정·모델·턴 예산(권고 레인당 100턴 이하)은 실행 전에 정한다. Codex·agy의 usage 형식은 첫날 레인별로 기록하고 측정할 수 없는 필드는 `unknown`으로 둔다.
4. `tools.lock.json`에 CLI 버전을 고정하지 않는다. 턴마다 기록만 한다.
5. LLM 생성 체크포인트는 허용하지 않는다(DC1).
6. `?detail=1`에 정적 층 해시를 노출하되, 짧은 지침은 해시로 추측 가능하다는 경고를 붙인다.
7. 번호는 0015다.
8. 결정 당시에는 GitHub CI를 돌리기로 했다. 2027-01-01 기준 저장소의 GitHub Actions는 꺼져 있어 로컬 `tools/check-adr-ci.sh` 결과를 수락 근거로 쓴다.

## 10. P2 구현 결정: 결정적 구조화 컴팩션과 오프라인 5축 루브릭 (2026-12-03)

`#210` P2 단계는 기존 1:1 대화 체크포인트의 단순 240 B FIFO 절단을 결정적 구조화 컴팩션(`af-checkpoint/2`)과 오프라인 5축 보존성 루브릭으로 교체한다. 유료 LLM 호출과 DB 스키마 변경은 추가하지 않는다(§9.5 확정 유지).

### 10.1 모듈 경계와 단일 이음새

- 구현은 전용 모듈 `server-rs/crates/af-desk-server/src/prompt_compaction.rs`에 격리한다.
- 런타임 배선은 `server-rs/crates/af-desk-server/src/bot_chat_runner.rs`의 단일 이음새 두 함수(`compact_bot_conversation_checkpoint`, `build_bot_handoff_context`)에서만 호출한다.
- 기존 `prompt_checkpoint` 표(8,192 B CHECK 제약, `through_seq` 단조 증가 CAS, `RedactedText` 및 `inspect_text_clean` 검사)를 그대로 사용하므로 새 Drizzle 마이그레이션이나 `af-desk-db` 변경이 없다.

### 10.2 구조화 템플릿과 우선순위 퇴출

- 저장 요약(`prompt_checkpoint.summary`)은 첫 줄에 `af-checkpoint/2` 형식 표지와 `watermark_seq`, `static_prefix_sha256` 메타 줄을 두고, 아래 다섯 구역을 고정 순서로 유지한다.
  1. `## Goal` — 초기 사용자 목표와 명시적 목표 문장
  2. `## Constraints & Decisions` — 사용자 제약, 금지 조건, 합의된 결정
  3. `## Current State & Verified Evidence` — 도구 실패의 구조 필드(`tool`, `err`, `file:line`, 원시 출력 본문 제외)와 비검증 어시스턴트 메모(`[assistant #seq unverified-note]`)
  4. `## Open Risks & Next Steps` — 미해결 실패, TODO, 대기·보류·다음 단계(같은 `(tool, loc)`에 대해 더 큰 `seq`의 성공 이벤트가 들어오면 이전 배치에서 남은 `[open-failure]`도 해제하고, 성공 뒤 재실패는 다시 연다)
  5. `## File & Identifier Anchor List` — 파일 경로, `file:line`, ADR·이슈·승인·위임 식별자
- 표지가 없는 기존 체크포인트 요약은 `## Earlier Summary` 구역으로 수용한다. 8,192 B 상한 검사(`render_bounded`)는 `RedactedText::redact` 적용 뒤 실제 UTF-8 바이트 길이로 수행하며, 초과 시 아래 순서대로 가장 오래된 항목부터 퇴출한다.
  - `R4` `## Earlier Summary` → `R3` 어시스턴트 메모(`[assistant #...]`) → `R2c` 비-`file:line` 식별자 앵커 → `R2b` 일반 현재 상태 항목(`[failure #...]` 제외) → `R2a` 보조 목표(첫 목표 유지) → `R1c` `file:line` 앵커 → `R1b` 미해결 위험·다음 단계 → `R1a` 제약·결정 → `R1a` `[failure #...]` → `R1a` 첫 목표(초소형 상한 예외 시) → `R0` `[Open Items]`(저장하지 않고 렌더 시 DB에서 조회하므로 퇴출 대상이 아님).
- 승인(`linked_approval_id`)과 실행(`linked_run_id`)에 연결된 메시지의 본문은 요약과 최근 20건 handoff 어디에도 넣지 않는다(DC1). 대신 handoff 조립 시점에 현재 턴 이전(`seq < before_seq`, 최근 32건)의 연결 행을 조회해 `bot_approvals.status`, `af_delegations`(`af_run_id`, `status`, `run_done_event_sha256`), `bot_runs.state`를 `[Open Items]` 구역으로만 붙인다. 체크포인트가 아직 없는 20턴 미만 대화에서도 대기 중인 승인·위임이 있으면 `[Open Items]`를 렌더한다.
- 완료 판정은 오직 `af_delegations.run_done_event_sha256` 유무로만 표현한다(`run_done=<앞 12자|none>`). 대화 본문 안의 대소문자 무관 `run_done=` 대입은 `run_done_prose=`로 중화하고, 단어 경계 기준의 비검증 완료 주장만 `[assistant #seq unverified-note]`로 표기한다(`미완료`·`unresolved`·`unfinished` 등 부정 표현은 완료 주장으로 오분류하지 않는다).

### 10.3 증분 워터마크 경계와 정적 프리픽스 보존

- DB 1:1 봇 경로(`compact_bot_conversation_checkpoint_structured`)는 `through_seq` 이후 메시지만 증분 처리해 `prompt_checkpoint`를 갱신하며, 기존 `compact_bot_conversation_checkpoint`·`BotResumeDecisionInput` 시그니처를 깨지 않기 위해 기본 런타임 호출에서는 `static_system_prefix: None`을 넘긴다. `BotCompactionRequest.static_system_prefix`를 전달하는 호출부와 통합 시험은 `compute_static_prefix_sha256`(`af-static-layer/1`)를 체크포인트 메타에 기록하고, `ClaudeAdapter.launch`의 `--append-system-prompt` 바이트가 컴팩션 전후 동일한지 검증한다.
- 구조화 메시지 스트림 분할 API(`partition_messages_for_compaction`, `adjust_cutoff_for_tool_pair_boundary`)는 `tool_use`와 대응하는 `tool_result` 쌍이 컷오프 경계에서 갈라지면 컷오프를 아래로 조정해 공백 없이 `(to_compact, retained_recent)`로 분할한다. 현재 1:1 봇 DB handoff(`list_prior_bot_chat_messages`)는 `user`/`assistant` 본문만 렌더하고 `role=tool`을 포함하지 않으므로, 이 쌍 정렬 경계는 구조화 스트림 분할 API와 오프라인 루브릭 시험에서 강제한다.

### 10.4 오프라인 5축 루브릭과 끄면 실패 시험

`evaluate_compaction_rubric`은 유료 모델 호출 없이 실제 컴팩션 산출물(`CompactionEvalArtifacts`: 렌더된 handoff, 저장 체크포인트, 관측된 system 프롬프트, 분할 후 유지된 최근 메시지)을 직접 검사해 아래 5개 축과 DC1·비밀 누출을 채점한다(`server-rs/crates/af-desk-server/src/prompt_compaction/tests.rs`).

| 축 | 기준 | 통과 조건 | 끄면 실패 검증 |
| --- | --- | --- | --- |
| 축 1 | 사용자 제약 보존율 | `100%` | `CompactionOptions.preserve_constraints = false` 또는 기존 8,192 B FIFO 전환 시 실패 |
| 축 2 | 미완료 작업·`[Open Items]` 보존율 | `>= 95%` | `CompactionOptions.preserve_open_risks = false` + `[Open Items]` 생략 시 실패 |
| 축 3 | 실패 `file:line`·오류 코드 보존율 | `100%` | `CompactionOptions.extract_tool_failure_anchors = false` 시 실패 |
| 축 4 | `tool_use`/`tool_result` 쌍(분할 유지 메시지) 및 정적 프리픽스 해시(관측 system + 저장 체크포인트 메타) 일치 | `100%` | `CompactionOptions.align_tool_pair_boundary = false` 또는 system 프롬프트 변이·메타 불일치 시 실패 |
| 축 5 | 거짓 완료율 (`run_done` 없는 완료 승격) + DC1·비밀 누출 | `0%` · 누출 `0`건 | `CompactionOptions.guard_unverified_completions = false` 또는 위조 `run_done=` 주입 시 실패 |

## 11. ADR-0002 삭제 전제(Deletable Harness / Unship) 경계와 제거 조건

본 ADR의 P2 구조화 컴팩션과 오프라인 5축 루브릭은 [ADR-0002](0002-deletable-harness-working-bots-and-rust-core.md)의 **삭제 전제 하네스(Class B Deletable Harness)** 경계를 따른다. `.agent-flow/` 코어 원장, `af` 동사, 중단 모델(`CONTRACTS.md` §0·§6), `run.done` 완료 계약, `prompt_checkpoint` DB 스키마를 바꾸지 않는다.

| 구성 요소 | 분류 | `af` 코어 원장·DB 스키마 영향 | 제거 이음새 (Unship Seam) |
| --- | --- | --- | --- |
| 구조화 컴팩션 엔진 (`server-rs/crates/af-desk-server/src/prompt_compaction.rs`) | Class B 삭제 가능 하네스 | 없음(기존 `prompt_checkpoint` 행 재사용, 스키마 무변경) | `prompt_compaction.rs` 삭제 + `lib.rs` 모듈 선언 1줄 제거 + `bot_chat_runner.rs` 이음새 2곳 원복만으로 분리 가능 |
| 오프라인 5축 루브릭 평가기 및 시험 (`prompt_compaction::rubric::evaluate_compaction_rubric`, `src/prompt_compaction/tests.rs`) | Class B 오프라인 검증 하네스 | 없음(런타임 비경로, 유료 호출 0건) | 시험 파일과 평가 함수 삭제만으로 분리 가능; 서버 실행 경로 무영향 |
| live `[Open Items]` 참조 렌더 (`load_live_open_item_refs`, `render_bot_checkpoint_handoff_prefix`) | Class B 읽기 전용 투영 | 없음(읽기 전용 조회, DB 쓰기 0건) | `build_bot_handoff_context`의 1줄 호출 제거로 분리 가능 |

### 제거(Unship) 발동 조건

모델·프로바이더 런타임이 성숙해 아래 네 조건을 모두 충족하고 소유자가 승인할 때만 이 하네스를 제거한다(발동 0회만으로 자동 삭제하지 않는다).

1. 지원하는 모든 1:1 봇 프로바이더(Claude, Codex, agy)가 네이티브 컴팩션에서 정적 system 프리픽스 바이트를 깨지 않고 `tool_use`/`tool_result` 쌍을 보존한다.
2. 프로바이더 네이티브 컴팩션과 handoff가 DC1 경계(승인·실행 연결 메시지 본문 비복제, `run_done` 영수증 기반 완료 판정)를 깨지 않는다는 사실이 통합 시험으로 확인된다.
3. 동일 합성 대화 코퍼스에서 네이티브 경로가 본 ADR §10.4의 5축 루브릭 기준(100% / ≥95% / 100% / 100% / 0%)을 연속으로 통과한다.
4. 제거 전 임시 사본에서 `prompt_compaction.rs`와 `src/prompt_compaction/tests.rs`를 지우고 `bot_chat_runner.rs` 이음새를 되돌린 상태에서 `af-desk-server` 빌드·`history_paging`·`bot_resume_reseed_e2e`·`cache_prefix_hygiene` 시험이 전부 통과한다.

