# ADR-0027: Desk 서버 기능 표지(`capabilities`)와 라우팅 전 거절 관문

- **상태**: 채택 (Accepted)
- **날짜**: 2026-12-05 (2026-12-06 K14 개정, 2026-12-22 `agy` 행 현행 정리, 2027-01-01 상태 현행 정리)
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

설계 §2.5를 따른다. 예외와 보충은 다음과 같다. 지금 행과 상태의 정본은 `capability/*.rs`와 `CONTRACTS.md` §28이다.

- `bots.computer_control`의 범위는 설계 §2.5와 다르다. 막는 경로는 `POST /api/bots/*/computer/action`, `POST /api/computer/permissions/open`, `POST /api/computer/permissions/reset` 셋이다. 권한 초기화는 지원하지 않는 플랫폼에서 일하지 않고 200을 돌려주므로 막는다(`computer_use/helper_client.rs` `reset_tcc_permissions`). 상태 조회, 스트림, 정지, 넘겨받기는 도우미가 없어도 열어 둔다. 정지와 넘겨받기는 사람이 제어를 되찾는 안전 경로이고, 상태와 스트림은 `helperAvailable`을 있는 그대로 알린다. 상태 값은 macOS가 아니면 `unsupported_platform`, 도우미 실행 파일이 없으면 `missing_dependency`, 있으면 `available`이다.
- 설계 §1.4의 가짜 응답 경로는 이름을 새로 붙여 처음에 `not_built`로 넣었다. 지금은 모두 구현해 `available`이고, `automations.power_gate`만 macOS가 아니면 `unsupported_platform`이다. 지금 `not_built` 행은 없다. 대상은 다음과 같다: `images.connection_test`, `automations.import`, `automations.starter`, `automations.templates`, `automations.upcoming`, `automations.power_gate`, `agent_config.diff`, `mcp_marketplace.preview`, `setup.claude_sdk`, `providers.history`, `studios.backup_verify`, `studios.bot_command`, `bots.onboarding`.
- 설계 이후 찾은 가짜 응답 경로를 더 넣었다. `mcp_marketplace.install_test`(`POST /api/mcp-marketplace/installs/**/test`)는 구현 뒤 `available`이 됐다. `POST /api/bots/workspace/scan`과 `/api/bots/media-slots`는 핸들러가 지워져 404이므로 행을 두지 않는다(설계 F2).
- `images.remote_fetch`는 `available`이다. 원격 이미지 가져오기는 설계 P3에서 구현했다. 그래서 관문은 `POST /api/remote-image`와 `GET /api/remote-image/*`를 더는 막지 않는다. 행의 `routes`는 비어 있다. 행은 지우지 않는다. 클라이언트가 id 없는 표지를 `not_built`로 보고 닫기 때문이다(§3).
- `af.gc_run`(`POST /api/af/gc`)의 상태는 `af_gc_run_state`가 코어의 `af gc --run` 지원을 살펴 정한다(`#2726`). 지원하지 않으면 `missing_dependency`(503)다. 살핀 값이 비어 있거나 낡았을 수 있어 `server.rs`가 누른 순간 관문 앞에서 코어를 한 번 살핀다. 살피기 자체가 실패해도 `503 capability_unavailable`(`missing_dependency`)이고 `af gc`를 부르지 않는다. 프로젝트 kit의 `afdesk/11`과 그 프로젝트가 쓰는 `af`는 표가 볼 수 없으므로 `features/af_cli/gc.rs`가 한 번 더 본다. `features/af_cli/cli.rs`에는 따로 거절하는 분기를 두지 않는다.
- `providers.anthropic_messages`, `providers.openai_responses`, `providers.google_generate_content`는 상태 함수가 정한다(`#2421`). 런타임마다 전송, 단가, 운영 승인이 모두 있어야 하고 하나라도 없으면 `disabled`다. 스키마, 기동 정산, 보관함이 준비되지 않으면 `missing_dependency`다. 키를 저장한 것만으로는 열리지 않는다(`CONTRACTS.md` §26.6·§30, `ADR-0013` §2.4).
- `app.self_update`는 `disabled`로 유지한다(`#2358`). `CONTRACTS.md` §38의 업데이트·복구 조건이 검증되기 전까지는 수동 외부 배포만 허용한다.
- `mobile.push`(`/api/mobile/push-token`)는 구현 뒤 `available`이 됐다. `DELETE /api/mobile/biometric-key`는 실제로 키를 지우고(`delete_mobile_biometric_key`), `POST /api/auth/sign-in`은 서버에서 지워졌으므로 행이 필요 없다.
- 실행 환경을 살피는 행: `qa.headless_browser`는 QA 브라우저 관리자가 실행 파일을 찾았는지, `qa.mobile_tooling`은 `adb`나 `xcrun`이 있는지, `oncall.repro`는 `AFDESK_B_OFF`를 본다. 셋 다 없거나 꺼져 있으면 각각 `missing_dependency`, `missing_dependency`, `disabled`다. `qa.ios_simulator_input`은 macOS가 아니면 `unsupported_platform`, 입력 도구가 없으면 `missing_dependency`다. 실행 중인 Android 가상 기기가 없을 때 같은 실행 중 조건은 snapshot에 미리 나타나지 않고 호출할 때 `qa.mobile_tooling`/`missing_dependency`로 거절된다.
- `providers.cli_auto_update`: 현재 등록된 프로바이더 모두 `opt_in_auto_update=false`를 선언하며, 하나라도 `true`면 `available`, 아니면 `disabled`다(`CONTRACTS.md` §28·§32.4). 실행에는 프로바이더 지원, 소유자 옵트인(기본값 꺼짐), §32 요건이 필요하며 수동 `providers.cli_update`와는 별개다.
- 본문이나 메모리 상태에 따라 갈리는 §1.4의 두 경로는 경로만 보는 관문으로 막을 수 없어 표에 넣지 않았다. 담당은 설계 F5다. 모르는 id로 부른 `POST /api/channels/pairings/confirm`은 404 `pairing_not_found`로 고친다. triage 보고의 `recorded` 응답도 F5가 고친다.

