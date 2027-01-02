# ADR-0038: 고객 프로젝트 완료 검사 — 승인된 명령만 실행하고, 최대 3회까지 실패를 돌려준다

- **상태**: 채택 (Accepted). 2026-12-22 소유자가 결정 13개를 승인했다.
- **날짜**: 2026-12-22
- **기준 커밋**: `3f39b2320`
- **구현 상태**(2027-01-01 확인): 서버 `#2990`, 대화별 스위치 `#3070`, 웹 `#3739`, Android `#3025`, iOS `#3026`, Mac `#3922`가 병합됐다. 표지 `sessions.completion_checks`는 아직 `disabled`이고, 배포 빌드에는 이를 켜는 설정이 없다. 켜는 함수는 시험 빌드에만 있다(`completion_checks.rs`의 `is_capability_enabled`).
- **적용 범위**: `docs/adr/`, `design/SPEC/CONTRACTS.md`(§28·§51), `design/model/src/bin/completion_check_model.rs`, 후속 구현(`#2526` 서버·DB·프로토콜 및 `#2526` 하위 화면 이슈 `#2547`–`#2550`)
- **관련 ADR**: [`ADR-0001`](0001-coding-and-design-principles.md), [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0008`](0008-design-system-ssot-and-shared-components.md), [`ADR-0013`](0013-provider-adapter-interface-and-registry.md), [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md), [`ADR-0027`](0027-desk-capability-flags-and-fail-closed-gate.md), [`ADR-0028`](0028-agy-first-class-provider-and-terms-boundary.md), [`ADR-0035`](0035-promise-ledger-and-single-policy-function.md)
- **관련 이슈**: `#2525`(계약·모델·ADR), `#2526`(구현), `#2547`(웹), `#2548`(Mac GPUI), `#2549`(Android), `#2550`(iOS)

**결정 한 줄:** 프로젝트마다 기본 꺼짐으로 두고, 소유자가 내용을 보고 승인한 `checks` 명령만 파일이 바뀐 정상 코딩 턴 뒤에 실행하며, 실패하면 같은 세션에 최대 3번 자동 턴으로 돌려주되 `af` 원장·`run.done`은 바꾸지 않는다(전체 Class B).

---

## 1. 배경 및 결정 당시 확인 사실

이 절의 줄 번호와 "없다"는 서술은 기준 커밋 `3f39b2320`에서 확인한 값이다. 이후 구현은 §6에 적는다.

결정 당시 일반 Desk 코딩 세션은 모델 턴이 끝나도 고객 저장소가 정한 검사(`checks`)를 자동으로 돌리지 않았다. 반대로 저장소를 여는 것만으로 임의 명령을 돌리면 공급망·권한 위험이 크고, 실패를 끝없이 되돌리면 비용이 새거나 사용자 입력을 가로챈다.

| 확인한 사실 | 근거 |
|---|---|
| 프로젝트 설정 `checks` 상한 20개, 기본 시간 600초, 최대 3600초, 명령 길이 2000자 | `server-rs/crates/af-desk-db-base/src/project_config.rs:12-15` |
| 설정 읽기와 검증 함수는 `diagnose_project_config`다 | `server-rs/crates/af-desk-db-base/src/project_config.rs:188` |
| 공장 루프의 `maxFixAttempts` 기본값과 상한은 `2`(`MAX_FACTORY_FIX_ATTEMPTS`)다 | `app/packages/contracts/src/factory-api.ts:353`, `app/packages/contracts/src/checks.ts:7` |
| 일반 세션 턴 시작 경로는 `spawn_session_turn_with_provenance`다 | `server-rs/crates/af-desk-server/src/session_runner.rs:8338` |
| `TurnProvenance`는 `attended`와 `grant`만 가지며 `AutonomyLevel`을 갖지 않는다. `build_session_autonomy_input`은 현재 설정만 읽는다 | `server-rs/crates/af-desk-server/src/policy_shadow.rs:149`, `:960`, `server-rs/crates/af-policy/src/lib.rs:140-159` |
| `resolve_unattended_automation_stop_flags`는 비자동화 세션에서 `(false, false)`를 반환하고 `projects.kill_switch`를 읽지 않는다. 프로젝트 정지는 `set_project_kill_switch`(`POST /api/projects/:projectId/kill-switch`)와 `update_project`(`PATCH /api/projects/:id`) 두 경로가 `projects.kill_switch`에 저장한다 | `server-rs/crates/af-desk-server/src/policy_shadow.rs:1941`, `:1982-1985`, `server-rs/crates/af-desk-db-delivery/src/factory.rs:1168`, `server-rs/crates/af-desk-server/src/factory/mod.rs:255`, `:568`, `server-rs/crates/af-desk-db/src/write.rs:468-473`, `server-rs/crates/af-desk-server/src/routes_batch2/projects_settings.rs:347` |
| `usage_ledger`에는 `origin` 열이 없고 기존 `turn_kind` 열(기본 `'normal'`, `CHECK` 제약 없음)이 있다. 현재 세션 턴 기록은 `turn_kind: None`을 넘긴다 | `server-rs/crates/af-desk-db/migrations/20261204090000_usage_cache_metrics/migration.sql:1`, `server-rs/crates/af-desk-db-usage/src/write_usage.rs:110`, `:620-621`, `:656`, `:676`, `:704`, `server-rs/crates/af-desk-db/src/read.rs:2462`, `server-rs/crates/af-desk-server/src/session_runner.rs:6639` |
| 소유자 승인 주체 판정 함수는 `is_owner_approval_actor`(`desktop_owner:`, `ssh_attach:`)다 | `server-rs/crates/af-desk-server/src/oncall_repro.rs:381` |
| `af-desk-server`의 `reap_process_group_async`는 `is_safe_child_pgid`와 생존 여부만 본다(살아 있는 서버의 보유 자식 핸들 정리용). 재시작 뒤 검증에 쓸 `current_boot_id`와 `lstart` 조회는 `af-qa-node`에 있으며 `af-desk-server/Cargo.toml`은 아직 이에 의존하지 않는다. macOS 실측에서 `sh -c "sleep 5"`의 `comm`은 `exec` 뒤 바뀌고 시스템 셸 환경 변수는 `ps`로 읽히지 않으므로 `exe`/`comm`과 환경 표식은 쓰지 않는다 | `server-rs/crates/af-desk-server/src/providers/drivers.rs:2410`, `:2517`, `server-rs/crates/af-qa-node/src/executor.rs:904`, `:959` |
| 오프라인 백업 복원 정화 함수 `sanitize_and_verify_restored_desk_db`는 `post_restore_generation`을 새 UUID로 바꾸고 `estop_epoch`*(전역 E-Stop은 `#5237`·`ADR-0035 §11.1`으로 폐기 결정; 내부 승인·복원 세대 번호 `estop_epoch`는 DB 열·와이어 서명 필드를 유지하고 Rust 내부 접근 함수만 중립 이름으로 분리)*를 1 올린다 | `server-rs/crates/af-desk-server/src/host_adopt.rs:1755`, `:2507`, `:2530` |
| `redact_sensitive_text`는 `DEFAULT_PREVIEW_LIMIT = 200`으로 잘라 8KB 전달에 쓸 수 없다. `redact_sensitive_text_untruncated`는 200자 절단 없이 비밀을 가린다 | `server-rs/crates/af-redact/src/lib.rs:58`, `server-rs/crates/af-redact/src/lib.rs:2134`, `server-rs/crates/af-redact/src/lib.rs:2141` |
| `ProviderDescriptor`는 정적 능력 표다. `Capabilities`에는 현재 일반 코딩 세션 이어 보내기 필드가 없다(`supports_isolated_bot_resume`는 격리 봇 전용이다) | `server-rs/crates/af-desk-server/src/providers/mod.rs:725`, `server-rs/crates/af-desk-server/src/providers/mod.rs:1110-1122` |
| `settings.json`의 `projects.<pid>` 검증기 `validate_project_override_entry`는 현재 `completionChecks` 키를 따로 막지 않는다 | `server-rs/crates/af-desk-db-base/src/settings.rs:1651` |
| 직접 API 런타임은 소유자가 시작하지 않은 턴을 거절한다(`direct_api_owner_only_required`) | `design/SPEC/CONTRACTS.md` §26.7(`P14`) |
| 기능 표지 `capabilities.schema`는 `1`이며, `available` 항목은 단일 필드 불변식을 따른다 | `design/SPEC/CONTRACTS.md` §28 |

## 2. 대안 비교

최종 채택안(옵트인·명령 승인·최대 3회 자동 반환·Class B 격리)의 장단점과 다른 선택지를 함께 비교한다.

| 대안 | 영향 범위 | 장점 | 단점·위험 | 판정 |
|---|---|---|---|---|
| **A. 프로젝트별 옵트인 + 소유자 명령 승인 + 최대 3회 자동 반환 (채택)** | DB 표 1개, `settings.json` 전용 키, `ProviderDescriptor` 능력 필드 1개, `sessions.completion_checks` 표지, 웹 설정·4앱 결과 UI | 미승인 명령 실행이 0건이다. 통과 시 추가 모델 호출이 0회다. 사용자 우선·정지·권한 축소가 모델로 검증된다. `AFDESK_B_OFF=1`과 표지로 즉시 끌 수 있다 | 사용자가 처음에 직접 켜고 승인해야 한다. 명령이 바뀔 때마다 재승인이 필요하다. 고객 CLI 종료 훅과 겹치면 검사가 두 번 돌 수 있다(안내로 완화). 자동 턴 최대 3회분의 비용이 생길 수 있다 | **채택** |
| **B. 기본 켜짐 + 저장소 `checks` 자동 실행** | 서버 턴 종료 경로, 보안 모델 | 설정 단계가 없다 | 저장소를 열거나 pull 한 것만으로 임의 명령이 실행된다. 신뢰 경계 위반이다 | 기각 |
| **C. 검사만 1회 실행하고 자동 반환 없음** | DB·API·UI 일부 | 자동 턴 비용과 루프 위험이 0이다 | 실패를 고치는 핵심 편익이 사라진다. 사용자가 매번 실패 로그를 복사해 다시 보내야 한다 | 기각 |
| **D. 경로별 검사 선택(문서만 수정 시 생략)** | 파일 분류기, 프로젝트 설정 스키마, 오판 위험 | 사소한 변경에서 검사 시간이 줄어든다 | 경로 규칙 오판으로 깨진 빌드·문서 검사를 놓친다. 고객이 정한 `checks`의 의미가 흐려진다 | 기각 |
| **E. `af` 원장/`run.done`과 통합** | 코어 원장 계약, `CONTRACTS.md` §0–§6, §9 | 완료 판정이 한 곳으로 보인다 | 일반 Desk 세션과 `af` 코딩 run의 층이 섞인다. 고객 검사 실패가 `af` 상태를 오염시킨다 | 기각 |
| **F. 직접 API 런타임도 자동 반환 허용** | `§26.7 P14`, `policy_model` | 모든 런타임에서 동작이 같다 | 소유자가 시작하지 않은 유료 API 호출을 열어 `P14` 약관·비용 경계를 깬다 | 기각 |

**채택안의 감수 사항(trade-off):** 소유자의 초기 승인 수고, 명령 변경 시 재승인, 고객 CLI 훅과의 중복 실행 가능성, 자동 턴 최대 3회 비용을 감수한다. 대신 미승인 실행 0건, 조기 중단(`no_progress`), 사용자 우선, 권한 비확대, Class B 전체 삭제 가능성을 확보한다.

## 3. 결정

2026-12-22 소유자가 `#2525`의 결정 13개를 모두 승인했다. 상세 규약은 [`design/SPEC/CONTRACTS.md`](../../design/SPEC/CONTRACTS.md) §51이 정본이다.

1. **켜는 방법**: 기본 꺼짐. 프로젝트별 옵트인. 웹 프로젝트 설정에서 소유자가 켜고 승인한다. 결과는 웹·Mac·Android·iOS에서 본다. 표지 `sessions.completion_checks`는 구현·검증 완료 전까지 `disabled`다.
2. **명령 신뢰**: 소유자(`is_owner_approval_actor`)가 내용을 보고 승인한 SHA-256 해시와 일치할 때만 실행한다. 바뀌면 다시 승인받는다. `PATCH /api/settings`로 `projects.<pid>.completionChecks`를 보내면(부모 객체 우회 포함) `400 invalid_settings_patch`로 거절한다. 기능 표지 `sessions.completion_checks`가 `disabled`인 동안에도 소유자 승인 철회는 `DELETE /api/projects/:projectId/completion-checks`(게이트 예외)로 허용한다.
3. **실행 조건**: 정상 종료한 쓰기 가능 코딩 턴에서 코드 지문이 바뀌었을 때만 연쇄를 시작한다. 그 밖의 턴은 검사 0, 자동 턴 0이다.
4. **작은 작업**: 문서·문구 변경도 검사를 건너뛰지 않는다. 통과하면 모델 호출은 0회다.
5. **상한과 영속성**: 반환은 최대 3회다. 대화별 `untilChecksPass`·`checkRounds`로 끄거나 1–3회로 줄일 수 있고 기본값은 켜짐·3회다(§51.4.1). 같은 (코드 지문, 실패 서명)이면 조기 중단한다. 횟수·해시·마지막 결과·`auto_turn_ids_json`·원래 권한(`origin_elevation_grant`, `origin_autonomy`)·`estop_epoch`*(내부 승인·복원 세대 번호, DB 열·와이어 서명 필드는 유지하고 Rust 내부 접근 함수만 중립 이름으로 분리)*·`stop_detail`·프로세스 신원 4열(`check_pgid`, `check_boot_id`, `check_leader_lstart`, `check_restore_generation`, 전수 `NULL` 또는 전수 `NOT NULL`)은 `completion_check_chains` 표에 저장한다.
6. **사용자 우선**: 검사 중·대기 중 사용자 메시지나 취소가 오면 자동 재시도를 멈추고, `retry_queued` 상태면 대기 턴도 같은 트랜잭션에서 지운다. `retry_running` 상태는 `cancel`(및 전환기 레거시 `estop`, `#5237`·`ADR-0035 §11`으로 전역 E-Stop 폐기) 외에는 즉시 닫지 않고 자동 턴 종료 시 닫는다.
7. **정지와 권한**: `host_boot_hold`(대기) > `project_paused`(`projects.kill_switch` 직접 조회 및 `set_project_kill_switch`·`update_project` 두 경로의 동일 트랜잭션 기록; `server-rs/crates/af-desk-server/src/completion_checks.rs:1226`은 `scope_paused: false` 고정), `provider_disabled`, `usage_limit`(사건 시점 미기록, 자동 턴 시작 직전 판정 전용), `policy_denied`(§30.2 순서 1–7 거부 코드와 `stop_detail` 기록), `AFDESK_B_OFF=1`·표지 비활성(`feature_disabled`, 부팅 정리·대기 턴 삭제·재활성 후 비재개)을 시작 지점마다 다시 확인한다. *(전역 E-Stop은 `#5237`·`ADR-0035 §11`으로 폐기 결정됐으나 PR 3 이행 전까지 기존 차단을 유지하며, 내부 승인·복원 세대 번호 `estop_epoch` 고정·재확인만 유지한다.)* 자동 턴은 DB에 고정한 `origin_elevation_grant`와 `origin_autonomy`를 각각 `narrow_elevation_grant`와 `min`으로 좁힌 값만 쓰며(`attended: false`), 무인 쓰기 불가(`read_only`·`supervised`)면 자동 턴 없이 `failed`/`retry_unavailable`(`stop_detail = 'unattended_write_unavailable'`)로 닫는다.
8. **비용과 직접 API**: 자동 턴 사용량은 기존 표·열을 바꾸지 않고 기존 `usage_ledger.turn_kind` 열에 `"completion_check"`를 기록해 따로 합산하며 `usage_ledger.initiator_kind`(§26.7)는 바꾸지 않는다. 자동 턴 ID 목록은 `completion_check_chains.auto_turn_ids_json`에 저장한다. 직접 API 런타임은 `§26.7 P14`에 따라 자동 재시도를 빼고 결과만 남긴다.
9. **전달 내용**: 실패한 명령·종료 코드·시간 초과·로그 끝 8KB(8,192바이트)만 신뢰하지 않는 자료로 표시해 보낸다. 기존 `redact_sensitive_text`는 200자 절단(`DEFAULT_PREVIEW_LIMIT`)이 있어 쓰지 않고, **`redact_sensitive_text_untruncated`**로 먼저 비밀을 가린 뒤 끝 8KB를 UTF-8 경계에서 자른다.
10. **완료 의미**: 결과는 `passed`("검사 명령 통과", 2027-01-01 §7에서 문구 변경), `failed`("검사 실패"), `not_run`("실행하지 못함") 세 가지뿐이며 `run.done`과 `af` 원장을 바꾸지 않는다.
11. **중복 실행**: 고객 CLI 종료 훅을 찾거나 끄지 않는다. 설정 화면에서 `duplicateHookNotice: true`로 알린다.
12. **프로바이더 분기 금지(서술자 전용)**: 어떤 코드도 프로바이더 이름 문자열로 동작을 가르지 않는다. 같은 세션 이어 보내기 가능 여부와 직접 API 여부는 모두 정적 서술자(`ProviderDescriptor.capabilities`)와 레지스트리 등록부로만 판정한다. 이어 보내기는 `#2526`이 추가한 전용 불리언 필드 `supports_session_continuation`으로 판정한다(`supports_isolated_bot_resume`는 격리 봇 전용이므로 재사용하지 않는다).
13. **실행 환경 (규칙 A·B·C)**: 세션 작업 폴더에서 서버 비밀 환경 변수를 빼고 `PATH`, `HOME`, `LANG`, `TMPDIR`, `CI=1`만 넘긴다. 프로젝트당 동시 1개. (A) 살아 있는 서버의 중단(`cancel`·`user_message`·`project_paused`·`provider_disabled`·`approval_changed`; 전역 `estop`은 `#5237`·`ADR-0035 §11`으로 폐기 결정됐으며 PR 3 이행 전까지 기존 차단 유지)과 시간 초과는 보유한 미수확 자식 핸들과 `reap_process_group_async`로 즉시 정리한다(런타임 기능 비활성은 부팅 또는 다음 시작 지점에서 관측). (B) 재시작 뒤 저장된 `check_pgid`는 같은 부팅 ID(macOS `kern.bootsessionuuid`), 같은 `post_restore_generation`, 같은 `TZ=UTC LC_ALL=C` `lstart`(`SIGKILL` 직전 재검증 포함)일 때만 신호를 보낸다(`comm`·환경 표식 미사용). (C) 다른 부팅·복원·다른 `lstart`는 신호 0건으로 4열·`check_unverified_since`를 비우고 `check_pending`으로 이동한다. 같은 부팅·세대에서 그룹 생존·신원 미확인이면 신호 0건으로 4열을 유지하고 `check_unverified_since`(최초 1회 고정)를 기록한 뒤 `check_pending`으로 되돌리며 그룹 종료까지 프로젝트 새 검사를 막는다(기한은 대기 중인 모든 연쇄에 적용, 만료 시 `interrupted`·`stop_detail = 'check_group_unverified'`, 차단 유지). `check_running`에 4열이 모두 `NULL`이면 신호 0건으로 `check_pending`으로 되돌린다. 원격 호스트는 첫 버전에서 실행하지 않고 `not_run`/`remote_host`로 표시한다.

## 4. Class B 경계, 삭제(Unship) 조건, 끄는 방법

[`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md) §2.3에 따라 영구 코어(Class A)와 삭제 가능 보완(Class B)을 분리한다.

### 4.1 경계

| 대상 | 부류 | 격리 경계 |
|---|---|---|
| 완료 검사 연쇄 실행기, 검사 프로세스 기동·수확, 자동 반환 생성, 로그 끝 8KB 조립 | **Class B (삭제 가능)** | `completion_check` 전용 모듈 및 `sessions.completion_checks` 표지 |
| `completion_check_chains` DB 표와 전용 마이그레이션 | **Class B (삭제 가능)** | 단일 표(`af-desk-db/migrations/`), 기존 표·열 변경 0 |
| `GET/PUT/DELETE /api/projects/:projectId/completion-checks` 및 `settings.json` 전용 키 | **Class B (삭제 가능)** | `GET`/`PUT`은 `/api/projects/*/completion-checks` 정적 라우트 게이트(`DELETE`는 승인 철회를 위해 게이트 예외) |
| `af` 원장, `run.done`, `effective_policy`, `estop_epoch`(내부 승인·복원 세대 번호; 전역 `desk_flags.estop`은 `#5237`·`ADR-0035 §11`으로 폐기), `is_owner_approval_actor`, `redact_sensitive_text_untruncated`, `diagnose_project_config`, `reap_process_group_async`(살아 있는 핸들 전용), `current_boot_id`·`lstart` 조회(`af-qa-node`에서 공용화), `usage_ledger.turn_kind`, `projects.kill_switch` | **Class A (영구)** | 기존 코어 재사용만 하며, 복원 정화(`sanitize_and_verify_restored_desk_db`)의 `check_*` 4열 비움과 `set_project_kill_switch`·`update_project`의 연쇄 중단 기록은 단일 경계로 훅 연결한다 |

### 4.2 삭제(Unship) 조건

아래 둘 중 하나가 충족되면 완료 검사 모듈, `completion_check_chains` 표, `sessions.completion_checks` 라우트·설정을 단일 diff로 제거한다. 제거 뒤에도 `af` 원장, 일반 세션, 기존 `settings.json` 키는 그대로 동작한다.

1. 지원하는 모든 경유 프로바이더가 `ProviderDescriptor`에 등록된 네이티브·표준화된 종료 검사 + 실패 반환 계약을 제공하고, Desk가 별도 프로세스 그룹·해시·재시도 상태를 유지할 필요가 없어진다.
2. 출시 후 3~6개월 동안 실측 사용률(활성 프로젝트 수, 통과·수정 성공률)이 낮거나 중복 실행·비용 회귀 때문에 소유자가 폐기를 결정한다.

### 4.3 끄는 방법

| 범위 | 방법 | 효과 |
|---|---|---|
| 프로젝트 1개 | 표지 `available`일 때 `PUT /api/projects/:projectId/completion-checks` `{ "enabled": false }`, `disabled` 중에도 가능한 `DELETE /api/projects/:projectId/completion-checks` | 승인 해시를 지우고 열린 연쇄에 `approval_changed`를 기록한다(`DELETE`는 기능 표지 게이트 예외로 항상 철회 가능). 이후 검사·자동 턴 0 |
| 서버 전체(기능 표지) | `sessions.completion_checks`를 `Unavailable(Disabled)`로 유지 | `GET/PUT`은 `503 capability_unavailable`, `DELETE`는 소유자 승인 철회 허용, 턴 종료는 연쇄 미생성, 부팅 시 열린 연쇄는 `feature_disabled`로 닫고 대기 턴을 지운다. 기존 결과는 읽기만 남는다 |
| 서버 전체(환경변수) | `AFDESK_B_OFF=1` | 표지가 `disabled`가 되고 검사와 자동 턴이 0이다. 이 상태로 뜨면 열린 연쇄 전체를 `feature_disabled`로 닫고 대기 턴을 지우며, 런타임에도 다음 시작 지점(`check_pending`·`retry_queued`)에서 닫는다. 스위치를 내려도 닫힌 연쇄는 재개하지 않는다 |
| 스키마 되돌리기 | `completion_check_chains` 표 삭제 | 다른 표와 기능이 참조하지 않으므로 영향이 없다 |

## 5. 모델 검증 범위와 병합·생략 항목

모델: [`design/model/src/bin/completion_check_model.rs`](../../design/model/src/bin/completion_check_model.rs) (`completion_check_output.txt`: 757,521상태, 1,730,880전이, 반례 0, 순환 0, 도달 가능성 29/29, 변이 38/38).

### 5.1 상태·결과 1:1 대응

| 모델 | `CONTRACTS.md` §51 | 비고 |
|---|---|---|
| `Phase::CheckPending` | `check_pending` | 1:1 |
| `Phase::CheckRunning` | `check_running` | 1:1 |
| `Phase::RetryQueued` | `retry_queued` | 1:1 |
| `Phase::AutoTurn` | `retry_running` | 이름만 다르며 뜻은 1:1 |
| `Phase::Reported` | `reported` | 1:1 |
| `Phase::Start`, `Phase::UserTurn`, `Phase::Closed` | 연쇄 생성 전 단계·미생성 종료 | 연쇄 행이 없는 상태 |
| `Phase::Lost` | 없음 | `MutPendingInMemory` 검출용 침몰 상태(정상 모델 미도달) |
| `(Passed, None)` | `passed` / `null` | 1:1 |
| `(Failed, LimitReached)` | `failed` / `limit_reached` | 1:1 |
| `(Failed, NoProgress)` | `failed` / `no_progress` | 1:1 |
| `(Failed, RetryUnavailable)` | `failed` / `retry_unavailable` | 1:1 |
| `(NotRun \| Failed, Interrupted)` | `not_run \| failed` / `interrupted` | 규칙 C 기한 만료 시 `returned_count == 0`이면 `not_run`, `>= 1`이면 `failed` (`retry_running` 재시작은 `failed`/`interrupted`) |
| `(NotRun, ApprovalRequired)` | `not_run` / `approval_required` | 1:1 |
| `(NotRun \| Failed, CheckError)` | `not_run \| failed` / `check_error` | 도달 가능성 점검은 `not_run:check_error`만 포함 |
| `(NotRun \| Failed, Stopped(s))` | `not_run \| failed` / `stopped` + `stoppedBy` | 도달 가능성 점검은 `failed:stopped:*`만 포함 |

### 5.2 정지 사건 1:1 대응과 병합 항목

| §51 `stopped_by` | 모델 `Stop` | 비고 |
|---|---|---|
| `user_message` | `Stop::UserMessage` | 1:1 |
| `cancel` | `Stop::Cancel` | 1:1 |
| ~~`estop`~~ *(폐기, `#5237`)* | ~~`Stop::Estop`~~ | **2027-01-02 `#5237`·`ADR-0035 §11.1`:** 전역 E-Stop과 `Stop::Estop`은 폐기 결정(PR 4에서 정리 예정). 내부 승인·복원 세대 번호 `estop_epoch`(DB 열·와이어 서명 필드는 유지하고 Rust 내부 접근 함수만 중립 이름으로 분리) 고정·상승 재확인만 유지 |
| `project_paused` | `Stop::ProjectPaused` | 1:1 (기록 경로 `MutIgnorePause`와 미기록 재확인 `MutSkipPauseRecheck` 모두 검증) |
| `provider_disabled` | `Stop::ProviderDisabled` | 1:1 (사건 시점 미기록, 시작 지점 재확인 `MutIgnoreProviderBlock` 검증) |
| `usage_limit` | `Stop::UsageLimit` | 1:1 (사건 시점 미기록, `RetryQueued` 생성 허용, `auto_start` 재확인 `MutSkipUsageLimitRecheck` 검증) |
| `policy_denied` | `Stop::PolicyDenied` | §30.2 순서 2a–7 거부 코드 병합(사건 시점 미기록, `auto_start` 재확인 `MutSkipPolicyRecheck` 검증; `host_boot_hold`는 대기로 분리) |
| `approval_changed` | `Stop::ApprovalChanged` | 1:1 (사건 시점 미기록, 승인 철회·명령 변경·프로젝트 끄기 병합, `MutIgnoreApprovalChange`·`MutSkipApprovalCheck` 검증) |
| `feature_disabled` | `Stop::FeatureDisabled` | 런타임 및 부팅 시 `AFDESK_B_OFF=1`과 표지 비활성화 병합(`MutKeepOpenOnBOffBoot`, `MutKeepQueuedOnBOff`, `EV_B_OFF_CLEAR` 비재개 검증) |

**모델이 추가 검증하는 항목:**
- **규칙 A (살아 있는 서버 중단):** `CheckRunning` 중 `recorded_stop_event`는 보유한 자식 핸들을 정리(`live_cut_reaped_child`)한다. 변이 `MutLiveCutLeavesChild`는 `orphan = true`인 채 `Reported`로 닫아 실제 상태 불변식 `A2_live_cut_kills_child`를 깨뜨린다.
- **규칙 B·C (`RESTART_CASES`):** `CheckRunning` 중 재시작은 `SameBootMatch`(신호 허용, `reaped_own_check_on_restart`), `DifferentBoot`·`RestoredCopy`·`SameBootWrongLstart`(신호 금지·4열 초기화, `skipped_signal_on_reused_or_restored`), `SameBootUnprovable`(신호 금지·4열 유지·프로젝트 차단, `unprovable_blocks_then_clears`, `unprovable_deadline_keeps_block`) 다섯 가지로 나뉜다. 변이 `MutSignalBarePgid`, `MutIgnoreBootId`, `MutIgnoreLeaderLstart`, `MutSignalRestoredRow`, `MutSignalUnprovable`이 모두 `G1_no_signal_to_unowned_process`를 깨뜨리고, `MutCheckBesideUnprovable`이 `C1_one_check_per_project`를 깨뜨린다. (`AFDESK_B_OFF=1` 부팅 전이는 `SameBootMatch`에서만 모델링하며 미확인 생존 그룹·다른 부팅·복원·다른 `lstart` 조합은 별도 분기로 두지 않는다.)
- **열린 연쇄 승인 변경 단일화:** `user_turn_end`만 `not_run`/`approval_required`를 내고, 열린 연쇄(`check_start`·`check_finish`·`auto_start`·`auto_turn_end`)는 `stopped`/`approval_changed`로 통일한다.
- `boot_hold`: `check_start`·`auto_start`에서 대기하며 `MutIgnoreBootHold`가 `H1_wait_during_boot_hold`를 깨뜨린다.
- `unattended_writable`: 무인 편집 불가 전환 시 자동 턴 없이 `RetryUnavailable`로 닫으며 `MutRetryWhenNotWritable`가 `T1_retry_capability`를 깨뜨린다.
- `MutKeepOpenOnBOffBoot`: `AFDESK_B_OFF=1` 부팅 시 열린 연쇄를 닫지 않아 재활성 뒤 재개되는 반례(`S1_no_auto_turn_after_stop`)를 낸다. `MutKeepQueuedOnBOff`는 `D2_no_stale_queued_turn_after_disable`를 낸다.

**모델이 병합하거나 범위 밖에 둔 항목:**

1. `policy_denied`는 §30.2 순서 2a–7 거부 코드(세부 값은 DB `stop_detail`에 보존)를 1개 상태로 병합한다.
2. `AFDESK_B_OFF=1` + 표지 `sessions.completion_checks != available` + 시작 시 프로젝트 꺼짐 → `cfg.b_off` 1개(실행 중/부팅 비활성화는 `b_off_now`·`Stop::FeatureDisabled`).
3. 읽기 전용 턴 + 질문 턴 + 비코딩 턴(`af`, 공장, 봇·방, 루틴, 자동화, 워크플로, 역할) + 비정상 종료 → `cfg.read_only` 1개.
4. 서술자 이어 보내기 불가 + 직접 API 런타임(`§26.7 P14`) → `cfg.retry_capable = false` 1개(무인 편집 불가 `unattended_writable`은 별도 검증).
5. `remote_host` 즉시 종료(`not_run`/`remote_host`)와 시작 시 코드 지문 실패(`not_run`/`check_error`)는 별도 분기로 두지 않음.
6. 여러 `checks` 명령(최대 20개)과 시간 초과 여부 → 단일 검사 단계와 실패 서명 2종(`Sig::A`, `Sig::B`).
7. 프로젝트 내 다른 세션의 동시 검사들 → 불리언 `other_running` 1개.
8. 서버 재시작 횟수 상한 `MAX_RESTARTS = 1`, 권한 순서 2단계(`Narrow < Wide`).
9. 바이트 해시·지문 계산, 8KB 절단과 비밀 가리기, OS별 부팅 ID(macOS `kern.bootsessionuuid`)·`TZ=UTC LC_ALL=C` `lstart` 실측 조회, `SIGTERM`→`SIGKILL` 유예 중 PID 재사용 재검증, `spawn()`–신원 4열 저장 사이 급사 창(§51.9 잔여 위험), SQLite 원자성, UI 표시는 모델 밖(`#2526` 및 화면 이슈 시험 범위).

## 6. 검증 기준과 후속 이슈

- **계약 이슈(`#2525`)**: 문서·ADR·모델 계약만 확정했다. 구현은 `#2526`(서버·DB·프로토콜·서술자 필드)과 화면 이슈 `#2547`–`#2550`에서 했다.
- **표지를 여는 조건**: `sessions.completion_checks`는 서버 검증과 네 앱 결과 표시 검증이 모두 끝난 뒤에만 `available`로 연다. 남은 검증 기록은 [미확인]이다. 여는 조건은 §7.3에서 더 좁혔다.
- **결정 당시 위험의 처리 결과**:
  - 프로세스 신원: `af-desk-server`가 `af-qa-node`에 의존해 부팅 ID·`lstart` 조회를 함께 쓴다. `sanitize_and_verify_restored_desk_db`는 `check_*` 4열과 `check_unverified_since`를 비운다.
  - 부팅 복구: `completion_checks::reconcile_on_boot`를 서버 시작 경로에서 부른다. boot-hold 중이면 해제 뒤에 부른다.
  - 프로젝트 정지: `set_project_kill_switch`와 `update_project`가 같은 트랜잭션에서 `project_paused`를 기록한다.
  - 설정 우회: `PATCH /api/settings`의 `completionChecks` 변경과 부모 객체를 통한 삭제를 `invalid_settings_patch`로 거절한다.
  - 대기 턴 소비자 차단: 범용 승격 함수 `start_queued_turn_on_tx`는 `completion_check` 턴을 `running`으로 바꾸지 않는다. `resume-recovery`가 이 턴을 가져가지 않는지는 `resume_recovery_never_takes_a_queued_retry_turn`이 확인한다.
  - 거부 코드 보존: `invariant_t1_descriptor_driven_no_provider_name_branching`이 §30.2 거부 코드별 대응을 확인한다. DB의 `stop_detail`까지 확인한 시험은 `model_not_allowed`(정책 거부 경로)와 `project_paused`(`killSwitch` 경로)다. 나머지 코드의 저장 시험은 찾지 못해 [미확인]이다.
  - 이어 보내기: `can_auto_retry_provider`는 직접 API를 뺀 뒤 `supports_session_continuation`만 본다.
- **남은 위험**: 검사 프로세스를 띄운 직후 신원 4열을 저장하기 전에 서버가 죽는 창은 §51.9의 잔여 위험으로 남는다.

## 7. 2027-01-01 개정: 명령 통과와 동작 확인을 나눈다

소유자가 "먼저 나눠 보여 주고, 그다음에 켠다"는 순서를 승인했다. 계약은 `CONTRACTS.md` §51.5.1이다.

### 7.1 결정

검사 명령의 종료 코드 0은 "검사 명령 통과"로만 부른다. 바뀐 기능을 실제로 확인했는지는 `behaviorCheck`로 따로 보낸다. 근거는 같은 코드에 사람이 남긴 직접 확인 결과(`CONTRACTS.md` §59)뿐이다.

| 대안 | 장점 | 단점·위험 | 판정 |
|---|---|---|---|
| **A. 직접 확인 결과를 근거로 쓴다 (채택)** | 이미 저장한다. 사람 호출자만 쓸 수 있다. 어느 코드를 봤는지(`codeState`) 남는다 | 사람이 확인하기 전에는 늘 "동작 확인 안 됨"이다 | 채택 |
| **B. 모바일 QA 판정(§27)을 근거로 쓴다** | 기기에서 실제로 실행한다 | 커밋에 묶여 있어 커밋하지 않은 변경을 검사한 결과와 이을 수 없다 | 기각. 커밋까지 묶는 방법이 생기면 다시 본다 |
| **C. 명령 이름으로 e2e 시험을 골라 동작 확인으로 본다** | 사람이 없어도 된다 | 이름은 무엇을 시험했는지 증명하지 않는다 | 기각 |
| **D. 에이전트의 확인 보고를 근거로 쓴다** | 빠르다 | 자기 신고다. 저장소 규칙이 금지한다 | 기각 |

"동작 확인"은 지금 코드에만 붙는다. 지금 코드인지는 아래 방법으로 본다.

| 대안 | 장점 | 단점·위험 | 판정 |
|---|---|---|---|
| **E. 비용이 적은 때에만 본다: 턴 끝, 새 검사 결과, 직접 확인 저장 (채택)** | 턴 끝에는 이미 쓰는 코드 지문만 비교한다. 트리 값을 더 계산하지 않는다 | 편집기로 직접 고친 변경은 다음 턴이나 다음 저장 전에는 모른다. 커밋만 해도 내려간다 | 채택 |
| **F. 화면을 열 때마다 트리 값을 계산한다** | 편집기 변경도 바로 안다 | 이 저장소에서 1초 넘게 걸린다 | 기각. 계산이 빨라지면 다시 본다 |

저장은 `last_result_json`의 선택 값 `codeState`와 `codeOutdated`만 더한다. 표, 열, 연쇄의 상태 전이는 바꾸지 않는다. 따라서 `completion_check_model`도 바꾸지 않는다(표시는 모델 밖이다, §5).

### 7.2 표지를 열었을 때의 위험

표지를 열어도 프로젝트마다 꺼진 채 시작한다.

| 위험 | 다루는 방법 | 남는 위험 |
|---|---|---|
| 검사 명령이 없는 프로젝트 | 켤 수 없다(`unavailableReason: "no_checks"`, `409 completion_checks_empty`). 승인한 뒤 명령을 지우면 실행하지 않고 `approval_required`로 남긴다 | 없음 |
| 아주 느린 검사 | 명령마다 기본 600초, 최대 3,600초에서 끊는다. 사용자 메시지와 취소가 검사를 끊는다 | 명령은 20개까지 차례로 돈다. 명령 전체에 거는 시간 상한은 없다. 같은 프로젝트의 다른 대화는 그동안 기다린다 |
| 비용 | 검사는 모델을 부르지 않는다. 실패를 돌려주는 자동 턴만 비용이 들고 최대 3번이다. 직접 API는 자동 턴을 쓰지 않는다 | 자동 턴 스위치를 고른 적 없는 대화는 켜짐이다(§51.4.1). 웹은 끈 값을 보낸다 |
| 승인 없는 명령 실행 | 소유자가 본 명령의 해시와 지금 명령이 같을 때만 실행한다. 바뀌면 다시 승인받는다 | 승인한 명령이 부르는 저장소 안 스크립트의 내용 변경은 해시가 잡지 못한다 |
| 코드 값(`codeState`)이 놓치는 변경 | 검사 앞뒤의 코드 지문이 다르면 `codeState`를 적지 않는다 | `snapshot_tree`는 빈 인덱스에서 시작해 git이 추적하지만 `.gitignore`에도 걸리는 파일을 빠뜨린다. 이 저장소는 167개다. 그 파일만 바뀌면 옛 `confirmed`가 남을 수 있어 표지를 열기 전에 고친다 |
| 턴 밖에서 바뀐 코드 | 턴 끝, 새 검사 결과, 직접 확인 저장 때 지금 코드인지 본다 | 사람이 편집기로 고치거나 되돌린 뒤 다음 턴이나 저장 전까지 옛 `confirmed`가 남는다. 턴 중에 서버가 죽은 때도 같다 |
| 코드 값 계산 시간 | 검사마다 한 번 계산한다 | 이 저장소(추적 파일 7,266개)에서 1.17~2.26초다. 작업 폴더의 인덱스를 복사해 시작하면 0.13~0.20초다 |
| 비개발 작업 | 봇, 방, 루틴, 자동화, 워크플로 대화는 대상이 아니다. 파일이 바뀌지 않은 턴도 검사하지 않는다 | 프로젝트에서 켜면 §54 작업 세션도 파일을 바꾼 턴 뒤에 검사한다. 이 결과는 완료가 아니다. 완료는 §54대로 사람이 판정한다 |

### 7.3 여는 조건과 삭제

- 표지는 네 앱이 두 값을 나눠 보여 주고, `codeState`가 위 파일을 빠뜨리지 않게 고치고, 서버 시험이 통과한 뒤에 연다. 이 개정에서 웹과 Mac을 바꾼다. Android와 iOS는 남은 일이다.
- 서브모듈 안의 커밋하지 않은 변경은 `codeState`에 들어가지 않는다. 표지를 열기 전에 이 변경도 잡거나, 서브모듈이 있는 저장소에서는 `confirmed`를 내지 않게 고친다.
- 같은 작업 폴더를 쓰는 다른 대화가 코드를 바꾸면 옛 `confirmed`가 남는다. 표지를 열기 전에 그 폴더를 쓰는 대화의 카드도 함께 내리게 고친다.
- 사람이 편집기로 고친 변경은 다음 턴이 끝날 때까지 모른다. 표지를 열기 전에 이 한계를 화면에 알리거나 줄인다.
- `codeState` 없이 남긴 `skipped`가 앞의 `matches`를 덮지 못한다. 표지를 열기 전에 항목의 가장 새 결과가 `matches`일 때만 `confirmed`가 되게 고친다.
- 검사가 트리 값을 계산하는 동안에는 취소가 바로 듣지 않는다(1~2초). 표지를 열기 전에 취소 신호를 함께 기다리게 고친다.
- Mac 결과 카드의 실제 화면은 표지가 꺼져 있어 아직 확인하지 않았다. 표지를 열 때 확인한다.
- 직접 확인을 부탁하고 답하는 화면과 `sessions.human_checks` 표지가 열리기 전에는 모든 결과가 "동작 확인 안 됨"이다.
- `behaviorCheck`와 직접 확인 저장 경로의 갱신 호출은 완료 검사와 함께 지운다(§4.2). 직접 확인 결과는 §59의 것이므로 남긴다.
