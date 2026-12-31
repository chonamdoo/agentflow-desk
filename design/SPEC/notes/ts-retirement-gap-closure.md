<!--
date: 2026-12-05
author: claude-fable-5-2 (설계 전용. 코드, 빌드, git 상태를 바꾸지 않았다. af 실행·모델·네트워크·gh 호출 없음. 로그인 파일을 읽지 않았다)
baselines: agentflow-desk HEAD 2dc8c42f4, 옛 TS는 bf7a25fde (`git show bf7a25fde:app/apps/server/src/...`)
method: 소스 읽기뿐이다. 실행해서 확인한 것은 없다. 근거 줄은 읽기 전용 탐색 에이전트 4개가 모았고, 안전에 걸리는 줄은 작성자가 다시 열었다(§1 머리말)
-->

# TS 서버 은퇴 뒤 남은 틈 닫기 설계 (가짜 성공 0건, 기능 표지 계약, 슬라이스)

- 표기: 표시가 없는 사실은 파일을 열어 확인한 것이다. `[제안]`은 이 문서가 새로 정하는 것, `[미확인]`은 확인하지 못한 것이다(§6에 확인 방법).
- 접두: `server:` = `server-rs/crates/af-desk-server/src/`, `BP` = `server:routes_batch3/bots_platform.rs`, `db:` = `server-rs/crates/af-desk-db/src/`, `web:` = `app/apps/web/src/`, `gpui:` = `experiments/desk-gpui/crates/`, `ios:`·`android:` = `mobile/ios`·`mobile/android` 아래의 그 이름 파일, `ts:` = `bf7a25fde:app/apps/server/src/`.
- 처분: **(a)** Rust로 구현, **(b)** 서버가 "지금은 안 됨"을 알리고 클라이언트가 그대로 보인다, **(c)** 죽은 코드를 지운다.

## 0. 결론

1. **가짜 성공은 한 장치로 한 번에 막는다.** 라우팅 직전에 기능 표지 표를 보는 관문을 두고, 표에 "없음"으로 적힌 경로는 일을 하지 않고 `capability_unavailable`로 거절한다(K0a). 표는 `GET /api/snapshot`에도 실려 네 클라이언트가 진입점을 숨기거나 사유를 보인다. 코드 `capability_unavailable`과 snapshot의 `features` 필드는 이미 있다(§2.1). 새로 만드는 것은 표와 관문뿐이다.
2. **표지로 풀 수 없는 안전 결함이 넷이다.** 로그인 라우트 삭제(F1), 모바일 세션의 검증 없는 E-STOP 해제(F2), 화면이 고정한 중단 대상이 서버에서 사라지는 것(F3), 지워지지 않는 생체 키(F1). K0a와 파일이 겹치지 않아 동시에 시작한다.
3. **감사에 없던 결함을 찾았다.** `POST /api/af/abort`가 `request_id`를 읽지 않아 대상 없는 `af abort`가 나간다(§1.1 S5). `claim`·`gc` 조작도 없다. 가짜 응답 경로가 감사 목록 밖에 20개 넘게 더 있다(§1.4).
4. **컴퓨터 제어는 지금 아무도 쓰지 못한다.** 봇은 MCP 토큰 범위에 막히고, 클라이언트는 `computer/action`을 부르지 않는다. 도우미는 GPUI 앱 묶음에 들어 있지만 실제 실행 파일을 돌리는 시험이 없다(§1.3).
5. **1차 출하의 처분은 대부분 (b)다.** 브라우저 자동화, 음성, 채널 송수신, 템플릿·팩, 푸시는 옛 구현이 Rust에 없는 실행 환경(브라우저 엔진, 음성 엔진, 외부 자격)에 기대므로 표지로 정직하게 닫고, 옮길지는 사람이 정한다(§5 U9).
6. **사람이 정할 것이 11건이다(§5).** `CONTRACTS.md`를 고치는 것은 U1(표지 계약), U3(E-STOP 해제), U6(브라우저·Opaque Fill의 신뢰 경계. 옮기기로 할 때만)이고, U5는 `M1.md`의 변환표를 고친다. U4는 추천안이면 계약 변경이 없다.
7. 붙이기 루프와 공장 루프는 다시 설계하지 않는다. `af-attach-loop-rust.md`(A1~A6)와 `design/SPEC/notes/dark-factory-rust-loop.md`(S1~S13)를 그대로 가리킨다.

## 1. 틈과 처분

작성자가 다시 연 줄: `server:routes_batch2/network_mobile_config.rs:273-280`, `:1141-1155`, `:2817-2824`, `server:auth.rs:27`, `:39-44`, `:533-543`, `:920-953`, `server:routes_batch2/automations_github_qa.rs:1003-1010`, `:1320-1335`, `server:features/af_cli/cli.rs:270-290`, `:600-640`, `:765-840`, `BP:2197-2242`, `:2519-2533`, `:4827-4835`, `server:routes_batch3/channels_connectors.rs:143-153`, `:220-240`, `:399-433`, `server:features/realtime/ws_hub.rs:245-300`, `server:features/realtime/mcp_endpoint.rs:424-430`, `:1288`, `server:computer_use/takeover.rs:26-43`, `server:features/read_api/snapshot.rs:115-117`, `web:components/af/af-request-banner-state.ts:61-86`, `gpui:desk-protocol/src/af_ops.rs:1843-1880`, `design/SPEC/M1.md:318`, `:328-343`, `:358`, `server-rs/Cargo.lock`의 암호 크레이트 이름. 나머지 줄 번호는 탐색 에이전트의 보고다. 구현자는 착수할 때 그 줄을 다시 연다.

핸들러가 없는 경로는 `server:server.rs:3061` → `server:proxy.rs:952`의 404 `not_found`로 끝난다. 오류 봉투는 `{"error":{"code","message"}}`뿐이다(`server:routes_wave0.rs:53-61`, `:437`).

### 1.1 안전과 가짜 성공 (먼저 닫는다)