**`agy` 1급 프로바이더 행 ([`ADR-0028`](0028-agy-first-class-provider-and-terms-boundary.md), `design/SPEC/notes/agy-integration-tos-2026-12.md` §7.3·§10 K14):** K14 개정은 `providers.agy.usage_probe`, `af.worker.agy`, `af.reviewer.agy` 세 행을 제안했다. 현재 계약(`CONTRACTS.md` §28)에서는 다음과 같이 정리한다.

- **`providers.agy.usage_probe`는 은퇴한다.** 이 계약에서 독립 id로 두지 않고, 앞으로 등록할 예정도 없다. 호스트 `agy`의 사용량·설정 확인은 이미 프로바이더 프로브와 사용량 읽기 경로(`features/read_api/usage.rs`)에 들어 있다. 그 끄개와 강등은 `ADR-0028` §4 B3가 맡는다. 프로브가 꺼지거나(`AFDESK_B_OFF=1`) 해석에 실패해도 `GET /api/setup/status`를 거절하지 않고 `SetupCheck.logged_in: None`으로 강등한다. 사용량·로그인 표시는 이 id로 가르지 않는다.
- **`af.worker.agy`와 `af.reviewer.agy`는 등록하지 않았다.** `Capability`·`CapabilityId`·`capabilities.ts`에 없고, 현재 표의 행이 아니다. `snapshot`의 `items`에도 없으므로 클라이언트는 닫는 쪽 기본값(`not_built`, §2.2)으로 본다. 아래 표와 그 뒤의 규칙은 현재 행이 아니다. 나중에 명시적인 계약 변경으로 두 id를 등록할 때 지킬 개방 조건으로 남긴다. 그 변경은 각 기능의 선행 측정·개방 조건(`agy-integration-tos-2026-12.md` §7.4, `ADR-0028` §2.2)이 충족된 뒤 해당 슬라이스(D-C1·D-R1)에서 한다.
- **`providers.agy_read_only`는 위 셋과 다른 행이다.** 현재 표에 등록돼 있고 `routes`는 비어 있다. 읽기 전용 `agy` 실행을 OS 샌드박스에 가둘 수 있는지 알린다. 지원하면 `available`이다. 옵트인이 없거나 `AFDESK_B_OFF`가 켜지면 `disabled`, 지원하지 않는 플랫폼이면 `unsupported_platform`, 샌드박스 실행 도구가 없으면 `missing_dependency`다. 이 행이 `available`이어도 `agy` 워커나 리뷰어를 연 것이 아니다.

| 표지 id (미등록, 향후 개방 조건) | `available` | `unsupported_platform` | `missing_dependency` | `disabled` | `not_built` |
|---|---|---|---|---|---|
| `af.worker.agy` | 워커 배선(D-C1)이 있고 OS 백엔드와 호스트 고정(`tools.lock.json`의 `providers.agy`)이 있음 | macOS Seatbelt도 Linux Landlock ABI 6 이상도 아님 | 호스트 `tools.lock.json`에 `providers.agy`가 고정되지 않음 | 사용자가 `agy`를 끔 | 이 판의 서버에 `agy` 워커 배선이 없음 |
| `af.reviewer.agy` | 리뷰어 배선(D-R1)이 있고 OS 백엔드와 호스트 고정(`tools.lock.json`의 `providers.agy`)이 있음 | 위와 같음 | 위와 같음 | 위와 같음 | 이 판의 서버에 `agy` 리뷰어 배선이 없음 |

