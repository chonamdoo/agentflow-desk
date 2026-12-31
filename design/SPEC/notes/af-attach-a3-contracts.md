<!--
date: 2026-12-06
author: claude-fable-5-2 (설계 전용. 코드, 빌드, git 상태를 바꾸지 않았다. af 실행·모델·네트워크·gh 호출 없음. 로그인 파일을 읽지 않았다)
baselines: 로컬 `origin/main` 88af0aa8e (`git show 88af0aa8e:<path>`로 읽었다. 이 파일을 쓴 주 체크아웃의 HEAD는 6e07a862c로 88af0aa8e보다 254커밋 뒤라서 `af-attach-loop-rust.md`가 없다), 옛 TS는 삭제 전인 bf281b7b9
method: 소스 읽기와 `git grep`. 빌드, 시험, 서버 실행으로 확인한 것은 없다
input: /private/tmp/claude-501/s/674039356932/scratchpad/agy/attach-a3-report.md (구현자의 중단 보고)
decision: 2026-12-06 사용자가 §10의 Q1~Q8을 모두 추천안으로 정했다. §9의 문서 변경을 같은 날 적용했다
-->

# A3 계약 설계: 붙이기 상태 필드, 계산 INBOX, 정체 상한 설정

- 표기: 표시가 없는 사실은 이 문서를 쓰면서 `88af0aa8e`의 파일을 열어 확인한 것이다. `[제안]`은 이 문서가 새로 정하는 것, `[결정]`은 그 가운데 사용자가 승인한 것, `[미확인]`은 확인하지 못한 것이다.
- 접두 `server:`는 `server-rs/crates/af-desk-server/src/`, `db:`는 `server-rs/crates/af-desk-db/src/`, `ts:`는 `app/packages/contracts/src/`, `web:`은 `app/apps/web/src/`, `gpui:`는 `experiments/desk-gpui/crates/`, `old:`는 `bf281b7b9:app/apps/server/src/`다. 접두가 없으면 저장소 뿌리 기준이다.
- 범위: `af-attach-loop-rust.md` A3 가운데 계약이 없어 멈춘 세 가지다. 되풀이 제한, 정체 상한(5턴 고정), 내부 `attach_status()`는 계약 변경 없이 따로 구현 중이고 이 문서는 그 코드를 읽지 않았다 `[미확인: A3 코어 브랜치의 최종 모양]`.

## 0. 결론

1. **틈 1.** `GET /api/af/state`와 `Snapshot.af`의 af 상태 객체에 `attach` 키를 더한다. 안쪽 키는 그 객체의 다른 키처럼 snake_case이고, 막힌 카드는 `blocked[]` 한 목록으로 낸다. 내부 `AttachStatus`를 그대로 직렬화하지 않는다. WS 전용 프레임은 만들지 않는다.
2. **틈 2.** 서버 DB에 행을 만들지 않고 읽을 때 합친다. 종류 `attach_stalled`를 새로 둔다. 사람의 "다시 붙이기"는 `POST /api/af/attach/retry`이고 `af`를 부르지 않는다. `af:` 항목을 바꾸려는 `POST /api/inbox/*`는 409 `af_inbox_read_only` 또는 건너뜀(`skippedAfIds`)이다. 바뀌면 이미 계약에 있는 WS `inbox` 프레임으로 알린다. 이 계층은 Class B다(§3.6).
3. **틈 3.** 키는 `settings.af.attach.maxStalledTurns`(정수, 0~100, 기본 5, 0이면 끔)다. Rust의 설정 검증에 `af.attach` 네 키를 함께 더한다.
4. **중단 절차와 `abort_model.rs`는 바뀌지 않는다.** 새 경로는 프로세스에 신호를 보내지 않고, 붙이기는 지금과 같은 게이트를 지난다.
5. **사람이 정할 것 8건은 모두 정해졌다(§10).** 2026-12-06 사용자가 Q1~Q8을 추천안대로 승인했다. Q8 (2)의 응답 모양 어긋남은 별도 이슈로 둔다.

## 1. 근거

