# ADR-0027: Desk 서버 기능 표지(`capabilities`)와 라우팅 전 거절 관문

- **상태**: 채택 (Accepted)
- **날짜**: 2026-12-05 (2026-12-06 K14 개정)
- **적용 범위**: `server-rs/crates/af-desk-server`, `app/packages/contracts`, 웹·GPUI·iOS·Android 클라이언트
- **관련 ADR**: [`ADR-0001`](0001-coding-and-design-principles.md), [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0005`](0005-unified-product-ia-conversational-bots-and-invisible-core.md), [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md), [`ADR-0028`](0028-agy-first-class-provider-and-terms-boundary.md)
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
- 관문은 `server.rs`에서 두 곳에 놓인다. HTTP는 `dispatch_authenticated`의 boot-hold 판정 바로 뒤에 있다. WebSocket 업그레이드는 데스크톱 붙기 세션의 철회 재확인 뒤, `try_handle_batch4_ws` 바로 앞에 있다. 그래서 철회된 세션은 기능 거절보다 401을 먼저 받는다. 둘 다 같은 `capability::gate()`를 부른다.
- 관문은 DB가 있는 서버에서 켜진다. 레거시 상류(`legacy_upstream`)를 설정해도 batch1~3 라우트는 DB와 `data_dir`이 있으면 이 서버가 직접 처리하므로 관문을 끄지 않는다. 끄지 않는 예외는 둘이다. DB가 없는 서버는 이 라우트들을 처리하지 않는다. `proxy_only` 요청(인증을 상류에 넘긴 요청)과 상류로 넘기는 WebSocket 업그레이드는 이 서버의 핸들러에 닿지 않는다.
- WebSocket 거절도 HTTP와 같은 본문(§2.2)을 싣는다. 다른 WebSocket 거절(인증, 없는 경로)은 지금처럼 본문을 비운다.
- 관문은 경로와 메서드만 본다. 본문이나 실행 중 상태에 따라 갈리는 거절은 핸들러가 같은 `unavailable_response()` 또는 `unavailable_response_with_message()`를 불러 `capability`와 `reason`을 싣는다. QA 브라우저와 모바일 QA(`qa.headless_browser`, `qa.mobile_tooling`, `qa.ios_simulator_input`), 온콜 재현(`oncall.repro`)이 이 방식이다.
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

- `bots.computer_control`의 범위는 설계 §2.5와 다르다. 막는 경로는 `POST /api/bots/*/computer/action`, `POST /api/computer/permissions/open`, `POST /api/computer/permissions/reset` 셋이다. 권한 초기화는 지원하지 않는 플랫폼에서 일하지 않고 200을 돌려주므로 막는다(`computer_use/helper_client.rs` `reset_tcc_permissions`). 상태 조회, 스트림, 정지, 넘겨받기는 도우미가 없어도 열어 둔다. 정지와 넘겨받기는 사람이 제어를 되찾는 안전 경로이고, 상태와 스트림은 `helperAvailable`을 있는 그대로 알린다. 상태 값은 macOS가 아니면 `unsupported_platform`, 도우미 실행 파일이 없으면 `missing_dependency`, 있으면 `available`이다.
- 설계 §1.4의 가짜 응답 경로는 이름을 새로 붙여 `not_built`로 넣었다: `images.connection_test`, `automations.import`, `automations.starter`, `automations.templates`, `automations.upcoming`, `automations.power_gate`, `agent_config.diff`, `mcp_marketplace.preview`, `setup.claude_sdk`, `providers.history`, `studios.backup_verify`, `studios.bot_command`, `bots.onboarding`.
- 설계 이후 찾은 가짜 응답 경로를 더 넣었다. `mcp_marketplace.install_test`(`POST /api/mcp-marketplace/installs/**/test`)는 `not_built`다. `POST /api/bots/workspace/scan`과 `/api/bots/media-slots`는 핸들러가 지워져 404이므로 행을 두지 않는다(설계 F2).
- `images.remote_fetch`는 `available`이다. 원격 이미지 가져오기는 설계 P3에서 구현했다. 그래서 관문은 `POST /api/remote-image`와 `GET /api/remote-image/*`를 더는 막지 않는다. 행의 `routes`는 비어 있다. 행은 지우지 않는다. 클라이언트가 id 없는 표지를 `not_built`로 보고 닫기 때문이다(§3).
- `af.gc_run`(`POST /api/af/gc`)은 `missing_dependency`(503)다. af 코어의 워크트리 정리 규칙이 들어오기 전까지 닫는다(설계 U12′). 이 판정은 이 표에서만 한다. `features/af_cli/cli.rs`에는 따로 거절하는 분기를 두지 않는다.
- 막지 않는 경로: `POST`/`DELETE /api/mobile/push-token`은 이미 `mobile.push`(`not_built`)가 막는다. 고정 `{"ok":true}`를 돌려주는 핸들러는 지금 닿지 않는다. `DELETE /api/mobile/biometric-key`는 실제로 키를 지우고(`delete_mobile_biometric_key`), `POST /api/auth/sign-in`은 서버에서 지워졌으므로 행이 필요 없다.
- 실행 환경을 살피는 행: `qa.headless_browser`는 QA 브라우저 관리자가 실행 파일을 찾았는지, `qa.mobile_tooling`은 `adb`나 `xcrun`이 있는지, `oncall.repro`는 `AFDESK_B_OFF`를 본다. 셋 다 없거나 꺼져 있으면 각각 `missing_dependency`, `missing_dependency`, `disabled`다. `qa.ios_simulator_input`은 `not_built`다. 실행 중인 Android 가상 기기가 없을 때 같은 실행 중 조건은 snapshot에 미리 나타나지 않고 호출할 때 `qa.mobile_tooling`/`missing_dependency`로 거절된다.
- 본문이나 메모리 상태에 따라 갈리는 §1.4의 두 경로는 경로만 보는 관문으로 막을 수 없어 표에 넣지 않았다. 담당은 설계 F5다. 모르는 id로 부른 `POST /api/channels/pairings/confirm`은 404 `pairing_not_found`로 고친다. triage 보고의 `recorded` 응답도 F5가 고친다.

**`agy` 1급 프로바이더 추가 행 ([`ADR-0028`](0028-agy-first-class-provider-and-terms-boundary.md), `design/SPEC/notes/agy-integration-tos-2026-12.md` §7.3·§10 K14):** `agy` 편입에 따라 아래 세 행을 초기 표에 더한다. 실제 서버·계약 배선(`Capability`·`CapabilityId` 추가와 핸들러 전환)은 각 기능의 선행 측정·개방 조건(`agy-integration-tos-2026-12.md` §7.4, `ADR-0028` §2.2)이 충족된 뒤 해당 슬라이스(D-P1·D-C1·D-R1)에서 반영한다. 배선 전에는 `snapshot`의 `items`에 이 세 id가 없으므로 클라이언트는 닫는 쪽 기본값(`not_built`, §2.2)으로 처리한다.

| 표지 id | `available` | `unsupported_platform` | `missing_dependency` | `disabled` | `not_built` |
|---|---|---|---|---|---|
| `providers.agy.usage_probe` | 프로브가 배선되고 `agy`가 하한 버전 이상 | 없음 | `agy` 없음, 버전이 하한 미만 | `AFDESK_B_OFF=1`, 사용자가 `agy`를 끔 | 이 판의 서버에 프로브가 없음 |
| `af.worker.agy` | 워커 배선(D-C1)이 있고 OS 백엔드와 호스트 고정(`tools.lock.json`의 `providers.agy`)이 있음 | macOS Seatbelt도 Linux Landlock ABI 6 이상도 아님 | 호스트 `tools.lock.json`에 `providers.agy`가 고정되지 않음 | 사용자가 `agy`를 끔 | 이 판의 서버에 `agy` 워커 배선이 없음 |
| `af.reviewer.agy` | 리뷰어 배선(D-R1)이 있고 OS 백엔드와 호스트 고정(`tools.lock.json`의 `providers.agy`)이 있음 | 위와 같음 | 위와 같음 | 위와 같음 | 이 판의 서버에 `agy` 리뷰어 배선이 없음 |

- **로그인 상태는 표지가 아니다.** 표지는 "이 판의 서버가 할 수 있는가"를 알리고(§2.3), 로그인 여부는 설정 상태(`SetupCheck.logged_in`)에 둔다. 두 상태를 섞지 않는다.
- **§2.3 층 분리 (kit 표지는 읽지 않는다).** 위 세 행은 전역 `GET /api/snapshot`에서 일관되게 계산할 수 있는 서버·호스트 수준 조건(서버 배선, OS 백엔드, 호스트 `<state>/tools.lock.json`의 `providers.agy`, 사용자 설정)만 본다. 저장소마다 다른 kit 능력 표지(`afdesk/7`·`afdesk/8`)와 kit 빌드 상수는 Desk 표지가 읽거나 대신 검사하지 않는다(§2.3, `CONTRACTS.md` §28). `snapshot`이 `available`이어도 대상 저장소 kit에 `afdesk/7`·`afdesk/8`이 없으면 `af`가 계약(`CONTRACTS.md` §14·§25.4)대로 종료 코드 78(`kit_too_old`·`kit_upgrade_blocked`)을 내며, Desk는 이를 `af` 층의 오류로 그대로 전달한다. 이로써 `agy-integration-tos-2026-12.md` §7.3 `[제안]` 표의 kit 조건을 `CONTRACTS.md` §28에 맞춰 분리한다.
- **경로(`routes`)와 거절 범위.** 세 행 모두 관문의 `routes`는 비어 있다.
  - `providers.agy.usage_probe`와 `af.reviewer.agy`는 알림 전용이며 거절하는 HTTP 경로가 없다. 리뷰어는 `af`가 고르고 띄우므로 Desk가 직접 거절하지 않는다(`ADR-0028` §2.1·§2.3). `providers.agy.usage_probe`가 꺼지거나 사용 불가여도 `GET /api/setup/status`를 거절하지 않고, `ADR-0028` §4 B3에 따라 `SetupCheck.logged_in: None`으로 강등한다.
  - `af.worker.agy`는 경로·메서드만 보는 관문에 넣지 않고(§2.1), `POST /api/af/start`·`POST /api/af/pm-start`의 `provider: agy` 분기에서 핸들러가 같은 `Row.state`를 읽어 `unavailable_response()`(또는 `unavailable_response_with_message()`)로 `capability: "af.worker.agy"` 거절을 낸다. `features/af_cli/cli.rs`(`build_af_op_argv` HTTP 경로)의 기존 400 `unsupported_af_coding_provider` 거절은 D-C1 배선 시 이 501/503 봉투로 바꾸고 `cli.rs` 단위 시험과 `tests/provider_conformance.rs`를 함께 갱신한다. HTTP 거절이 아닌 내부 경로(`cli.rs`의 `read_tools_lock_provider_path`, `delegation.rs`의 `FallbackPrefill` · `ADR-0025`)는 바꾸지 않는다.
- **리뷰어 사유 매핑.** 병렬 리뷰 선행 설계(`design/SPEC/notes/af-review-parallel-subscription-aware.md` §6.1)의 호스트 수준 사유 낱말은 다음과 같이 옮긴다: `no_launcher`는 `not_built`, `no_backend`는 `unsupported_platform`, `not_pinned`는 `missing_dependency`, `disabled`는 `disabled`. `no_credential`, `logged_out`, `unknown`은 설정 상태에 남긴다.

## 3. 부류 (ADR-0002 §2.3)

| 대상 | 부류 | 삭제 조건 (Unship Trigger) |
|---|---|---|
| 관문, 거절 응답, 닫는 쪽 기본값(`capabilityState()`), `ErrorBody`의 두 선택 필드, `Capability` 집합과 행 자체 | A (영구) | 없음. 하지 않은 일을 했다고 하지 않는 규칙은 모델이나 CLI가 좋아져도 그대로다. 행이 없는 id는 클라이언트가 `not_built`로 닫으므로 구현한 기능도 행을 지우지 않는다 |
| 실행 환경을 살피는 상태 함수(`computer_control`: 플랫폼과 도우미, `qa_headless_browser`, `qa_mobile_tooling`; 배선 뒤 `af.worker.agy`·`af.reviewer.agy` 상태 함수 포함) | A (영구) | 없음. 기능이 구현된 뒤에도 그 판에서 쓸 수 있는지를 알린다 |
| `oncall_repro` 상태 함수 | B (지울 수 있음) | 이 함수는 온콜 재현의 Class B 끄개 `AFDESK_B_OFF`(`oncall_repro.rs` `CLASS_B_OFF_ENV`)만 읽는다. 그 끄개를 지우면 이 함수를 `available`로 바꾸거나, 온콜 재현 자체를 지울 때 행과 id를 함께 지운다 |
| `providers.agy.usage_probe` 상태 함수 (배선 뒤) | B (지울 수 있음) | `ADR-0028` §4 B3(`agy usage --json` 해석기, `AFDESK_B_OFF=1`로 끔)에 묶인다. `agy`가 문서화된 방식으로 인증 상태를 알려 B3를 대체하거나 출력 형식이 두 번 연속 깨져 재검토할 때 새 방식에 맞춰 상태 함수를 바꾸고, 프로브 자체를 지울 때 행과 id를 클라이언트 계약(`capabilities.ts`)에서 함께 뺀다 |
| 고정 답(`state: not_built`, `app.self_update`의 `state: disabled`, `af.gc_run`의 `state: missing_dependency`)과 그 행의 `routes` | B (지울 수 있음) | 그 기능을 구현하면 `state`를 실제로 살피는 함수(또는 `available`)로 바꾸고 고정 답을 지운다. `app.self_update`는 자체 업데이트(설치·재시작·되돌리기)를 구현하고 켤 때, `af.gc_run`은 af 코어가 워크트리 정리(§7.5 규칙의 `gc --run`)를 구현해 설치된 코어가 그것을 낼 때다. 관문이 막을 필요가 없어진 `routes`도 지운다. 기능 자체를 지우면 행과 id를 함께 지우고 클라이언트 계약(`capabilities.ts`)에서도 뺀다 |

## 4. 버린 대안

- **`GET /api/capabilities` 신설**: 클라이언트 넷에 호출과 무효화 시점이 새로 생긴다.
- **`/api/health`에 싣기**: 인증 없이 열린 경로라 기능 목록이 밖에 보인다.
- **WS `hello`에 싣기**: HTTP만 쓰는 화면이 받지 못한다.
- **알리지 않고 거절만**: 진입점을 미리 숨길 수 없다.
- **핸들러마다 거절 추가**: 경로 수만큼 분기가 늘고, 알림과 거절이 다른 값을 읽을 수 있다.

## 5. 확인 기준

- `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --test capability_contract`(T1–T6). 관문, snapshot 필드, 선택 필드 생략, WebSocket 거절 본문, `HEAD` 수용, 레거시 상류 설정 시 관문을 하나씩 끄면 실패한다.
- 기존 `capability_unavailable` 시험(`tests/qa_browser_cdp.rs`, `tests/qa_mobile_local_e2e.rs`, `tests/oncall_repro_e2e.rs`)이 `capability`와 `reason`까지 확인한다.
- `app/packages/contracts/test/capabilities.test.ts`가 닫는 쪽 기본값과 거절 본문 해석을 고정한다.
- `agy` 세 행의 배선 슬라이스(D-P1·D-C1·D-R1)는 각각 해당 `Capability`·`CapabilityId`를 추가할 때 `capability_contract`와 `capabilities.test.ts`에 대응 시험을 더한다. D-P1은 프로브 비활성 시 `GET /api/setup/status`가 거절되지 않고 `logged_in: None`으로 강등됨을, D-C1은 `POST /api/af/start`·`POST /api/af/pm-start`의 `provider: agy` 거절이 `capability_unavailable`(`capability: "af.worker.agy"`)로 내려감을 고정한다.