- **로그인 상태는 표지가 아니다.** 표지는 "이 판의 서버가 할 수 있는가"를 알리고(§2.3), 로그인 여부는 설정 상태(`SetupCheck.logged_in`)에 둔다. 두 상태를 섞지 않는다.
- **§2.3 층 분리 (kit 표지는 읽지 않는다).** 위 두 행은 등록되더라도 전역 `GET /api/snapshot`에서 일관되게 계산할 수 있는 서버·호스트 수준 조건(서버 배선, OS 백엔드, 호스트 `<state>/tools.lock.json`의 `providers.agy`, 사용자 설정)만 본다. 저장소마다 다른 kit 능력 표지(`afdesk/7`·`afdesk/8`)와 kit 빌드 상수는 Desk 표지가 읽거나 대신 검사하지 않는다(§2.3, `CONTRACTS.md` §28). `snapshot`이 `available`이어도 대상 저장소 kit에 `afdesk/7`·`afdesk/8`이 없으면 `af`가 계약(`CONTRACTS.md` §14·§25.4)대로 종료 코드 78(`kit_too_old`·`kit_upgrade_blocked`)을 내며, Desk는 이를 `af` 층의 오류로 그대로 전달한다. 이로써 `agy-integration-tos-2026-12.md` §7.3 `[제안]` 표의 kit 조건을 `CONTRACTS.md` §28에 맞춰 분리한다.
- **경로(`routes`)와 거절 범위.** 두 행은 등록되더라도 관문의 `routes`를 비운다.
  - `af.reviewer.agy`는 알림 전용이며 거절하는 HTTP 경로가 없다. 리뷰어는 `af`가 고르고 띄우므로 Desk가 직접 거절하지 않는다(`ADR-0028` §2.1·§2.3).
  - `af.worker.agy`는 경로·메서드만 보는 관문에 넣지 않는다(§2.1). 등록 뒤에는 `POST /api/af/start`·`POST /api/af/pm-start`의 `provider: agy` 분기에서 핸들러가 같은 `Row.state`를 읽어 `unavailable_response()`(또는 `unavailable_response_with_message()`)로 `capability: "af.worker.agy"` 거절을 낸다. 등록 전에는 `features/af_cli/cli.rs`(`build_af_op_argv` HTTP 경로)의 기존 400 `unsupported_af_coding_provider` 거절을 그대로 둔다. 이 거절은 D-C1 등록 때 이 501/503 봉투로 바꾸고 `cli.rs` 단위 시험과 `tests/provider_conformance.rs`를 함께 갱신한다. HTTP 거절이 아닌 내부 경로(`cli.rs`의 `read_tools_lock_provider_path`, `delegation.rs`의 `FallbackPrefill` · `ADR-0025`)는 바꾸지 않는다.
- **리뷰어 사유 매핑 (등록할 때 적용).** 병렬 리뷰 선행 설계(`design/SPEC/notes/af-review-parallel-subscription-aware.md` §6.1)의 호스트 수준 사유 낱말은 다음과 같이 옮긴다: `no_launcher`는 `not_built`, `no_backend`는 `unsupported_platform`, `not_pinned`는 `missing_dependency`, `disabled`는 `disabled`. `no_credential`, `logged_out`, `unknown`은 설정 상태에 남긴다.

## 3. 부류 (ADR-0002 §2.3)