| # | 확인한 것 | 위치 |
|---|---|---|
| E1 | `GET /api/af/state`는 `ProjectionReader::build_af_state_json`의 결과를 그대로 낸다. 최상위 키는 snake_case다(`state_root`, `host_state_root`, `state_root_mismatch`, `state_root_warning`, `hold`, `unregistered_scopes`, `projects`, `cards`, `runs`). `GET /api/snapshot`은 투영 DB가 초기화돼 있을 때만 같은 객체를 `af`로 싣는다 | `server:features/read_api/snapshot.rs:149-162`, `:87-96`, `:125-129`, `db:projection.rs:157-192` |
| E2 | TS `AfStateSchema`와 GPUI `AfState`도 snake_case이고 `attach`가 없다. 호스트가 더하는 키(`host_state_root`, `scope`, `recovery`, `presets`)도 같은 표기다 | `ts:ws.ts:203-225`, `:260`, `gpui:desk-protocol/src/types.rs:703-730`, `:51` |
| E3 | 내부 `AttachStatus`는 `rename_all = "camelCase"`이고 필드가 여섯이다. 부르는 곳은 `attach.rs`와 시험뿐이라 지금 어떤 응답에도 실리지 않는다. `no_scope_runs`의 키는 run id, `self_refusals`의 키는 `"<project>:<card>"`이고 바퀴마다 비운다 | `server:features/af_cli/attach.rs:67-76`, `:474-502`, `:606`, `:632-641`, `:655`, `:847`, `:921` |
| E4 | 루프 수준 사유 문자열은 `host_not_normal`, `host_id_unavailable`, `attach_state_unavailable`이다. 카드 수준 사유는 `AttachSkipReason::as_str()`(`no_scope`, `unsupported`, `needs_interactive_session`, `backed_off` 등)와 `provider_not_locked`다 | `attach.rs:483`, `:490`, `:550`, `:671`, `server:features/af_cli/attach_plan.rs:93-107` |
| E5 | 감독자는 기동 모드가 `Normal`이 아니거나 `legacy_upstream`이 있으면 만들어지지 않는다 | `server:server.rs:246-258`, `server:boot_hold.rs:31-38` |
| E6 | 웹은 af 상태를 `Snapshot.af`로 읽고, GPUI는 `Snapshot.af`와 `get_af_state()` 둘 다 쓴다 | `web:components/af/af-card-list.tsx:49`, `gpui:desk-protocol/src/settings_ext.rs:1461-1463`, `gpui:desk-gpui/src/backend.rs:2994` |
| E7 | `server-rs`에서 `projection.db`에 쓰는 SQL은 시험 파일에만 있다. 계약도 투영기의 Rust 대응을 `[미확인]`으로 적는다 | `server-rs/crates/af-desk-server/tests/gap_closure_integration.rs:340-346`, `tests/publish_credential.rs:219-223`, `design/SPEC/CONTRACTS.md:729` |
| E8 | af 출처 INBOX는 계산이고 서버 DB에 행을 만들지 않는다. `attach_failed`도 계산이다. `resolve`·`retry`는 409, `dismiss`·`restore`는 건너뛰고 응답에 적는다 | `design/SPEC/M1.md:301`, `:307`, `:364-366` |
| E9 | Rust의 INBOX 읽기는 SQLite `inbox_items`만 본다. 바꾸는 쪽은 `UPDATE`뿐이라 없는 id에는 0행이고 `resolve`는 404 `inbox_item_not_found`가 된다 | `server:features/read_api/inbox_search.rs:10-46`, `snapshot.rs:31`, `db:read.rs:941-1001`, `server:routes_batch3/sessions_inbox_orch.rs:852-920`, `db:write_sessions.rs:2920-2958` |
| E10 | TS 계약과 두 클라이언트는 계산 항목을 이미 안다: `afInboxVersion{serverId, revision}`, WS `inbox` 프레임, `skippedAfIds`, `af:` 접두 판정. 웹은 revision이 늘지 않은 프레임을 버리고, GPUI는 프레임의 `items`로 INBOX 전체를 바꾼다 | `ts:ws.ts:43-47`, `:249-250`, `:345-351`, `ts:api.ts:739-744`, `:756-760`, `web:lib/snapshot-inbox.ts:21-23`, `:64-84`, `:94-100`, `web:lib/realtime.ts:321`, `gpui:desk-protocol/src/inbox.rs:160-165`, `:203-213`, `gpui:desk-protocol/src/types.rs:830-834`, `gpui:desk-protocol/src/realtime.rs:674-694` |
| E11 | Rust WS가 내는 프레임은 `hello`, `events`, `resync`, `pong`뿐이다. 사건 로그에 남지 않는 방송 통로는 이미 있다 | `server:features/realtime/ws_hub.rs:157`, `:179`, `:214`, `:246`, `:277`, `:325-343`, `server:event_hub.rs:35`, `:94-101`, `:138-139` |
| E12 | `InboxItemKind`는 닫힌 `z.enum`이고 `attach_stalled`가 없다. 웹은 스냅숏을 `Snapshot.parse`로 읽으므로 모르는 종류가 오면 파싱이 실패한다(스키마를 읽고 내린 판단이다. 실행해 보지는 않았다). GPUI는 `Other(String)`, Android는 `else`, iOS는 `default`로 받는다 | `ts:entities/inbox.ts:5-39`, `web:lib/api/http-client.ts:155`, `gpui:desk-protocol/src/inbox.rs:9-24`, `:77`, `mobile/android/core/model/src/main/kotlin/com/agentflow/mobile/core/model/AgentFlowEnums.kt:115-127`, `mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowData/SurfaceDtos.swift:845-859` |
| E13 | 옛 TS의 `attach_failed` 항목: id `af:<project>:<cardKey>:attach_failed`, `priority: high`, `notify: failure`, `resolution.af{project, cardKey, run, exitCode, stderrTail, backoffUntil}`. 거절 코드는 `af_inbox_readonly`. revision은 계산 조각을 내보낼 때마다 1씩 늘렸다. 되풀이 제한은 세 값 가운데 하나라도 0이면 꺼졌다 | `old:af/attach-loop.ts:1108-1143`, `:346-352`, `old:af/legacy-guard.ts:273-284`, `old:af/server-inbox.ts:25-26`, `:60-64`, `old:routes/inbox.ts:55-86` |
| E14 | GPUI 시험의 가짜 서버는 거절 코드를 `af_inbox_read_only`로 내고 시험이 그 문자열을 본다. 지금 저장소에서 두 철자 가운데 살아 있는 것은 이것뿐이다. GPUI는 `af:` 항목의 승인·숨기기를 화면에서 막는다 | `gpui:desk-protocol/tests/protocol_integration.rs:413-425`, `:1749`, `gpui:desk-gpui/src/backend.rs:1673-1681`, `gpui:desk-gpui/src/inbox_pane.rs:86-100` |
| E15 | `POST /api/af/<op>`는 `op`에 `/`가 없을 때만 `build_af_op_argv`로 간다. `/af/` 아래에 `/`가 있는 경로는 호스트 기능이다(`/af/diagnostics/compare`, `/af/compositions`, `/af/incidents/<action>`, `/af/retro/…`). boot-hold에서 막는 시작 경로는 한 함수에 모여 있다 | `server:features/af_cli/cli.rs:155`, `:181`, `:212-227`, `:265-288`, `server:boot_hold.rs:76-160` |
| E16 | TS 설정에는 `af.attach.{fastExitThresholdMs, maxFastExits, backoffMs}`가 있고 0을 받는다. Rust는 `PATCH /api/settings`에서 `af`를 검사하지 않고 그대로 합쳐 저장하며, 기본값에도 `af`가 없다. 이 세 키를 읽는 코드는 계약 패키지 밖에 없다 | `ts:settings.ts:83-88`, `:504-510`, `app/packages/contracts/test/settings.test.ts:172-191`, `db:settings.rs:226-300`, `:594-632`, `db:write.rs:563-580` |
| E17 | 되풀이 제한과 정체 상한은 Class B이고 호스트 설정에만 두며 `AFDESK_B_OFF=1`로 끈다. B의 값을 A의 코드 경로가 읽지 않는다. 화면의 모든 조작은 `af` 호출 하나다 | `docs/adr/0002-deletable-harness-working-bots-and-rust-core.md:40`, `design/SPEC/IMPLEMENTER-GUIDE.md:63`, `:69`, `CONTRACTS.md:668` |
| E18 | 이미 어긋나 있는 것(이 설계의 범위 밖). Rust의 `dismiss`·`restore` 응답은 `{ok, updated}`인데 TS와 GPUI는 `{dismissed, ids, kept}`를 기대한다. Rust의 `counts`는 `{open, needsYou, total}`인데 TS는 `{open, byProject, byKind}`다. 실행했을 때의 영향은 `[미확인]` | `sessions_inbox_orch.rs:874-883`, `db:models.rs:219-225`, `ts:api.ts:739-744`, `:764-768`, `web:lib/api/http-client.ts:231`, `gpui:desk-protocol/src/inbox.rs:203-213` |

## 2. 틈 1: `attach` 필드

### 2.1 대안

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| 가. af 상태 객체에 `attach` 키, 안쪽은 snake_case, 막힌 카드는 `blocked[]` 한 목록 **(추천)** | `snapshot.rs`의 두 곳, 내부 상태를 응답 모양으로 바꾸는 함수 하나, `ts:ws.ts`, `gpui:desk-protocol/src/types.rs` | 객체 안의 표기가 하나다(E1, E2). 화면은 `(project, card)`로 사유를 찾는다. 내부 맵의 키 방식 둘(E3)이 계약에 새지 않는다 | 내부 구조체와 응답 모양이 달라 변환이 하나 생긴다. `no_scope` 기록에 project와 card를 더 담아야 한다 |
| 나. `attachStatus` 키로 내부 `AttachStatus`를 그대로 직렬화 | `snapshot.rs`, 스키마 둘 | 서버 변경이 가장 작다 | snake_case 객체 안에 camelCase가 섞인다. 맵 둘의 키가 서로 달라 화면이 카드를 찾으려면 문자열을 쪼개야 한다. 내부 필드를 고칠 때마다 계약이 바뀐다 |

### 2.2 계약 `[결정]`

```jsonc
// GET /api/af/state 와 GET /api/snapshot 의 af 객체에 더한다
"attach": {
  "running": true,              // 이 서버의 루프가 지금 붙이기를 하는가
  "host_id": "…",               // af host id. 모르면 null
  "reason": null,               // running 이 false 이거나 붙일 수 없는 사유. 아래 표
  "active_runs": ["<run>"],     // 이 서버가 띄운 감독자가 살아 있는 run
  "blocked": [
    { "project": "<project id>", "card": "<card key>", "run": "<run>",
      "code": "stalled",        // 아래 표
      "until": null,            // backed_off 만 RFC 3339 시각. 그 밖은 null
      "count": 5,               // backed_off: 이어진 빠른 종료 수. stalled: 진전 없이 끝난 턴 수. 그 밖은 null
      "inbox_id": "af:<project>:<card key>:attach_stalled" }   // 대응하는 INBOX 항목. 없으면 null
  ]
}
```

