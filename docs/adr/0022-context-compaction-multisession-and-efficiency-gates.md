# ADR-0022: 컨텍스트 압축, 멀티 세션 경계, 런타임 효율화 및 선결 검증 게이트 정책

> `1c2b7368e` 이후 TS 서버 경로는 삭제됨. G7 행이 인용한 TS CLI `bots-commands.ts`와 `backup-sqlite-sanitize-p45.ts`도 함께 지워졌다. 현재 위치는 같은 행이 인용한 Rust 쓰기 경로 `af-desk-db-bots/src/write_bots.rs`(`set_estop`), `routes_batch3/bots_platform.rs`, `features/realtime/mcp_endpoint.rs`, `host_adopt.rs`다. 오프라인 백업 정제의 Rust 대응은 [미확인]. 아래 본문의 경로는 결정 당시 근거로 둔다. *(또한 `estop` 전역 정지·`R3-5`·`G7`은 2027-01-02 `#5237`·`ADR-0035 §11`으로 전역 E-Stop이 폐기되어 역사 기록이다.)*

- **상태**: 채택 (Accepted)
- **날짜**: 2026-12-04
- **기준 커밋**: `main` (`7476533df`)
- **적용 범위**: `server-rs` (`af-desk-db`, `af-desk-server`), Mac GPUI (`desk-protocol`, `desk-gpui`), `app/apps/web`
- **관련 ADR**: [`ADR-0001`](0001-coding-and-design-principles.md), [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0008`](0008-design-system-ssot-and-shared-components.md), [`ADR-0012`](0012-unified-agent-instructions-and-workspace-permission-defaults.md), [`ADR-0015`](0015-prompt-cache-and-context.md), [`ADR-0016`](0016-pm-readonly-briefing-mcp-and-codemode-experiments.md), [`ADR-0017`](0017-ops-hardening-cache-hygiene-and-eval-boundaries.md), [`ADR-0020`](0020-production-runtime-stability-and-release-verification.md), [`ADR-0021`](0021-bot-and-room-deep-drill-policy.md)

**결정 한 줄:** `main@7476533df` 4대 영역 감사·적대적 교차 검토·선결 게이트(G1–G9) 실측을 바탕으로, **Class A 영구 코어**(정직한 단일 턴 컨텍스트 텔레메트리, `/compact` 중단 턴 상태 정확성, 그룹방 예산 강제, `/side-chat`·`/review` fail-closed 안전 경계)와 **Class B 삭제 가능한 하네스**(엄격한 Claude `auto` 거절 단기 캐시, `[Turn Context]` 동일 일자 중복 생략)만 즉시 실행하고, 미검증 전송·격리·원장 의미 전환 항목은 G1–G9 재개 조건 하에 보류하며, 공유 워크트리 다중 쓰기 탭과 `estop` 폴링 전면 교체*(과거 기록: 전역 E-Stop은 `#5237`로 폐기)*는 비권장(기각)으로 고정한다.

### 지금 상태 (2027-01-01에 코드와 대조)

아래 줄은 본문보다 우선한다. §1의 "관측 원인", §4.1, §5.2는 결정 당시의 측정 기록이다.

| 항목 | 지금 |
|---|---|
| `R2-1 단계 0` (§1.2) | 임시 `501` 스텁은 삭제 조건을 채워 지웠다. `/side-chat`, `/review`, `/handoff`, `/promote`는 새 세션을 만드는 경로로 바뀌었다(`routes_batch3/derived_sessions.rs`, `handle_session_side_chat`). 부모 세션에 쓰기 턴을 넣지 않는 규칙은 그대로다 |
| `R2-1 본체` (§2) | 서버는 구현됐다. 사이드 챗과 리뷰는 읽기 전용 대화다(`is_read_only_chat`) |
| `R3-4` (§1.6) | 지웠다(#754). `[Turn Context]`는 다시 매 턴 그대로 보낸다 |
| `R3-6(a)` (§1.5) | 남아 있다. `providers/claude.rs`의 `ClaudeAutoFallbackSession`이다 |
| `G8` (§1.4) | 취소와 정지로 끝난 턴도 쓴 토큰을 정산한다(`settle_or_accumulate_pass_tokens`) |
| 선제 스킬 덤프 (§5.1) | 지웠다. 까닭은 [`ADR-0031`](0031-core-skill-mcp-desk-integration.md) §6에 있다 |

---

## 배경 및 Class A / Class B 아키텍처 경계

`main@7476533df` 기준 4대 영역(① 대화 자동 압축, ② 한 프로젝트·워크트리 내 멀티 대화창, ③ 런타임 토큰·캐시·권한·예산 비효율, ④ `claude-opus-5-5` 적대적 교차 검토 및 G1–G9 읽기 전용 실측)을 점검한 결과 다음 사실이 확인됐다.

1. **텔레메트리 계약 누락과 42.7배 오표시**: 서버 `UsageSessionSummary`가 `latest_turn_context_tokens`를 내려주지 않아 GPUI가 누적 토큰을 턴 수로 나누는 폴백을 수행했고, 실제 turn 12 점유량이 `47,929`인 세션에서 `현재 누적 2.0M 토큰` 배너를 오발화했다. Codex는 `total_token_usage` 우선 반환 구조 때문에 19행 전부가 `last_context_tokens = 0`이었다.
2. **비격리 `/side-chat`·`/review` 쓰기 주입 결함**: 읽기 전용으로 기대되는 라우트가 대기 중 턴을 중단(`interrupt_queued = true`)하고 부모 세션 쓰기 권한 그대로 턴을 실행하는 안전 결함이 확인됐다.
3. **턴 상태·원장 의미·예산 통제 경계**: `/compact`가 중단한 활성 턴을 `'completed'`로 기록하고 있었고, Claude `reported_cost_usd` 누적 중복과 레거시 그룹방 예산 미차감 경계가 식별됐다.
4. **외부 아키텍처 패턴 중립 비교 (`ADR-0008`)**: 외부 도구들의 설계는 제품명 대신 **상주 스트림 네이티브 압축 패턴**, **5단계 호스트 프루닝·요약 패턴**, **1워크트리 다중 쓰기 탭·이진 분할 패턴**, **격리 워크트리 1:1 패턴**, **병렬 분할 터미널 워크스페이스 패턴** 등 중립적 기술 패턴으로만 평가해 본 ADR에 반영한다.

`ADR-0002 §2.3`(삭제를 전제한 설계)에 따라 본 ADR의 실행·보류 항목은 다음 두 계층으로 엄격히 구분한다.

| 계층 | 정의 및 수명 원칙 | 본 ADR 적용 항목 |
|---|---|---|
| **Class A 영구 코어 (Permanent Core)** | 모델·CLI 역량이 아무리 높아져도 유지해야 하는 진실한 관측, 상태 기계 정확성, 예산 강제, fail-closed 안전·격리 불변식 | `R1-A + R3-1`(텔레메트리 정상화·Codex 분리 추출), `R2-1 단계 0`의 부모 쓰기 주입 금지 불변식, `S6+`(`/compact` `'interrupted'` 기록), `G8`(그룹방 예산 정산·차단), `Session Work-Item Ledger` 영속 원장·복합키·권한/증거 경계·REST/MCP/UI, `R3-6(b)`(원장 의미 버전 정합, 보류) |
| **Class B 삭제 가능한 하네스 (Deletable Harness)** | 현재 업스트림 CLI 제약이나 프롬프트 비용을 보완하는 임시 어댑터·캐시·중복 제거·전환 스텁. 코어 상태 기계와 비결합된 단일 응집 경계 뒤에 격리하고, 업스트림·본체 충족 시 단일 diff로 제거(Unship) | `R3-6(a)`(Claude `auto` 거절 단기 TTL 캐시), `R3-4`(`[Turn Context]` 동일 UTC 일자 중복 생략, 지움), `Session Work-Item Ledger` 컴팩션 감지·다이제스트 게이트 `[Open Work Items]` 재주입(`AFDESK_B_OFF=1`), `R2-1 단계 0`의 임시 `501` 스텁 분기(지움), `R1-C` 호스트 측 reseed·압축 스캐폴딩(보류) |

---

## 1. 채택·즉시 실행 항목

아래 6개 항목은 선결 게이트 실측과 교차 검토를 통과해 즉시 구현·병합한다. 모든 구현은 `ADR-0001`(인라인 서술 주석 0건, `#[allow(...)]` 0건)과 `AGENTS.md §3`(장치를 끄면 실패하는 결정론적 오프라인 회귀 시험, 유료 호출 시험 0건)을 따른다.

### 1.1 `R1-A + R3-1`: 컨텍스트 텔레메트리 정상화 및 Codex `last_token_usage` 별도 추출 `[Class A 영구 코어]`

- **대상 경로**: `server-rs/crates/af-desk-db-core/src/models.rs`, `server-rs/crates/af-desk-db/src/read.rs`, `server-rs/crates/af-desk-server/src/providers/codex.rs`, `experiments/desk-gpui/crates/desk-gpui/src/{main.rs,thread_pane.rs}`
- **관측 원인 (G1·G3)**:
  - `af-desk-db-core/src/models.rs:740`의 `UsageSessionSummary`에는 `session_id`, `totals`, `turns`만 있고 `latest_turn_context_tokens`가 누락되어 `desk-protocol/src/usage.rs:433`이 항상 `None`으로 역직렬화됐다.
  - `desk-gpui/src/main.rs:417-459`는 `None`일 때 `sum(input + cache_read + cache_write) / turns`로 폴백해 실측 세션 `ff9e4068-5639-4b2b-91d9-12c9cad17a65`(12행, turn 12 실제 `last_context_tokens = 47,929`)에서 `24,557,239 / 12 = 2,046,436` → `현재 누적 2.0M 토큰`으로 150K 배너(`thread_pane.rs:6739, 6760, 6812`)를 42.7배 오발화했다.
  - `providers/codex.rs:646-672`는 `total_token_usage`를 우선 반환하고 `last_token_usage`를 폴백으로만 사용해 Codex 19행 전부가 `last_context_tokens = 0`이었다.
- **확정 결정**:
  1. `af-desk-db` `UsageSessionSummary`에 `#[serde(skip_serializing_if = "Option::is_none")] pub latest_turn_context_tokens: Option<u64>`(JSON `latestTurnContextTokens`)를 추가하고, `usage_ledger`에서 해당 `session_id`의 최신 `last_context_tokens > 0` 값을 반환한다. 해당하는 행이 없으면 반드시 `None`을 반환하며 누적 합산으로 대체하지 않는다.
  2. `providers/codex.rs`는 과금·누적 집계를 위한 `total_token_usage` 추출을 그대로 유지하면서, 별도 추출 경로로 `last_token_usage`에서 `last_context_tokens`와 `peak_context_tokens`를 분리 기록한다.
  3. `desk-gpui`의 `estimate_latest_turn_context_tokens`(`main.rs:417-459`)에서 누적÷턴 폴백 계산을 제거한다. 서버가 `None`을 반환하면 `None`을 유지해 미계측·레거시 행에서 거짓 배너가 뜨지 않도록 숨긴다.
  4. `thread_pane.rs`의 장기 컨텍스트 배너 문구를 `"현재 누적 ..."`에서 실제 지표 의미에 맞는 `"현재 컨텍스트 ..."`로 교정한다.

### 1.2 `R2-1 단계 0`: `/side-chat`·`/review`·`/handoff`·`/promote` 부모 세션 쓰기 턴 주입 fail-closed 차단 `[Class A 안전 불변식 + Class B 전환 스텁]`

> 스텁은 지웠고 네 경로는 구현됐다. 아래 결정 가운데 지금도 지키는 것은 "부모 세션에 쓰기 턴을 넣지 않고 대기 턴을 끊지 않는다"와 2항이다.

- **대상 경로**: `server-rs/crates/af-desk-server/src/routes_batch3/sessions_inbox_orch.rs`, `server-rs/crates/af-desk-db/src/write_sessions.rs`
- **관측 원인 (G5·S7)**:
  - `sessions_inbox_orch.rs:462-488`이 `/side-chat`, `/review`, `/handoff`, `/promote`를 부모 `session_id`의 `dispatch_session_turn_action` → `spawn_session_turn`으로 라우팅하고, `write_sessions.rs:1169-1171`에서 `interrupt_queued = (act != "steer")`가 `true`가 되어 읽기 전용 요청이 대기 중인 턴을 중단시키고 부모 세션 쓰기 권한으로 실행되는 안전 결함이 확인됐다.
  - G5 확인 결과 `design/SPEC/CONTRACTS.md`에 해당 파생 HTTP 라우트 계약이 없으며, `experiments/desk-gpui/`와 `mobile/`(Android·iOS)의 실호출자는 0건이다. 반면 레거시 웹 UI(`app/apps/web`)에는 4곳의 호출 진입점(`app/apps/web/src/components/thread/review-dialog.tsx:85`, `app/apps/web/src/components/thread/promote-everyday.tsx:32`, `app/apps/web/src/components/shell/command-palette.tsx:144,168`, `app/apps/web/src/components/composer/composer.tsx:328`)이 존재하므로, 이들 경로는 `501` 에러를 수신하도록 fail-closed로 전환됨을 명시적으로 기록한다.
- **확정 결정**:
  1. `POST /api/sessions/:id/side-chat`, `POST /api/sessions/:id/review`, `POST /api/sessions/:id/handoff`, `POST /api/sessions/:id/promote`는 대기 턴을 중단하거나 부모 세션 쓰기 턴을 spawn하지 않고 즉시 fail-closed(HTTP `501`)로 거부하며 각 라우트별 에러 코드를 반환한다(`side_chat_not_implemented`, `review_session_not_implemented`, `handoff_session_not_implemented`, `promote_session_not_implemented`).
  2. `write_sessions.rs`에서도 허용 목록(`messages`, `message`, `send`, `steer`, `respond`, `interrupt`, `stop`, `compact`) 외 파생 액션이 유입되면 `unsupported_turn_action`으로 거부하고 `interrupt_queued = true`가 절대 설정되지 않도록 방어한다.
- **격리 경계 및 삭제/Unship 트리거 (`ADR-0002 §2.3`)**:
  - 임시 `501` 차단 스텁은 라우트 진입점 단일 함수(`unimplemented_derived_session_action`)에 격리한다.
  - **삭제/교체 트리거**: §2.3의 **R2-1 본체**(격리 read-only child 세션 + spawn 시점 canonical worktree 1-writer 제한 + 프로바이더별 read-only 부정 시험 통과)가 출하되면 임시 `501` 스텁 분기만 단일 diff로 제거·교체한다. 부모 쓰기 세션에 비격리 턴을 주입하거나 대기 턴을 중단하지 않는 불변식 자체는 Class A 영구 코어로 유지한다.

### 1.3 `S6+`: `POST /api/sessions/:id/compact` 중단 턴 상태 `'interrupted'` 교정 `[Class A 영구 코어]`

- **대상 경로**: `server-rs/crates/af-desk-db/src/write_sessions.rs` (`:1067-1070`)
- **관측 원인**: `/compact` 호출 시 실행 중인 활성 턴을 중단하면서도 DB 상태를 `'interrupted'`가 아닌 `'completed'`로 기록해 `turns` 완료율 통계를 오염시켰다.
- **확정 결정**: `/compact`로 중단되는 활성 턴의 상태를 `'interrupted'`로 수정하고, 기존 `'completed'` 오기록을 잡아내는 DB 회귀 테스트를 추가한다.

### 1.4 `G8`: 그룹방(`p4_room_chains`) 예산 차감 정합 확인 및 잔여 공백 보강 `[Class A 영구 코어]`

- **대상 경로**: `server-rs/crates/af-desk-server/src/room_runner.rs`, `server-rs/crates/af-desk-db/src/rooms.rs`
- **관측 원인 (G8)**:
  - DB에서 관측된 `p4_room_chains.tokens_used = 0` 행 10건(`token_budget = 50,000`, 실제 `usage_ledger` 소모 `893,220` 토큰 = 17.9배 초과)은 모두 `2026-12-02 14:31–21:03 KST`에 실행된 레거시 행이며, `reserve_chain_pass`/`settle_chain_pass` 커밋(`add20408c`, `2026-12-02 21:54 KST`)은 마지막 룸 체인 종료 약 51분 뒤에 도입됐다.
  - 현재 `HEAD`는 `Succeeded`/`Failed` 시 실사용 토큰을 정산하고 `HALTED_BUDGET`으로 차단하지만(`room_runner.rs:2219-2295, 2371, 2440`), `Cancelled`/`Stopped(Estop|RoomInactive)` 경로(`room_runner.rs:2346-2363`, *전역 E-Stop은 `#5237`·`ADR-0035 §11`으로 폐기, 과거 기록*)는 `0` 토큰으로 정산해 부분 소모량이 누락되는 경계 공백이 남아 있다.
- **확정 결정**: `reserve_chain_pass` / `settle_chain_pass`와 `accumulate_chain_tokens_tx` 폴백 경로 전체에서 실제 소모 토큰이 빠짐없이 `p4_room_chains.tokens_used`에 정산되고 `token_budget` 초과 시 즉시 `HALTED_BUDGET`으로 중단됨을 검증·보강하며, 통합 회귀 테스트로 고정한다.

### 1.5 `R3-6(a)`: 엄격한 Claude `--permission-mode auto` 거절 판정 및 프로세스 범위 단기 TTL 캐시 `[Class B 삭제 가능한 하네스]`

- **대상 경로**: `server-rs/crates/af-desk-server/src/providers/claude.rs`, `server-rs/crates/af-desk-server/src/session_runner.rs`
- **관측 원인 (S8)**: `providers/claude.rs:66`의 거절 감지가 `combined.contains("auto")` 같은 느슨한 부분 문자열 매칭을 사용해 OAuth 만료·네트워크 오류·일반 stderr 문자열을 오판할 위험이 있었고, 미지원 계정에서는 매 턴 실패 서브프로세스 1회를 낭비했다.
- **확정 결정**:
  1. 거절 판정을 CLI의 명시적 `--permission-mode` / `auto` 모드 미지원 오류 문구로만 엄격히 제한하고, 비권한 오류 신호(`NON_PERMISSION_FAILURE_SIGNALS`)는 전체 메시지(stdout+stderr 전 행) 단위로 검사해 멀티라인 OAuth·네트워크 오류 오탐을 차단하되, 명시적 `auto` 거절 문구와 함께 나오는 `"api key"`/`"authentication"`(`"Auto mode is not available with API key authentication"`)은 미탐되지 않도록 판정한다.
  2. `(account_id, cli_version, model)` 키(모델 미지정 시 `"default"`) 기반의 프로세스 메모리 내 단기 TTL(10분) 캐시를 추가해 특정 모델(예: Haiku) 거절이 다른 모델(Opus/Sonnet)을 강등하지 않게 격리하고, TTL 만료 또는 CLI 업그레이드 시 자동 복구되도록 한다.
  3. `AFDESK_B_OFF=1`(`CLASS_B_OFF_ENV`) 설정 시 캐시 조회·기록·폴백 재시도를 입구에서 완전히 비활성화(패스스루)한다.
- **격리 경계 및 삭제/Unship 트리거 (`ADR-0002 §2.3`)**:
  - 판정 함수, 단기 TTL 캐시, `AFDESK_B_OFF=1` 게이트, 세션 턴 단위 핸들(`ClaudeAutoFallbackSession`)은 모두 `providers/claude.rs` 내 `auto_mode_fallback` 단일 응집 경계에 격리하고, DB 영속화나 `session_runner.rs` 코어 상태 기계 결합을 금지한다.
  - **삭제/Unship 트리거**: 업스트림 Claude CLI가 대상 플랜 전반에서 `--permission-mode auto`를 정식 지원하거나 구조화된 capability 메타데이터로 사전 판별을 제공하고, 정상 노출 하에 연속 관찰 기간 동안 거절 폴백 발동이 0건으로 수렴하면 해당 모듈과 호출 훅을 단일 diff로 삭제한다.

### 1.6 `R3-4` (재구성): `[Turn Context]` 동일 UTC 일자 연속 재개 턴 중복 생략 `[Class B 삭제 가능한 하네스]`

> 지웠다(#754). 한 턴에 아끼는 양이 `20 B`뿐이어서 삭제 조건을 채웠다(`ADR-0023` §1.1). 3항과 4항, 격리 경계는 지금 코드에 없다. 5항은 그대로 지킨다.

- **대상 경로**: `server-rs/crates/af-desk-server/src/session_runner.rs`, `server-rs/crates/af-desk-server/src/routes_batch3/sessions_inbox_orch.rs`
- **재구성 근거**: Coding과 CodeReview는 중복 주입이 아니라 서로 다른 스킬 번들이며, `[Active Stack Skills Reminder]`를 제거하면 압축 직후 스킬 재주입 경로(`session_runner.rs:2606-2633`)와 정면 충돌한다.
- **확정 결정**:
  1. Coding과 CodeReview 스킬 번들은 모두 유지한다.
  2. `[Active Stack Skills Reminder]`는 압축(`compacted`) 또는 UTC 날짜 변경 시 반드시 방출한다.
  3. `prepare_session_turn_context`는 `turn_context_dedup` 캐시를 **읽기 전용 조회**로만 판정해 조기 실패·취소 시 전역 상태를 오염시키지 않으며, 실제 전달 기록(`PendingTurnContextDelivery::commit_delivered`)은 CLI 실행 성공(`Ok(output)`) 직후 `(provider, resume_token, utc_date, content_sha256)` 단위로만 커밋한다. 동일 세션·동일 프로바이더·동일 재개 토큰·동일 UTC 일자·비압축 연속 재개 턴에서 직전 전달 블록과 바이트가 완전히 동일한 `[Turn Context]`만 축약 마커(`[Turn Context]\nunchanged`)로 대체하고, 유휴 세션 `/compact` 호출 시 즉시 무효화한다.
  4. `AFDESK_B_OFF=1`(`CLASS_B_OFF_ENV`) 설정 시 중복 생략과 캐시 커밋을 입구에서 완전히 비활성화(패스스루)한다.
  5. `session_runner.rs:830-836`(S5)의 `resume_token` 부재 시 `evaluate_session_resume_policy` 조기 반환 경계는 쓰기 코딩 턴 중 비의도 reseed를 막는 현 동작을 유지하고 단위 테스트로 고정한다.
- **격리 경계 및 삭제/Unship 트리거 (`ADR-0002 §2.3`)**:
  - 세션별 `[Turn Context]` 해시·프로바이더·재개 토큰·UTC 일자 비교, `AFDESK_B_OFF=1` 게이트, 성공 후 커밋 핸들(`PendingTurnContextDelivery`)은 `session_runner.rs` 내 `turn_context_dedup` 단일 독립 모듈에 격리해 `ADR-0015`의 정적 층/턴 층 계약과 프롬프트 프레임 조립 코어를 오염시키지 않는다.
  - **삭제/Unship 트리거**: 업스트림 프로바이더 CLI가 구조화된 턴 메타데이터 델타 API를 기본 제공하거나, 중복 생략으로 절감되는 턴 층 바이트가 실측상 무시 가능 수준으로 수렴할 때 모듈과 커밋/무효화 호출을 단일 diff로 제거한다.

### 1.7 `Session Work-Item Ledger`: 영속 작업 원장 및 컴팩션 복원 재주입 `[Class A 영구 코어 + Class B 삭제 가능한 하네스]`

- **대상 경로**: `server-rs/crates/af-desk-db/src/work_items.rs`, `server-rs/crates/af-desk-server/src/work_items.rs`, `server-rs/crates/af-desk-server/src/features/realtime/mcp_endpoint.rs`, `server-rs/crates/af-desk-server/src/session_runner.rs`, `server-rs/crates/af-desk-server/src/providers/codex.rs`
- **배경 및 문제**: 장기 코딩 세션이 수동 `/compact` 또는 프로바이더 CLI 오토 컴팩션을 거치면 사용자가 초기에 지시한 미완료 작업 항목과 원문 제약(`verbatim_constraint`)이 유실되거나, 에이전트가 근거 없이 완료를 자기 신고할 위험이 존재한다.
- **확정 결정 — Class A 영구 코어 (영구 유지)**:
  1. SQLite `session_work_items` 테이블을 복합 기본키 `PRIMARY KEY (session_id, id)`와 상태/증거 `CHECK` 제약(`verified_done` 시 비어 있지 않은 `evidence_ref` 필수)으로 영속화하며, 세션당 최대 200건 상한(`work_item_limit_exceeded`)과 필드 길이 초과 fail-fast 거부를 강제한다.
  2. 비완료 상태(`open`/`in_progress`/`blocked`/`dropped_by_user`) 저장·전이 시 `evidence_ref`는 항상 `NULL`로 정규화하고, 비완료 상태에서 `verified_done`으로 진입할 때는 이번 요청 입력에 비어 있지 않은 새 `evidence_ref`를 필수로 요구해 선행·잔존 `evidence_ref` 우회를 차단한다.
  3. 호출자 권한 경계를 엄격히 분리한다: REST UI/호스트 경로(`WorkItemActor::UserHost`)는 사용자 제어(`verified_done` 완료 확정·`user_confirmed`, `dropped_by_user`, 원문 제약 수정, 종결 항목 재개방)를 전담하는 반면, 에이전트 MCP 경로(`WorkItemActor::AgentMcp`)는 비종결 상태(`open`/`in_progress`/`blocked`) 전용으로 제한하며 ① `McpCaller::ScopedToken` 교차 세션 차단(`mcp_session_scope_mismatch`), ② `user_confirmed` 사칭 금지(`mcp_user_confirmed_forbidden`), ③ `verified_done` 및 `dropped_by_user` 생성·전이 금지(`mcp_user_only_status`, 완료 확정은 `UserHost` REST/검증 원장 전용), ④ 기존 `verbatim_constraint` 덮어쓰기 금지(`mcp_constraint_immutable`), ⑤ 종결 상태(`verified_done`/`dropped_by_user`) 항목의 재개방 및 동일 상태 필드(`title`·`evidence_ref`·`origin_turn_seq`) 덮어쓰기 전면 금지(`mcp_terminal_status_locked`)를 강제한다.
     - **에이전트의 끝냄 보고(`doneReport`).** 세션 할 일은 선택 칸 `doneReport`를 싣는다. 값은 `null`이거나 `{"evidence","reportedAt"}`다. MCP 도구 `desk_session_work_items_transition`은 `status`가 `in_progress`일 때만 선택 값 `doneEvidence`(빈 글이 아닌 2,000자 이하, 비밀은 가린다)를 받고, 받으면 `doneReport`를 적는다. 상태는 `in_progress` 그대로이고 `verified_done`이 되지 않는다. `user_confirmed`와 프로바이더 할 일 목록은 근거로 받지 않으며 오류 코드는 끝냄 근거와 같다. 사람이 `PATCH`로 끝냄(`verified_done`)을 정할 때는 지금처럼 `evidenceRef`를 보내야 한다. 서버가 `doneReport`를 근거로 저절로 옮기지 않는다. 보고한 뒤 누구든 상태나 제목을 바꾸거나 `doneEvidence` 없이 다시 옮기면 `doneReport`는 `null`이 된다. 보고는 모델 호출, 푸시, 승인을 만들지 않고 `run.done`과 관계가 없다. 바뀌면 `session.work_items.updated`를 지금처럼 1건 보낸다. 누가 읽고 쓸 수 있는지는 바뀌지 않는다.
  4. REST `GET/POST/PATCH /api/sessions/:id/work-items*`, MCP `desk_session_work_items_{list,upsert,transition}`, 세션 스냅샷(`workItems`·`projectArchived`) 및 실시간 이벤트 동기화, GPUI 스레드 체크리스트 UI는 영구 코어로 유지한다.
  5. 3개 프로바이더(Claude·Codex·AGY) 세션 턴 실행 시 세션 스코프 토큰으로 바인딩된 로컬 MCP(`afdesk_work_items`, `desk_session_work_items_{list,upsert,transition}`, `sessionId` 생략 자동 바인딩·배치 `items[]`·`in_progress` 우선 정렬)를 자동 주입하는 경계는 Class A 영구 코어로 유지하며, `ADR-0012` 권한 격리 경계를 다음과 같이 엄격히 고정한다:
     - **차단 경계 (`NoTools` · `UnattendedReject` · 비유인 격리)**: `ToolProfile::NoTools`, `TurnPermissionPolicy::UnattendedReject`, 또는 비유인 비-`full`(`rejects_interactive_prompts() == true`) 세션에는 `session_runner`·3개 프로바이더 어댑터·AGY ACP 권한 판정기 전 계층에서 `afdesk_work_items` MCP 서버·토큰·`--allowedTools`·`allow_once` 예외를 절대 주입하거나 허용하지 않는다(`reject_once`).
     - **원장 3도구 예외 경계 (유인 `ReadOnly` · `plan_mode`)**: 유인(`attended`) 세션의 `ReadOnly`(`ReadOnlyExplorer`·`plan_mode`·`read_only` 자율성) 및 `Supervised`/`WorkspaceAutoEdit`/`FullBypass` 모드에서는 워크스페이스 쓰기·임의 명령 차단을 유지한 채, `afdesk_work_items` 서버의 닫힌 원장 3도구(`desk_session_work_items_{list,upsert,transition}`)에 한해 자동 주입 및 AGY `allow_once` 예외를 허용한다. 동 서버의 타 도구(`desk_bots_estop` 등, *`#5237`로 폐기 예정인 과거 예시*)와 타 MCP 서버 도구는 `reject_once` 및 HTTP `403`으로 차단한다.
     - **옛 도구 이름의 제거(Unship) 조건**: 점이 든 옛 이름 호환은 `design/SPEC/CONTRACTS.md` §54.5의 90일 조건에 따라 제거한다.
     - **토큰 수명주기 및 기동 청소**: 턴 단위 토큰 폐기는 DB 폐기 성공 시에만 완료 표시하고 실패 시 `Drop` 재시도를 유지하며, 서버 기동 시 비정상 종료로 남은 `role = 'session_work_items'` 토큰을 일괄 삭제하고 `<data_dir>/tmp/afdesk-work-items-mcp-*.json` 잔존 임시 파일을 정리한다.
- **수명주기 및 아카이브 정책 (안 1 채택)**:
  1. 종결 상태인 완료(`verified_done`, 비어 있지 않은 `evidence_ref` 필수)와 제외(`dropped_by_user`) 행은 감사 이력 보존을 위해 SQLite `session_work_items`에 유지하되, 프롬프트 재주입 대상에서는 완전히 제외(0바이트)한다.
  2. 세션·프로젝트 삭제는 기존 소프트 아카이브(`server-rs/crates/af-desk-db/src/write.rs:525` `archive_project`, `write_sessions.rs:831-858` `set_session_archived`)와 일관되게 `session_work_items` 행을 보존하여 복원 시 일관성을 유지한다. 단, 아카이브된 세션(`archived_at IS NOT NULL` 또는 `status = 'archived'`) 및 아카이브된 프로젝트(`projects.archived_at IS NOT NULL`) 소속 세션의 `work-items` 쓰기(REST `POST`/`PATCH`, MCP `upsert`/`transition`)는 `DbError::Conflict` (`session_archived`, HTTP `409`)로 차단하고, 조회(`GET`/MCP `list`)만 감사 이력 열람을 위해 허용한다.
  3. 추후 `storage_maintenance.rs`에 영구 삭제(purge)가 도입될 때는 세션 하드 삭제 트랜잭션에 `DELETE FROM session_work_items WHERE session_id = ?1`을 반드시 연결해 고아 행이 남지 않도록 고정한다.
- **확정 결정 — Class B 삭제 가능한 하네스 (`AFDESK_B_OFF=1` 완전 격리)**:
  1. `server-rs/crates/af-desk-server/src/work_items.rs` 단일 응집 경계에 컴팩션 감지(`compact_boundary`/토큰 35%+ 급감/`/compact` 마커), 다이제스트 기반 전달 캐시(`PendingWorkItemsDelivery`), `[Open Work Items]`(<= 1,536B UTF-8, 개행 정규화 및 생략 안내 예약) 프롬프트 재주입을 격리한다.
  2. 풀 `[Open Work Items]` 블록은 ① `/compact`·호스트 reseed 직후, ② CLI 오토 컴팩션 감지(`compact_boundary`/토큰 35%+ 급감, 실패·중단 턴의 `compact_boundary` 포함), ③ 미완료 작업 다이제스트 또는 `resume_token` 변경·최초 전달 시에만 주입하며, 일반 비컴팩션 재개 턴에서 미완료 목록이 직전 전달과 동일하면 0바이트로 생략한다. 단, `resume_token`이 부재(`None`/빈 문자열)한 콜드 턴은 전달 캐시에 기록하지 않고 매 턴 상시 주입하여 후속 콜드 턴의 재주입이 생략되지 않도록 보장한다.
  3. `AFDESK_B_OFF=1` 설정 시 `build_open_work_items_block`, `mark_session_compacted`, `observe_turn_compaction_signals`, `observe_non_success_turn_compaction` 전부가 입구에서 즉시 패스스루되어 프롬프트 주입 0바이트 및 `desk_flags` 읽기/쓰기/삭제 I/O 0건을 보장한다(Class A 원장·REST·MCP·UI는 그대로 동작).
- **삭제/Unship 트리거 (`ADR-0002 §2.3`)**:
  - 업스트림 프로바이더 CLI가 컨텍스트 압축 경계를 넘겨도 세션별 미완료 작업 목록과 원문 제약을 구조화 슬롯으로 무손실 보존함을 오프라인 적대적 컴팩션 회귀 시험에서 100% 입증하면, `af-desk-server/src/work_items.rs`의 Class B 감지·`desk_flags` 마커·다이제스트 캐시·재주입 경로만 단일 diff로 삭제하고 Class A 원장·API·MCP·UI는 그대로 유지한다.

---

## 2. 보류 (`Deferred`) 항목 및 재개 조건 (게이트 G1–G9 매핑)

아래 7개 항목은 선결 게이트 미충족, 전송 방식 불일치, 보안·격리 경계 충돌 또는 원장 의미 혼재 위험 때문에 현 단계에서 구현하지 않고 보류한다.

| 항목 | 계층 | 보류 핵심 사유 | 연관 게이트 | 재개 조건 (모두 충족 시 착수) |
|---|---|---|---|---|
| **R1-B** (프로바이더 네이티브 압축 연동) | Class B / 어댑터 | 상주 스트림·RPC 기반 패턴과 달리 Desk는 one-shot CLI(`claude -p --resume`, `codex exec`) 호출 구조. G6에서 one-shot 온디맨드 압축 미지원 확인. 호스트 DC1·비밀 마스킹·스킬 재주입 보장 불가 | **G6**, **G2**, **S6+** | ① 업스트림 CLI의 one-shot 압축 공식 지원 또는 상주 스트림/app-server RPC 전환 결정 ② G2·R3-6(b) 원장 정합 완료 ③ 압축 직후 핀 스킬 재주입 회귀 시험 통과 |
| **R1-C** (보조 LLM 요약 및 쓰기 세션 자동 reseed) | Class B 하네스 | 진행 중 쓰기 코딩 세션을 4 KiB 체크포인트+최근 6턴으로 끊으면 파일·도구 상태 유실 위험. 보조 LLM 요약은 비용·지연·오프라인 시험 부담 큼. G4 세분화 표본 부족(`N=8<20`) | **G4**, **G1/G3**, **S5** | ① R1-A+R3-1 완료로 전 프로바이더 단일 턴 점유량 안정 계측 ② G4 `(provider, source)`별 `N >= 20` 및 TTL 분포 확정 ③ 수동 `"요약 이어서 새 작업"` 버튼 또는 유휴+TTL 만료 한정 자동 reseed로 범위 축소 ④ 결정적 `af-checkpoint/2` 한계 실증 후 보조 LLM 재검토. **일부만 소유자 결정으로 예외(2026-12-23 승인, §6):** `쉬는 대화 미리 압축`만 진행한다. ②와 ④는 채워지지 않았고 ①은 확인하지 않았다. 나머지 R1-C는 계속 보류한다 |
| **R2-1 본체** (실제 read-only `side-chat`·`review` 우측 패널, 서버 구현됨) | Class A 격리 + UI | `sessions_inbox_orch.rs:140`은 세션 단위 락(`session_lock(&sid)`)뿐이며 spawn 시점 canonical worktree 1-writer 강제와 프로바이더 3종 read-only 강제 검증이 선결 필요 | **G5**, **R1-A**, **R3-3 결합** | ① R2-1 단계 0 및 R1-A+R3-1 완료 ② spawn 시점 canonical worktree 1-writer 락 구현 ③ Claude·Codex·Agy read-only 쓰기 차단 부정 시험 통과 ④ `ADR-0008` SSOT 기반 GPUI 우측 패널 슬롯·다크/라이트·실측 검증 ⑤ R3-3과 워크트리 비공유 보장 |
| **R2-3** (격리 세션 2분할 뷰 + 자동 워크트리) | UI + 워크트리 정책 | 병렬 분할 터미널 워크스페이스 가시성을 안전하게 얻으려면 격리 워크트리 1:1 패턴이 필수이나, `+ 새 작업` 자동 워크트리 생성(디스크·빌드 캐시·merge-back) 정책과 2-slot `ThreadPane` 구독 2배 부하 설계가 선결 과제 | **R2-1 본체** | ① R2-1 본체 출하 후 병렬 모니터링 마찰 재측정 ② `+ 새 작업` 자동 워크트리 생성·캐시·merge-back 정책의 별도 ADR 승인 ③ 2-slot `ThreadPane`의 realtime/usage 구독 공유(중복 제거) 설계 |
| **R3-2** (Claude·Codex 봇 및 룸 영구 `resume`) | 격리 정책 (소유자 게이트) | G9 확인 결과 `ADR-0015`(C1, §2.5, §3.2)가 저장소 경계(`CLAUDE_CONFIG_DIR` 외부 잔존·백업 제외·비밀 비잔존), B-2 결속, 미확보 오류 시그니처, 미측정 구독 가중치를 이유로 명시적 비활성 유지. G4 표본 부족(`N=8`) 및 대부분 `idle_gap >= 1h` | **G9**, **G4**, **G1/G3**, **D3** | ① `ADR-0015 §2.5` 요건(최소 2주 계측 + G4 `N >= 20` 및 TTL 이내 재호출 실익 입증) ② 외부 트랜스크립트 격리·파기·비밀 마스킹 설계(R2-1 child 격리와 통합 검토) ③ `CLAUDE_SESSION_NOT_FOUND_SIGNATURES` 및 Codex reseed 경로 검증 ④ 소유자 명시 승인 |
| **R3-3** (QA/버그 봇 테스트 실행 티어) | 권한·샌드박스 (소유자 게이트) | `"읽기 전용 테스트"`는 모순(`cargo test`·`npm test` 등은 임의 코드 실행·디스크 쓰기 수반). 동일 워크트리 사용 시 R2-1 1-writer 붕괴. `ADR-0012`·`ADR-0016`의 `IsolationScope::Bot` 상한(`ReadOnlyExplorer`/`NoTools`)과 충돌 | **G9**, **R2-1 결합** | ① `"read-only test"` 개념 폐기 및 전용 격리 테스트 티어 재정의 ② 전용 `bot_worktrees` + 네트워크 차단 샌드박스 + `action_ticket`/소유자 승인 경계 설계 ③ `IMPLEMENTER-GUIDE §5` 멈추고 묻는 조건에 따른 소유자 사전 승인 |
| **R3-6(b)** (`result.usage` vs `modelUsage` 및 비용 누적 원장 의미 버전 전환) | Class A 원장 정합 | G1에서 혼합 의미·`reported_cost_usd` 누적 중복 확정했으나, G2에서 실제 캡처된 멀티턴 `--resume` 비비밀 `stream-json` 픽스처가 0건. 의미 버전 없이 파서만 바꾸면 과거·신규 원장 집계가 오염됨 | **G2**, **G1** | ① 비비밀 실측 멀티턴 `--resume` Claude `stream-json` 샘플(성공·실패·타임아웃·재시드) 캡처 및 오프라인 픽스처 고정 ② `usage_ledger` 의미 버전 컬럼 마이그레이션 및 구간 분리 집계 구현 ③ 레거시 DB 업그레이드(`ADR-0020 D3`) 및 비용 중복 0건 회귀 시험 통과<br>**비용만 먼저 풂(2026-12-23 소유자 승인, #2676)**: CLI가 대화 전체의 누적 비용을 알리면 새 턴부터 앞 턴과의 차이만 저장한다. 기준값이 없거나 값이 줄어든 턴은 0이 아니라 모름(`NULL`)으로 둔다. ①~③은 나머지(`modelUsage` 폴백 토큰, 의미 버전 컬럼, 구간 분리 집계)에만 적용한다. 이미 저장된 행은 고치지 않는다. 그래서 `reported_cost_usd`에는 누적값인 옛 행과 차이만 담은 새 행이 섞여 있고, 열로는 구분되지 않는다. |

---

## 3. 비권장 (`Rejected / Not Recommended`) 항목 및 근거

아래 2개 항목은 구조적 안전 회귀와 비용 대비 실익 부족으로 채택하지 않는다.

### 3.1 `R2-2`: 공유 워크트리 내 다중 쓰기 탭 + 임의 이진 분할 (`1워크트리 다중 쓰기 탭 패턴`) `[비권장]`

1. **공유 워크트리 동시 쓰기 경합(Dirty-Tree Race)**: 동일 `worktree_path`/`cwd`에서 여러 쓰기 가능 세션 탭이 동시에 동작하면 파일 덮어쓰기, Git index 락 경합, 부분 기록 파일 읽기 오염이 구조적으로 발생한다. 하위 CLI 프로세스의 디스크 쓰기는 UI 경고나 세션 단위 락(`session_lock(&sid)`)으로 차단할 수 없다.
2. **이중 탐색 계층 충돌**: 기존 좌측 사이드바(`Project → Sessions`)와 워크트리 상단 탭 바가 공존하면 사용자 탐색 모델과 상태 소유권이 둘로 갈라진다.
3. **높은 개편 비용 대비 대체 가능성**: `af-desk-db`의 워크트리 1급 컨테이너 승격과 `desk-gpui` 단일 `DeskApp.thread_pane`(`main.rs:1583`)의 재귀 이진 분할 엔진 전면 개편이 필요하지만, 실제 사용자 요구(미커밋 diff 위 질문·교차 리뷰, 독립 작업 병렬 관찰)는 **R2-1(단일 writer + 격리 read-only `side-chat`) + R2-3(격리 워크트리 1:1 기반 2분할 뷰)** 조합으로 더 안전하게 충족된다.

### 3.2 `R3-5`: `estop` SQLite 폴링의 `tokio::sync::watch` 전면 교체 `[과거 기록 — #5237로 전역 E-Stop 폐기]`

> **2027-01-02 안내 (`#5237`, `ADR-0035 §11`):** 아래 내용은 2026-12-04 결정 당시의 기록이다. 전역 E-Stop 기능 자체를 5-PR 단계로 폐기하므로 신규 구현 기준으로 쓰지 않는다.

1. **안전장치 단일 장애점(Fail-Open) 회귀 위험**: `estop`은 봇·그룹방 실행을 강제 중단하는 최후 안전장치다. 폴링을 제거하고 메모리 내 `watch` 알림으로만 의존하면, 향후 추가되는 DB 쓰기 경로나 오프라인 복원·채택 경로(`host_adopt.rs:1641-1680`) 중 한 곳만 알림을 누락해도 정지 불능 회귀가 발생한다.
2. **실측 대비 미미한 경합 이득 (G7·D8)**: G7 실측에서 `~/.agentflow-desk/agentflow.db`는 **`PRAGMA journal_mode = wal`**로 동작함이 확인됐다. WAL 모드에서 봇(150ms × 3쿼리 = 20 QPS)·룸(200ms × 2쿼리 = 10 QPS)의 소형 읽기 트랜잭션은 쓰기를 막지 않는다.
3. **조건부 제한 허용**: 향후 정지 응답 지연 단축이 정량적으로 요구될 경우에도 **폴백 폴링을 유지한 상태에서 `DeskDb::set_estop` 런타임 진입점 2곳(`POST /api/bots/estop`, MCP `desk_bots_estop`)에 `watch`를 보조 가속기로만 추가**하는 방안만 검토하며, 폴링 제거는 허용하지 않는다.

---

## 4. 선결 검증 게이트 G1–G9 실측 기록 및 객관적 완료 기준

### 4.1 선결 검증 게이트 G1–G9 읽기 전용 실측 결과 (2026-12-04, 무변경·비밀 비열람·유료 호출 0건)

| 게이트 | 검증 대상 | 실측 결과 (원시 코드 · 읽기 전용 DB · CLI `--help` 기준) | 판정 및 후속 영향 |
|---|---|---|---|
| **G1** | `ff9e4068-5639-4b2b-91d9-12c9cad17a65` 12행(`usage_ledger`) 행별 분석 (D1·D2) | • **Codex**(`gpt-6.2-astra`, 5행): `sum(in+cr+cw) = 11,789,414`(48.0%), 5행 전부 `last_context_tokens = 0`, `api_request_count = 1`, `reported_cost_usd = NULL`. Row 5(`in=181,126, cr=11,083,264`)는 `desk_flags['codex_cum:...']` 확인 결과 `apply_codex_cumulative_delta`(`af-desk-db-usage/src/write_usage.rs:393-537`)가 행 1–4 합계(`in=67,680, cr=457,344`)를 이미 차감한 단일 멀티스텝 턴 증가분.<br>• **Claude**(`claude-opus-5-5`, 7행): `sum(in+cr+cw) = 12,767,825`(52.0%). `r21(0.7302)` → `r26(2.4878)` → `r29(3.8862)` → `r37(5.2347)` → `r38 failed timeout(5.2347, r37과 비용 완전 중복, 8.38M 토큰)` → `r53(req=17, last_ctx=187,500 == in+cr+cw, cost=9.2490)` → `r58(req=15, last_ctx=47,929 == in+cr+cw, cost=0.6484 재설정)`.<br>• 보조 증거(`cda439ec`): 완료 4행 합계(`in=8, cr=20,253, cw=24,647, cost=0.2086`)가 후속 `failed` 행 60·61에 그대로 중복 기록됨. | **D1·D2 확정.** 동일 컬럼에 멀티스텝 턴 합계, 실패 턴 누적 `modelUsage` 폴백, 단일 스텝 `result.usage`가 혼재하고, Claude `reported_cost_usd`는 `PerTurnDelta`(`session_runner.rs:3642-3659`) 아래 차분 없이 누적 중복 합산됨 → `R1-A+R3-1` 즉시 진행, `R3-6(b)`는 G2+의미 버전으로 보류 |
| **G2** | `server-rs/` 내 Claude `stream-json` 테스트 픽스처 | `tests/usage_ledger_e2e.rs`, `providers/claude.rs:947-1025`, `session_runner.rs:6584`에 **합성 픽스처만 존재**(실제 캡처된 멀티턴 `--resume` 비비밀 샘플 **0건**). 파서(`providers/claude.rs:515-565, 653-662, 670-746`)는 `total_cost_usd`를 그대로 읽고, `result.usage` 우선 후 `!snapshot.has_tokens()`일 때만 `modelUsage` 폴백. | **샘플 부재 확정.** `R3-6(b)` 원장 의미 전환 보류 유지 |
| **G3** | `server-rs/` 내 Codex JSONL 픽스처 및 추출 경로 | 합성 픽스처만 존재(실측 멀티스텝 JSONL **0건**). `session_runner.rs:6742` 및 `providers/codex.rs:646-672, 689-704`에서 `extract_codex_token_count_usage`가 `total_token_usage`(`is_cumulative=true`)를 `last_token_usage`보다 우선 반환하고 `turn.completed.usage`가 덮어쓰며 `last_context_tokens`·`peak_context_tokens`를 전혀 채우지 않음. | **구조 확정.** `R1-A+R3-1`에서 `total_token_usage`와 별개로 `last_token_usage` 추출 경로 신설 |
| **G4** | `usage_ledger`의 `cache_write_5m` vs `cache_write_1h` 및 `idle_gap_ms` 분포 | 전체 61행 중 **`cache_write_5m_tokens`는 61/61행 전부 `0`**. ADR-0015 이후 세분화 비영(non-zero) 행은 총 **`N = 8`**(`claude/bot` 5/5행 100% 1h `118,874`; `claude/user` 3/3행 100% 1h `12,713`; `claude/room` 16행은 전부 ADR-0015 이전; `codex` 19행 전부 `cw = 0`). `idle_gap_ms` 분포: `claude/bot`(6건 중 `<5m` 1건 7.5s, `5m..1h` **0건**, `>=1h` 5건 1.04h–23.99h), `claude/user`(5건 중 `<5m` 1건 실패 58.7s, `5m..1h` **0건**, `>=1h` 4건 1.24h–26.67h), `codex/bot`(2건: 94.6s, 23.97h). | **표본 미달(`N = 8 < 20`, `5m..1h` 0건).** 관측분은 100% 1h이나 통계적 근거 부족 → `R1-C`, `R3-2` 보류 유지 |
| **G5** | `CONTRACTS.md` 계약 및 실호출자(`side-chat`, `review`, `handoff`, `promote`, `compact`) | `design/SPEC/CONTRACTS.md`에 해당 5개 HTTP 라우트 정의 **0건**(`promote`는 `af` abort-intent 승격 용어만 존재). 정본 스키마는 `app/packages/contracts/src/api.ts:361-465`·`app/docs/DESIGN.md:122, 226-257`에 있으며 `side-chat`/`review`는 신규 read-only child `{ sessionId }` 반환으로 정의. 실호출자: `experiments/desk-gpui/` **0건**, `mobile/` **0건**, 레거시 웹 UI `app/apps/web`의 `http-client.ts:193-213` 및 4개 컴포넌트(`review-dialog.tsx:85`, `promote-everyday.tsx:32`, `command-palette.tsx:144,168`, `composer.tsx:328`)만 연결. | **계약 충돌 없음 확정.** `R2-1 단계 0`에서 4개 파생 라우트(`/side-chat`·`/review`·`/handoff`·`/promote`)를 `501` fail-closed 차단(레거시 웹 UI 4곳 영향 명시) |
| **G6** | one-shot CLI 네이티브 압축 지원 (`--help`·문서) | • `claude 2.1.336 --help`: 온디맨드 압축 플래그·서브커맨드 **없음**(`--autocompact <auto\|tokens>` 및 `--system-prompt-snapshot`만 존재). `app/docs/DESIGN.md:238`은 상주 스트림 입력(`--input-format stream-json`) 전제.<br>• `codex --help` / `codex exec --help` / `codex exec resume --help`: `compact` 매칭 **0건**(`resume`, `fork`, `review`, `help`만 존재). `app/docs/DESIGN.md:246` 기준 압축은 `codex app-server` JSON-RPC `thread/compact/start` 전용. | **one-shot 미지원 확정.** `R1-B` 보류 유지 |
| **G7** | SQLite `journal_mode` 및 `estop` 쓰기 경로 전수 조사 | `PRAGMA journal_mode` = **`wal`**. 프로덕션 `estop` 쓰기 경로: ① 런타임 `DeskDb::set_estop`(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:1668-1731`) 호출 2곳(`POST /api/bots/estop` `bots_platform.rs:1809-1825`, MCP `desk.bots.estop` `mcp_endpoint.rs:1302-1310`), ② 오프라인 복원·채택 `host_adopt.rs:1641-1680`. `crates/`(`af` 코어) 참조 **0건**, CLI(`bots-commands.ts:567-588`)는 HTTP 경유, `backup-sqlite-sanitize-p45.ts`는 오프라인 백업 정제 전용. | **WAL 확정 + 오프라인 쓰기 경로 존재.** `R3-5` 폴링 전면 교체 비권장 확정 *(과거 기록: `#5237`·`ADR-0035 §11`으로 전역 E-Stop 폐기)* |
| **G8** | `p4_room_chains.tokens_used = 0` 원인 및 커밋 이력 | DB의 `p4_room_chains` 10행(`tokens_used = 0`, `token_budget = 50,000`)과 `source='room'` 25행은 모두 `2026-12-02 14:31–21:05 KST` 기록이며 `chain_pass`는 0행. `3ad4d91a5`(`20:52 KST`)에서 예산 누적이 최초 추가됐고 **`add20408c`(`21:54 KST`)**·`a92cfef4d`·`ac1bee96f`에서 `reserve_chain_pass`/`settle_chain_pass`가 도입·강화됨(마지막 DB 체인 종료 약 51분 뒤). 현재 `HEAD`는 `Succeeded`/`Failed` 시 정산·`HALTED_BUDGET` 차단하나, `Cancelled`/`Stopped`는 `0` 정산. | **레거시 시점 차이 + 취소 경로 공백 확인.** `G8` 정산 정합 점검·회귀 시험 즉시 실행 |
| **G9** | `IsolationScope::Bot` · `--no-session-persistence` · `--ephemeral` 근거 ADR | `docs/adr/0015-prompt-cache-and-context.md`(C1 L21, §2.5 L279-292, §3.2 L328)가 외부 저장소 경계(`CONTRACTS.md §26.4`), B-2 격리·결속, 미확보 세션 미발견 시그니처, 미측정 구독 가중치를 이유로 명시적 비활성 및 소유자 게이트를 고정. `ADR-0012`(L81, L90)·`ADR-0016`(L45-47)이 `IsolationScope::Bot`을 `ReadOnlyExplorer`/`NoTools` 상한과 임시 `0600` `--mcp-config`·`--strict-mcp-config`로 제한. | **의도적 격리 설계 확정.** `R3-2`, `R3-3` 보류 및 소유자 승인 게이트 유지 |

### 4.2 객관적 완료 기준 (Objective Acceptance Criteria)

본 ADR의 즉시 실행 항목(§1)은 아래 3개 범주의 기계적·정량적 검증을 모두 통과해야 완료로 판정한다.

1. **결정적 오프라인 회귀 시험 (`AGENTS.md §3` 장치를 끄면 실패하는 시험, 유료 호출 0건)**
   - **`R1-A + R3-1`**: `af-desk-db`에서 `UsageSessionSummary::latest_turn_context_tokens`가 최신 비영 `last_context_tokens`가 있으면 `Some(val)`, 없으면 `None`을 반환함을 검증; `providers::codex`가 `total_token_usage`와 별개로 `last_token_usage`에서 `last_context_tokens`를 추출함을 검증; `desk-gpui`에서 `latest_turn_context_tokens == None`일 때 누적÷턴 폴백 없이 `None`을 반환해 배너를 숨기고 `"현재 컨텍스트"` 문구를 렌더링함을 검증.
   - **`R2-1 단계 0`**: `/side-chat`·`/review`·`/handoff`·`/promote` 호출 시 각각 고유 에러 코드(`side_chat_not_implemented`, `review_session_not_implemented`, `handoff_session_not_implemented`, `promote_session_not_implemented`)의 HTTP `501` fail-closed 응답 반환, `interrupt_queued` 미설정, 부모 세션 쓰기 턴 0건 검증.
   - **`S6+`**: `/compact`가 활성 턴을 중단할 때 `'completed'`가 아닌 `'interrupted'`로 저장하고, 유휴 세션 `/compact` 호출 시 `[Turn Context]` 중복 캐시를 무효화함을 회귀 시험으로 검증.
   - **`G8`**: 그룹방 체인 실행 시 실제 토큰이 `p4_room_chains.tokens_used`에 정산되고 `token_budget` 초과 시(`entry_pass1` 정산 직후 포함) 메인 루프(`set_p4_room_turn_owner`) 진입 없이 `HALTED_BUDGET`으로 즉시 중단됨을 회귀 시험으로 검증.
   - **`R3-6(a)`**: 명시적 `--permission-mode auto` 거절 오류(명시 거절 문구와 함께 나오는 `"api key"`/`"authentication"` 포함)만 `(account_id, cli_version, model)` 단기 TTL 캐시에 기록되고, 멀티라인 OAuth 만료·네트워크 오류·일반 `"auto"` 포함 stderr는 오판 캐시 0건이며, `AFDESK_B_OFF=1` 시 완전히 패스스루됨을 검증.
   - **`R3-4` & `S5`**: `prepare_session_turn_context`가 전역 캐시를 선변경하지 않고 CLI 성공 후 커밋된 `(provider, resume_token, utc_date, sha256)` 일치 턴에서만 `[Turn Context]`를 축약하며, 조기 실패·유휴 `/compact`·`resume_token` 변경·UTC 날짜 변경·`AFDESK_B_OFF=1` 시 풀 블록이 방출되고 Coding·CodeReview 번들과 `resume_token` 부재 시 조기 반환 경계(S5)가 유지됨을 검증.
   - **`Session Work-Item Ledger`**: 복합키 `(session_id, id)` 세션 격리, `ScopedToken` 교차 세션 차단(`mcp_session_scope_mismatch`), 에이전트 MCP 4대 제한 및 선행/잔존 `evidence_ref` 우회 차단, 일반 무변경 재개 턴 0바이트 vs 컴팩션/변경 후 100% 재주입(<= 1,536B), `AFDESK_B_OFF=1` 시 `desk_flags` I/O 0건을 오프라인 단위·E2E 시험으로 검증.
2. **정량 전후 관측 지표**
   - `last_context_tokens > 0` 행의 단일 턴 컨텍스트 표시 오차 **0%** 및 미계측·레거시 행의 `2.0M` 오탐 배너 **0건**.
   - `last_token_usage`를 포함한 신규 Codex 턴의 `last_context_tokens > 0` 기록률 **100%**(기존 `0/19`).
   - `/compact` 중단 턴의 `'completed'` 오기록 **0건**.
   - `/side-chat`·`/review` 호출로 인한 부모 세션 쓰기 턴 주입 및 대기 턴 중단 **0건**.
   - 신규 그룹방 체인의 `token_budget` 초과 미차단 **0건**.
   - 미지원 계정의 TTL 내 반복 `--permission-mode auto` 실패 스폰 **0건** 및 비관련 오류 오판 캐시 **0건**.
3. **ADR · 린트 · CI 관문 (`ADR-0001`, `ADR-0002`, `ADR-0008`, `ADR-0020`)**
   - `sh tools/lint-diff.sh --staged`: 종료 코드 `0`, 위반 `0건`(인라인 서술 주석 `0건`, `#[allow(...)]` `0건`, 스킵 테스트 `0건`).
   - `sh tools/check-adr-ci.sh`: 종료 코드 `0`.
   - `ADR-0008` 외부 제품명 흔적 검사: 변경 diff 및 본 ADR 전체에서 금지 제품명 매칭 **0건**.
   - `ADR-0002 §2.3` 삭제 가능성 점검: 각 Class B 하네스(`R3-6(a)`, `R3-4`, `Session Work-Item Ledger` 컴팩션 재주입, `R2-1 단계 0` 임시 `501` 스텁)가 단일 응집 경계에 격리되어 본 ADR에 명시된 Unship 트리거 도달 시 코어 상태 기계 수정 없이 제거 가능함을 확인.

---

## 5. 대규모 코드베이스 운영 모범 사례 대조 및 하네스 경계 정책 (Anthropic 2026-05-14 기준)

- **비교 원전**: Anthropic, *How Claude Code works in large codebases: best practices and where to start* (`2026-05-14`)
- **실측 전제 (`main@3624cb49a` 감사 + `claude-opus-5-5` 65턴 읽기 전용 교차 검토)**: 로컬 프로바이더 CLI 3종 실측(`claude 2.1.336`, `codex-cli 0.173.0`, `agy 1.5.23`)과 오프라인 바이트 실측(유료 호출 0회)을 대조해, 원전의 **7개 확장 계층**(`CLAUDE.md` 계층화·Hooks·Skills·Plugins·MCP·LSP·Subagents)과 **3대 패턴**(컨텍스트 스코핑 · 모델 진화별 하네스 적극 정리 · DRI/거버넌스)을 아래 4범주로 고정한다. 직접 실행 검증하지 못한 CLI 내부 동작(예: Claude `-p` 하위 폴더 가산 로드, `--system-prompt-snapshot=on` 라이브 재개, Codex/Agy `.ignore`·`permissions.deny` 동등성, Agy ACP `~/.gemini/GEMINI.md` 자동 로드, 다수 프로젝트 Orchestrator `turn_context_dedup` 절감량)은 `[미확인]`으로 분리한다.

### 5.1 10축 4분류 경계 확정표

| 분류 | 정책 원칙 | 적용 대상 (근거) |
|---|---|---|
| **(a) 이미 일치 · Class A 유지** | 원전 권고 수준을 충족하거나 더 강한 보안·격리 불변식으로 영구 유지 | 12단계 결정론적 CI(`tools/check-adr-ci.sh`, `af-arch-lint`), 3라운드 리뷰 수렴 상한(`REVIEW.md`), Ed25519 서명 불변 스킬 배포(`ADR-0010`), 권한·세션 격리 결속 인자(`providers/mod.rs:898-921`, `ADR-0012`·`ADR-0016`), `Session Work-Item Ledger` 액터 분리(`§1.7`), `AFDESK_B_OFF=1` Class A/B 경계(`ADR-0002 §2.3`) |
| **(b) CLI 네이티브 · 저장소 설정 위임 (호스트 미구현)** | 프로바이더 CLI 또는 대상 저장소가 담당할 영역을 Desk 호스트가 중복 구현하지 않음 | 하위 디렉터리 `CLAUDE.md`/`AGENTS.md` 계층 탐색, 런타임 훅 실행기, 범용 독자 플러그인 마켓플레이스, 다국어 LSP 데몬 내장(`ADR-0014 §1.2`), `.ignore`·`.claude/settings.json` `permissions.deny`·루트 코드베이스 맵, 세션 내부 탐색 서브에이전트, 다인 엔터프라이즈 정책 게이트웨이 |
| **(c) 채택·즉시 반영 (`dd4b7fbbf`, `0519dae3a` 및 R1 보강)** | 오프라인 실측으로 입증된 이중 주입·예산 불일치·루트 오염·UI 정직성·은퇴 하네스를 즉시 해소 | ① `ADR-0015 §2.2` PR-5 완수(Claude 정적 `StaticSystemPrompt` 유지 + system 층 중복 auto-skills 제거, `prompt_dispatched` 후 영수증 기록, `compact_boundary_seen`/`/compact` 시 영수증 reset 및 `channel: "user_message"` 구형 호환)<br>② Desk 프롬프트 24 KiB 선택·포맷 예산 정합(`agent_instructions.rs`, `af-skill-bundle` 64 KiB `verify.rs` 보존) 및 본문 절단 시 `truncated_by_budget = true` 정직 보고<br>③ 스킬 스캔 루트(`skill_scan_dir`)와 프로젝트 지침 루트(`instructions_dir`) 분리(Claude·Codex·AGY 3종 공통, 심볼릭·경계 이탈 차단)<br>④ `에이전트 구성` UI 정직성 배너(`MCP 서버` 보안 격리 안내 + `/sync-cli` 기본 프로필 중복 안내, SSOT·5해상도 실측)<br>⑤ 은퇴 확정 `LegacySubagentHarness::Gemini` Unship(`bot_chat_runner.rs`, 활성 `Cursor`·1급 `SupportedProvider::Agy` 유지) |
| **(d) 보류 및 3~6개월 주기 Unship 재평가** | 원전 패턴 2(모델·CLI 진화에 맞춘 설정 리뷰) 및 `ADR-0002 §2.3`에 따라 측정 근거로 축소·삭제 또는 소유자 게이트로 관리 | ① 호스트 24 KiB 선제 스킬 덤프(지움, `ADR-0031` §6)<br>② 기본 프로필 중복 유발 `/sync-cli` 쓰기 경로(`agent_instructions.rs`, `ADR-0012 §1 결정 3항` 개정 필요)<br>③ `turn_context_dedup`(지움, #754) 및 `auto_mode_fallback`(3~6개월 뒤 Unship 평가)<br>④ GPUI/워크트리 하위 `cwd`(`StartSessionRequest` 상대 `subdir`) 확장(보류)<br>⑤ 외부 MCP 허용목록 패스스루(`ADR-0010`·`ADR-0016`·`session_runner.rs` 부정 시험 개정 및 소유자 사전 승인 필수) |

### 5.2 오프라인 바이트 실측 근거 (유료 LLM 0회)

- **모노레포 루트 스캔 오염**: 본 저장소 루트 스캔 시 **12개 스택**이 동시 감지되어 순수 Rust(`server-rs/`) 작업에도 Android 스킬 2종(`원본 6,279 B / 포맷 6,377 B`, 출력 `23,949 B`의 **26.6%**)이 주입되고 Rust 스킬(`codebase-design`, `backend-api-contract`)이 밀려났다. `skill_scan_dir`를 하위 `cwd`(`server-rs/`)로 분리한 라이브 E2E에서는 Claude·Codex·AGY 3종 모두 `Detected stacks: rust` 단일 감지, Android 스킬 **0건**으로 해소됐다.
- **이중 예산 불일치**: 기존 `auto_resolve`(64 KiB)와 포맷터(24 KiB) 불일치로 6개 중 3개 스킬 본문이 절단(`code-generation-discipline` `16,250 B → 4,145 B`, 74.5% 손실)되면서도 `truncated_by_budget = false`로 보고됐다. `af-skill-bundle` 64 KiB(`verify.rs` `CHECK_NO_LINT_SUPPRESSION` 보호)는 유지하되 Desk 프롬프트 경로만 24 KiB로 일치시키고 본문 절단 시 `truncated_by_budget = true`를 반환하도록 고정했다.
- **Claude `T3` 리뷰 전환 이중 주입**: `ADR-0015 §2.2.1` 미이행 상태에서 `T3` 호스트 주입이 `49,899 B`(기본 지침) ~ `55,234 B`(6,047 B 지침)였으나, PR-5 반영 후 라이브 E2E에서 정적 `--append-system-prompt`는 T1~T3 `831 B` 동일 SHA-256을 유지하고 유저 단일 채널(`T1 18,585 B → T2 217 B 리마인더 → T3 20,900 B`)로 절감됐으며 spawn 실패 턴의 허위 영수증은 3프로바이더 모두 **0건**으로 확인됐다.
- **기본 프로필 `/sync-cli` 중복**: 격리 프로필(`CLAUDE_CONFIG_DIR`/`CODEX_HOME`/`AGY_HOME`)을 쓰지 않는 기본 프로필 계정에서만 `$HOME` CLI 파일과 호스트 `INSTRUCTIONS.md`가 100% 중복되므로, 새 Class B 해시 분기를 늘리는 대신 UI 안내로 정직하게 고지한다.

### 5.3 주기적 하네스 정리 규율 (원전 패턴 2 ↔ `ADR-0002 §2.3`)

1. **정기 리뷰 주기**: 메이저 프로바이더 모델·CLI 출시 시 또는 최소 **3~6개월 주기**로 `ADR-0002`/`ADR-0022`에 등록된 모든 Class B 하네스(`auto_mode_fallback`, `work_items` 컴팩션 재주입)의 실측 발동률과 절감 바이트를 재평가한다.
2. **삭제 우선 원칙**: 업스트림 CLI·모델이 네이티브로 해결해 실익이 없거나 신모델 성능을 제약하는 규칙·하네스는 유지하지 않고 단일 diff로 삭제(Unship)하며, Class A 불변식(권한·격리·예산·증거 기반 원장·결정론적 CI)만 영구 코어로 남긴다.

---

## 6. `쉬는 대화 미리 압축` — 소유자 결정으로 예외 (2026-12-23 승인)

> **승인됨(2026-12-23).** 소유자가 2026-12-22에 이 기능을 넣기로 결정했고 2026-12-23에 아래 문구와 `CONTRACTS.md` §48.4를 승인했다. 조건은 다음과 같다. 기본은 꺼짐이다. 1시간 캐시를 기록한 Claude 세션에서만 실행한다. 절약 효과는 아직 재지 않았다. 재개 조건 ②와 ④가 채워지지 않은 채로 예외 승인했다(6.2).

### 6.1 하는 일

오래 쉰 긴 세션에 다음 메시지가 오면, 식은 캐시 전체를 다시 쓰지 않는다. 기존 재시드 경로로 요약과 최근 대화만 새 프로바이더 세션에 보낸다. 쉬는 동안에는 아무 일도 하지 않는다. 돌아오지 않는 대화에는 비용이 0이다.

설정은 둘이다. `compaction.idleCompactEnabled`(기본 `false`)와 `compaction.idleCompactMinUsedPercent`(정수 40–90, 기본 50)다.

### 6.2 재개 조건 대조

| R1-C 재개 조건 | 상태 | 근거 |
|---|---|---|
| ① 전 프로바이더 단일 턴 점유량 안정 계측 | 확인 안 함 | 이 작업에서 다시 재지 않았다. 점유량이 `0`이거나 창 크기를 모르면 압축하지 않는다 |
| ② `(provider, source)`별 `N >= 20`과 TTL 분포 확정 | **미충족. 소유자 결정으로 예외** | 마지막 실측은 `N = 8`이다(G4). 이 작업에서 운영 DB를 다시 재지 않았다 |
| ③ 유휴와 TTL 만료로 범위 축소 | 충족 | 두 조건을 모두 만족할 때만 실행한다. 아래 6.3의 시험이 경계를 확인한다 |
| ④ `af-checkpoint/2` 한계 실증 | **미충족. 소유자 결정으로 예외** | 새 LLM 요약은 넣지 않았다. 기존 재시드의 요약을 그대로 쓴다 |

`R1-B`와 `ADR-0033` P2(프로바이더 CLI의 압축을 호스트가 거는 방식)는 재개하지 않는다. 이 기능은 CLI 압축이 아니라 호스트 재시드다.

### 6.3 안전 경계

- 캐시 수명은 직전 턴의 원장 값으로만 정한다. `cache_write_1h_tokens > 0`이면 1시간이다. 그 밖은 모두 모름이며 압축하지 않는다.
- `cache_write_5m_tokens`만 있는 행은 수명으로 쓰지 않는다. 프로바이더가 수명을 알려 주지 않은 때에도 같은 값이 저장되어 둘을 구분할 수 없다.
- 실행 중인 턴, 실행 중인 자식 세션, 승인·질문 대기, 끝나지 않은 직전 턴, `af` 결속 세션, 제공자 위임 세션은 제외한다.
- 봇 대화는 이 설정을 받지 않는다(`CONTRACTS.md` §48).
- 사용량 임계값도 함께 넘었으면 임계값 압축으로 한 번만 센다.

### 6.4 남은 위험

1. 재시드하면 프로바이더 세션 안의 파일 읽기와 도구 상태가 사라진다. 미완료 작업 목록과 핀 스킬은 기존 재주입 경로로 다시 보낸다.
2. 절감액은 재지 않았다. 1시간 캐시를 쓴 `claude` 세션에서만 발동한다. `codex`와 `agy`는 수명을 기록하지 않아 발동하지 않는다.
3. 새 세션의 첫 턴이 실패해도 예전 세션으로 돌아가지 않는다. 기존 재시드와 같다.

### 6.5 Class와 삭제 조건

- **Class B**다. 판정과 설정은 `af-desk-db/src/idle_compaction.rs` 한 곳에 둔다. 끄는 스위치는 `af-desk-server`에만 둔다(`af-desk-db`는 Class A라 스위치를 참조할 수 없다). `AFDESK_B_OFF=1`이면 턴 시작 때 판정하지 않고, 세션 사용량 응답에서도 `idle`을 뺀다.
- **삭제 조건**은 둘 중 하나다. 프로바이더 CLI가 식은 캐시를 스스로 줄인다. 또는 출시 뒤 원장 표본 `N >= 20`에서 유휴 뒤 `cache_write` 절감이 확인되지 않는다.
