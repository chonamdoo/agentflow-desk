# ADR-0026: Desk 서버 기능 표지(`capabilities`)와 라우팅 전 거절 관문

- **상태**: 채택 (Accepted)
- **날짜**: 2026-12-05
- **적용 범위**: `server-rs/crates/af-desk-server`, `app/packages/contracts`, 웹·GPUI·iOS·Android 클라이언트
- **관련 ADR**: [`ADR-0001`](0001-coding-and-design-principles.md), [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0005`](0005-unified-product-ia-conversational-bots-and-invisible-core.md), [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md)
- **계약**: `design/SPEC/CONTRACTS.md` §28
- **설계 근거**: TS 서버 은퇴 뒤 틈 닫기 설계 §2(기능 표지 계약), §7(부류와 삭제 조건), §8 U1 결정(2026-12-05)

**결정 한 줄:** Desk 서버는 이 판에서 할 수 없는 일을 표 하나(`capability` 모듈)에 적고, 인증과 boot-hold 판정 뒤 라우트 분기 앞의 관문이 그 표에서 "없음"인 경로를 일하지 않고 `capability_unavailable`로 거절한다. 같은 표를 `GET /api/snapshot`의 `capabilities`로 알려 네 클라이언트가 진입점을 숨기거나 사유를 보인다.

---

## 1. 배경

TS 서버를 은퇴한 뒤 Rust 서버에는 일을 하지 않고 `{ok:true}`를 돌려주는 경로가 남았다. PR 병합(`POST /api/prs/*/merge`), 행동 티켓 발급·소비(`POST /api/bots/tickets/{issue,dispatch}`), 팩 설치(`POST /api/bots/packs/*`), 백업 복원(`POST /api/bots/backups/restore`)이 그 예다. 클라이언트는 이 응답을 성공으로 보여 준다. 한편 클라이언트는 어떤 기능이 이 판에 없는지 미리 알 방법이 없어, 눌러 본 뒤에야 오류를 본다.

오류 코드 `capability_unavailable`은 이미 있다(QA 브라우저 501, 온콜 재현 `AFDESK_B_OFF=1` 503). snapshot에도 `features` 필드가 있지만 사용자의 설정값(`automations`)을 담는다.

## 2. 결정

### 2.1 표와 관문

- 표는 `server-rs/crates/af-desk-server/src/capability/`에 둔다. `mod.rs`는 닫힌 집합 `Capability`(`ALL`), 사유 `Reason`, 상태 `State`, 행 `Row { capability, routes, state }`, `match_route()`, `unavailable_response()`, `gate()`, `snapshot_value()`를 갖는다. 행은 레인 파일(`sessions`, `studio`, `bots`, `mobile`, `channels`, `github`, `misc`)에 나눠 둔다. 뒤의 슬라이스는 자기 레인 파일만 고친다.
- 관문은 `server.rs`에서 두 곳에 놓인다. HTTP는 `dispatch_authenticated`의 boot-hold 판정 바로 뒤, WebSocket 업그레이드는 `try_handle_batch4_ws` 바로 앞이다. 둘 다 같은 `capability::gate()`를 부른다. 관문은 서버가 자기 라우트를 직접 처리할 때만 켜진다. DB가 없는 서버나 레거시 상류(`legacy_upstream`)로 넘기는 서버, `proxy_only` 요청(인증을 상류에 넘긴 요청)에는 적용하지 않는다. 이때 경로의 주인은 이 표가 아니라 상류다.
- 관문은 경로와 메서드만 본다. 본문에 따라 갈리는 거절(봇 실행의 `browser_ops` 도메인 등)은 핸들러가 같은 `unavailable_response()`를 부른다.
- 거절과 snapshot은 같은 `Row.state` 함수를 읽는다. 그래서 "된다고 알리고 거절"하거나 그 반대가 나올 수 없다.
- 관문이 막은 핸들러의 가짜 성공 분기(`{ok:true}`)는 이 결정에서 지우지 않는다. 동작이 바뀌지 않는 삭제는 따로 한다(설계 F4).

### 2.2 계약

- 거절 본문: `{"error":{"code":"capability_unavailable","message":…,"capability":"<id>","reason":"<사유>"}}`. `capability`와 `reason`은 `ErrorBody`의 선택 필드다. 값이 없으면 직렬화하지 않으므로 다른 오류 응답은 바뀌지 않는다.
- 사유는 닫힌 집합이다: `not_built`, `unsupported_platform`(501), `missing_dependency`, `disabled`(503). 클라이언트는 상태 코드가 아니라 `code`로 가른다.
- 알림: snapshot의 `"capabilities":{"schema":1,"items":{"<id>":{"state":"available"}|{"state":"unavailable","reason":…}}}`. `features.automations`는 그대로 둔다.
- 클라이언트는 `items`에 id가 없거나 `schema`를 모르면 "없음"으로 본다. TS 공유 계약은 `app/packages/contracts/src/capabilities.ts`의 `capabilityState()`가 이 규칙을 담는다.

### 2.3 kit 기능 표지와의 관계

`CONTRACTS.md` §14의 kit 기능 표지(`afdesk/N`)는 `af`가 저장소 kit의 계약 단계를 가리는 장치다. 이 ADR의 표지는 Desk 서버가 클라이언트에게 "이 판의 서버가 할 수 있는가"를 알리는 장치다. 두 표지는 층이 다르다. 서로의 값을 읽거나 섞지 않는다.

### 2.4 초기 표

설계 §2.5를 따른다. 예외와 보충은 다음과 같다.

- `bots.computer_control`은 `POST /api/bots/*/computer/action`만 막는다. 상태 조회·스트림·정지·넘겨받기·권한 경로는 도우미가 없어도 열려 있어야 한다. 정지는 안전 경로이고, 상태와 스트림은 `helperAvailable`을 그대로 알린다. 상태는 macOS가 아니면 `unsupported_platform`, 도우미 실행 파일이 없으면 `missing_dependency`, 있으면 `available`이다.
- 설계 §1.4의 가짜 응답 경로는 이름을 새로 붙여 `not_built`로 넣었다: `images.connection_test`, `automations.import`, `automations.starter`, `automations.templates`, `automations.upcoming`, `automations.power_gate`, `agent_config.diff`, `mcp_marketplace.preview`, `setup.claude_sdk`, `providers.history`, `studios.backup_verify`, `studios.bot_command`, `bots.onboarding`.
- 본문이나 메모리 상태에 따라 갈리는 §1.4의 두 경로(모르는 id의 `channels/pairings/confirm`, triage 보고의 `recorded`)는 경로만 보는 관문으로 막을 수 없어 표에 넣지 않았다.

## 3. 부류 (ADR-0002 §2.3)

| 대상 | 부류 | 삭제 조건 (Unship Trigger) |
|---|---|---|
| 관문, 거절 응답, 닫는 쪽 기본값(`capabilityState()`), `ErrorBody`의 두 선택 필드 | A (영구) | 없음. 하지 않은 일을 했다고 하지 않는 규칙은 모델이나 CLI가 좋아져도 그대로다 |
| 표의 행 하나하나(레인 파일의 `ROWS`) | B (지울 수 있음) | 그 기능이 구현되거나 기능 자체를 지우면 그 행을 지운다. 레인 파일의 행이 0이 되면 그 레인 파일을 지운다. 모든 행이 사라지면 관문, `Capability` 집합, 빈 `items`만 남긴다 |

## 4. 버린 대안

- **`GET /api/capabilities` 신설**: 클라이언트 넷에 호출과 무효화 시점이 새로 생긴다.
- **`/api/health`에 싣기**: 인증 없이 열린 경로라 기능 목록이 밖에 보인다.
- **WS `hello`에 싣기**: HTTP만 쓰는 화면이 받지 못한다.
- **알리지 않고 거절만**: 진입점을 미리 숨길 수 없다.
- **핸들러마다 거절 추가**: 경로 수만큼 분기가 늘고, 알림과 거절이 다른 값을 읽을 수 있다.

## 5. 확인 기준

- `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --test capability_contract`(T1–T5). 관문, snapshot 필드, 선택 필드 생략을 하나씩 끄면 실패한다.
- 기존 `capability_unavailable` 시험(`tests/qa_browser_cdp.rs`, `tests/oncall_repro_e2e.rs`)이 그대로 통과한다.
- `app/packages/contracts/test/capabilities.test.ts`가 닫는 쪽 기본값과 거절 본문 해석을 고정한다.