| `reason` | 뜻 |
|---|---|
| `null` | 사유 없음 |
| `not_started` | 이 서버에 루프가 없다(E5) |
| `host_not_normal` | 기동 모드가 `normal`이 아니다 |
| `host_id_unavailable` | `af host id`를 읽지 못했다 |
| `attach_state_unavailable` | 루프의 상태를 읽지 못했다 |

| `blocked[].code` | 뜻 | INBOX |
|---|---|---|
| `no_scope` | 실행 범위가 없다. `af scope init` 뒤 새로 시작해야 한다 | 없음 |
| `unsupported` | 붙일 수 없는 프로바이더다 | 없음 |
| `needs_interactive_session` | 비대화형 권한 방식이 없는 카드다(D4) | 없음 |
| `provider_not_locked` | `tools.lock.json`에 그 프로바이더가 없다 | 없음 |
| `backed_off` | 되풀이 제한으로 쉬는 중이다 | `attach_failed` |
| `stalled` | 정체 상한으로 멈췄다 | `attach_stalled` |

- `code`의 문자열은 `AttachSkipReason::as_str()`의 값을 그대로 쓴다(E4). 클라이언트는 모르는 `code`와 `reason`을 "붙이지 못함"으로 보인다.
- 이 계약을 구현한 서버는 `attach`를 항상 싣는다. 키가 없으면 클라이언트는 "모름"으로 보고 아무것도 그리지 않는다.
- **`GET /api/snapshot`.** `af`를 싣는 조건은 그대로 둔다(E1). 투영 DB가 없는 호스트의 스냅숏에는 `af`도 `attach`도 없다. 그 호스트에서는 카드 목록도 비므로(E7) 붙이기 사유를 걸 카드가 없다. 투영기의 Rust 이식은 이 설계의 범위 밖이다.
- **WS.** `attach` 전용 프레임을 만들지 않는다. 사람의 조치가 필요한 두 경우(`backed_off`, `stalled`)는 INBOX 프레임이 알린다(§3.4). 나머지는 다음 스냅숏이나 `GET /api/af/state`에서 보인다.
- 공장의 `worker{attached, reason}`(`dark-factory-rust-loop.md` S1)은 이 응답 필드가 아니라 프로세스 안의 `attach_status()`를 읽는다.

## 3. 틈 2: INBOX `attach_failed`와 `attach_stalled`

### 3.1 저장 방식

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| 가. 서버 메모리에서 계산해 읽을 때 합친다 **(추천)** | 새 파일 하나, 읽기 경로 넷, 바꾸는 경로 넷, WS 방송 | `M1.md:301`, `:307`과 `CONTRACTS.md:1133-1134`를 지킨다. 서버 DB를 지워도 같다. 서버를 다시 띄우면 세는 값과 항목이 함께 사라져 어긋나지 않는다 | 읽기 경로마다 합치는 호출이 든다. 사건 로그에 남지 않아 WS 알림을 따로 내야 한다 |
| 나. `inbox_items`에 행을 쓴다 | `attach.rs`, `af-desk-db` | 기존 조회, 개수, `inbox.updated` 사건을 그대로 쓴다 | 계약 위반이다(E8). 서버를 다시 띄우면 메모리의 멈춤은 사라지는데 열린 행은 남아 거짓 표시가 되고, 그 행을 닫는 정리 루프가 더 필요하다 |

### 3.2 종류

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| 가. 새 종류 `attach_stalled` **(추천)** | `ts:entities/inbox.ts`, `gpui:desk-protocol/src/inbox.rs`, 웹·GPUI·Android·iOS의 종류별 문구와 분기(E12, §6) | 사람이 할 일이 다르다(쉬었다 다시 붙는 것과 사람이 풀어야 하는 것). 화면이 타입이 있는 `kind`로 가른다 | 클라이언트 넷을 함께 고친다. 웹은 계약 패키지가 먼저 들어가야 한다(E12) |
| 나. `attach_failed` 하나에 `resolution.af.cause`로 구분 | 서버만 | 열거형을 건드리지 않는다 | 화면이 타입 없는 `resolution`을 읽어 버튼을 가른다. "연결 실패"라는 지금 문구(`web:lib/i18n/messages/ko-pages.ts:94`)가 정체에는 맞지 않는다 |

### 3.3 사람이 푸는 길

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| 가. `POST /api/af/attach/retry` **(추천)** | `cli.rs`의 경로 하나, `boot_hold.rs`의 목록 한 줄, 클라이언트의 호출 하나씩 | `/af/` 아래 호스트 기능의 선례를 따른다(E15). `M1.md:364`의 "af 출처면 409"에 예외를 두지 않는다 | `af`를 부르지 않는 화면 조작이 생긴다. `CONTRACTS.md:668`의 P1에 한 줄이 필요하다(Q3) |
| 나. `POST /api/inbox/:id/resolve`를 붙이기 항목에만 허용 | `sessions_inbox_orch.rs`, 클라이언트의 `af:` 차단 조건 | 새 경로가 없다 | 같은 경로가 id에 따라 409이기도 하고 조작이기도 하다. GPUI가 `af:` 항목을 일괄로 막는 조건(E14)을 종류별로 풀어야 한다 |

### 3.4 알림

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| 가. 계약에 있는 WS `inbox` 프레임을 낸다 **(추천)** | `event_hub.rs`, `ws_hub.rs`, 스냅숏의 `afInboxVersion` | 두 클라이언트가 이미 구현했다(E10). 멈춘 카드를 사람이 바로 안다 | Rust에는 이 프레임이 없어 방송 한 갈래를 더한다(E11). GPUI가 목록 전체를 바꾸므로 프레임마다 DB 항목도 읽어 실어야 한다 |
| 나. HTTP만. 다음 스냅숏에서 보인다 | 없음 | 서버 변경이 작다 | 웹이 스냅숏을 다시 받는 때는 `resync`와 새로 고침이다(`web:lib/realtime.ts:330`. 그 밖의 조건은 `[미확인]`). 사람이 풀어야 하는 멈춤이 화면에 늦게 뜬다 |

### 3.5 계약 `[결정]`

**항목.** id는 옛 형식을 잇는다(E13). `InboxItem`의 표기를 따라 camelCase다.

| 필드 | `attach_failed` | `attach_stalled` |
|---|---|---|
| `id` | `af:<project>:<card key>:attach_failed` | `af:<project>:<card key>:attach_stalled` |
| `status` | `open` | `open` |
| `priority` | `high` | `high` |
| `notify` | `failure` | `needs_you` |
| `projectId` | 그 카드의 project id | 같다 |
| `requestId` | 카드의 `request_id`, 없으면 null | 같다 |
| `attempts` | 이어진 빠른 종료 수 | 진전 없이 끝난 턴 수 |
| `createdAt` / `updatedAt` | 첫 빠른 종료 / 마지막 종료 | 멈춘 시각 |
| `resolution.af` | `{project, cardKey, run, exitCode, stderrTail, backoffUntil}` | `{project, cardKey, run, attempt:{task, n}, waitingKind, cardState, turns}` |
| 나머지 | `sessionId`, `threadId`, `itemId`, `issue`, `pr`, `automationRunId`, `resolvedAt`은 null | 같다 |