| # | 틈 | 서버 (근거) | 사용자가 보는 것 (근거) | 처분 | 슬라이스 |
|---|---|---|---|---|---|
| S1 | 로그인 | `POST /api/auth/sign-in`이 검사 없이 `{ok:true}`. 쿠키를 주지 않는다(`network_mobile_config.rs:273-280`). 인증 면제는 Local 진입뿐(`auth.rs:39-44`, `:533-543`). 옛 TS는 비밀번호·잠금·세션 쿠키(`ts:routes/network.ts:476-532`). 비밀번호 방식 원격 접속은 계약이 꺼 둔 기능이다(`CONTRACTS.md:665`) | 웹만 부른다(`web:lib/api/network-api.ts:85-104`, `web:components/shell/sign-in.tsx:38`). `sign_in_required`가 오면 비밀번호 화면이 뜨고, 무엇을 넣어도 "성공" 뒤 새로 고친다 | **(c)** 라우트와 비밀번호 화면 삭제 | F1, C1 |
| S2 | PR 병합 | `POST /prs/*/merge`가 병합 없이 `{ok:true}`(`automations_github_qa.rs:1328-1335`). 옛 TS는 af의 PR이면 409 `af_pr_merge_required`, 아니면 GitHub API로 병합(`ts:services/github/github-service.ts:288-312`) | GPUI는 **"PR #n 병합 요청됨"**(`gpui:desk-gpui/src/workbench_git_pane.rs:1265-1280`). 웹은 응답 모양이 달라 "Couldn't merge"(`web:…/pr-details.tsx:52`) | 지금 **(b)**, af의 PR은 뒤에 **(a)** `af merge` 경유. 그 밖의 PR 병합은 **(c)** | K0a, P6 |
| S3 | 행동 티켓 | `POST /bots/tickets/issue`·`dispatch`가 `{ok:true}`(`BP:2519-2533`). `GET·POST /channels/tickets`도 `{ok:true,tickets:[]}`(`channels_connectors.rs:143-153`). 옛 TS는 발급·소비·생체 확인(`ts:routes/bots.ts:6018-7243`). 표 `action_tickets` 등은 마이그레이션에 있고 Rust는 쓰지 않는다 | 웹의 제어 넘기기·답하기는 200을 성공으로 본다(`web:components/bots/bots-api.ts:1189`, `:1219`). GPUI는 "티켓 발급 요청이 서버에 반영되었습니다"(`gpui:desk-gpui/src/channels_ops_view.rs:872-893`). 발급은 웹·iOS·Android에서 실패로 보인다 | 지금 **(b)**, 뒤에 **(a)** | K0a, P8 |
| S4 | E-STOP 해제와 생체 확인 | challenge는 저장하지 않는 UUID다(`BP:2227-2235`). `POST /bots/estop`은 `active:false`만 보고 푼다(`BP:2205-2226`). `mobile:standard` 세션도 이 경로에 닿는다(`auth.rs:920-953`). 규범은 모바일의 E-STOP 해제에 생체 인증을 요구하고(`P4-BOT-PLATFORM.md:148`) 판정 불가는 닫는다(`:38`). `DELETE /mobile/biometric-key`는 지우지 않고 `{ok:true}`(`network_mobile_config.rs:2817-2824`) | 앱 화면에서는 필드 이름이 달라 실패로 보이지만(`ios:Dtos.swift:279-281`), 라우트는 모바일 세션의 맨 요청을 받는다 | 해제 차단은 즉시 **(a)**, 검증은 **(a)** | F2, F1, P2 |
| S5 | 중단 대상 | `abort-run`이 없어 400 `unknown_af_op`(`cli.rs:277-284`, `:781-782`). **`abort`는 본문의 `request_id`를 읽지 않아 `af abort`만 나간다**(`cli.rs:785-800`). `card`는 `--card`로 붙는다(변환표는 `--origin card:<card>`, `M1.md:332`). `claim`·`gc`·`close`도 없다(`M1.md:337-341`). 옛 TS는 `--run`, `--request`, `--origin`(`ts:af/routes-table.ts:435-456`) | 웹 취소 버튼은 "조작 실패"(`web:components/af/af-card-list.tsx:333`), GPUI는 "접수 여부 미확인"(`af_ops.rs:718-719`). genesis 전 취소는 고정한 대상이 빠진 채 나간다(`af-request-banner-state.ts:76-85`, `af_ops.rs:1862-1877`). 웹은 `claim`·`gc`도 부른다(`web:components/af/af-card-row.tsx:541`, `:563`) | **(a)** | F3 |
| S6 | 팩 설치 | `packs/preview`·`install-approvals`·`commit`이 `{ok:true}`(`BP:2519-2533`). 승인 확정 라우트는 없다. 설치 불변식(L0, `scriptsInert`)은 계약에 있다(`CONTRACTS.md:1229`) | 웹은 "Install approval ID missing"(`bots-api.ts:1382`), 미리보기는 200을 그대로 믿는다(`:1324`) | **(b)** | K0a |
| S7 | 백업 복원 | `POST /bots/backups/restore`가 `{ok:true}`(`BP:2519`). 부르는 클라이언트는 없다 | — | **(b)**, 계약(`CONTRACTS.md:1254-1263`)대로의 복원은 **(a)** | K0a, P10 |

### 1.2 영역별: 없는 라우트와 스텁

| # | 틈 | 서버 (근거) | 사용자가 보는 것 (근거) | 처분 | 슬라이스 |
|---|---|---|---|---|---|
| G1 | 세션 명령 목록 | `GET /sessions/:id/commands` 없음(`server:features/read_api/sessions.rs:63-233`). 프로젝트용은 있다(`…/projects.rs:142`) | 웹 작성기의 `/` 메뉴가 말없이 빈다(`web:…/use-suggestions.ts:43`) | **(a)** 작음 | P1 |
| G2 | 곁대화·리뷰·넘기기·승격 | 501, 코드가 넷으로 갈라져 있다(`server:routes_batch3/sessions_inbox_orch.rs:81-100`, `:703-706`). 옛 TS 약 2,100줄 | 웹만. 진입점이 보이고 누르면 토스트(`web:…/composer.tsx:336`, `session-actions.ts:52`, `:352`, `promote-everyday.tsx:32`) | **(b)**, 코드 통일 | K0a, C1 |
| G3 | WS `watch_session` | 서버는 `ping`·`subscribe`·`snapshot`만 본다(`ws_hub.rs:268-300`). 모든 사건을 모두에게 보낸다. 옛 TS는 `transcript` 메시지를 보냈다(`ts:realtime/hub.ts:141-145`, `:277-317`) | 웹만 보낸다(`web:…/realtime-socket.ts:85-128`). `transcript`를 기다리는 곳이 있다(`web:…/queries.ts:324-340`) | 확인 뒤 **(c)** 또는 **(a)** (§6 V4) | C1 |
| G4 | 작업대 브라우저 | `open`·`navigate`는 본문을 메모리에 두고 `{ok:true}`, `tabs`는 `[]`, 나머지 일곱은 404, `/ws/browser`는 엔진 없는 중계(`server:routes_batch3/studios_workbench_factory.rs:28-35`, `:766-821`, `ws_hub.rs:564-609`). 옛 TS는 브라우저 엔진을 러너나 데스크톱에서 띄웠다 | 웹만(`web:lib/api/http-features.ts:73-97`, 패널 `right-panel.tsx:167`). 토스트 오류 | **(b)**. 뒤에 `server:qa_browser`(CDP, 5,426줄) 위로 옮길지는 U9 | K0a, C1 |
| G5 | 음성 | `/stt`·`/tts`·로컬 모델 받기/지우기 없음. `/voice/voices`는 빈 목록, `/voice/local`은 모양이 다름, `speech-summary`는 `{ok:true,summary:""}`(`studios_workbench_factory.rs:47-54`, `:823-843`). 옛 TS는 클라우드 음성 API와 로컬 음성 인식 애드온 | 웹 받아쓰기·읽어 주기는 토스트 오류. GPUI는 목록만 읽는다(`gpui:desk-protocol/src/settings_ext.rs:1568`) | **(b)**. 엔진 선택은 U9 | K0a, C1, C2 |
| G6 | 봇 워크플로 정의 | `/:id/workflows`는 **실행 기록**을 낸다(`BP:4434-4453`). 정의의 GET·PATCH·DELETE·run은 없다. 표 `workflow_definitions`는 마이그레이션에 없다(옛 TS가 실행 중에 만들었다) | 웹 빌더(`web:components/bots/bot-templates-api.ts:551-649`), GPUI(`gpui:desk-protocol/src/workflows.rs:390-466`), Android 조회. 목록 오류는 빈 목록으로 삼킨다 | **(b)**. 옮길지 지울지는 U9 | K0a, C1, C2, C4 |
| G7 | 워크트리 cockpit·walkthrough | cockpit 없음, walkthrough는 `{completed:false,steps:[]}`(`BP:4488-4494`) | 웹만 cockpit을 부르고 실패를 `null`로 삼켜 아무것도 안 보인다(`bots-api.ts:736`) | **(c)** 호출과 빈 응답 삭제 | F2, C1, C2 |
| G8 | 템플릿·팩·가져오기·초안 | `templates`·`role-packs`는 빈 목록(`BP:2236-2242`), `packs`는 404 `bot_not_found`, 미리보기 셋은 요청을 되돌려 준다(`BP:2252-2268`), `draft`는 `{ok:true}`. 옛 카탈로그 파일은 HEAD에 없다 | 웹 갤러리 전체가 숨는다(`web:…/bot-pack-gallery.tsx:132`). 초안은 실패를 잡아 대체 초안과 성공처럼 읽히는 안내를 넣는다(`web:…/bot-create-modal.tsx:245`). GPUI·Android는 빈 상태 문구 | **(b)**. 카탈로그를 다시 만들지는 U9 | K0a, C1, C2, C4 |
| G9 | 전체 보관함 | `GET /bots/library`가 빈 목록(`BP:2314-2320`). 봇별 보관함은 실제다(`BP:4461-4485`) | 웹만(`bots-api.ts:675`) | **(a)** 작음 | P4 |
| G10 | 호출부 없는 봇 스텁 | `workspace/scan`, `media-slots`(POST·GET), `delegation/capabilities`(고정 목록, `BP:2197-2204`) | 부르는 클라이언트 없음 | **(c)** | F2 |
| G11 | 채널·커넥터 | 커넥터의 `test`·`oauth/*`·`sync`·`send-*`, 채널의 `send`·`test`·`webhook`, `/webhooks/*`, `inbound`가 전부 `{ok:true}`(`channels_connectors.rs:20-28`, `:143-153`, `:220-240`, `:399-433`). 저장·바인딩은 실제다. 옛 어댑터는 약 5,000줄 | GPUI는 **"연결 확인 성공"**, "동기화 완료 · 새 항목 0건"(`gpui:desk-gpui/src/backend.rs:4481-4508`). 웹은 "새 메시지 undefined건"(`web:…/email-social-cards.tsx:93-94`) | **(b)**. 어느 서비스를 옮길지는 U9 | K0a, C1, C2 |
| G12 | GitHub 읽기 | 연결은 고정 `false`, 동기화는 `{ok:true}`, `GET /prs/*`는 상세까지 `{diff:""}`, 세션 GitHub는 빈 값, 이슈 상세는 404(`automations_github_qa.rs:1253-1343`). Rust에 GitHub 클라이언트가 없다(`server:setup_status.rs:319`만) | GPUI는 "동기화 완료"(`workbench_git_pane.rs:594-595`). 웹은 "Sync failed" | 지금 **(b)**, 뒤에 **(a)** 공장 설계의 `gh` 포트 위에 | K0a, P5 |
| G13 | 이슈 triage | 없음. 화면 호출부도 없다(`web:lib/api/http-orchestration.ts:74-75`의 래퍼뿐) | — | **(c)** | C1 |
| G14 | 공장 | `set-type`, 후속 이슈 등록·무시, 표본 점검 이슈 등록 없음(`server:factory/mod.rs:755`). tick·scout는 `executed:false`를 낸다(`db:factory.rs:334-360`) | 웹만. 오류 토스트 | 공장 설계 S1·S11·3차를 따른다. 그때까지 **(b)** | K0a |
| G15 | 릴리스 QA 요약 | 실행기가 `UnwiredModelExecutor` 하나다(`BP:2753`, `:3362`, `server:routes_batch3/qa_summary_turn.rs:68-76`) | 대화에 "미확정 — QA 조회를 수행할 수 없어요 (capability_unavailable)"가 저장된다(`server-rs/crates/af-skill-bundle/src/qa_summary.rs:614-616`). 거짓은 아니지만 내부 코드가 본문에 나온다 | **(a)** | P7 |
| G16 | 업데이트 설치 | `install`·`restart`·`rollback`이 `{ok:true}`(`server:routes_batch2/providers_secrets.rs:676-687`). 자체 업데이트는 계약이 꺼 둔 기능이다(`M1.md:318`) | GPUI는 "업데이트 설치를 요청했습니다."(`settings_ext.rs:1487`) | **(c)** | K0a, C1, C2 |
| G17 | 원격 이미지 | 허가 발급은 되고 가져오기는 늘 502(`automations_github_qa.rs:641-670`, `:2161-2168`) | 웹 이미지가 실패 상태 | **(a)** 작음 | P3 |
| G18 | 훅·스킬 쓰기 | 501 `read_only_config`(`network_mobile_config.rs:1141-1155`). ADR-0023이 읽기 전용을 영구 코어로 적었다(§2.1 2축) | 웹에 쓰기 화면이 남아 토스트 오류(`web:…/hook-dialog.tsx:170`, `2dc8c42f4`의 `skill-switches.tsx`에서 `client.agentConfig.switchSkill` 호출) | **(c)** 웹 쓰기 화면 삭제 | C1 |
| G19 | 푸시 토큰 | `{ok:true}`(`network_mobile_config.rs:299-306`). 옛 TS는 푸시 서비스 둘에 직접 보냈다 | iOS는 디코드 실패, Android는 "푸시 토큰 등록 실패 (HTTP 200)" | **(b)**. 구조는 U10 | K0a, C3, C4 |
| G20 | iOS 사건 목록 | iOS만 `/api/af/incidents/`를 부른다(`ios:SurfaceRepository.swift:78`). 서버는 슬래시 없는 경로만 맞춘다(`cli.rs:182`) | "장애 접수" 화면이 불러오기 실패 `[미확인: 실행하지 않음]` | **(a)** 클라이언트 경로 수정 | C3 |
| G21 | GPUI 자동화 켜기 | `PATCH /automations/:id/enabled`를 부르는 함수에 호출부가 없다(`gpui:desk-protocol/src/automations.rs:62-79`) | — | **(c)** | C2 |