| 대상 | 부류 | 삭제 조건 (Unship Trigger) |
|---|---|---|
| 관문, 거절 응답, 닫는 쪽 기본값(`capabilityState()`), `ErrorBody`의 두 선택 필드, `Capability` 집합과 행 자체 | A (영구) | 없음. 하지 않은 일을 했다고 하지 않는 규칙은 모델이나 CLI가 좋아져도 그대로다. 행이 없는 id는 클라이언트가 `not_built`로 닫으므로 구현한 기능도 행을 지우지 않는다 |
| 실행 환경을 살피는 상태 함수(`computer_control`: 플랫폼과 도우미, `qa_headless_browser`, `qa_mobile_tooling`; 앞으로 등록되면 `af.worker.agy`·`af.reviewer.agy` 상태 함수 포함) | A (영구) | 없음. 기능이 구현된 뒤에도 그 판에서 쓸 수 있는지를 알린다 |
| `oncall_repro` 상태 함수 | B (지울 수 있음) | 이 함수는 온콜 재현의 Class B 끄개 `AFDESK_B_OFF`(`oncall_repro.rs` `CLASS_B_OFF_ENV`)만 읽는다. 그 끄개를 지우면 이 함수를 `available`로 바꾸거나, 온콜 재현 자체를 지울 때 행과 id를 함께 지운다 |
| `providers.agy_read_only` 상태 함수 | A (영구): 옵트인 허가, 플랫폼·샌드박스 실행 도구 검사, 닫는 쪽 판정 / B (지울 수 있음): Class B 끄개 `AFDESK_B_OFF` 분기 | A 부분은 없음. 옵트인이 없거나 지원하지 않는 플랫폼이거나 도구가 없으면 계속 닫는다. B 부분은 그 끄개를 지울 때 `disabled` 분기만 지운다. 끄개를 지워도 `available`로 바꾸지 않고 어떤 권한도 열지 않는다. 남은 A 판정이 그대로 닫는다 |
| `providers.agy.usage_probe` (K14 제안, 은퇴) | 해당 없음 | 독립 id로 두지 않으므로 이 표의 부류와 삭제 조건이 없다. 호스트 사용량 프로브(`agy usage --json` 해석기, `AFDESK_B_OFF=1`로 끔)의 부류와 삭제 조건은 `ADR-0028` §4 B3를 따른다 |
| 고정 답(`app.self_update`의 `state: disabled` 등)과 그 행의 `routes` | B (지울 수 있음) | 그 기능을 구현하면 `state`를 실제로 살피는 함수(또는 `available`)로 바꾸고 고정 답을 지운다. `app.self_update`는 자체 업데이트(설치·재시작·되돌리기)를 구현하고 켤 때다. 관문이 막을 필요가 없어진 `routes`도 지운다. 기능 자체를 지우면 행과 id를 함께 지우고 클라이언트 계약(`capabilities.ts`)에서도 뺀다 |

## 4. 버린 대안

- **`GET /api/capabilities` 신설**: 클라이언트 넷에 호출과 무효화 시점이 새로 생긴다.
- **`/api/health`에 싣기**: 인증 없이 열린 경로라 기능 목록이 밖에 보인다.
- **WS `hello`에 싣기**: HTTP만 쓰는 화면이 받지 못한다.
- **알리지 않고 거절만**: 진입점을 미리 숨길 수 없다.
- **핸들러마다 거절 추가**: 경로 수만큼 분기가 늘고, 알림과 거절이 다른 값을 읽을 수 있다.

## 5. 확인 기준

- `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --features test-support --test capability_contract`(T1–T6). 관문, snapshot 필드, 선택 필드 생략, WebSocket 거절 본문, `HEAD` 수용, 레거시 상류 설정 시 관문을 하나씩 끄면 실패한다.
- 기존 `capability_unavailable` 시험(`tests/qa_browser_cdp.rs`, `tests/qa_mobile_local_e2e.rs`, `tests/oncall_repro_e2e.rs`)이 `capability`와 `reason`까지 확인한다.
- `app/packages/contracts/test/capabilities.test.ts`가 닫는 쪽 기본값과 거절 본문 해석을 고정한다.
- `af.worker.agy`·`af.reviewer.agy`를 명시적 계약 변경으로 등록하는 슬라이스(D-C1·D-R1)는 각각 해당 `Capability`·`CapabilityId`를 추가할 때 `capability_contract`와 `capabilities.test.ts`에 대응 시험을 더한다. D-C1은 `POST /api/af/start`·`POST /api/af/pm-start`의 `provider: agy` 거절이 `capability_unavailable`(`capability: "af.worker.agy"`)로 내려감을 고정한다.
- 은퇴한 `providers.agy.usage_probe`는 표지 시험 대상이 아니다. 대신 `ADR-0028` §4 B3에 따라 `tests/setup_onboarding_api.rs`에 회귀 시험을 더하고 유지해야 한다. 이 시험은 CI에서 조건 없이 돈다. 시험이 직접 만든 `bin` 경로에 격리된 가짜 `agy` 실행 파일 고정물(fixture)을 두고 쓴다. 설치된 `agy`, 실제 로그인, 네트워크가 필요 없다. 시험은 두 경우를 다룬다. 첫째, Class B를 끈 경우(`AFDESK_B_OFF=1`)에는 가짜 실행 파일이 실행되지 않음을 확인한다. 둘째, Class B가 켜진 경우에는 가짜 실행 파일이 잘못된 `agy usage --json` 출력을 낸다. 두 경우 모두 두 가지를 확인한다. `GET /api/setup/status`가 거절되지 않고 성공 응답을 낸다. `SetupCheck.logged_in`이 `None`이다.
