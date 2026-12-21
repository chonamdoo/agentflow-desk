# ADR-0037: 옵트인 기능 7묶음 롤아웃, 보안 게이트 보존 및 읽기 전용 사전 탐색 계약

- **상태**: 제안 (Proposed)
- **날짜**: 2026-12-22
- **기준 커밋**: `origin/main@17bf20bd0` (감사 입력 `wave2-g7-codex-design.md`, 기준 `934e0f950`)
- **적용 범위**: `docs/adr/`, `design/SPEC/CONTRACTS.md`(§28·§50), `design/DESIGN.md`(§13), 후속 구현(`af-protocol`, `af-desk-tools`, `app/packages/contracts`, `af-desk-db`, `af-desk-server`, `@codeden/web`)
- **관련 ADR**: [`ADR-0001`](0001-coding-and-design-principles.md), [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0008`](0008-design-system-ssot-and-shared-components.md), [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md), [`ADR-0027`](0027-desk-capability-flags-and-fail-closed-gate.md), [`ADR-0028`](0028-agy-first-class-provider-and-terms-boundary.md), [`ADR-0029`](0029-end-to-end-wiring-gates.md), [`ADR-0035`](0035-promise-ledger-and-single-policy-function.md)
- **관련 이슈**: `#2371` (`O-01`–`O-09`, `R-06`, `R-07`)

**결정 한 줄:** 이번 단계에서는 기존에 꺼 둔 `O-01`–`O-08` 옵트인 기능을 자동으로 켜지 않고 명시적 동의와 필수 안전 검사를 유지하며, `O-09`의 필수 구독 검증을 보존한 채 캐시 우회 강제 검사만 선택형으로 분리하고, `R-06`은 권한 있는 조회에 기본 개방하되 `R-07`은 `personal_assist.device_query`가 열린 동안 권한 있는 로컬 소유자에게만 개방한다.

---

## 1. 배경 및 현재 확인 사실

이슈 `#2371`의 7개 기능 표지는 이미 `CapabilityId`에 등록돼 있다. `AFDESK_LSP_DIRECT_DOWNLOAD`와 `AFDESK_CLAUDE_LIVE_PREFLIGHT`는 그 7개 ID 밖의 운영 제어다.

| 항목 | 확인한 사실 | 근거 |
|---|---|---|
| `lsp.manager` / `lsp.bridge` (`O-01`, `O-02`) | `AFDESK_LSP_ENABLED=1` 또는 `settings.lsp.enabled == true`로 옵트인하며, `AFDESK_B_OFF=1`·`AFDESK_LSP_OFF=1`이면 꺼진다. 현재 `lsp_opt_in_enabled`는 `AFDESK_LSP_ENABLED=1`이면 저장된 `false`를 읽기 전에 `true`를 반환한다 | `server-rs/crates/af-desk-server/src/capability/misc.rs:42-108`, `server-rs/crates/af-desk-server/src/capability/misc.rs:69-76`, `server-rs/crates/af-desk-server/src/capability/misc.rs:301-319` |
| `AFDESK_LSP_DIRECT_DOWNLOAD` (`O-08`) | 값이 `1`이 아니면 `StrictOfflineRejectSource`로 외부 다운로드를 거절한다 | `server-rs/crates/af-desk-server/src/lsp_manager/install.rs:32`, `server-rs/crates/af-desk-server/src/lsp_manager/install.rs:1237`, `server-rs/crates/af-desk-server/src/lsp_manager/install.rs:1262-1269` |
| `sessions.conversation_quote` (`O-03`) | `settings.sessions.conversationQuote == true`가 아니면 `disabled`다 | `server-rs/crates/af-desk-server/src/capability/sessions.rs:3-31`, `server-rs/crates/af-desk-server/src/capability/sessions.rs:98` |
| `sessions.approved_recall` (`O-04`) | `settings.sessions.approvedRecall == true`가 아니면 `disabled`다. 현재 코드는 `§28`·`§34` 선행 조건을 별도로 강제하지 않는다 | `server-rs/crates/af-desk-server/src/capability/sessions.rs:34-55`, `server-rs/crates/af-desk-server/src/capability/sessions.rs:106` |
| `bots.memory_restore_review` (`O-05`) | `settings.bots.memoryRestoreReview == true`가 아니면 `disabled`다 | `server-rs/crates/af-desk-server/src/capability/bots.rs:6-26`, `server-rs/crates/af-desk-server/src/capability/bots.rs:118` |
| `providers.multi_account_login` (`O-06`) | 현재 `AFDESK_MULTI_ACCOUNT_LOGIN_AVAILABLE` 환경변수로만 제어한다 | `server-rs/crates/af-desk-server/src/capability/misc.rs:340-344`, `server-rs/crates/af-desk-server/src/capability/misc.rs:359-371` |
| `providers.agy_read_only` (`O-07`) | 설정·환경변수 옵트인 외에 `/usr/bin/sandbox-exec` 실행 가능 여부를 검사한다. 현재 `agy_pm_sandbox_support_for_opt_in`은 `Some(false)`여도 환경변수 확인으로 내려간다 | `server-rs/crates/af-desk-server/src/capability/misc.rs:32-40`, `server-rs/crates/af-desk-server/src/capability/misc.rs:266-270`, `server-rs/crates/af-desk-server/src/providers/agy_sandbox_profile.rs:13`, `server-rs/crates/af-desk-server/src/providers/agy_sandbox_profile.rs:224-230`, `server-rs/crates/af-desk-server/src/providers/agy_sandbox_profile.rs:281-316` |
| `AFDESK_CLAUDE_LIVE_PREFLIGHT` (`O-09`) | 일반 비테스트 실행에서는 이미 `true`를 반환하며(`AFDESK_TEST != "1"` 및 격리 bin dir 미설정), 환경변수 `1`은 저장된 기록이 없고 테스트/격리 환경이라 원래 건너뛸 때만 사전 검사를 강제한다. 카나리 검증 캐시 TTL은 `60초`다 | `server-rs/crates/af-desk-server/src/providers/claude_auth.rs:29-30`, `server-rs/crates/af-desk-server/src/providers/claude_auth.rs:1019`, `server-rs/crates/af-desk-server/src/providers/claude_auth.rs:2058-2073` |
| LSP 플랫폼 제약 (`R-06`) | 비-macOS `sourcekit-lsp` 설치 미리보기는 `501 unsupported_platform`으로 거절한다. 반면 한 프로브 경로는 `override_binary` 검사를 플랫폼 검사보다 먼저 수행한다 | `server-rs/crates/af-desk-server/src/lsp_manager/install.rs:698-726`, `server-rs/crates/af-desk-server/src/lsp_manager/install.rs:1939-1945` |
| 기기 조회 제약 (`R-07`) | `QueryKind`는 `calendar_busy`·`contact_selected` 두 값이며 미지원 기기는 `501 unsupported_device`로 거절한다. `§28`은 `/api/personal-connections/device/*`를 `personal_assist.device_query` 아래에 둔다 | `server-rs/crates/af-desk-server/src/personal_connections/device.rs:50-63`, `server-rs/crates/af-desk-server/src/personal_connections/device.rs:349`, `server-rs/crates/af-desk-server/src/personal_connections/device.rs:1080-1088` |
| `PATCH /api/settings` 현행 권한 범위 | 현재 소유자 검사는 `providers` 일부 키(`agyReadOnlySandbox`, `allowlist`, `defaultModels`, `blackboxModels`, `httpEndpointHosts`, `cliAutoUpdate`), `mobile`, `autonomy`, `projects.*.autonomy`만 막는다. `lsp.*`·`sessions.*`·`bots.*`는 아직 소유자 검사 밖이고 `mobile:standard`는 auth 계층에서 `/api/settings`가 열려 있다 | `server-rs/crates/af-desk-server/src/routes_batch2/projects_settings.rs:463-496`, `server-rs/crates/af-desk-server/src/auth.rs:1129-1150` |
| 기능 표지 스냅샷 제약 | `t1_snapshot_capabilities_list_every_capability_id`는 `available` 항목의 필드 수가 정확히 1개(`state`)인지 검증한다 | `server-rs/crates/af-desk-server/tests/capability_contract.rs:604-620` |

## 2. 결정: 기능별 롤아웃 정책

### 2.1 기능 결정 표

| ID | 기능 | 현재 동작 | 결정 |
|---|---|---|---|
| `O-01` | `lsp.manager` | 설정 또는 환경변수 옵트인 | 명시적 옵트인 유지 |
| `O-02` | `lsp.bridge` | 매니저 옵트인 공유 + 턴 단위 제한 | 매니저 실효 상태 아래 명시적 옵트인 유지 |
| `O-03` | `sessions.conversation_quote` | 기본 꺼짐 | 명시적 옵트인 유지 |
| `O-04` | `sessions.approved_recall` | 기본 꺼짐 | 서버 강제 선행 조건 게이트를 동반한 명시적 옵트인 |
| `O-05` | `bots.memory_restore_review` | 기본 꺼짐 | 로컬 소유자(`desktop_owner:`·`Local`)의 명시적 옵트인 유지 |
| `O-06` | `providers.multi_account_login` | 환경변수 제어 | 서버 강제 선행 조건 게이트 충족 뒤 소유자의 명시적 옵트인 |
| `O-07` | `providers.agy_read_only` | 설정·환경변수 + OS 샌드박스 | 필수 OS 검사 아래 명시적 옵트인 |
| `O-08` | 직접 LSP 다운로드 (`AFDESK_LSP_DIRECT_DOWNLOAD`) | 환경변수 제어, 기본 오프라인 | 로컬 소유자(`desktop_owner:`·`Local`)의 명시적 옵트인 + 설치별 승인 |
| `O-09` | 실시간 구독 사전 검사 (`AFDESK_CLAUDE_LIVE_PREFLIGHT`) | 일반 프로덕션에서 자동 실행(환경변수 `1`은 테스트/격리 건너뜀 환경 강제) | 필수 계정 검증 보존 + `CANARY_CACHE_TTL`(60초) 우회 강제 재검사를 선택형 설정으로 분리 |
| `R-06` | LSP 플랫폼·설치 가능 탐색 | 일부 정보만 노출 | 권한 있는 조회에 한해 기본 개방 |
| `R-07` | 기기 조회 지원·허용 탐색 | 소유자용 사전 탐색 부재 | `personal_assist.device_query`가 열린 동안 권한 있는 로컬 소유자에게 읽기 전용 개방(`§28` 정합) |

### 2.2 위험 근거

| 기능 묶음 | 명시적 동의가 필요한 이유 |
|---|---|
| LSP (`O-01`, `O-02`) | 제3자 실행 파일을 기동하고 워크트리 내용을 언어 도구에 노출한다 |
| 대화 인용 (`O-03`) | 대화 맥락 사이로 원문을 옮긴다 |
| 지속 승인 회상 (`O-04`) | 고른 정보를 이후 세션 전달용으로 저장한다 |
| 기억 복원 (`O-05`) | 사용자가 앞서 삭제·철회한 기억을 되살릴 수 있다 |
| 다중 계정 (`O-06`) | 실행 신원과 계정 격리 경계를 바꾼다 |
| AGY 샌드박스 (`O-07`) | 운영체제별 격리 수단(`/usr/bin/sandbox-exec`)에 의존한다 |
| 직접 다운로드 (`O-08`) | 외부 네트워크 전송과 실행 파일 설치 경로를 연다 |

`O-09`의 필수 계정 검증은 계정 신원과 과금 경계를 지키므로 끄기 대상이 아니다. 선택형 설정 `providers.claudeForceLivePreflight`는 `CANARY_CACHE_TTL`(60초) 캐시를 우회해 즉시 새 사전 검사를 수행할지 여부만 제어한다.

`R-06`과 `R-07` 탐색은 실행 파일 설치, 언어 서버 기동, 프로바이더 실행, 기기 조회를 수행하지 않는다. `R-07`은 기존 `§28` 경로 표지 규칙을 그대로 지켜 `personal_assist.device_query`가 꺼져 있을 때 `503 capability_unavailable`을 유지한다.

### 2.3 설정 우선순위와 불변식

모든 `O` 계열 선택 기능은 아래 순서를 따른다.

1. 전역 안전 스위치와 Class B 끄기 스위치(`AFDESK_B_OFF=1`, 기능별 `*_OFF=1`).
2. 필수 플랫폼·의존성·보안 검사 및 출시 선행 조건 게이트(OS 샌드박스, 계정 신원·과금 검증, SHA-256 무결성 검증, 서버 강제 출시 선행 조건).
3. 권한 있는 소유자가 저장한 설정값(`PATCH /api/settings`, 키별 쓰기 주체와 거절 코드는 `CONTRACTS.md` §50.1). 저장된 `false`는 긍정 레거시 환경변수보다 우선한다.
4. 호환용 레거시 환경변수 폴백. 설정값이 부재(`null` 또는 미기재)할 때만 읽는다.
5. 선택적 부작용 기능의 기본 꺼짐(`false`).

필수 보안 검사와 출시 선행 조건은 이 우선순위로 끌 수 없다.

**의도된 우선순위 역전(정렬 대상 2곳):** 후속 구현은 현재 긍정 환경변수가 저장된 `false`를 이기는 두 경로를 모두 3순위가 4순위를 덮도록 수정한다.

- `lsp_opt_in_enabled`(`server-rs/crates/af-desk-server/src/capability/misc.rs:69-76`): 현재 `AFDESK_LSP_ENABLED=1`이면 설정 파일을 읽기 전에 `true`를 돌려준다. 수정 후에는 `lsp.enabled: false`가 저장돼 있으면 실효값이 `false`다.
- `agy_pm_sandbox_support_for_opt_in`(`server-rs/crates/af-desk-server/src/providers/agy_sandbox_profile.rs:309-316`): 현재 `Some(false)`여도 환경변수로 내려간다. 수정 후에는 `providers.agyReadOnlySandbox: false`가 저장돼 있으면 실효값이 `false`다.

### 2.4 기능 표지 스키마 불변과 탐색 분리

- 새 기능 표지 ID는 추가하지 않는다. `capabilities.schema`는 `1`을 유지한다.
- `available` 항목 안에 메타데이터를 넣지 않는다(`server-rs/crates/af-desk-server/tests/capability_contract.rs:604-620` 준수).
- 탐색과 운영 상태는 별도 계약(`design/SPEC/CONTRACTS.md` §50)으로 노출한다.
  - 운영 상태: `GET /api/settings/feature-status`(로컬 소유자 전용, `Cache-Control: no-store`, 부작용 0건).
  - LSP 사전 탐색(`R-06`): `GET /api/lsp/status` 확장 필드(`platformSupported`, `queryAvailable`, `directDownloadEnabled`, `installMode`, `unavailableCode`).
  - 기기 사전 탐색(`R-07`): `POST /api/personal-connections/device/discovery`(`personal_assist.device_query` 게이트 하, 로컬 소유자 전용, `Cache-Control: no-store`, 비공개 식별자의 URL 로그 노출 방지, `availableKinds = supportedKinds ∩ allowedKinds`).

## 3. 출시 선행 조건과 Class A/B 경계

### 3.1 출시 선행 조건 (우선순위 2 서버 강제)

- **`O-04` (`sessions.approved_recall`)**: `CONTRACTS.md` §28·§34의 `#816`·`#817` 선결 조건이 서버 판 상수 또는 검증된 출시 증거로 충족되기 전에는 저장값이 `true`여도 실효값은 `false`이며, 켜기(`true`) 요청은 `409 release_prerequisite_unmet`으로 거절한다(끄기 `false`는 항상 허용).
- **`O-05` (`bots.memory_restore_review`)**: `CONTRACTS.md` §26.4·§28의 로컬 소유자(`desktop_owner:`·`Local`) 명시 설정 및 개별 복구 검증을 유지한다. 화면이 준비되기 전까지 토글만으로 완료 처리하지 않는다.
- **`O-06` (`providers.multi_account_login`)**: `CONTRACTS.md` §26.7·§28의 서버·클라이언트 검증 순서(`#1983`, `#1985`–`#1987`, `#1989`)가 충족되기 전에는 저장값이 `true`여도 실효값은 `false`이며, 켜기(`true`) 요청은 `409 release_prerequisite_unmet`으로 거절한다(끄기 `false`는 항상 허용).
- **`O-07` (`providers.agy_read_only`)**: 실행 가능한 `/usr/bin/sandbox-exec` 검사를 유지한다.
- **`R-07` (기기 탐색)**: `CONTRACTS.md` §26.10의 소유자·기기·봇·비공개 대화 범위와 `mobile:standard` 경계, §28 `personal_assist.device_query` 표지를 그대로 따른다.

`[미확인]` 위 과거 선행 이슈(`#816`, `#817`, `#1983`, `#1985`–`#1987`, `#1989`)의 종결·병합 증빙은 이번 문서 PR 범위에서 독립 재확인하지 않았다. 출시 전에 별도 증거로 확인한다.

### 3.2 Class A/B 경계와 Unship 조건 (`ADR-0002` §2.3)

| 대상 | 부류 | Unship 조건 |
|---|---|---|
| 설정 우선순위 검증, 키별 쓰기 주체 검사, 출시 선행 조건 강제 게이트, `O-09` 필수 신원·과금 검증, `O-07` 샌드박스 미지원 시 fail-closed 거절(Unship 시 원래 `CAPABILITY_UNAVAILABLE_CODE` 거절 복원), `R-06`/`R-07` 직접 호출 `501` fail-closed | A (영구) | 없음 |
| `O-07` macOS Seatbelt 래퍼와 프로브(`server-rs/crates/af-desk-server/src/providers/agy_sandbox_profile.rs`) | B (삭제 가능) | `docs/adr/0002-deletable-harness-working-bots-and-rust-core.md:47` 및 `server-rs/crates/af-desk-server/src/providers/agy_sandbox_profile.rs:15` 조건(업스트림 `agy` CLI가 OS Seatbelt 래퍼 없이 파일시스템·네트워크 격리를 강제하는 네이티브 read-only 권한 잠금을 제공) 충족 시 단일 diff로 삭제 |
| `O-01`·`O-02` LSP 수퍼바이저 및 `afdesk_lsp` 브리지 | B (삭제 가능) | `server-rs/crates/af-desk-server/src/lsp_manager/mod.rs:50-52`와 `ADR-0023` §2.5 조건(3프로바이더의 Class A 격리 내 네이티브 읽기 전용 LSP 지원 또는 3~6개월 또는 200턴 이상 실측 효용 미미) 충족 시 단일 diff로 삭제 |
| `AFDESK_B_OFF`·`AFDESK_LSP_OFF` 끄기 분기 및 레거시 환경변수 폴백 | B (삭제 가능) | 소유자 설정 마이그레이션과 해당 기능의 Class B 해제가 끝나면 폴백 분기만 제거한다. 제거 뒤에도 기본 꺼짐과 필수 A 보안 검사는 유지한다 |

## 4. 대안 비교

| 대안 | 장점 | 단점·위험 | 결정 |
|---|---|---|---|
| **명시적 옵트인 유지 + §28 정합 별도 탐색 계약 (채택)** | 기존 `capabilities` 스냅샷과 `501`/`503` 방어를 깨지 않으면서 소유자가 실행 전에 지원·허용 상태를 안다 | 별도 DTO·스키마·테스트 갱신이 필요하다 | **채택** |
| `O-01`–`O-08` 일괄 기본 활성화 | 초기 조작 단계가 줄어든다 | 외부 실행·다운로드·기억 복원·계정 전환 등 보안 민감 경로를 동의 없이 연다 | 기각 |
| `capabilities` `available` 항목에 메타데이터 삽입 | 추가 경로 없이 한 번에 조회할 수 있다 | `server-rs/crates/af-desk-server/tests/capability_contract.rs:604-620`의 단일 필드 불변식과 기존 클라이언트를 깨뜨린다 | 기각 |
| `R-07`을 §28 `personal_assist.device_query` 면제 목록에 추가 | 첫 허용 전에도 탐색을 호출할 수 있다 | §28과 PR 16 설계를 모두 변경해야 한다 | 기각 |
| `GET` 쿼리로 기기 탐색 | HTTP 의미가 단순해 보인다 | 비공개 `deviceId`·`botId`·`conversationId`가 URL 쿼리 로그에 남을 수 있다 | 기각 |

## 5. 검증 기준

- 문서 PR 검증: `sh tools/test-g6-docs-structure.sh`, `sh tools/lint-diff.sh --staged`, `sh tools/lint-diff.sh --diff origin/main..HEAD`, 형식 모델 3종(`abort_model`, `gates_model`, `personal_access_model` diff 0).
- 후속 구현 PR은 `O-01`–`O-08` 각각의 ON·OFF 효과 시험, `O-09` `CANARY_CACHE_TTL` 우회 ON·OFF 시험, `R-06`·`R-07` 사전 탐색 및 직접 호출 `501`·`503` 회귀 시험, `PATCH /api/settings` 주체 거절 시험(`mobile:standard`, `ssh_attach:`), `gen-ts-contracts --check`, `settings-effect-gate`를 통과해야 한다.
- 유료 모델 호출, 외부 다운로드, 실계정 전환, 사용자 설정 변경은 모든 자동 시험에서 금지한다.