### 1.3 컴퓨터 제어 (감사 B)

| # | 틈 | 근거 | 처분 | 슬라이스 |
|---|---|---|---|---|
| B1 | 봇이 도구에 닿지 못한다 | 운영 코드가 만드는 MCP 토큰은 `session_work_items`뿐이고(`server:work_items.rs:165`) 그 범위는 목록과 호출에서 다른 도구를 뺀다(`mcp_endpoint.rs:424-430`, `:1288`). `--disable computer_use`는 프로바이더 CLI 자체 기능을 끄는 것이라 별개다(`server:providers/codex.rs:49`) | **(a)**, 영구 코어 변경이라 U7 뒤 | P9b |
| B2 | 클라이언트도 실행을 부르지 않는다 | `computer/action`을 부르는 클라이언트가 없다. GPUI는 상태·권한·넘겨받기·정지만(`gpui:desk-protocol/src/computer.rs:300-324`), 웹은 `computer/stream`만 부른다(`bots-api.ts:1451`) | B1과 같이 | P9b |
| B3 | 실제 도우미를 돌린 시험이 없다 | 시험은 가짜 Python 도우미를 쓴다(`server:computer_use/mod.rs:1470-1480`). 도우미는 GPUI 앱 묶음에 들어간다(`experiments/desk-gpui/scripts/bundle-macos-app.sh:154-175`) | **(a)** | P9a |
| B4 | `launch_app` MCP 도구 없음 | 프로토콜과 HTTP에는 있다(`server:computer_use/protocol.rs:18`, `mod.rs:641`). MCP 목록에는 없다(`mcp_endpoint.rs:71-202`, `:699-711`) | **(a)** | P9b |
| B5 | 상태 이름 불일치 | 서버는 `idle`·`bot_control`·`waiting_approval`·`user_takeover`·`estopped`(`takeover.rs:26-43`). 웹은 `idle`·`bot_control`·`wall_wait`·`human_control`만 알고(`web:components/bots/bot-workspace.tsx:584-591`) `human_control`일 때만 화면을 가린다(`web:routes/bots.tsx:1229-1239`). GPUI는 서버와 맞는다 | **(a)** 웹을 서버에 맞춘다 | C1 |
| B6 | 봇 브라우저, 벽, 넘겨받기, Opaque Fill, 가린 스크린샷 | Rust에 없다. `bot.browser.*` 사건을 내지 않고, 스크린샷 라우트가 없고, `browser/wall/resolve`는 `{ok:true}`(`BP:4827-4858`). `browser_ops`는 허용 문자열일 뿐이다(`db:write_bots.rs:2061`). 네 클라이언트에 벽 카드가 남아 있다(`web:…/bot-browser-card.tsx:531`, `gpui:desk-gpui/src/bots_pane.rs:14794`, `ios:BotBrowserCardView.swift:83`, `android:BotBrowserCard.kt:115`). 규범은 벽 사다리와 Opaque Fill을 요구하고 신뢰 경계를 Electron Main으로 적었다(`P4-BOT-PLATFORM.md:121`, `:124`, `CONTRACTS.md:1276`) | **(b)**. 옮기려면 계약부터(U6) | K0a, F2, C1~C4 |
| B7 | 도우미 상태를 GPUI만 안다 | `GET /api/computer/status`(`protocol.rs:132-141`)를 웹·iOS·Android는 읽지 않는다 | **(a)** 표지의 사유로 싣는다 | K0a |

### 1.4 감사에 없던 가짜 응답 (기본 처분: K0a에서 거절, (a)/(c)는 호출부 확인 뒤)