- `title`과 `body`는 서버가 쓰는 한국어 문장이다. 화면의 종류 이름과 버튼은 클라이언트가 `kind`로 정한다. `stderrTail`은 `af-redact`를 지난 로그의 끝 2,000자 이하다.
- **보이는 동안.** `attach_failed`는 그 카드가 쉬는 동안, `attach_stalled`는 멈춘 동안이고, 둘 다 가장 최근 board에서 그 카드가 여전히 `IDLE`, 같은 run, 호스트가 자기일 때만 보인다. 서버를 다시 띄우면 둘 다 없어지고 루프가 다시 센다.
- **정체가 풀리는 때.** `(attempt, waiting.kind, card_state)` 가운데 하나가 바뀌었을 때(터미널에서 사람이 한 일도 여기에 든다), "다시 붙이기"를 눌렀을 때, 서버를 다시 띄웠을 때다(Q7).

**읽기.**

| 경로 | 규칙 |
|---|---|
| `GET /api/inbox` | `status`가 없거나 `open`이면 DB 항목 뒤에 계산 항목을 id 오름차순으로 붙인다. `projectId`가 있으면 그 프로젝트의 것만. `limit`는 DB 항목에만 건다 |
| `GET /api/inbox/counts` | 계산 항목 수를 `open`과 `total`에, `notify`가 `needs_you`인 것을 `needsYou`에 더한다 |
| `GET /api/inbox/:id` | `af:`로 시작하면 계산 항목에서 찾고 없으면 404 `inbox_item_not_found`. DB를 보지 않는다 |
| `GET /api/snapshot` | `inbox`에 같은 방법으로 붙이고 `afInboxVersion`을 싣는다 |

**알림.** 계산 항목이 생기거나 바뀌거나 없어지면 `{"type":"inbox","items":[…],"afInboxVersion":{"serverId","revision"}}`를 보낸다. `items`는 스냅숏의 `inbox`와 같은 방법으로 만든 전체 목록이다. `serverId`는 서버 프로세스가 뜰 때 만든 값이고, `revision`은 계산 조각을 내보낼 때마다(스냅숏 응답 포함) 1씩 는다(E10, E13). 사건 로그에 적지 않는다. 스냅숏의 DB 항목 상한은 지금 500건이고(`snapshot.rs:31`) `ts:ws.ts:345`의 주석은 1,000건이다. 이 차이는 이 설계가 정하지 않는다.

**바꾸는 요청.** 판정은 id가 `af:`로 시작하는가 하나다. 서버는 `af:`로 시작하는 id의 DB 행을 만들지 않는다.

| 경로 | `af:` 항목일 때 |
|---|---|
| `POST /api/inbox/:id/resolve` | 409 `af_inbox_read_only`. 문구에 쓸 조작을 적는다(붙이기 항목이면 `POST /api/af/attach/retry`). DB를 건드리지 않는다 |
| `POST /api/inbox/:id/retry` | 409 `af_inbox_read_only` |
| `POST /api/inbox/dismiss`, `restore` | 그 id는 건너뛰고 응답의 `skippedAfIds`에 적는다. 나머지 id는 지금대로 처리한다 |

거절 코드의 철자는 `af_inbox_read_only`로 한다. 옛 TS 서버는 `af_inbox_readonly`였지만 삭제됐고, 지금 이 문자열을 보는 코드는 GPUI 시험 하나다(E13, E14).

**"다시 붙이기".** `POST /api/af/attach/retry`, 본문 `{"project":"<project id>","card":"<card key>"}`.

- 그 카드의 되풀이 제한(쉬는 시각과 세던 수)과 정체 멈춤을 서버 메모리에서 지우고 루프를 깨운다. 다음 바퀴가 평소 규칙(대상 선택과 게이트)으로 붙인다.
- `af`를 부르지 않는다. 원장, 제어 원장, 서버 DB에 쓰지 않고 `af-calls.jsonl`에 남지 않는다. `AF_HUMAN_SURFACE`와 무관하다.
- 응답 200 `{"ok":true,"cleared":["stalled"]}`. `cleared`는 `"backoff"`, `"stalled"` 가운데 지운 것이고, 지울 것이 없으면 빈 배열이다(두 번 눌러도 오류가 아니다).
- `project`나 `card`가 없으면 400 `invalid_request`. boot-hold면 409 `host_boot_hold`(새 일을 시작하는 조작으로 다룬다, `CONTRACTS.md:1325`). 루프가 없거나 돌지 않으면 409 `attach_loop_not_running`.
- 터미널에는 대응 동작을 두지 않는다. 터미널에서 사람이 `af work`로 붙이면 같은 게이트를 지나고, 그 결과 세 값이 바뀌면 멈춤도 풀린다.

### 3.6 부류와 삭제 조건

**이 계층은 Class B다.**

- 입력이 B 장치 둘(되풀이 제한, 정체 상한)의 메모리뿐이다. `AFDESK_B_OFF=1`이면 두 장치가 꺼져 항목이 0건이고 계층은 아무 일도 하지 않는다.
- 흐름이 한 방향이다. 붙이기 루프의 상태 → 항목. 루프의 붙이기 판단, 게이트, 중단, 조정은 이 계층을 읽지 않는다. 서버 DB, 원장, 사건 로그에 쓰지 않는다.
- 경계는 새 파일 하나(`server:features/af_cli/attach_inbox.rs`: 상태를 항목으로 바꾸는 순수 함수, `af:` 판정, 합치기, revision)와 경로 파일의 호출부다. 파일과 호출부를 지워도 `af-attach-loop-rust.md` §4.2의 T1~T12가 통과해야 한다.
- 409 가드는 `M1.md` §5가 이미 정한 응답을 맞추는 것이다. 가드가 없어도 DB에 행이 생기지는 않는다(E9). 그래서 가드도 같은 경계에 두고 함께 지운다.
- **삭제 조건.** `af` 코어가 워커 기동을 직접 맡아 `attach*.rs`를 지울 때 함께 지운다(`ADR-0002` §2.3과 같은 조건).
- **범위 밖.** `M1.md` C12의 카드에서 계산하는 항목(`NEEDS_YOU`, `BLOCKED`, `READY_TO_MERGE`, `ABORTING`)은 넣지 않는다. 그 항목은 B의 값에 기대지 않으므로, 넣을 때 합치기와 가드의 부류를 다시 정한다.

## 4. 틈 3: 정체 상한의 설정 키

| 결정 | 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|---|
| 이름 | 가. `settings.af.attach.maxStalledTurns` **(추천)** | `ts:settings.ts`의 기존 객체에 한 줄 | `maxFastExits`와 짝이 맞는다. 설정 파일의 자리가 하나다 | 타입 이름 `AfAttachBackoffSettings`가 내용과 조금 어긋난다(이름은 그대로 둔다) |
| | 나. `settings.af.attach.stall.maxTurns` | 새 객체와 타입 | 정체 관련 값을 더 넣을 자리가 있다 | 값 하나에 층이 하나 는다. 더 넣을 값이 지금 없다 |
| 검증 | 가. Rust에 `af.attach` 네 키의 검증과 타입 있는 읽기를 더한다 **(추천)** | `db:settings.rs` | 틀린 값을 `PATCH`에서 거절한다. 틀린 값이 저장되면 웹의 `Snapshot.parse`가 실패할 수 있다(E12, E16. 실행 확인은 `[미확인]`) | 기존 세 키도 함께 검사하게 돼 변경이 조금 넓다 |
| | 나. 읽을 때만 기본값으로 바꾼다 | `db:settings.rs`의 읽기 함수 | 변경이 작다 | 틀린 값이 파일과 스냅숏에 그대로 남는다 |

계약 `[결정]`:

