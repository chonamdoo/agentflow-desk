# ADR-0037: 옵트인 기능 7묶음 롤아웃, 보안 게이트 보존 및 읽기 전용 사전 탐색 계약

- **상태**: 제안 (Proposed)
- **날짜**: 2026-12-22
- **기준 커밋**: `origin/main@17bf20bd0` (감사 입력 `wave2-g7-codex-design.md`, 기준 `934e0f950`)
- **적용 범위**: `docs/adr/`, `design/SPEC/CONTRACTS.md`(§28·§50), 후속 구현(`af-protocol`, `af-desk-tools`, `app/packages/contracts`, `af-desk-db`, `af-desk-server`, `@codeden/web`)
- **관련 ADR**: [`ADR-0001`](0001-coding-and-design-principles.md), [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0008`](0008-design-system-ssot-and-shared-components.md), [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md), [`ADR-0027`](0027-desk-capability-flags-and-fail-closed-gate.md), [`ADR-0028`](0028-agy-first-class-provider-and-terms-boundary.md), [`ADR-0029`](0029-end-to-end-wiring-gates.md), [`ADR-0035`](0035-promise-ledger-and-single-policy-function.md)
- **관련 이슈**: `#2371` (`O-01`–`O-09`, `R-06`, `R-07`)

**결정 한 줄:** 이번 단계에서는 기존에 꺼 둔 `O-01`–`O-08` 옵트인 기능을 자동으로 켜지 않고 명시적 동의와 필수 안전 검사를 유지하며, `O-09`의 필수 구독 검증을 보존하고, `R-06`·`R-07` 읽기 전용 사전 탐색만 새 기능 표지 ID 추가 없이 기본 개방한다.

---

## 1. 배경 및 현재 확인 사실

이슈 `#2371`의 7개 기능 표지는 이미 `CapabilityId`에 등록돼 있다. `AFDESK_LSP_DIRECT_DOWNLOAD`와 `AFDESK_CLAUDE_LIVE_PREFLIGHT`는 그 7개 ID 밖의 운영 제어다.

| 항목 | 확인한 사실 | 근거 |
|---|---|---|
| `lsp.manager` / `lsp.bridge` (`O-01`, `O-02`) | `AFDESK_LSP_ENABLED=1` 또는 `settings.lsp.enabled == true`로 옵트인하며, `AFDESK_B_OFF=1`·`AFDESK_LSP_OFF=1`이면 꺼진다 | `server-rs/crates/af-desk-server/src/capability/misc.rs:42-108`, `:301-319` |
| `AFDESK_LSP_DIRECT_DOWNLOAD` (`O-08`) | 값이 `1`이 아니면 `StrictOfflineRejectSource`로 외부 다운로드를 거절한다 | `server-rs/crates/af-desk-server/src/lsp_manager/install.rs:32`, `:1237`, `:1262-1269` |
| `sessions.conversation_quote` (`O-03`) | `settings.sessions.conversationQuote == true`가 아니면 `disabled`다 | `server-rs/crates/af-desk-server/src/capability/sessions.rs:3-31`, `:98` |
| `sessions.approved_recall` (`O-04`) | `settings.sessions.approvedRecall == true`가 아니면 `disabled`다 | `server-rs/crates/af-desk-server/src/capability/sessions.rs:34-55`, `:106` |
| `bots.memory_restore_review` (`O-05`) | `settings.bots.memoryRestoreReview == true`가 아니면 `disabled`다 | `server-rs/crates/af-desk-server/src/capability/bots.rs:6-26`, `:118` |
| `providers.multi_account_login` (`O-06`) | 현재 `AFDESK_MULTI_ACCOUNT_LOGIN_AVAILABLE` 환경변수로만 제어한다 | `server-rs/crates/af-desk-server/src/capability/misc.rs:340-344`, `:359-371` |
| `providers.agy_read_only` (`O-07`) | 설정·환경변수 옵트인 외에 `/usr/bin/sandbox-exec` 실행 가능 여부를 검사한다. 현재 `agy_pm_sandbox_support_for_opt_in`은 `Some(false)`여도 환경변수 확인으로 내려간다 | `server-rs/crates/af-desk-server/src/capability/misc.rs:32-40`, `:266-270`, `server-rs/crates/af-desk-server/src/providers/agy_sandbox_profile.rs:13`, `:224-230`, `:281-316` |
| `AFDESK_CLAUDE_LIVE_PREFLIGHT` (`O-09`) | 비테스트 일반 실행에서 이미 자동 활성화되며, 환경변수가 `1`이면 추가 강제 검사를 수행한다 | `server-rs/crates/af-desk-server/src/providers/claude_auth.rs:29`, `:2058-2073` |
| LSP 플랫폼 제약 (`R-06`) | 비-macOS `sourcekit-lsp` 설치 미리보기는 `501 unsupported_platform`으로 거절한다. 반면 한 프로브 경로는 `override_binary` 검사를 플랫폼 검사보다 먼저 수행한다 | `server-rs/crates/af-desk-server/src/lsp_manager/install.rs:698-726`, `:1939-1945` |
| 기기 조회 제약 (`R-07`) | `QueryKind`는 `calendar_busy`·`contact_selected` 두 값이며 미지원 기기는 `501 unsupported_device`로 거절한다. 소유자가 호출 전에 지원·허용 교집합을 조회할 경로가 없다 | `server-rs/crates/af-desk-server/src/personal_connections/device.rs:50-63`, `:349`, `:1080-1088` |
| 기능 표지 스냅샷 제약 | `t1_snapshot_capabilities_list_every_capability_id`는 `available` 항목의 필드 수가 정확히 1개(`state`)인지 검증한다 | `server-rs/crates/af-desk-server/tests/capability_contract.rs:604-620` |

## 2. 결정: 기능별 롤아웃 정책

### 2.1 기능 결정 표

| ID | 기능 | 현재 동작 | 결정 |
|---|---|---|---|
| `O-01` | `lsp.manager` | 설정 또는 환경변수 옵트인 | 명시적 옵트인 유지 |
| `O-02` | `lsp.bridge` | 매니저 옵트인 공유 + 턴 단위 제한 | 매니저 아래 명시적 옵트인 유지 |
| `O-03` | `sessions.conversation_quote` | 기본 꺼짐 | 명시적 옵트인 유지 |
| `O-04` | `sessions.approved_recall` | 기본 꺼짐 | 선행 조건 게이트를 동반한 명시적 옵트인 |
| `O-05` | `bots.memory_restore_review` | 기본 꺼짐 | 로컬 소유자의 명시적 옵트인 유지 |
| `O-06` | `providers.multi_account_login` | 환경변수 제어 | 출시 검증 증거 확보 뒤 소유자의 명시적 옵트인 |
| `O-07` | `providers.agy_read_only` | 설정·환경변수 + OS 샌드박스 | 필수 OS 검사 아래 명시적 옵트인 |
| `O-08` | 직접 LSP 다운로드 (`AFDESK_LSP_DIRECT_DOWNLOAD`) | 환경변수 제어, 기본 오프라인 | 로컬 소유자의 명시적 옵트인 + 설치별 승인 |
| `O-09` | 실시간 구독 사전 검사 (`AFDESK_CLAUDE_LIVE_PREFLIGHT`) | 일반 프로덕션에서 자동 활성 | 필수 계정 검증 보존 + 선택형 강제 검사 분리 |
| `R-06` | LSP 플랫폼·설치 가능 탐색 | 일부 정보만 노출 | 권한 있는 조회에 한해 기본 개방 |
| `R-07` | 기기 조회 지원·허용 탐색 | 소유자용 사전 탐색 부재 | 권한 있는 읽기 전용 조회에 한해 기본 개방 |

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

`O-09`의 필수 계정 검증은 계정 신원과 과금 경계를 지키므로 끄기 대상이 아니다. 강제 재검사(`providers.claudeForceLivePreflight`)만 선택형 운영 설정으로 분리한다.

`R-06`과 `R-07` 탐색은 실행 파일 설치, 언어 서버 기동, 프로바이더 실행, 기기 조회를 수행하지 않는다. 따라서 권한 있는 호출자에게 기본 개방한다.

### 2.3 설정 우선순위와 불변식

모든 `O` 계열 선택 기능은 아래 순서를 따른다.

1. 전역 안전 스위치와 Class B 끄기 스위치(`AFDESK_B_OFF=1`, 기능별 `*_OFF=1`).
2. 필수 플랫폼·의존성·보안 검사(OS 샌드박스, 계정 신원·과금 검증, SHA-256 무결성 검증).
3. 권한 있는 소유자가 저장한 설정값(`PATCH /api/settings`). 저장된 `false`는 긍정 레거시 환경변수보다 우선한다.
4. 호환용 레거시 환경변수 폴백. 설정값이 부재(`null` 또는 미기재)할 때만 읽는다.
5. 선택적 부작용 기능의 기본 꺼짐(`false`).

필수 보안 검사는 이 우선순위로 끌 수 없다. `providers.agyReadOnlySandbox`처럼 현재 `Some(false)`가 환경변수로 떨어지는 경로는 후속 서버 구현에서 3순위가 4순위를 덮도록 정렬한다.

### 2.4 기능 표지 스키마 불변과 탐색 분리

- 새 기능 표지 ID는 추가하지 않는다. `capabilities.schema`는 `1`을 유지한다.
- `available` 항목 안에 메타데이터를 넣지 않는다(`capability_contract.rs:604-620` 준수).
- 탐색과 운영 상태는 별도 계약(`design/SPEC/CONTRACTS.md` §50)으로 노출한다.
  - 운영 상태: `GET /api/settings/feature-status`(소유자 전용, 부작용 0건).
  - LSP 사전 탐색(`R-06`): `GET /api/lsp/status` 확장 필드(`platformSupported`, `queryAvailable`, `directDownloadEnabled`, `installMode`, `unavailableCode`).
  - 기기 사전 탐색(`R-07`): `POST /api/personal-connections/device/discovery`(비공개 식별자의 URL 로그 노출 방지, `availableKinds = supportedKinds ∩ allowedKinds`).

## 3. 출시 선행 조건과 Class A/B 경계

### 3.1 출시 선행 조건

- **`O-04` (`sessions.approved_recall`)**: `CONTRACTS.md` §28·§34에 적힌 `#816`·`#817` 선결 조건이 충족되고 재검증되기 전에는 `available`로 열지 않는다.
- **`O-05` (`bots.memory_restore_review`)**: `CONTRACTS.md` §26.4·§28의 로컬 소유자 명시 설정 및 개별 복구 검증을 유지한다. 화면이 준비되기 전까지 토글만으로 완료 처리하지 않는다.
- **`O-06` (`providers.multi_account_login`)**: `CONTRACTS.md` §26.7·§28에 적힌 서버·클라이언트 검증 순서(`#1983`, `#1985`–`#1987`, `#1989`) 완료 전에는 기본 꺼짐을 유지한다.
- **`O-07` (`providers.agy_read_only`)**: 실행 가능한 `/usr/bin/sandbox-exec` 검사를 유지한다.
- **`R-07` (기기 탐색)**: `CONTRACTS.md` §26.10의 소유자·기기·봇·비공개 대화 범위와 `mobile:standard` 경계를 그대로 따른다.

`[미확인]` 위 과거 선행 이슈(`#816`, `#817`, `#1983`, `#1985`–`#1987`, `#1989`)의 종결·병합 증빙은 이번 문서 PR 범위에서 독립 재확인하지 않았다. 출시 전에 별도 증거로 확인한다.

### 3.2 Class A/B 경계와 Unship 조건 (`ADR-0002` §2.3)

| 대상 | 부류 | Unship 조건 |
|---|---|---|
| 설정 우선순위 검증, 소유자 권한 검사, `O-09` 필수 신원·과금 검증, `O-07` OS 샌드박스 검사, `R-06`/`R-07` 직접 호출 `501` fail-closed | A (영구) | 없음 |
| `O-01`·`O-02` LSP 수퍼바이저 및 `afdesk_lsp` 브리지 | B (삭제 가능) | `server-rs/crates/af-desk-server/src/lsp_manager/mod.rs:50-52`와 `ADR-0023` §2.5 조건(3프로바이더의 Class A 격리 내 네이티브 읽기 전용 LSP 지원 또는 3~6개월·200턴 실측 효용 미미) 충족 시 단일 diff로 삭제 |
| `AFDESK_B_OFF`·`AFDESK_LSP_OFF` 끄기 분기 및 레거시 환경변수 폴백 | B (삭제 가능) | 소유자 설정 마이그레이션과 해당 기능의 Class B 해제가 끝나면 폴백 분기만 제거한다. 제거 뒤에도 기본 꺼짐과 필수 A 보안 검사는 유지한다 |

## 4. 대안 비교

| 대안 | 장점 | 단점·위험 | 결정 |
|---|---|---|---|
| **명시적 옵트인 유지 + 별도 탐색 계약 (채택)** | 기존 `capabilities` 스냅샷과 `501` 방어를 깨지 않으면서 소유자가 실행 전에 지원·허용 상태를 안다 | 별도 DTO·스키마·테스트 갱신이 필요하다 | **채택** |
| `O-01`–`O-08` 일괄 기본 활성화 | 초기 조작 단계가 줄어든다 | 외부 실행·다운로드·기억 복원·계정 전환 등 보안 민감 경로를 동의 없이 연다 | 기각 |
| `capabilities` `available` 항목에 메타데이터 삽입 | 추가 경로 없이 한 번에 조회할 수 있다 | `capability_contract.rs:604-620`의 단일 필드 불변식과 기존 클라이언트를 깨뜨린다 | 기각 |
| `GET` 쿼리로 기기 탐색 | HTTP 의미가 단순해 보인다 | 비공개 `deviceId`·`botId`·`conversationId`가 URL 쿼리 로그에 남을 수 있다 | 기각 |

## 5. 검증 기준

- 문서 PR 검증: `sh tools/test-g6-docs-structure.sh`, `sh tools/lint-diff.sh --staged`, `sh tools/lint-diff.sh --diff origin/main..HEAD`.
- 후속 구현 PR은 `O-01`–`O-09` 각각의 ON·OFF 효과 시험, `R-06`·`R-07` 사전 탐색 및 직접 호출 `501` 회귀 시험, `gen-ts-contracts --check`, `settings-effect-gate`를 통과해야 한다.
- 유료 모델 호출, 외부 다운로드, 실계정 전환, 사용자 설정 변경은 모든 자동 시험에서 금지한다.