| 파일 | 경로와 응답 (줄) | 이름이 나오는 클라이언트 파일 수 |
|---|---|---|
| `automations_github_qa.rs` | `POST /images/test` `{ok:true}`(632-640), `automations/import*`·`reload` `{ok:true}`(1031-1045), `projects/:id/automations/starter`(1100-1107), `automations/templates`·`upcoming` `[]`(963-990), `automations/power-gate` `{allowed:true}`(1003-1010), triage 보고가 `ready`가 아니면 쓰지 않고 `recorded`(744-750) | images/test 웹1·GPUI1, import 웹2·GPUI1, templates 웹2, upcoming 웹1·GPUI1, 나머지 0 |
| `network_mobile_config.rs` | `agent-config/diff`(864-869), `mcp-marketplace/preview*` `{ok:true,tools:[]}`(2044-2054) | 각 웹1·GPUI1 |
| `providers_secrets.rs` | `setup/claude-sdk` `{installed:true}`와 설치 `{ok:true}`(536-552), `providers/:id/history` 빈 목록과 `hide` `{ok:true,hidden:0}`(474-489) | claude-sdk 웹2, history 웹1 |
| `studios_workbench_factory.rs` | `sessions/:id/checkpoints` `[]`와 **`sessions/:id/restore` `{ok:true}`**(1235-1250), `studios/backup/verify`·`bot/command` `{ok:true}`(426-433) | checkpoints 웹3·GPUI2, restore 웹2, 나머지 0 |
| `bots_platform.rs` | `onboarding/first-chat/accept`·`mcp-connectors`가 봇 존재만 보고 `{ok:true}`(5174-5187) | 각 웹1 |
| `channels_connectors.rs` | 모르는 id의 `pairings/confirm`에 `{ok:true}`(136-141). 페어링은 메모리에만 있다(`server:routes_batch3/mod.rs:47`) | — |

메모리에만 두고 성공을 돌려주는 것(재기동하면 사라진다): 페어링, 백업 목록(`BP:2429-2442`), genui 블록(`BP:4497-4542`). F5에서 영속화하거나 표지로 닫는다.

### 1.5 감사 내용 정정

- `GET /connectors/:id`는 옛 TS에도 없었고 부르는 클라이언트가 없다. 틈이 아니다.
- 로그인은 쿠키를 주지 않으므로 인증 우회가 아니라 가짜 성공이다. 면제도 Local 진입에 한한다.
- 푸시 토큰은 앱에서 실패로 보인다(조용한 무동작이 아니다).
- 컴퓨터 상태 가운데 `idle`·`bot_control`은 맞는다. 어긋나는 것은 셋이다.
- 도우미는 포장에 들어 있다. 빠진 것은 실제 실행 파일 시험이다.

## 2. 공통 계약: 기능 표지 `[제안]`

### 2.1 이미 있는 것

| 있는 것 | 위치 | 쓸 수 있는가 |
|---|---|---|
| 오류 코드 `capability_unavailable` | Rust: 501(`server:qa_browser/mod.rs:216-222`), 503(`server:oncall_repro.rs:285-292`, `AFDESK_B_OFF=1`). 시험이 고정한다(`tests/qa_browser_cdp.rs:330-331`, `tests/oncall_repro_e2e.rs:567`). 네 클라이언트의 Health Studio가 이 코드를 한국어로 바꾼다(`web:components/health-studio/health-studio-api.ts:219` 등). ADR-0002 §4가 미지원 경로의 닫는 방식으로 적었다 | **그대로 쓴다** |
| snapshot의 `features` | `{"automations": bool}`(`snapshot.rs:115-117`). 웹 계약(`app/packages/contracts/src/ws.ts:261`)과 GPUI(`gpui:desk-protocol/src/types.rs:13-16`, `:55`)가 읽는다. 네 클라이언트 모두 `/api/snapshot`을 받는다 | 옆에 `capabilities`를 더한다 |
| kit 기능 표지 `afdesk/N` | `CONTRACTS.md:812-813`. `af` relay가 저장소 kit의 단계를 가리는 장치다 | 쓰지 않는다. 층이 다르다(`af`와 kit 사이) |
| `GET /bots/delegation/capabilities` | 고정 목록, 읽는 클라이언트 없음(`BP:2197-2204`) | 지운다(G10) |
| 갈라진 501 코드 | `*_not_implemented` 넷, `read_only_config`, `remote_image_fetch_unavailable` | 앞의 넷과 마지막은 통일한다. `read_only_config`는 ADR-0023이 인용하므로 둔다 |

### 2.2 알리는 길의 대안

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| **가. snapshot에 `capabilities` (추천)** | `snapshot.rs`, 웹 계약 한 줄, GPUI `types.rs`, iOS·Android의 snapshot DTO | 네 클라이언트가 이미 받는 응답이다. 요청이 늘지 않는다. 다시 연결할 때 함께 갱신된다 | snapshot이 약 1KB 커진다. 도우미 설치처럼 중간에 바뀌는 상태는 다음 snapshot까지 늦다 |
| 나. `GET /api/capabilities` 신설 | 라우트 하나와 클라이언트 넷의 새 호출·보관 | 스키마가 독립이다 | 호출과 무효화 시점이 네 군데에 새로 생긴다 |
| 다. `/api/health`에 싣는다 | `routes_wave0.rs` | 가장 먼저 받는다 | 인증 없이 열리는 경로다(`auth.rs:27`). 기능 목록이 밖에 보인다 |
| 라. WS `hello`에 싣는다 | `ws_hub.rs:245-250` | 연결마다 온다 | HTTP만 쓰는 화면이 못 받는다 |
| 마. 알리지 않고 호출 때 거절만 | 서버만 | 가장 작다 | 진입점을 미리 숨길 수 없다. 눌러 봐야 안다 |

### 2.3 계약

- **거절.** 본문 `{"error":{"code":"capability_unavailable","message":…,"capability":"<id>","reason":"<사유>"}}`. `capability`와 `reason`은 `ErrorBody`에 선택 필드로 더한다(없으면 직렬화하지 않아 기존 응답이 바뀌지 않는다). 상태는 `not_built`·`unsupported_platform`이 501, `disabled`·`missing_dependency`가 503이다(기존 두 쓰임과 같다). 클라이언트는 상태가 아니라 `code`로 가른다.
- **사유(닫힌 집합).** `not_built`(이 판에 없다), `unsupported_platform`, `missing_dependency`(도우미·`gh`·키가 없다), `disabled`(설정이나 계약이 꺼 둠).
- **알림.** snapshot에 `"capabilities":{"schema":1,"items":{"<id>":{"state":"available"}|{"state":"unavailable","reason":…}}}`. `features.automations`는 사용자의 설정값이므로 그대로 둔다.
- **클라이언트 규칙.** `items`에 id가 없거나 `schema`를 모르면 "없음"으로 본다(닫는 쪽, `P4-BOT-PLATFORM.md:38`). `not_built`는 진입점을 숨기고, 나머지 셋은 진입점을 두되 사유와 할 일을 보인다. 낙관적 성공 문구는 `ok` 응답 본문의 필드를 확인한 뒤에만 낸다.
- **문구.** 사유별 한국어 문구 넷을 클라이언트마다 공용 컴포넌트 한 곳에 둔다. 코드 원문은 진단 서랍에만 보인다(ADR-0005 DC5). 문구 초안은 구현 때 `write-for-work`로 확정한다.

### 2.4 서버 구조

| 위치 | 내용 |
|---|---|
| `server:capability/mod.rs` (새) | `enum Capability`(닫힌 집합, `ALL`), `State`, `Row{id, routes:&[(Method, 경로 틀)], state: fn(&ProbeCtx)->State}`, `match_route()`, `unavailable_response()`, `snapshot_value()` |
| `server:capability/{bots,sessions,github,channels,studio,mobile,misc}.rs` (새) | 레인별 `ROWS`. 뒤의 슬라이스는 자기 레인 파일만 고친다 |
| `server:server.rs` | 인증과 boot-hold 판정 뒤, 라우트 분기 앞에 관문 한 줄: 맞는 행이 "없음"이면 그 응답으로 끝낸다 |
| `server:features/read_api/snapshot.rs` | `capabilities` 필드 |