| 키 | 기본 | 범위 | 뜻 |
|---|---|---|---|
| `fastExitThresholdMs` | 10000 | 0 이상의 정수 | 기존 |
| `maxFastExits` | 3 | 0 이상의 정수 | 기존 |
| `backoffMs` | 300000 | 0 이상의 정수 | 기존 |
| `maxStalledTurns` | 5 | 0 이상 100 이하의 정수 | 같은 카드에서 워커가 이만큼 이어서 끝났는데 `(attempt, waiting.kind, card_state)`가 그대로면 붙이기를 멈춘다 |

- **끄기.** 앞의 셋 가운데 하나라도 0이면 되풀이 제한이 꺼진다(E13). `maxStalledTurns`가 0이면 정체 상한이 꺼진다. `AFDESK_B_OFF=1`이면 둘 다 꺼진다. 새 스위치는 없다.
- **상한 100.** 형제 키에는 상한이 없다. Rust 검증이 터무니없는 값을 거를 기준이 필요해 둔 값이고 기본값의 20배다.
- **Rust 검증.** `validate_settings_patch`가 `af`와 `af.attach`가 객체인지, 네 키가 범위 안의 정수인지 본다. 어긋나면 400 `invalid_settings_patch`. 모르는 키는 지금처럼 그대로 둔다.
- **Rust 읽기.** `read_af_attach_settings(&Value)`를 `read_response_style_settings`(`db:settings.rs:35`)와 같은 모양으로 둔다. 손으로 고친 파일에 틀린 값이 있으면 그 키만 기본값으로 본다. 루프는 바퀴마다 이 함수로 읽는다.
- **기본값.** `default_settings_json`에 `af.attach` 네 키를 넣어 `GET /api/settings`와 스냅숏에 실제 쓰는 값이 보이게 한다. GPUI가 기본값을 따로 갖지 않게 하려는 것이다.
- **설정 화면.** 칸을 더하지 않는다. 기존 세 키도 화면이 없다(E16).

## 5. ADR 적용

| ADR | 이 설계에서 지키는 것 |
|---|---|
| `ADR-0001` | 응답 모양을 바꾸는 일과 항목을 만드는 일을 순수 함수로 두고 루프에서 떼어 낸다(단일 책임, 부수 효과). 사유 문자열은 `AttachSkipReason::as_str()` 한 곳에서 온다(중복 배제). 틀린 설정은 `PATCH`에서 거절한다(빠른 실패). 새 주석을 쓰지 않는다. 화면 문구는 `write-for-work`로 검토하고, 버튼과 배지를 넣는 화면은 실측 또는 갤러리 출력을 붙인다 |
| `ADR-0002` | §3.6. A의 코드 경로는 네 설정값과 이 계층을 읽지 않는다. 삭제 조건을 §2.3에 한 문장 더한다(§9.2) |
| `ADR-0008` | "다시 붙이기" 버튼, `attach_stalled` 배지, 카드의 붙이기 사유 줄은 SSOT의 기존 컴포넌트와 토큰만 쓴다(웹 `components/ui/*`, GPUI `theme.rs`·`ui_components.rs`). GPUI에 px, 글꼴, 색의 리터럴을 새로 쓰지 않는다. 문서와 diff에 외부 경쟁 제품명을 쓰지 않는다 |
| `ADR-0023` | 규칙을 문서가 아니라 코드로 강제한다: 409 가드, 설정 검증, 닫힌 열거형, "끄면 실패" 시험. 프로바이더 CLI가 가진 기능을 호스트에 다시 만들지 않는다. 이 계층은 Class B 점검 주기에 `attach*.rs`와 함께 본다 |

중단 절차: `AGENTS.md` 5항에 해당하지 않는다. 새 경로는 프로세스를 끝내거나 신호를 보내지 않고, 붙이기는 `af scope exec` 게이트를 그대로 지난다.

## 6. 닿는 파일

| 패키지 | 파일 | 바꾸는 것 | 틈 |
|---|---|---|---|
| `af-desk-server` | `features/af_cli/attach.rs` | 내부 상태를 `attach` 응답 모양으로 바꾸는 함수, `no_scope` 기록에 project·card, 카드의 멈춤 지우기, 바뀜 알림, 설정 읽기 | 1, 2, 3 |
| | `features/af_cli/attach_plan.rs` | 정체 사유 문자열 `stalled`(A3 코어가 이미 넣었으면 그대로) | 1 |
| | `features/af_cli/attach_inbox.rs` (새 파일) | 항목 만들기, `af:` 판정, 합치기, `afInboxVersion` | 2 |
| | `features/af_cli/cli.rs` | `POST /af/attach/retry` | 2 |
| | `features/read_api/snapshot.rs` | `attach` 넣기(두 곳), `inbox` 합치기, `afInboxVersion` | 1, 2 |
| | `features/read_api/inbox_search.rs` | 목록, 개수, 단건에 합치기 | 2 |
| | `routes_batch1/mod.rs`와 `Batch1Context`를 만드는 세 곳(`server.rs:3014`, `routes_batch2/mod.rs:987`, `features/realtime/sse_streams.rs:405`) | 감독자를 읽는 손잡이 | 1, 2 |
| | `routes_batch3/sessions_inbox_orch.rs` | 409 가드와 `skippedAfIds` | 2 |
| | `boot_hold.rs` | 막는 시작 경로에 `["af","attach","retry"]` | 2 |
| | `event_hub.rs`, `features/realtime/ws_hub.rs` | `inbox` 프레임 방송 | 2 |
| | `tests/af_attach_loop_e2e.rs`, `tests/batch1_reads.rs` | §7의 시험 | 1, 2, 3 |
| `af-desk-db` | `settings.rs` | 검증, `read_af_attach_settings`, 기본값 | 3 |
| `contracts` | `ws.ts` | `AfStateSchema.attach` | 1 |
| | `entities/inbox.ts` | `attach_stalled` | 2 |
| | `api.ts` | `AfAttachRetryRequest`, `AfAttachRetryResponse` | 2 |
| | `settings.ts` | `maxStalledTurns` | 3 |
| | `test/schemas.test.ts`, `test/settings.test.ts`, `test/api.test.ts` | §7의 시험 | 1, 2, 3 |
| `web` | `lib/inbox.ts`, `components/inbox/inbox-entry.tsx`, `components/af/af-inbox-card.tsx`, `lib/i18n/messages/ko-pages.ts`, `en-pages.ts` | `attach_stalled`의 묶음, 문구, "다시 붙이기" 버튼 | 2 |
| | `lib/api/client.ts`, `http-client.ts` | `retryAfAttach` | 2 |
| | `components/af/af-card-list.tsx` | 카드의 붙이기 사유 줄 | 1 |
| `desk-protocol` | `src/types.rs` | `AfState.attach`와 그 타입 | 1 |
| | `src/inbox.rs` | `InboxItemKind::AttachStalled` | 2 |
| | `src/af_ops.rs` | `retry_af_attach` | 2 |
| | `tests/protocol_integration.rs` | 가짜 서버에 새 경로와 새 종류 | 1, 2 |
| `desk-gpui` | `src/inbox_pane.rs`, `src/backend.rs` | 종류의 배지와 필터, 붙이기 항목에서만 "다시 붙이기" | 2 |
| | 카드의 붙이기 사유를 그릴 화면 `[미확인: 어느 파일인지 읽지 않았다]` | 사유 줄 | 1 |
| Android | `core/model/…/AgentFlowEnums.kt`, `data/…/mapper/DeskMappers.kt` | 종류의 문구와 상태 매핑 | 2 |
| iOS | `AgentFlowData/SurfaceDtos.swift`, `AgentFlowDomain/Models/UserFacingCopy.swift` | 같다 | 2 |
| 문서 | `CONTRACTS.md`, `M1.md`, `docs/adr/0002-…md`, `notes/af-attach-loop-rust.md` | §9 | 전부 |

모바일의 "다시 붙이기" 버튼은 넣지 않는다. 문구와 상태 매핑만 맞춘다.

## 7. 시험

수락은 상태를 가진 가짜 `af`와 가짜 프로바이더로 한다(`af-attach-loop-rust.md` §4.1, 비용 0). 유료 호출이 없다.

| # | 시험 | 보는 것 | 끄면 실패하는 장치 |
|---|---|---|---|
| S1 | `af_state_carries_attach` | `no_scope` 거부 뒤 `GET /api/af/state`의 `attach.blocked[0]`에 `project`, `card`, `code == "no_scope"`가 있고 `hostId`, `activeRuns` 같은 camelCase 키가 없다 | `snapshot.rs`의 `attach` 넣기, 응답 모양 변환 |
| S2 | `snapshot_af_attach_matches_state` | 투영 DB가 있을 때 스냅숏의 `af.attach`가 S1과 같다. 없을 때 `af`가 없다 | 스냅숏 쪽 넣기 |
| S3 | `attach_absent_loop_reports_not_started` | boot-hold로 뜬 서버에서 `running == false`, `reason == "not_started"` | 감독자 없음 처리 |
| S4 | `backoff_inbox_item_is_computed` (T13에 더한다) | 빠른 종료 3번 뒤 `GET /api/inbox`, `/inbox/:id`, 스냅숏에 `af:…:attach_failed`가 있고 `inbox_items`의 행 수가 그대로다. `counts.open`이 1 늘었다 | 합치기 |
| S5 | `stalled_inbox_item_is_computed` (T14에 더한다) | 진전 없는 5턴 뒤 `attach_stalled` 항목이 있고 여섯 번째 `scope exec`가 없다. `AFDESK_B_OFF=1`이면 항목이 없고 여섯 번째가 있다 | 정체 상한, 항목 만들기 |
| S6 | `attach_inbox_survives_db_wipe` | 멈춘 채 서버 DB 파일을 지워도 항목이 그대로 보인다 | 메모리 계산(행으로 저장하면 실패) |
| S7 | `attach_retry_clears_stall_without_af` | `POST /api/af/attach/retry` → 200, `cleared == ["stalled"]`. 응답 시점까지 `af-calls.jsonl`의 줄 수가 그대로다. 다음 바퀴에 `scope exec`가 한 번 있고 항목이 없어진다. 한 번 더 누르면 `cleared == []` | 멈춤 지우기 |
| S8 | `stall_clears_on_progress` | 가짜 `af`가 `attempt.n`을 올리면 사람의 조작 없이 다음 바퀴가 붙인다 | 세 값 비교 |
| S9 | `af_inbox_mutations_are_guarded` | `af:` id에 `resolve`와 `retry`가 409 `af_inbox_read_only`. `dismiss`가 그 id를 `skippedAfIds`에 적고 같이 보낸 DB 항목은 처리한다 | 409 가드(끄면 404가 된다) |
| S10 | `attach_retry_blocked_in_boot_hold` | boot-hold에서 409 `host_boot_hold` | `boot_hold.rs`의 목록 |
| S11 | `ws_inbox_frame_on_attach_change` | 멈추는 순간 `type == "inbox"` 프레임이 오고 `items`에 항목과 열린 DB 항목이 함께 있다. 푼 뒤 프레임에는 항목이 없다. 두 프레임의 `serverId`가 같고 `revision`이 늘었다. 스냅숏의 `revision`도 프레임보다 뒤면 더 크다 | 방송, revision |
| S12 | `stall_cap_reads_host_setting` | `maxStalledTurns: 2`면 2턴 뒤 멈춘다. 0이면 6턴째도 붙인다 | 설정 읽기(5로 고정하면 실패) |
| S13 | `settings_patch_validates_af_attach` (퇴역, 상위 대체: `af_attach_loop_e2e.rs`의 `g49_af_attach_fast_exit_threshold_and_max_exits_mutations_change_backoff`, `contract_s12_stall_cap_reads_host_setting`) | `-1`, `1.5`, `"5"`, `101`을 400 `invalid_settings_patch`로 거절하고 `0`과 `100`을 받는다. 기존 세 키의 음수도 거절한다 | 검증 |
| S14 | `af_attach_settings_default_and_recover` (퇴역, 상위 대체: `af_attach_loop_e2e.rs`의 `contract_s12_stall_cap_reads_host_setting`, `g49_af_attach_fast_exit_threshold_and_max_exits_mutations_change_backoff`) | 빈 설정과 틀린 값이 든 파일에서 `read_af_attach_settings`가 `10000, 3, 300000, 5`를 낸다. `GET /api/settings`에 네 키가 있다 | 읽기 함수, 기본값 |
| S15 | 계약 패키지 | `AfStateSchema`가 `attach`를 보존한다(스키마에서 빼면 값이 사라진다). `InboxItemKind`가 `attach_stalled`를 받는다. `Settings.parse({}).af.attach.maxStalledTurns === 5`이고 `-1`, `1.5`, `101`을 거절한다 | 스키마 세 곳 |
| S16 | `desk-protocol` | `AfState`가 `attach.blocked[].code`를 읽는다. `"attach_stalled"`가 `Other`가 아니라 `AttachStalled`다. `retry_af_attach`가 `POST /api/af/attach/retry`에 `project`, `card`를 보낸다 | 타입, 열거형, 호출 |
| S17 | `desk-gpui`, 웹 | `attach_stalled`와 `attach_failed` 항목에만 "다시 붙이기"가 보이고 누르면 새 경로를 부른다. 다른 `af:` 항목에는 없다 | 버튼 조건 |

`AFDESK_B_OFF=1`로 `af-attach-loop-rust.md` §4.2의 T1~T12를 다시 돌려 모두 통과하는 것을 본다.

## 8. 슬라이스 `[제안]`

이슈 하나가 패키지 하나, 브랜치 하나, PR 하나다. 진행 중인 계약 없는 코어를 A3a라 부른다.

| # | 패키지 | 내용 | 수락 명령 | 의존 |
|---|---|---|---|---|
| A3b | `contracts` | `attach` 스키마, `attach_stalled`, `maxStalledTurns`, 다시 붙이기의 요청·응답 타입 | `pnpm --dir app --filter ./packages/contracts test` (S15) | 이 문서의 승인 |
| A3c | `af-desk-db` | 설정 검증, 읽기 함수, 기본값 | `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-db settings` (S13, S14) | 승인 |
| A3d | `af-desk-server` | `attach` 필드, 계산 INBOX, 가드, 다시 붙이기, WS 프레임, 설정 읽기 | `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --test af_attach_loop_e2e contract_` (S1~S12) | A3a, A3b, A3c |
| A3e | `desk-protocol`과 `desk-gpui` | 타입, 호출, 배지와 버튼, 카드의 사유 줄 | `cargo test --manifest-path experiments/desk-gpui/Cargo.toml -p desk-protocol attach_`, `-p desk-gpui --features desk-gpui/test-support attach_` (S16, S17) | A3d의 응답 모양 |
| A3f | `web` | 묶음, 문구, 버튼, 카드의 사유 줄 | `pnpm --dir app --filter ./apps/web test` (S17) | A3b |
| A3g | Android, iOS | 종류의 문구와 상태 매핑 | `mobile/android`와 `mobile/ios`의 매퍼 단위 시험 `[제안: 시험 이름은 그때 정한다]` | 없음(지금도 기본 분기로 받는다, E12) |