거절과 알림이 같은 `Row.state`를 읽으므로 "된다고 알리고 거절"이나 그 반대가 나올 수 없다. 관문은 경로만 보므로 본문에 달린 것(`browser_ops` 도메인)은 핸들러가 같은 `unavailable_response()`를 부른다(F2).

### 2.5 기능 id (K0a의 표, 초기 상태)

| id | 경로 | 초기 | 푸는 슬라이스 |
|---|---|---|---|
| `sessions.side_chat`·`.review`·`.handoff`·`.promote` | `POST /sessions/:id/{side-chat,review,handoff,promote}` | `not_built` | U9 |
| `sessions.checkpoints` | `GET …/checkpoints`, `POST …/restore` | `not_built` | F5 |
| `workbench.browser` | `/sessions/:id/browser/*`, `GET /browser/dev-servers`, `/ws/browser` | `not_built` | U9 |
| `voice.speech`, `voice.local_stt` | `/stt`, `/tts`, `/voice/voices`, `/utility/speech-summary` / `/voice/local*` | `not_built` | U9 |
| `bots.browser` | 스크린샷, `browser/wall/resolve`, 도메인 `browser_ops` | `not_built` | U6 |
| `bots.computer_control` | `/api/computer/*`, `/bots/:id/computer/*` | 도우미가 있으면 `available`, 없으면 `missing_dependency`, macOS가 아니면 `unsupported_platform` | — |
| `bots.workflow_definitions` | `/bots/:id/workflows/:wid*` (목록 경로는 §6 V8) | `not_built` | U9 |
| `bots.templates` | `templates`, `role-packs`, `packs*`, `templates/*/preview`, `import/*/preview`, `draft` | `not_built` | U9 |
| `bots.action_tickets` | `bots/tickets/{issue,dispatch}`, `channels/tickets*` | `not_built` | P8 |
| `bots.backup_restore` | `bots/backups/restore` | `not_built` | P10 |
| `bots.library_index` | `GET /bots/library` | `not_built` | P4 |
| `mobile.biometric` | `estop/release-challenge`, `tickets/biometric-challenge` | `not_built` | P2 |
| `mobile.push` | `mobile/push-token` | `not_built` | U10 |
| `channels.delivery` | `/webhooks/*`, `channels/inbound*`, `channels/ingress`, `channels/status`, `channels/connectors/:p/{send,test,webhook}` | `not_built` | U9 |
| `connectors.runtime` | `connectors/:id/{test,oauth/*,sync,send-request,send-execute}` | `not_built` | U9 |
| `github.sync` | `github/connection`, `projects/:id/github/sync`, `GET /prs/*`, `sessions/:id/github`, 이슈 상세 | `not_built` → P5 뒤 `gh` 로그인이 없으면 `missing_dependency` | P5 |
| `github.pr_merge` | `POST /prs/*/merge` | `not_built` → P6 뒤 `gh` 로그인이 없으면 `missing_dependency`. 판정은 `github.sync`가 쓰는 `gh` 로그인 검사를 그대로 쓴다(U4: 병합은 `gh` 로그인이 있는 기계에서만) | P6 |
| `factory.set_type`, `factory.follow_ups` | `factory/set-type`, `follow-ups/*`, `spot-check/file-issue` | `not_built` | 공장 S11, 3차 |
| `images.remote_fetch` | `GET /remote-image/*` | `not_built` | P3 |
| `app.self_update` | `updates/{install,restart,rollback}` | `disabled` | — (C1·C2가 버튼을 지운 뒤 행과 arm 삭제) |
| `qa.summary_model` | 경로 없음(알림만) | `not_built` | P7 |
| §1.4의 것 | 그 표의 경로 | `not_built` | F5 |

`af.gc_run`(`POST /api/af/gc`, U12′)을 닫는 원본도 이 표 하나로 둔다. 2026-12-05 기준 그 닫힘은 `features/af_cli/cli.rs`의 `gc` 분기에 따로 있다.

## 3. 갈림길의 대안 비교

| 대상 | 안 | 영향 범위 | 장점 | 단점 | 근거 |
|---|---|---|---|---|---|
| S1 로그인 | **삭제 (추천)** | `network_mobile_config.rs`, `auth.rs:39-44`, 웹 화면 하나 | 계약과 같아진다. 인증 면제 경로가 하나 준다 | `sign_in_required`를 받은 웹은 다시 연결하라는 안내만 본다 | `CONTRACTS.md:665` |
| | 비밀번호 로그인을 옮긴다 | 세션 저장, 잠금, 쿠키 | 옛 동작 복원 | 계약이 꺼 둔 원격 방식을 되살린다 | `ts:routes/network.ts:476-532` |
| S2 병합 | **af의 PR만 `af merge`로, 그 밖은 버튼 삭제 (추천)** | `cli.rs`(`--expect` 전달), 웹·GPUI 버튼 | 병합이 원장에 남고 head sha를 맞춘다. 사람만 한다 | 사용자의 `gh` 로그인이 있는 기계에서만 된다(헤드리스 자격은 `publish` 전용, `CONTRACTS.md:612`) | `CONTRACTS.md:940-950`, `cli.rs:781-782` |
| | Desk가 GitHub에 직접 병합 | GitHub 클라이언트와 토큰 보관 | 모든 PR을 병합 | Desk가 토큰을 다룬다. 공장 설계의 "1차에 Desk는 GitHub에 쓰지 않는다"와 어긋난다 | `dark-factory-rust-loop.md` §2.4 |
| S4 E-STOP | **지금 모바일 해제를 막고 검증을 옮긴다 (추천)** | `BP:2205-2235`, 새 의존성 하나(P-256 검증. `server-rs/Cargo.lock`에는 `ed25519-compact`·`sha2`뿐이다) | 규범과 같아진다 | 검증이 들어올 때까지 폰에서 못 푼다(데스크톱에서는 푼다) | `P4-BOT-PLATFORM.md:148`, `ts:bots/core/biometric-signing.ts` |
| | 폰의 해제를 영구히 막는다 | 같은 곳 | 의존성 없음 | 규범이 허용한 기능을 뺀다 | 같은 줄 |
| S5 중단 | **변환표대로 옮긴다 (추천)** | `cli.rs` 한 함수 | 화면이 고정한 대상이 그대로 간다 | 병렬 작업과 같은 파일 | `M1.md:332-341`, `CONTRACTS.md:630` |
| | 클라이언트가 `abort`+`run`으로 바꾼다 | 웹·GPUI | 서버 변경 없음 | `request_id` 누락은 남는다. 변환표와 다르다 | — |
| G3 watch | 웹의 송신·수신 삭제 | 웹 세 파일 | 서버 변경 없음 | 전체 사건만으로 대화가 다 채워지는지 `[미확인]` | `web:…/realtime.ts:140` |
| | 서버가 `transcript`를 보낸다 | `ws_hub.rs` | 옛 동작 | 웹만 쓰는 통로를 새로 만든다 | `ts:realtime/hub.ts:277-317` |
| B6 봇 브라우저 | **표지로 닫는다 (추천, 1차)** | 표와 클라이언트 넷 | 없는 것을 없다고 한다. 불변식을 건드리지 않는다 | 벽 카드 코드가 죽은 채 남는다 | `P4-BOT-PLATFORM.md:36`, `:121` |
| | `qa_browser` 위에 다시 만든다 | 새 런타임, 벽 탐지, 넘겨받기, 마스킹 | 브라우저 일을 하는 봇 | 신뢰 경계가 Electron Main으로 적혀 있어 계약을 먼저 고쳐야 한다 | `CONTRACTS.md:1276-1277` |
| | 클라이언트의 벽·브라우저 화면 삭제 | 클라이언트 넷 | 죽은 코드 0 | 다시 만들 때 화면을 새로 짠다 | §1.3 B6 |

## 4. 슬라이스

이슈 하나 = 패키지 하나 = 브랜치 하나 = PR 하나다. 모든 PR은 커밋 전에 `sh tools/lint-diff.sh --staged`가 0 위반이어야 한다. `cargo test`에는 `--manifest-path server-rs/Cargo.toml -p af-desk-server`가 붙는다. 리뷰는 `REVIEW.md`의 3라운드 안에서 끝낸다.