**순서 제약.** A3b가 A3d보다 먼저 들어가야 한다. 서버가 `attach_stalled`를 내는데 웹 번들의 열거형이 옛것이면 스냅숏 파싱이 실패한다(E12).

## 9. 문서 변경안 (2026-12-06 적용)

### 9.1 `design/SPEC/CONTRACTS.md` (기준 `88af0aa8e`)

```diff
@@ §7.3 붙이기 루프 (652-656행) @@
 ### 7.3 붙이기 루프
 
 `card_state == "IDLE"`이고 `host`가 이 데스크톱의 호스트 id(§15.3)인 카드에 호스트(서버 또는 러너)가 `af scope exec`로 워커를 붙인다. 거부는 건너뛴다. 대상의 원본은 제어 원장이다(`start.requested.host`, `host.claimed`). 서버 DB에 두지 않는다.
 
+- **되풀이 제한과 정체 상한 (B, `ADR-0002` §2.3).** 값은 호스트 설정 `settings.af.attach`에만 둔다. 게이트, 중단, 조정은 이 값을 읽지 않는다. 세는 값과 멈춤은 서버 메모리에만 있고 서버를 다시 띄우면 다시 센다.
+
+  | 키 | 기본 | 범위 | 뜻 |
+  |---|---|---|---|
+  | `fastExitThresholdMs` | 10000 | 0 이상의 정수 | 이 시간 안에 끝난 워커를 빠른 종료로 센다 |
+  | `maxFastExits` | 3 | 0 이상의 정수 | 같은 카드에서 빠른 종료가 이만큼 이어지면 쉰다 |
+  | `backoffMs` | 300000 | 0 이상의 정수 | 쉬는 시간 |
+  | `maxStalledTurns` | 5 | 0 이상 100 이하의 정수 | 같은 카드에서 워커가 이만큼 이어서 끝났는데 `(attempt, waiting.kind, card_state)`가 그대로면 붙이기를 멈춘다 |
+
+  앞의 셋 가운데 하나라도 0이면 되풀이 제한이, `maxStalledTurns`가 0이면 정체 상한이 꺼진다. `AFDESK_B_OFF=1`이면 둘 다 꺼진다. 서버는 `PATCH /api/settings`에서 범위를 벗어난 값을 400 `invalid_settings_patch`로 거절하고, 저장된 값의 형식이 틀리면 그 키만 기본값으로 본다. 정체로 멈춘 카드는 그 세 값 가운데 하나가 바뀌거나, 사람이 "다시 붙이기"를 누르거나, 서버가 다시 뜨면 풀린다.
+- **붙이기 상태 `attach`.** `GET /api/af/state`와 `GET /api/snapshot`의 `af` 객체에 호스트가 더하는 키다. `af-board/1`의 필드가 아니고 투영 DB에 두지 않는다. 표기는 그 객체의 다른 키처럼 snake_case다. 이 계약을 구현한 서버는 항상 싣는다.
+
+  ```jsonc
+  "attach": { "running": true, "host_id": "…"|null, "reason": null|"…", "active_runs": ["<run>"],
+              "blocked": [ { "project": "…", "card": "…", "run": "…"|null, "code": "…",
+                             "until": "<RFC 3339>"|null, "count": 5|null, "inbox_id": "af:…"|null } ] }
+  ```
+
+  `reason`: `not_started`(이 서버에 루프가 없다), `host_not_normal`, `host_id_unavailable`, `attach_state_unavailable`. `blocked[].code`: `no_scope`, `unsupported`, `needs_interactive_session`, `provider_not_locked`, `backed_off`(되풀이 제한. `until`과 `count`가 있다), `stalled`(정체 상한. `count`가 있다). 클라이언트는 모르는 값을 "붙이지 못함"으로 보인다. WS 전용 프레임은 없다.
+- **"다시 붙이기" (`POST /api/af/attach/retry`).** 본문 `{"project","card"}`. 그 카드의 되풀이 제한과 정체 멈춤을 서버 메모리에서 지우고 루프를 깨운다. 다음 바퀴가 평소 규칙과 게이트로 붙인다. `af`를 부르지 않고 원장, 제어 원장, 서버 DB에 쓰지 않으며 `af-calls.jsonl`에 남지 않는다. 그래서 §7.2 변환표와 §7.5 P1의 조작에 들지 않는다. 응답 200 `{"ok":true,"cleared":[…]}`(`"backoff"`, `"stalled"` 가운데 지운 것. 없으면 빈 배열). `project`나 `card`가 없으면 400 `invalid_request`, boot-hold면 409 `host_boot_hold`, 루프가 없거나 돌지 않으면 409 `attach_loop_not_running`.
+
 ### 7.4 세션 입출력
@@ §20.2 서버 DB 뒤, §21 앞 (1137-1138행) @@
 
+### 20.3 서버 메모리의 계산 INBOX (B)
+
+- af 출처의 INBOX 항목은 서버 DB에 행을 만들지 않고 읽을 때 계산해 합친다(`M1.md` C12). id는 `af:`로 시작하고, 서버는 `af:`로 시작하는 id의 DB 행을 만들지 않는다. Rust 서버가 지금 계산하는 것은 붙이기 루프의 두 종류다. 둘 다 B 장치의 표시이고 `AFDESK_B_OFF=1`이면 0건이다.
+
+  | `kind` | `id` | 보이는 동안 | `notify` | `resolution.af` |
+  |---|---|---|---|---|
+  | `attach_failed` | `af:<project>:<card key>:attach_failed` | 그 카드가 되풀이 제한으로 쉬는 동안 | `failure` | `{project, cardKey, run, exitCode, stderrTail, backoffUntil}` |
+  | `attach_stalled` | `af:<project>:<card key>:attach_stalled` | 그 카드가 정체 상한으로 멈춘 동안 | `needs_you` | `{project, cardKey, run, attempt, waitingKind, cardState, turns}` |
+
+  둘 다 `status: "open"`, `priority: "high"`이고, 가장 최근 board에서 그 카드가 `IDLE`, 같은 run, 호스트가 자기일 때만 보인다. `stderrTail`은 `af-redact`를 지난 로그의 끝 2,000자 이하다.
+- **읽기.** `GET /api/inbox`(`status`가 없거나 `open`일 때. `projectId`가 있으면 그 프로젝트의 것만), `GET /api/inbox/counts`, `GET /api/inbox/:id`, `GET /api/snapshot`의 `inbox`에 합친다. DB 항목 뒤에 계산 항목을 id 오름차순으로 붙인다.
+- **알림.** 계산 항목이 생기거나 바뀌거나 없어지면 WS로 `{"type":"inbox","items":[…],"afInboxVersion":{"serverId","revision"}}`를 보낸다. `items`는 스냅숏의 `inbox`와 같은 전체 목록이다. `serverId`는 서버 프로세스가 뜰 때 만든 값이고 `revision`은 계산 조각을 내보낼 때마다(스냅숏 응답 포함) 1씩 는다. 사건 로그에 적지 않는다.
+- **바꾸는 요청.** id가 `af:`로 시작하면 `POST /api/inbox/:id/resolve`와 `retry`는 409 `af_inbox_read_only`이고 문구에 쓸 조작을 적는다(붙이기 항목은 §7.3의 "다시 붙이기"). `POST /api/inbox/dismiss`와 `restore`는 그 id를 건너뛰고 응답의 `skippedAfIds`에 적는다.
+- 이 계층을 지워도, 서버 DB를 지워도, 서버를 다시 띄워도 원장과 board는 같다. 서버를 다시 띄우면 계산 항목은 없어지고 루프가 다시 센다.
+
 ## 21. 등급 C·D의 계약 (M4)
@@ 변경 기록 (1429-1431행) @@
 ## 변경 기록
 
+### 2026-12-06, 설계 결정 (붙이기 상태 필드, 계산 INBOX, 정체 상한 설정, A3)
+
+| # | 무엇을 | 왜 | 닿는 패키지 |
+|---|---|---|---|
+| 1 | `§7.3`에 되풀이 제한과 정체 상한의 설정 키 넷(`settings.af.attach`, `maxStalledTurns` 추가), 끄는 조건, Rust의 검증을 적었다 | D6(정체 상한, 호스트 설정)의 키와 범위가 계약에 없었고 Rust는 `af.attach`를 검사하지 않았다(`SPEC/notes/af-attach-a3-contracts.md` §4) | `af-desk-db`, `af-desk-server`, `app/packages/contracts` |
+| 2 | `§7.3`에 `GET /api/af/state`와 스냅숏 `af`의 `attach` 키(snake_case, `blocked[]`)를 더했다 | 왜 붙지 않는지를 화면이 읽을 필드가 없었다. 내부 구조체는 표기가 달라 그대로 실을 수 없었다(같은 문서 §2) | `af-desk-server`, `app/packages/contracts`, `desk-protocol` |
+| 3 | `§20.3`을 더했다: 계산 INBOX의 두 종류(`attach_failed`, 새 `attach_stalled`), 읽기 경로의 합치기, WS `inbox` 프레임과 `afInboxVersion`, `af:` 항목에 대한 409 `af_inbox_read_only`와 `skippedAfIds`. `§7.3`에 `af`를 부르지 않는 "다시 붙이기" 경로를 더하고 P1의 조작이 아님을 적었다 | `M1.md` C11·C12가 정한 계산 항목을 Rust 서버가 낼 길이 없었고, 정체를 사람이 푸는 경로가 없었다(같은 문서 §3). 중단 절차는 바꾸지 않았다 | `af-desk-server`, `app/packages/contracts`, `app/apps/web`, `desk-protocol`, `desk-gpui`, `mobile` |
+
 ### 2026-12-05, 설계 결정 (Desk 서버 기능 표지, U1, ADR-0027)
```

### 9.2 함께 고칠 문서

| 파일 | 자리 | 바꿀 글 |
|---|---|---|
| `design/SPEC/M1.md` | `:301` | "숫자 셋은 호스트 설정이다"를 "숫자 넷(정체 상한 포함, 계약 §7.3)은 호스트 설정이다"로. 같은 문단에 `attach_stalled`와 계약 §20.3을 가리키는 한 줄 |
| | `:364-365` | 409의 코드가 `af_inbox_read_only`임을 적는다 |
| `docs/adr/0002-deletable-harness-working-bots-and-rust-core.md` | `:40` 끝 | "`attach_inbox.rs`의 계산 INBOX 계층과 `af:` 가드도 같은 경계의 Class B이며 `attach*.rs`와 함께 지운다." |
| `design/SPEC/notes/af-attach-loop-rust.md` | `:218` | A3 행에 이 문서와 A3a~A3g를 가리키는 줄 |

## 10. 사람이 정할 것

각각 하려던 것, 막는 것, 길을 적는다. 여덟 건 모두 2026-12-06에 정해졌고, 결정은 각 항목 아래에 적었다.

**Q1. `attach`의 모양과 스냅숏.** 하려던 것: 화면이 붙지 않는 사유를 읽는다. 막는 것: 계약에 필드가 없고(E2) 내부 구조체의 표기가 다르다(E3). 길: (가) §2.2 그대로(추천). 투영 DB가 없는 호스트의 스냅숏에는 `af`가 없는 지금 동작을 둔다. (나) 스냅숏이 `af`를 항상 싣게 바꾼다. `snapshot.af`가 있는지로 가르는 클라이언트 분기에 영향이 간다 `[미확인: 분기 전수]`.

결정: (가) — 2026-12-06 사용자 승인.

**Q2. 새 종류 `attach_stalled`.** 막는 것: 열거형에 없다(E12). 길: (가) 새 종류(추천, 클라이언트 넷을 함께 고친다). (나) `attach_failed`에 원인 필드를 더한다(서버만 고친다. 화면이 타입 없는 필드로 가른다).

결정: (가) — 2026-12-06 사용자 승인.

**Q3. "다시 붙이기"가 `af`를 부르지 않는 화면 조작이 된다.** 막는 것: `CONTRACTS.md:668`의 P1은 화면의 모든 조작이 `af` 호출 하나라고 적는다. 정체는 서버 메모리에만 있어 대응하는 `af` 동사가 없다. 길: (가) `POST /api/af/attach/retry`를 두고 P1의 조작이 아님을 계약에 적는다(추천, §9.1). (나) `POST /api/inbox/:id/resolve`에 붙이기 항목만 예외를 둔다. (다) 사람의 조작을 두지 않고 진전이 관측되거나 서버가 다시 뜰 때만 풀린다(D6의 "사람이 푼다"와 다르다).

결정: (가) — 2026-12-06 사용자 승인.

**Q4. "다시 붙이기"가 되풀이 제한(쉬는 5분)도 푸는가.** `af-attach-loop-rust.md:103-104`는 정체만 사람이 푼다고 적는다. 길: (가) 둘 다 푼다(추천. 로그인을 고친 사람이 5분을 기다리지 않는다. 버튼 하나로 두 항목을 다룬다). (나) 정체만 푼다.

결정: (가) — 2026-12-06 사용자 승인.

**Q5. 거절 코드의 철자.** 길: (가) `af_inbox_read_only`(추천. 지금 이 문자열을 보는 코드는 GPUI 시험뿐이라 고칠 곳이 없다, E14). (나) 옛 TS 서버의 `af_inbox_readonly`(GPUI 시험의 가짜 서버와 단언을 고친다).

결정: (가) — 2026-12-06 사용자 승인.

**Q6. WS `inbox` 프레임을 이번에 넣는가.** 길: (가) 넣는다(추천, §3.4). (나) HTTP만 먼저 내고 프레임은 뒤 슬라이스로 미룬다. 멈춘 카드가 화면에 늦게 뜬다.

결정: (가) — 2026-12-06 사용자 승인.

**Q7. 정체가 진전 관측으로 저절로 풀리는가.** 계약 문구는 "세 값 가운데 하나가 바뀌면 풀린다"로 적었다. 구현 중인 A3a가 멈춘 카드의 board를 계속 비교하는지는 `[미확인]`이다. 길: (가) 풀린다(추천. 터미널에서 한 일이 앱에 그대로 반영된다). (나) 사람의 조작과 재기동으로만 풀린다. A3a와 다르면 A3d에서 맞춘다.

결정: (가) — 2026-12-06 사용자 승인.

**Q8. 범위.** (1) `maxStalledTurns`의 범위 0~100과 "0이면 끔", 그리고 기존 세 키까지 Rust에서 검증하는 것을 승인하는가. (2) 이미 어긋나 있는 `dismiss`·`restore`·`counts`의 응답 모양(E18)은 이 슬라이스에 넣지 않고 별도 이슈로 둔다(추천). `skippedAfIds`만 지금 응답에 더한다.

결정: (1) 승인, (2) 별도 이슈 — 2026-12-06 사용자 승인. 이 슬라이스에는 `skippedAfIds`만 더한다.