### 4.1 1차: 안전 (가장 먼저, 넷이 동시에)

순서의 기준은 "보안과 가짜 성공이 먼저"다. 로그인은 F1, PR 병합과 티켓은 K0a, `abort-run`은 F3이 닫는다. 넷은 고치는 파일이 겹치지 않아 같은 날 시작할 수 있고, F1과 F3은 K0a를 기다리지 않는다.

| # | 내용 | 고치는 파일 | 수락 명령 | 의존·조율 |
|---|---|---|---|---|
| **K0a** | 기능 표지 표, 관문, snapshot 필드, 오류 필드. §2.5의 경로 전부가 거절된다(S2, S3, S6, S7 포함) | `server:capability/*`(새), `server.rs`, `snapshot.rs`, `routes_wave0.rs`, `app/packages/contracts/src/ws.ts`와 `capabilities.ts`(새) | `cargo test --test capability_contract` (T1~T5) | 없음 |
| **F1** | 로그인 라우트와 면제 삭제, 생체 키 실제 삭제 | `network_mobile_config.rs`, `auth.rs` | `cargo test --test mobile_auth_surface` (T6, T7) | U2 |
| **F2** | 모바일 세션의 E-STOP 해제 거절(`biometric_required`), `browser_ops` 실행 거절, 죽은 스텁 arm과 G7·G10 삭제 | `bots_platform.rs` | `cargo test --test bots_fail_closed` (T8~T10) | U3. 호출자의 세션 범위를 핸들러가 볼 수 있는지 `[미확인]`(§6 V6) |
| **F3** | `abort-run`, `abort`의 `request_id`→`--request`·`card`→`--origin card:`, 대상 없는 `abort` 거절, `claim`, `gc`(U12′: af를 부르지 않고 503으로 닫음), `close` | `features/af_cli/cli.rs` | `cargo test features::af_cli::cli` 와 `cargo test --test af_abort_target` (T11~T14) | **병렬 작업(`cli.rs`, 위임)과 조율.** 붙이기 루프 A1도 같은 파일이다. U5 |
| F4 | 관문 뒤에 남은 죽은 스텁 arm 삭제(동작 변경 없음) | `automations_github_qa.rs`, `channels_connectors.rs`, `studios_workbench_factory.rs`, `providers_secrets.rs`, `sessions_inbox_orch.rs` (파일마다 PR) | K0a의 T2가 그대로 통과 | K0a |
| F5 | §1.4: 호출부를 확인해 (a)/(c)를 가르고, 메모리 전용 셋을 영속화하거나 닫는다 | §1.4의 파일(F4 뒤) | `cargo test --test capability_contract extras_` | K0a, F4, §6 V7 |

### 4.2 2차: 클라이언트 (넷이 동시에, K0a 뒤)

| # | 내용 | 수락 명령 |
|---|---|---|
| C1 웹 | snapshot의 표지 읽기와 공용 "쓸 수 없음" 컴포넌트(`web:components/ui/`, `design-system.ts`로 내보냄), §1의 진입점 숨김·사유 표시, 비밀번호 화면 삭제, B5 상태 이름, G13·G18 삭제, G3(§6 V4 뒤) | `pnpm --dir app --filter ./apps/web typecheck && pnpm --dir app --filter ./apps/web test` (T15, T16) |
| C2 GPUI | `Snapshot.capabilities`, `DeskError`의 표지 오류, `ui_components.rs`의 공용 줄(토큰만 쓴다), 낙관 문구 넷 수정("병합 요청됨", "연결 확인 성공", "동기화 완료", "업데이트 설치를 요청했습니다"), G21 삭제 | `cargo test --locked --manifest-path experiments/desk-gpui/Cargo.toml -p desk-protocol --tests` 와 `-p desk-gpui --features desk-gpui/test-support --test pane_layout_audit` (T17, T18) |
| C3 iOS | snapshot DTO, `ApiClient`의 표지 오류, 공용 뷰, 푸시·티켓·생체·벽 카드 진입점, G20 경로 | `(cd mobile/ios/Packages/AgentFlowKit && swift test)` (T19) |
| C4 Android | snapshot DTO, `ApiErrors.kt`, 디자인시스템 컴포저블, 같은 진입점 | `./mobile/android/gradlew -p mobile/android :app:testDebugUnitTest` (T20) |

UI를 고치는 PR은 ADR-0001의 실측 표를 붙인다. Android는 사용자 지침대로 `compose-*` 스킬을 먼저 본다.

### 4.3 3차: 구현 (레인이 다르면 동시에)

| # | 내용 | 파일(레인) | 수락 명령 | 의존 |
|---|---|---|---|---|
| P1 | 세션 명령 목록: 프로젝트용 읽기를 세션의 작업 디렉터리로 | `features/read_api/sessions.rs` | `cargo test --test batch1_reads session_commands` | — |
| P2 | 생체 서명 검증(1회용 60초 challenge, 주체 결속), E-STOP 해제에 적용, 응답 필드 이름 맞춤 | `bots_platform.rs`, `capability/mobile.rs` | `cargo test --test mobile_biometric` (T21) | F2, U3 |
| P3 | 원격 이미지 가져오기(기존 URL 검사를 쓴다) | `automations_github_qa.rs` | `cargo test --test batch2_control_crud remote_image` | F4 |
| P4 | 전체 보관함: 봇별 조회를 묶는다 | `bots_platform.rs` | `cargo test --test bots_library` | F2 |
| P5 | GitHub 읽기: 연결·동기화·PR 상세와 diff·이슈 상세 | 공장 설계 S4의 `GhCli` 포트 위 | `cargo test --test github_read` (가짜 `gh`) | **공장 S4**, U4 |
| P6 | af의 PR 병합: `merge`에 `--expect` 전달, 화면은 board가 낸 인자를 쓴다 | `cli.rs`, 웹·GPUI 버튼 | `cargo test --test af_merge_expect` | P5, F3, U4. **`cli.rs` 조율** |
| P7 | QA 요약 실행기 연결, 대화 본문에서 내부 코드 빼기 | `qa_summary_turn.rs`, `af-skill-bundle` | `cargo test --test qa_summary_e2e` | §6 V9 |
| P8 | 행동 티켓 발급·소비·취소 | `bots_platform.rs`, `channels_connectors.rs`, `db:` | `cargo test --test action_tickets` | P2 |
| P9a | 실제 도우미 계약 시험(macOS): 빌드한 실행 파일과 프로토콜을 주고받는다 | `server-rs/…/tests/`, `native/computer-use-macos` | `cargo test --test computer_use_real_helper` | §6 V5 |
| P9b | 봇 범위 MCP 토큰과 `computer_launch_app` 도구. 승인 CAS와 E-STOP은 그대로 | `work_items.rs`, `mcp_endpoint.rs`, 러너 | `cargo test --test bot_runner_mcp_4axis computer_` | U7, P9a |
| P10 | 백업 암호화와 복원 | `bots_platform.rs`, `db:` | `cargo test --test bot_backup_restore` | F2 |
| R1 | 재발 방지: 클라이언트가 부르는 경로가 서버 경로 집합이나 표지 표에 있는지 보는 검사 | `server-rs/crates/af-desk-tools`(`feature_map.rs:583`의 수집기 재사용), `.agent-flow/arch-rules.toml` | `cargo run … --bin af-feature-map-check -- --client-parity`와 `--self-test` | K0a. 추출 정밀도 `[미확인]` |
| — | 붙이기 루프 A1~A6, 공장 S1~S13 | 각 문서 | 각 문서 | A1은 F3과 `cli.rs`를 나눈다 |

4차(U9·U6·U10이 정해진 뒤 따로 설계): 작업대 브라우저, 봇 브라우저와 벽, 음성, 채널 어댑터, 템플릿·팩 카탈로그, 봇 워크플로 정의, 푸시, 세션 파생 넷.

### 4.4 순서와 병렬

```
K0a ─┬─ F4(파일별) ─ F5        C1 ∥ C2 ∥ C3 ∥ C4 (K0a 뒤)
F1 ──┤                         P1, P3, P7, P9a (서로 다른 파일)
F2 ──┼─ P2 ─ P8, P4, P10 (bots_platform.rs: 차례로)
F3 ──┴─ P6 (cli.rs: 병렬 작업·A1과 차례를 정한다)      공장 S4 ─ P5 ─ P6
```

같은 파일을 고치는 것은 같은 레인이다: `network_mobile_config.rs`(F1), `bots_platform.rs`(F2→P2→P4→P8→P10), `cli.rs`(F3→P6, 조율), `automations_github_qa.rs`(F4→P3). K0a·F1·F2·F3은 파일이 겹치지 않는다.

### 4.5 시험 (끄면 실패)

| # | 확인하는 것 | 끄면 |
|---|---|---|
| T1 | snapshot `capabilities.items`의 키가 `Capability::ALL`과 같다 | 필드나 id를 빼면 실패 |
| T2 | "없음"인 행의 경로를 전부 불러 `code`, `capability`, `reason`, 상태를 본다. DB 행 수와 `af-calls.jsonl` 줄 수가 그대로다 | 행을 지우거나 arm이 `{ok:true}`를 내면 실패 |
| T3 | 거절의 `reason`과 snapshot의 `reason`이 같다 | 둘이 다른 값을 읽으면 실패 |
| T4 | 관문이 인증보다 뒤다: 자격 없는 요청은 401이고 `capability`가 없다 | 관문을 앞으로 옮기면 실패 |
| T5 | 기존 `capability_unavailable` 시험(QA 브라우저 501, 온콜 503)이 그대로 통과한다 | 봉투를 깨면 실패 |
| T6 | `POST /api/auth/sign-in`: Local에서 자격 없이 401, 자격이 있으면 404 | arm이나 면제를 되살리면 실패 |
| T7 | 생체 키를 지운 뒤 같은 기기의 키 조회가 비어 있다 | 삭제를 빼면 실패 |
| T8 | `mobile:standard` 세션의 `estop {active:false}`는 403이고 `desk_flags.estop`이 1로 남는다. 설치 토큰은 푼다 | 검사를 빼면 실패 |
| T9 | 도메인 `browser_ops`인 실행 생성은 거절되고 `bot_runs` 행이 없다 | 검사를 빼면 실패 |
| T10 | 지운 경로(`workspace/scan`, `media-slots`, `delegation/capabilities`)가 404다 | arm을 되살리면 실패 |
| T11 | `abort-run {project,run}` → 가짜 `af`가 받은 인자가 `abort --run <run>`이다 | 매핑을 빼면 400 |
| T12 | `abort {project,request_id}` → `abort --request <id>` | 빼면 대상 없는 `abort`가 기록돼 실패 |
| T13 | 대상이 없는 `abort`는 400 `abort_target_required`이고 `af`가 불리지 않는다 | 가드를 빼면 실패 |
| T14 | `claim`·`close`의 인자가 `M1.md` §4와 같고, `gc`는 U12′대로 af를 부르지 않고 503 `capability_unavailable`(`af.gc_run`, `missing_dependency`)이다(`af_abort_target.rs::t14_claim_close_follow_m1_and_gc_is_unavailable`) | 빼면 400 |
| T15 | 웹: 표지가 "없음"이면 진입점이 없고, id가 빠진 snapshot도 "없음"으로 본다 | 선택자를 빼면 실패 |
| T16 | 웹: 컴퓨터 상태 다섯이 모두 표시 문구를 갖고 `user_takeover`에서 화면을 가린다 | 매핑을 빼면 실패 |
| T17 | GPUI: 표지 오류 본문이 `CapabilityUnavailable{capability,reason}`으로 해석된다 | 해석을 빼면 실패 |
| T18 | GPUI: 병합·동기화·연결 확인·업데이트가 오류를 받으면 성공 문구를 내지 않는다 | 낙관 문구를 되살리면 실패 |
| T19·T20 | iOS·Android: 표지 오류 해석, 빠진 id의 닫힘, G20 경로 | 같음 |
| T21 | 올바른 서명만 해제한다. 틀린 서명, 다시 쓴 challenge, 60초 넘긴 challenge는 403이고 E-STOP이 남는다. 키는 시험 안에서 만든다 | 검증을 빼면 틀린 서명이 통과해 실패 |

가짜 `af`는 기존 방식(`tests/publish_credential.rs:264-295`의 `tools.lock.json`)을 쓰고 받은 인자를 파일에 적는다. 유료 호출과 실제 `gh` 호출은 없다.

## 5. 사람이 정할 것

각각 하려던 것, 막는 것, 길을 적는다. **[계약]**은 `CONTRACTS.md`를, **[SPEC]**은 그 밖의 SPEC 본문을 고친다는 표시다.

- **U1. 기능 표지 계약을 어디에 적는가. [계약]** 막는 것: 서버와 네 클라이언트 사이의 새 약속인데 계약에는 kit 표지(§14)만 있다. 길: (가) 새 ADR과 `CONTRACTS.md`에 짧은 절 하나(kit 표지와 다른 층임을 적는다. 추천). (나) ADR만. (다) §2.2의 알리는 길을 "나"로 바꾼다.
- **U2. 비밀번호 로그인을 지운다.** 막는 것: 없음(`CONTRACTS.md:665`와 같다). 길: (가) 삭제(추천). (나) 옮긴다(§3).
- **U3. 모바일의 E-STOP 해제. [계약]** 막는 것: 생체 요건이 `P4-BOT-PLATFORM.md:148`에만 있고 `CONTRACTS.md` §26.3에는 없다. 길: (가) §26.3에 "모바일 세션의 해제는 생체 서명 검증 뒤에만" 한 줄을 더하고 F2→P2로 간다(추천). (나) F2만 하고 폰의 해제를 뺀다.
- **U4. PR 병합.** 막는 것: 능동 병합은 사람만 한다(`CONTRACTS.md:944`). 헤드리스 자격은 `publish` 전용이다(`:612`). 길: (가) af의 PR만 `af merge --expect`로, `gh` 로그인이 있는 기계에서만. 그 밖의 PR 병합 버튼은 지운다. 계약 변경 없음(추천). (나) §7.1을 넓혀 `merge`에도 자격을 싣는다 **[계약]**. (다) Desk가 직접 병합한다(§3).
- **U5. `abort` 변환표. [SPEC `M1.md`]** 막는 것: `M1.md:332`의 `abort` 줄에는 `card`만 있고, 화면은 `run`이나 `request_id`만 쓰라고 한다(`CONTRACTS.md:630`). 길: (가) `M1.md` §4의 `abort` 줄에 `request_id` → `--request`를 더하고 대상 없는 호출은 거절한다(추천). (나) 표는 두고 구현만 맞춘다(표와 구현이 다시 갈린다).
- **U6. 봇 브라우저와 Opaque Fill의 신뢰 경계. [계약]** 막는 것: 규범이 Electron Main을 단일 신뢰 실행기로 적었는데(`CONTRACTS.md:1276`, `P4-BOT-PLATFORM.md:124`) 데스크톱은 GPUI로 바뀌었다. 길: (가) 1차는 표지로 닫고 `credential_fill`은 계속 거절한다. 옮길 때 설계 변경 절차로 경계를 다시 정한다(추천). (나) 지금 계약을 고치고 4차에 넣는다. (다) 클라이언트의 벽·브라우저 화면을 지운다.
- **U7. 봇이 컴퓨터 도구에 닿게 한다.** 막는 것: MCP 토큰 범위는 영구 코어의 보안 경계다(ADR-0023 §2.1 5축). 길: (가) 봇별 선택, 승인 CAS·E-STOP 유지, macOS와 도우미가 있을 때만. ADR을 먼저 쓰고 P9a 뒤에 한다(추천). (나) 1차 출하에서 뺀다. 넘겨받기·정지·권한 화면은 두고, 봇 설정에는 컴퓨터 제어를 "쓸 수 없음"으로 보인다. (다) HTTP 실행만 클라이언트에 연다.
- **U8. 자체 업데이트 화면을 지운다.** 막는 것: 없음(`M1.md:318`). GPUI 앱 묶음의 갱신 경로가 따로 있는지는 `[미확인]`(§6 V10). 길: (가) 설치·재시작·되돌리기 버튼 삭제(추천). (나) 표지 `disabled`로 사유만 보인다.
- **U9. 4차 기능의 출하 범위.** 작업대 브라우저, 음성, 채널 서비스, 템플릿·팩, 봇 워크플로 정의, 세션 파생 넷을 각각 옮길지 지울지. 길: (가) 1차는 전부 표지로 닫아 출하하고 기능마다 따로 정한다(추천). (나) 일부를 1차에 넣는다(각각 설계가 필요하다). (다) 지운다.
- **U10. 푸시 알림의 구조.** 막는 것: 옛 구현은 서버가 푸시 서비스 자격을 가졌다. 비밀 규칙(AGENTS 3항)과 부딪힌다. 길: (가) 1차는 표지로 닫는다(추천). (나) 중계 서비스를 따로 설계한다.
- **U11. 미확인 실측을 누가 하는가.** §6의 V1·V2·V5는 실제 `af`나 실제 도우미를 돌려야 한다. 사람이 하고 출력을 F3·P9a의 PR에 붙인다.

## 6. 확인하지 못한 것과 확인 방법

| # | 미확인 | 확인 방법 |
|---|---|---|
| V1 | 대상 없는 `af abort`가 무엇을 멈추는지(S5의 실제 피해) | 코어 `crates/af-cli/src`의 abort 진입 함수를 읽는다. 또는 사람이 임시 상태 뿌리에서 실제 `af`로 돌린다 |
| V2 | 실제 `af`가 `abort --card`를 받는지 | V1과 같다 |
| V3 | iOS의 슬래시 붙은 경로가 실제로 404인지 | C3에서 `GET /api/af/incidents/` 통합 시험 한 건 |
| V4 | `transcript` 메시지 없이 웹 대화가 다 채워지는지 | Rust 서버에 웹을 붙여 한 턴을 흘리고 `GET /sessions/:id/snapshot`과 화면 항목을 비교한다 |
| V5 | 실제 도우미가 접근성 권한 없이 어디까지 도는지 | 빌드한 실행 파일에 `--status`와 프로토콜 첫 주고받기를 돌린다 |
| V6 | 봇 라우트 핸들러가 호출자의 세션 범위를 볼 수 있는지 | `auth.rs`의 `AuthDecision::Allow{actor}`가 `Batch3` 문맥까지 오는지 읽는다 |
| V7 | §1.4 경로의 화면 도달 여부와 옛 동작 | 표의 파일에서 호출부를 따라가고 `ts:`의 같은 라우트를 읽는다 |
| V8 | `/:id/workflows`의 실행 기록 응답을 쓰는 곳, 만든 실행을 돌리는 코드가 있는지 | `tests/gap_closure_integration.rs:732-754`와 `db:write_bots.rs:3812` 주변을 읽는다 |
| V9 | QA 요약에 쓸 글 전용 단발 호출 경로가 Rust에 있는지 | `server:bot_chat_runner.rs`의 프로바이더 호출부를 읽는다 |
| V10 | GPUI 앱 묶음의 자체 갱신 경로 | `experiments/desk-gpui/scripts`와 `gpui:desk-gpui/src/settings_pane.rs`를 읽는다 |
| V11 | board의 `actions[]`에 병합 조작이 실리는지(P6) | 코어 `board.rs`를 읽는다 |
| V12 | `POST /shutdown`의 `{ok:true}` arm에 닿는지 | `server.rs:2386-2389`의 분기를 읽는다 |
| V13 | 감사가 센 "없는 라우트 33개"의 정확한 수 | R1의 검사가 낸 목록으로 대신한다 |
| V14 | 탐색 에이전트가 보고한 줄 번호 가운데 작성자가 다시 열지 않은 것 | 각 슬라이스 착수 때 연다 |

## 7. 부류와 삭제 조건

| 대상 | 부류 | 이유와 삭제 조건 |
|---|---|---|
| 관문, 거절 응답, 닫는 쪽 기본값 | A (영구) | 하지 않은 일을 했다고 하지 않는다. 모델이나 CLI가 좋아져도 그대로다 |
| E-STOP 해제 검증, 중단 대상 전달, 병합의 `af merge` 경유 | A | 권한과 정확한 원장 |
| 표의 행 하나하나 | B (지울 수 있다) | 기능이 구현되거나 지워지면 그 행을 지운다. 행이 0이 되면 `capability/`의 레인 파일을 지우고 관문과 `enum`만 남긴다 |
| 클라이언트의 "쓸 수 없음" 컴포넌트 | B | 같은 조건. 진입점 숨김은 행과 함께 사라진다 |
| R1의 경로 대조 검사 | 판정기 | 클라이언트가 서버 경로를 생성된 계약에서만 얻게 되면 지운다 |

## 8. 결정 기록 (2026-12-05, 사용자)

사용자는 §5의 권장안대로 진행하라고 지시했다.

| # | 결정 |
|---|---|
| U1 | 기능 표지 계약은 새 ADR과 `CONTRACTS.md`의 짧은 절에 적는다. kit 표지(`afdesk/N`)와 다른 층임을 명시한다 |
| U2 | 비밀번호 로그인 라우트를 삭제한다(`CONTRACTS.md:665`) |
| U3 | `CONTRACTS.md` §26.3에 "모바일의 E-STOP 해제는 생체 서명 검증 뒤에만"을 더한다. 지금은 해제를 막고(F2) 검증은 P2에서 구현한다 |
| U4 | PR 병합은 af의 PR만 `af merge --expect`로 한다(`gh` 로그인이 있는 기계). 그 밖의 병합 버튼은 삭제한다 |
| U5 | `abort` 변환표에 `request_id` → `--request`를 더하고 대상 없는 호출은 거절한다(`M1.md` §4) |
| U6 | 봇 브라우저·Opaque Fill은 1차에 표지로 닫고 `credential_fill`은 계속 거절한다 |
| U7 | 봇의 컴퓨터 도구 접근은 ADR을 먼저 쓰고, 실제 도우미 시험(P9a) 뒤 봇별 선택으로 연다 |
| U8 | 자체 업데이트의 설치·재시작·되돌리기 버튼을 삭제한다(`M1.md:318`) |
| U9 | 4차 기능은 1차에 전부 표지로 닫아 출하하고 기능마다 따로 정한다 |
| U10 | 푸시 알림은 1차에 표지로 닫는다 |
| U11 | 실제 `af`·실제 도우미 확인은 사람이 하고 출력을 F3·P9a의 PR에 붙인다 |

### 8.1 추가 결정 (2026-12-05, 사용자)

| # | 결정 |
|---|---|
| U12 | (U12′로 대체됨) `af gc`는 코어에 `gc --run <run>`을 구현한다(af 저장소). 계약 `CONTRACTS.md` §16.3과 `M1.md` §4의 `gc --run`은 그대로 둔다. 코어에 들어가기 전까지 Desk의 `POST /api/af/gc`는 `capability_unavailable`(`af.gc_run`, `core_missing`)로 닫는다 |
| U13 | `CONTRACTS.md` §26.3에 "봇·세션 토큰은 `estop`을 해제할 수 없다"를 더한다. MCP `desk.bots.estop`의 해제는 설치 토큰만 허용한다 |
| U12′ | (2026-12-05 개정, 사용자) U12를 C로 바꾼다. af 코어의 워크트리 정리 규칙(§7.5: `worker.exited`, int 조상, 미커밋 0, ignored 소유 증명, archive 봉인, `agentFlow/docs/design/agent-flow-v2-design.md:390-392`)과 Desk 계약의 `gc --run` 조건(`CONTRACTS.md:963`)이 어긋나 지금 구현하면 미커밋 작업 손실 경로가 생긴다. 계약은 그대로 두고 `POST /api/af/gc`는 `capability_unavailable`(`af.gc_run`, `missing_dependency`, 503)로 닫는다. 실제 정리는 af 코어 3단계(`design.md:2189`)에서 §7.5대로 구현한다 |
