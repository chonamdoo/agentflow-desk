---
status: accepted
date: 2026-12-03
scope: agentflow-desk (server-rs/crates/af-desk-server, server-rs/crates/af-desk-db, server-rs/crates/af-qa-node, server-rs/crates/af-arch-lint, .agent-flow/checks, deploy/vm, tools/check-adr-ci.sh, tools/skill-eval-loop, skills/desk/control-desk)
---

# ADR-0017: 운영 진단 경계, 아키텍처 CI 강제, 프롬프트 캐시 위생, QA 노드 격리 및 스킬 평가 상한

Claude Opus 5.5 (`high`)와 Gemini 4 Neon (`high`)의 `main @ 4dd916d2` 기준 이중 모델 코드베이스 감사·공동 설계 결과를 바탕으로, `#169`, `#170`, `#171`, `#135`, `#191`, `#192`, `#193`, `#194`, `#195`, `#210`의 기술 아키텍처 결정을 본 ADR로 확정한다. `#211`의 PM 봇 브리핑과 Code Mode 결정은 별도 문서(`ADR-0016`)와 브랜치 범위로 분리해 다룬다.

## 1. 맥락

`main @ 4dd916d2` 기준 코드베이스 실측에서 다음 5가지 구조적 공백이 확인됐다.

1. **운영 진단 수단 부재 (`#191`)**: 레거시 TypeScript CLI(`app/apps/cli/src/doctor.ts`)는 `ADR-0006`으로 동결됐고(이후 `1c2b7368e`에서 `app/apps/cli`째 삭제), Rust 쪽에는 읽기 전용 진단 바이너리가 없었다. 기존 `DeskDb::open`은 디렉터리 생성, WAL 전환, 마이그레이션을 수행하므로 진단 경로에서 호출하면 파일시스템과 DB 상태를 변경하는 부수 효과가 생긴다.
2. **아키텍처 경계 CI 미연결 (`#194`)**: `af-arch-lint` 크레이트에 그래프 평가 엔진(`layer_deny`, `no_cycles`, `allowed_entries`), 쌍 픽스처 증명, 메타 정책 보호가 구현돼 있었으나, `tools/check-adr-ci.sh`(8단계)가 `af-arch-lint check`를 실행하지 않았고 `.agent-flow/arch-rules.toml`에도 `secret-prefix-ssot` 규칙 1건만 등록돼 있었다.
3. **프롬프트 캐시 프리픽스 오염과 조기 재시드 회귀 (`#210`)**: 1:1 봇 `--resume`(`bot_conversations.resume_token`)이 활성화된 상태에서 `latest_bot_conversation_input_tokens`가 최근 3행의 `MAX`와 멀티스텝 누적 `result.usage`를 그대로 읽어, 35K 컨텍스트 × 3스텝 턴이 105K로 기록되며 90K 재시드 임계값을 오발화했다. 동시에 `room_runner.rs`의 `remaining hops`와 재개 세션의 동적 auto-skills가 `--append-system-prompt`를 턴마다 변경해 캐시 프리픽스를 깨뜨렸다.
4. **클라우드 호스트 배포 잔재와 QA 노드 인증·내구성 공백 (`#169`, `#170`)**: `#169`의 핵심 Rust 호스트 모듈은 대부분 구현됐으나 `deploy/vm/` 유닛과 강제 명령이 여전히 레거시 `/usr/local/bin/codeden`과 Rust 서버가 거부하는 인자(`--no-open`, `--tailscale-mobile`)를 참조했다. 또한 `/api/qa-node/*` 경로에 `CONTRACTS.md §7.6`이 요구하는 `qa:node` 베어러 스코프 격리와 세션 바인딩 `node_id` 검증이 빠져 요청 본문 스푸핑이 가능했고, 아티팩트 업로드가 `DiskGuard`·쿼터·원자적 쓰기 없이 `fs::write`를 직접 호출했다.
5. **스킬 평가 상한과 범위 분리 기준 미명문화 (`#192`, `#193`, `#195`, `#171`, `#135`)**: 스킬 개선 루프의 최대 반복 상한(`REVIEW.md` `MAX_REVIEW_ROUNDS = 3` 대응), 0-LLM 기본 실행 경계, 로컬 결정론 검증 가능 작업과 외부 VM·실기기·유료 평가 필요 작업의 분리 기준이 고정돼 있지 않았다.

## 2. 핵심 결정 비교표

| 결정 ID | 대상 이슈 | 채택안 | 기각안 | 채택 근거 |
| --- | --- | --- | --- | --- |
| **D1** | `#191` | `af_desk_db::doctor_probe::probe_readonly`(`SQLITE_OPEN_READ_ONLY` + `immutable=1` + `PRAGMA query_only=ON`) + 독립 `desk-doctor` 바이너리 | `DeskDb::open` 재사용, 설치 토큰을 읽어 인증 API 호출 | 파일·`-wal`·`-shm` 생성 0건 보장, `AGENTS.md §3` 비밀 비열람 준수, 루프백 SSRF 차단 |
| **D2** | `#194` | `ADR-0014` 외부 어댑터 `.agent-flow/checks/rust-module-graph.sh`(`af-arch-graph/1`) + 10개 규칙·쌍 픽스처 + CI Stage 9 연결 | `af-arch-lint` 코어에 Rust 파서 하드코딩 | `af-arch-lint` 언어 중립 코어 불변식 유지, `Cargo.lock` 신규 서드파티 0개, 10쌍 픽스처 fail-closed 증명 |
| **D3** | `#210` | 변동 요소를 사용자 턴 꼬리로 이동 + Claude `assistant` 스텝별 `message.usage` 파싱 + `LIMIT 1` 교정 + 6컬럼·2.0x 단가 + Pi식 워밍·무조건 1h TTL 배제 | 시스템 프롬프트에 동적 값 유지, 주기적 워밍 또는 전역 1h TTL 적용 | 정적 프리픽스 바이트 불변성 확보, 조기 90K 재시드 해소, CLI 래퍼 환경에서 불필요한 2.0x 쓰기 과금 방지 |
| **D4** | `#169`, `#170` | `qa:node` 전용 베어러 스코프 + 세션 바인딩 `node_id` + `DiskGuard`·쿼터·원자적 아티팩트 + `deploy/vm` 순수 Rust 전환 + `af-qa-node` 별도 크레이트 분리 | 요청 본문 `nodeId` 신뢰, `af-desk-server` 내부 바이너리로 `qa-node` 통합 | `CONTRACTS.md §7.6` 준수, 스푸핑·ENOSPC 손상 차단, 크레이트 경계로 `af_cli` 참조를 컴파일 타임에 차단 |
| **D5** | `#193` | `tools/skill-eval-loop` 오프라인 하네스(`MAX_HILL_ROUNDS=3`, Layer 0 0-LLM, 봉인 SHA-256 검증, 4종 실패 분류) | 무제한 자동 패치 루프 또는 CI 내 유료 LLM Judge 상시 실행 | `REVIEW.md` 3라운드 상한·`AGENTS.md §3` 유료 시험 금지·`ADR-0001` 5단계 강제 계층 일관 적용 |
| **D6** | `#192`, `#195`, `#171`, `#135` | 로컬 결정론 검증 단위(`#192`, `#195` Track B)와 외부 인프라·실기기·유료 평가 단위(`#171`, `#135`, `#195` 라이브 힐클라이밍) 명시적 분리 | 미설치 인프라·실기기 검증을 모의 통과로 대체하거나 로컬 착수 단위까지 일괄 보류 | 미실행·모의 통과 금지(`AGENTS.md §3`, `ADR-0018`)를 지키면서 로컬 출하 가능 단위를 즉시 전달 |

## 3. 확정 결정 상세

### 3.1 D1 — `#191` `desk-doctor` 엄격 읽기 전용 진단 경계

- **배경과 기각안**:
  - `DeskDb::open`을 진단 CLI에서 그대로 호출하는 안은 기각했다. `DeskDb::open`은 DB 파일이 없을 때 디렉터리와 빈 DB를 만들고 WAL 모드 설정과 마이그레이션을 실행하므로, 읽기 전용이어야 할 진단 도구가 운영 상태를 변조한다.
  - 설치 토큰(`install-token`)을 읽어 인증이 필요한 엔드포인트까지 호출하는 안도 기각했다. `AGENTS.md §3`은 비밀·로그인 파일·토큰을 읽거나 옮기는 동작을 금지한다.
- **확정 설계**:
  - **읽기 전용 DB 프로브 (`af-desk-db-base/src/doctor_probe.rs`)**: `probe_readonly(db_path, migrations_dir)`는 대상 파일이 없으면 생성하지 않고 `exists: false`를 반환한다. 파일이 있으면 `file:<escaped>?immutable=1` URI와 `OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX`로 열고 `PRAGMA query_only = ON`과 `PRAGMA quick_check`를 수행한다. `-wal`/`-shm` 파일 생성을 원천 차단해 읽기 전용(`0555`) 홈 디렉터리에서도 동작한다.
  - **시크릿 비열람과 마스킹**: `install-token` 등 민감 파일은 존재 여부와 파일 권한 메타데이터만 확인하고 본문을 읽지 않는다. 외부 명령 출력이나 경로 문자열은 `af_redact::redact_sensitive_text`를 거쳐 출력한다.
  - **루프백 전용 `--url` SSRF 가드**: `desk-doctor`의 `--url` 인자는 `http://127.0.0.1`, `http://localhost`, `http://[::1]` 루프백 주소만 허용한다. 외부 호스트, `http` 외 비허용 스킴, `--url`과 `--port`의 동시 지정은 종료 코드 `2`로 즉시 거부한다.
  - **출력 스키마와 종료 코드 (`desk-doctor/1`)**:
    - CLI: `desk-doctor [--home <경로>] [--url <루프백_URL> | --port <포트>] [--timeout-ms <밀리초>] [--migrations-dir <경로>] [--json] [--strict] [--help]` (기본 타임아웃 `800ms`, 허용 범위 `50..=30000ms`).
    - JSON 스키마: `schemaVersion: "desk-doctor/1"`, `overallStatus: "ok" | "warn" | "fail"`, `exitCode: 0 | 1`, `elapsedMs`, `home`, `url`, `checks: [{ id, status: "ok" | "warn" | "fail" | "skip", summary, detail, remediation }]`.
    - 종료 코드: `0`은 정상(또는 비엄격 모드의 경고), `1`은 실패 항목 존재(또는 `--strict` 모드에서 경고 존재), `2`는 인자 오류 또는 비루프백 `--url` 거부다.
- **불변식**:
  - 진단 전후 홈 디렉터리의 파일 목록, 바이트 해시, `-wal`/`-shm` 부재 상태가 동일해야 한다(쓰기 0건).
  - 어떤 오류·타임아웃 경로에서도 시크릿 평문이 stdout·stderr에 출력되지 않아야 한다.
- **검증 명령**:
  ```bash
  cargo test --manifest-path server-rs/Cargo.toml -p af-desk-db --test all -- doctor_probe::
  cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --features test-support --test desk_doctor_cli
  ```

### 3.2 D2 — `#194` ADR-0014 외부 모듈 그래프 어댑터 및 CI Stage 9 강제

- **배경과 기각안**:
  - `af-arch-lint` 내부에 Rust AST/모듈 파서를 직접 내장하는 안은 기각했다. `ADR-0014`는 `af-arch-lint`를 언어 중립 검증 코어로 유지하고 언어별 추출기는 프로젝트 로컬 `.agent-flow/checks/` 어댑터로 분리하도록 규정한다.
  - 기존 파일 이동 리팩터링(`desk-gpui`, `routes_batch*`)과 새 린트 규칙 도입을 한 PR에 묶는 안도 `ADR-0001`의 원자적 PR 분할 원칙에 따라 기각했다.
- **확정 설계**:
  - **외부 모듈 그래프 어댑터 (`.agent-flow/checks/rust-module-graph.sh`)**: 표준 라이브러리만 사용하는 프로젝트 로컬 어댑터가 `AF_ARCH_TARGET_DIR` 하위의 Rust 소스를 상태 기계 기반으로 스캔해 주석, 일반·raw 문자열, `#[cfg(test)]` 블록을 제외한 모듈 간 `use crate::`/`super::`/경로 참조를 `af-arch-graph/1` JSON(`nodes`, `edges`)으로 출력한다.
  - **10개 규칙과 쌍 픽스처 (`fixtures_verified=10`)**: `.agent-flow/arch-rules.toml`에 다음 10개 규칙과 각 규칙별 `positive`/`negative` 픽스처 10쌍을 고정한다.
    1. `secret-prefix-ssot` (`check_adapter`, `blocking`): 비밀 접두사·민감 키 표를 `af-redact` 단일 출처로 고정.
    2. `af-redact-leaf-isolation` (`graph_adapter`, `layer_deny`, `blocking`, 전이): `af_redact`가 상위 워크스페이스 크레이트를 참조하지 않음.
    3. `af-desk-db-no-server-dep` (`graph_adapter`, `layer_deny`, `blocking`, 전이): `af_desk_db`가 `af_desk_server`·`desk_gpui`를 참조하지 않음.
    4. `af-adr-lint-zero-workspace-deps` (`graph_adapter`, `layer_deny`, `blocking`, 전이): `af_adr_lint`의 워크스페이스·외부 의존성 0개 불변식 유지.
    5. `routes-batch1-no-later-batches` (`graph_adapter`, `layer_deny`, `blocking`, 직접): `routes_batch1`이 `routes_batch2..4`를 직접 참조하지 않음.
    6. `routes-batch2-no-later-batches` (`graph_adapter`, `layer_deny`, `blocking`, 직접): `routes_batch2`가 `routes_batch3..4`를 직접 참조하지 않음.
    7. `qa-not-import-af-invoker` (`graph_adapter`, `layer_deny`, `blocking`, 전이): `af_desk_db::qa_nodes_leases`와 `af_desk_server::qa_browser`가 `af_cli`·`af_compositions`를 참조하지 않음(`#135` §8.1 경계).
    8. `desk-gpui-ui-components-pure` (`graph_adapter`, `layer_deny`, `blocking`, 전이): `desk_gpui::theme`와 `ui_components`가 `backend`·`server_host`·`remote_attach`·`chat_transport`를 참조하지 않음.
    9. `no-rust-dead-code-allow` (`diff_token_ratchet`, `ratchet_diff`, `net_delta=false`): `server-rs/crates/**/*.rs`에 `#[allow(dead_code)]`·`#![allow(dead_code)]` 신규 추가 차단(기존 예외 경로 `af-skills-sync/tests/common/mod.rs`는 제거 시 `exclude_globs` 삭제).
    10. `no-rust-clippy-allow` (`diff_token_ratchet`, `ratchet_diff`, `net_delta=false`): `server-rs/crates/**/*.rs`에 `#[allow(clippy::`·`#![allow(clippy::` 신규 추가 차단(기존 예외 경로 `room_runner.rs`·`rooms.rs`는 정리 시 `exclude_globs` 삭제).
  - **지금 규칙 목록:** 위 10개는 도입 당시 규칙이다. 지금 목록과 예외 경로의 정본은 `.agent-flow/arch-rules.toml`이다.
  - **CI Stage 9 강제 (`tools/check-adr-ci.sh`)**: Stage 9는 `tools/arch-lint.sh` 캐시 실행기를 통해 `af-arch-lint check --repo-root "$REPO_ROOT" --config "$REPO_ROOT/.agent-flow/arch-rules.toml"`을 실행해 모든 규칙의 쌍 픽스처 증명과 규칙 검사를 fail-closed로 강제한다.
  - **내장 그래프 추출기 가속 (`#157`)**: `af-arch-lint rust-module-graph`가 병렬 스캔과 압축 JSON(`,`/`:`, `MAX_ADAPTER_STDOUT_BYTES` 8 MiB 상한 유지) 출력을 제공한다. `.agent-flow/checks/rust-module-graph.sh`는 `$AF_ARCH_LINT_BIN`이 있으면 Rust 경로를 호출하고, 없으면 기존 Python 구현으로 폴백한다. 단독 실행 경로가 은퇴되면 Python 폴백을 제거한다.
  - **후속 구조 이동 분할**: `desk-gpui` 미사용 코드 정리, `desk-gpui` 기능별 디렉터리 이동, `routes_batch1..4` 도메인 이동은 규칙 도입 PR과 분리된 순수 구조 PR로 후속 진행한다.
- **불변식**:
  - 어댑터는 `AF_ARCH_MODE` 같은 모드 분기를 두지 않으며, 쌍 픽스처 중 하나라도 실패하면 `exit 2`로 즉시 차단된다.
  - `Cargo.lock`에 신규 서드파티 크레이트를 추가하지 않는다.
- **검증 명령**:
  ```bash
  cargo test --manifest-path server-rs/Cargo.toml -p af-arch-lint --test rust_module_graph_adapter
  cargo run --manifest-path server-rs/Cargo.toml -p af-arch-lint -- check --repo-root . --config .agent-flow/arch-rules.toml
  ```

### 3.3 D3 — `#210` 프롬프트 캐시 프리픽스 위생, 스텝별 점유 토큰 및 5m/1h 계측

- **배경과 기각안**:
  - `remaining hops`와 재개 턴의 동적 auto-skills를 `--append-system-prompt`에 남겨 두는 안은 기각했다. `ClaudeAdapter`는 매 턴 시스템 프롬프트를 전달하므로 턴마다 변하는 문자열이 앞부분에 섞이면 프롬프트 캐시 프리픽스 적중이 무효화된다.
  - Pi식 주기적 캐시 워밍(idle timer로 빈/보조 요청을 주기 전송)과 모든 세션에 무조건 1h TTL(`ENABLE_PROMPT_CACHING_1H=1`)을 켜는 안도 기각했다. `#210` 실측 근거에 따르면 AgentFlow Desk의 프로바이더 호출은 직접 HTTP SDK가 아니라 CLI 래퍼 경유 구조여서 내부 프롬프트 캐시 브레이크포인트를 세밀히 제어할 수 없고, 짧은 1~2턴 작업이나 유휴 봇에 1h TTL(`2.0x` 쓰기 단가)이나 주기적 워밍을 걸면 캐시 절감보다 추가 과금이 더 커진다.
- **확정 설계**:
  - **정적 프리픽스 위생**:
    - `room_runner.rs`: `build_room_role_prompt`의 시스템 프롬프트에서 `remaining hops: {}`를 제거하고, 홉 잔여량 정보는 사용자 턴 메시지 꼬리로 이동한다. 서버 측 `effective_max_hops` 강제 로직은 그대로 유지한다.
    - `session_runner.rs`: 재개(resume) 세션에서는 턴마다 프롬프트 내용에 따라 달라지는 동적 auto-skills를 `--append-system-prompt`에 덧붙이지 않고 사용자 턴 메시지 꼬리로 분리해 정적 시스템 프리픽스의 바이트 동일성을 유지한다.
  - **Claude `stream-json` 스텝별 점유 토큰 파싱 (`providers/claude.rs`)**:
    - 최종 누적 `result.usage`만 소비하던 구조를 확장해, 스트림 내 모든 `type == "assistant"` 이벤트의 `message.usage`를 순차 추적한다.
    - 각 스텝에서 `api_request_count`를 증가시키고, 마지막 `assistant` 스텝의 `input_tokens + cache_read_input_tokens + cache_creation_input_tokens`를 실제 컨텍스트 점유량 `last_context_tokens`로 추출한다.
    - `cache_creation.ephemeral_5m_input_tokens`와 `ephemeral_1h_input_tokens`를 분리 파싱한다.
  - **조기 재시드 쿼리 교정 (`af-desk-db/src/history_paging.rs`)**:
    - `latest_bot_conversation_input_tokens`를 최근 3행의 `MAX`에서 최신 1행(`ORDER BY updated_at DESC, ts DESC LIMIT 1`)으로 교정하고, 기록된 `last_context_tokens`(단일 스텝 실제 점유량)를 우선 사용해 재시드 직후 2턴이 이전 대형 턴 때문에 반복 재시드되는 회귀와 멀티스텝 합산 오판(35K × 3 = 105K)을 동시에 제거한다.
  - **`usage_ledger` 및 CSV 6컬럼 확장과 `2.0x` 단가 반영**:
    - Drizzle 마이그레이션(`app/apps/server/drizzle/20261204090000_usage_cache_metrics/`, #219 뒤 `server-rs/crates/af-desk-db/migrations/20261204090000_usage_cache_metrics/`) 및 `af-desk-db/src/write_usage.rs`, `read.rs`에 6개 컬럼을 추가한다: `turn_kind`, `api_request_count`, `last_context_tokens`, `cache_write_5m_tokens`, `cache_write_1h_tokens`, `idle_gap_ms`.
    - 비용 계산에서 `cache_write_5m_tokens`는 `1.25x`, `cache_write_1h_tokens`는 `2.0x` 입력 단가를 적용한다. 측정되지 않은 `idle_gap_ms`는 `NULL`로 보존하고 CSV에서도 빈 문자열로 출력해 `0`과 구분한다.
  - **워밍·1h TTL 배제 정책**: CLI 래퍼 환경에서는 Pi식 주기 워밍을 구현하지 않으며, 1h TTL은 기본 비활성으로 유지한다. 향후 P2 단계에서 장기 수동 PM 세션(`turn_count >= 2` 및 대형 컨텍스트 조건)에 한해 명시적 옵트인으로만 재검토한다.
- **불변식**:
  - 동일 룸·동일 봇에서 홉 수만 달라져도 `build_room_role_prompt`의 시스템 프롬프트 바이트는 동일해야 한다.
  - 3스텝 × 35K(누적 105K) Claude 턴 이후 `last_context_tokens == 35_000`, `api_request_count == 3`으로 기록되고 90K 재시드가 발화하지 않아야 한다.
  - 원문 프롬프트와 비밀 문자열은 `usage_ledger`나 CSV에 저장하지 않는다.
- **검증 명령**:
  ```bash
  cargo test --manifest-path server-rs/Cargo.toml -p af-desk-db --test all -- usage_cache_metrics::
  cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --features test-support --test s8_bundle_4 -- bot_resume_reseed_e2e::
  cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --features test-support --test s8_bundle_1 -- cache_prefix_hygiene::
  ```

### 3.4 D4 — `#169`/`#170` `qa:node` 스코프 격리, 세션 바인딩, 원자적 아티팩트, `deploy/vm` 순수 Rust 전환 및 `af-qa-node` 분리

- **배경과 기각안**:
  - 기존 `/api/qa-node/*` 경로가 요청 본문의 `nodeId`/`sessionId`를 그대로 신뢰하고 `fs::write`로 아티팩트를 덮어쓰는 구조는 `CONTRACTS.md §7.6`과 Model 13의 보안·내구성 불변식을 위반하므로 유지할 수 없다.
  - Mac QA 노드 클라이언트를 `af-desk-server` 크레이트 내부의 추가 바이너리(`src/bin/`)로 넣는 안은 기각했다. 서버 의존 그래프 전체를 Mac 노드에 싣게 되고, QA 노드가 `af_cli`나 서버 DB 내부 모듈을 참조하지 못하도록 막는 경계가 2단계 린트에만 의존하게 된다.
- **확정 설계**:
  - **`qa:node` 전용 베어러 스코프 격리 (`auth.rs`, `network_mobile_config.rs`)**:
    - `CONTRACTS.md §7.6`에 맞춰 `qa:node` 스코프 발급·교환·검증 경로를 추가한다.
    - `qa:node` 베어러 토큰은 `GET /api/health`와 `/api/qa-node/*`만 허용하며, 오너·관리·`/api/af/*`·`/api/qa/*`·`/api/projects/*`·`/api/bots/*`·`/api/auth/ws-ticket`·`/mcp`·`/ws`는 전면 `403`으로 차단한다.
    - 반대로 `mobile:standard`, `mobile:readonly`, `desktop:attach` 등 타 스코프 토큰의 `/api/qa-node/*` 접근도 `403`으로 차단한다.
  - **세션 바인딩 `node_id` 강제 (`automations_github_qa.rs`, `qa_nodes_leases.rs`)**:
    - 인증된 `qa:node` 토큰의 세션 행에서 결정된 `node_id`와 `session_id`를 진실 원천으로 사용한다. 요청 본문의 `nodeId` 또는 `sessionId`가 세션 바인딩 값과 다르면 즉시 `403`으로 거부해 노드 간 임대·보고 스푸핑을 차단한다.
  - **원자적 아티팩트 업로드와 용량 보호 (`automations_github_qa.rs`, `disk_guard.rs`)**:
    - 쓰기 전 `DiskGuard`로 최소 여유 공간(`2 GiB`)을 검사해 부족하면 `507 Insufficient Storage`를 반환하고 DB 행을 생성하지 않는다.
    - 단일 파일(`20 MiB`), 작업당 누적(`200 MiB`), QA 아티팩트 루트 합계(`5 GiB`) 쿼터를 강제한다.
    - 업로드는 형제 임시 파일 쓰기 → `sync_all()` → SHA-256·크기 검증 → `rename` → 부모 디렉터리 동기화 → DB 행 등록 순서로 원자 수행한다. 동일 `(request_id, platform, attempt, artifact_id)`에 같은 SHA-256이 재전송되면 `200 OK` 멱등 응답을 반환하고, 내용이 다르면 기존 파일을 덮어쓰지 않고 `409 Conflict`를 반환한다.
  - **`deploy/vm/` 순수 Rust 전환 (`ADR-0006`)**:
    - `deploy/vm/systemd/user/afdesk-server.service`의 `ExecStart`를 `/usr/local/bin/af-desk-server --port 4317 --home /home/afdesk/.agentflow-desk --headless-host --host-mode-file /run/afdesk/mode --attach-port 4327`로 교체한다.
    - `deploy/vm/ssh/authorized_keys.template`의 강제 명령을 `/usr/local/bin/af-desk-host session issue --scope desktop:attach --json`으로 교체한다.
    - **판 배치 (`#2575`, `#2576`, 구현됨):** 소유자가 2026-12-22에 `CONTRACTS.md` §23.1을 승인했고 `deploy/vm/afdesk-release.py`가 구현한다. 위 두 경로는 `/opt/afdesk/current`를 가리키는 링크이고 `ExecStart`는 `/opt/afdesk/current/af-desk-server`를 쓴다.
    - `deploy/vm/{README.md,RESTORE-DRILL.md,restore-volume.sh,test-static.sh,test-bk1.sh,versions.env,systemd/user/afdesk-runner.service}`를 순수 Rust 바이너리와 `CD-1` SHA 기준으로 일치시키고 정적 시험으로 레거시 `codeden` 회귀를 차단한다.
  - **`boot_hold.rs` 신규 변경 경로 확장**:
    - 복구 직후 `boot-hold` 상태에서 실행·변경 시작을 막는 `is_boot_hold_blocked_start_path`를 확장해 `POST /api/rooms/:id/(messages|advance|chains|trigger)`, `POST /api/rooms/:id/cards/:cid/commit`, `POST /api/qa/(sessions|browser/sessions|requests/:id/run|requests/:id/jobs/:plat/rerun|mobile/devices/:p/:id/(boot|launch))`, `POST /api/projects/:id/self-improvement/**`를 `409 host_boot_hold`로 차단한다.
    - `halt`, `archive`, `approve`, `discard`, `cancel` 같은 중단·정리·승인 경로는 `boot-hold`에서도 허용을 유지한다.
  - **`af-qa-node` 별도 크레이트 분리 (`server-rs/crates/af-qa-node`)**:
    - `#170` 클라이언트 CLI는 `af-desk-server`와 분리된 독립 워크스페이스 크레이트 `server-rs/crates/af-qa-node`로 구현한다(기존 잠금 의존성 재사용, 신규 서드파티 0개).
    - 이를 통해 `af-qa-node`가 `af_cli`나 `af_desk_db` 내부 모듈을 참조할 수 없음을 1단계 컴파일 타임 경계로 보장한다. 클라이언트는 계정 위생 사전 검사(실패 시 `claim == 0`), `O_CREAT|O_EXCL`+`fsync` 크래시 안전 저널, 재기동 시 자식 PGID 회수 후 `BLOCKED` 보고(자동 재실행 금지, Model 13), 6단계 빌드 바인딩을 수행한다.
- **불변식**:
  - QA 경로와 `af-qa-node`는 `af` 상태 변경 호출을 수행하지 않으며, QA 결과는 `run.done`을 대체하지 않는다.
  - `127.0.0.1` 루프백 바인딩 기본값과 `publish` 자격 파일 격리(`/data`·저장소 하위 금지)를 유지한다.
- **검증 명령**:
  ```bash
  bash deploy/vm/test-static.sh
  bash deploy/vm/test-bk1.sh
  cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --features test-support --test qa_node_security_and_artifacts --test host_boot_hold_and_adopt --test host_cli
  ```

### 3.5 D5 — `#193` 오프라인 유계 스킬 힐클라이밍 경계

- [프로젝트별 스킬 자동 평가](../qa/skill-evaluation.md)도 오프라인으로 한정한다. 서버의 평가 모듈과 설정 화면은 Class B다. 공급자가 같은 기록 재생과 검증용 입력 분리를 지원하고 같은 반례를 통과하면 등록 경로와 화면을 제거한다. 소유자 승인, 원장과 기존 검증 절차는 그대로 유지한다.


- **배경과 기각안**:
  - 라운드 상한 없는 자동 프롬프트 수정 루프나 PR/CI 기본 경로에서 유료 교차 모델 Judge를 실행하는 안은 기각했다. `REVIEW.md`의 3라운드 수렴 상한, `AGENTS.md §3`의 유료 모델 호출 시험 금지, `self-improving-loop-final-design.md §0.1`의 온라인 자동 프로브 배제 원칙과 직접 충돌한다.
- **확정 설계 (`tools/skill-eval-loop/`)**:
  - **하드 수렴 상한 (`MAX_HILL_ROUNDS = 3`)**: 상수로 고정하고 `--max-rounds > 3` 입력은 종료 코드 `2`로 즉시 거부한다. 3라운드까지 개선에 수렴하지 못하면 4라운드를 열지 않고 `escalate_step_back`(종료 코드 `3`)을 출력해 접근 방식 재검토를 요구한다.
  - **기본 Layer 0 유료 모델 호출 0건**: 기본 모드는 표준 라이브러리 전용 결정론적 오프라인 평가(`check-adr-ci`, `check-skills-ci`, 기록된 트레이스·루브릭 재생)만 수행하며 유료 LLM 호출은 0건이다. `CI=true` 환경에서 라이브 모델 호출 옵션을 전달하면 fail-closed로 즉시 거부한다. 수동 옵트인 라이브 실행은 예산 상한(`budget_exceeded`, 종료 코드 `6`), 블라인드 작업 공간 격리, 실행자·심사자 모델 분리(`judge_model != executor_model`)를 강제한다.
  - **봉인 벤치마크 무결성 검증**: `*.benchmark.json.sha256` 봉인 다이제스트를 실행 전에 검증해 1바이트라도 변조되면 즉시 `benchmark_tampered`(종료 코드 `5`)로 중단한다. Layer 2 홀드아웃 스위트는 저장소 작업 트리 외부 경로만 허용한다.
  - **4종 실패 분류와 5단계 강제 계층 연동**:
    - 모든 실패를 `skill_clarity_gap`, `missing_reference`, `eval_rubric_defect`, `arch_or_ci_gap` 4종으로 분류한다.
    - `arch_or_ci_gap`이 1건이라도 감지되면 `ADR-0001`의 5단계 강제 계층에 따라 스킬 프롬프트 패치 생성을 즉시 차단(`blocked_arch_or_ci_gap`, 종료 코드 `4`)하고, 1~2단계 타입·린트·CI 규칙 승격을 위한 티켓(`skill-eval-promote-rule/1`)만 생성한다.
- **불변식**:
  - 기본 테스트와 CI 경로에서 외부 네트워크 소켓이나 유료 모델 API를 호출하지 않는다.
  - 4라운드 실행은 어떤 플래그 조합으로도 불가능하다.
- **검증 명령**:
  ```bash
  cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools
  ```

### 3.6 D6 — `#192`, `#195`, `#171`, `#135` 범위 및 이연 경계

아래 표는 결정 당시(2026-12-03) 구분이다. 2027-01-01 기준 `#135`, `#169`, `#170`, `#171`, `#195`는 모두 닫혔다. 닫힌 이슈가 실기기·외부 인프라 검증을 대신하지는 않는다.

로컬 결정론 검증으로 지금 완료할 수 있는 단위와, 외부 클라우드 VM·실기기·유료 평가·사람 승인에 의존해 명시적으로 이연해야 하는 단위를 아래 기준으로 분리한다.

| 구분 | 대상 이슈·단위 | 경계 근거 | 완료·해제 조건 |
| --- | --- | --- | --- |
| **로컬 결정론 검증 가능 (착수)** | `#192` `control-desk` 스킬 + 사용자 관점 Feature Map | GPUI `.id("...")`·모바일 접근성 태그·`skills/skills.lock.json` 해시·설명 겹침 검사를 모두 오프라인 정적·결정론 시험으로 검증 가능. `desk-doctor --json` + `--worktree` 선행 조건을 스킬 계약에 고정 | `desk-doctor` 병합, 셀렉터 존재 정적 검사 통과, `bash tools/check-skills-ci.sh --require-skillevaluator` 통과 |
| **로컬 결정론 검증 가능 (착수)** | `#195` Track B 무료 원장 기반 봇·스킬 건강 대시보드 | `usage_ledger`·`bot_runs`·`bot_chat_messages`·`bot_skill_releases` 읽기 전용 SQL 집계만 사용(유료 호출 0건, DB 쓰기 0건, `M7/G7` 충돌 없음). `#210` 캐시 지표 즉시 활용 | `#210` 원장 컬럼 병합, 합성 DB 회귀 픽스처 시험 통과, GPUI `ADR-0001` 실측 레이아웃 검증 |
| **조건부 로컬 (후속 웨이브)** | `#195` Track A-Local Benny 로컬 worktree + CDP 재현 엔진 | 로컬 임시 worktree 2개(`base` vs `head`)와 기존 `qa_browser` CDP·`png_diff`로 읽기 전용 재현 보고서 생성 가능(클라우드 자동 트리거 제외) | `#191`·`#192` 병합, 추적 브랜치 무수정·`af publish` 비호출 부정 시험 통과 |
| **명시적 이연 (외부 인프라·실기기·사람 승인)** | `#171` `PF-0`, `EV-1`..`EV-4` 실증 | 로컬 호스트에 `limactl` 부재, `EV-2`는 실제 Android/iOS 시뮬레이터 및 실기기 수동 검증 필수(`ADR-0018`: 모의 대체 금지), `EV-3`·`EV-4`는 AWS EC2/EBS/KMS/DLM 계정·비용 승인 필요 | `#169`·`#170` 병합, `limactl` 준비, AWS 비용·리전 승인 후 `docs/evidence/135/<ID>/` 원 출력 기록 |
| **명시적 이연 (상위 추적·사람 승인)** | `#135` 클라우드 Desk 상위 이슈 | `#169`·`#170`·`#171` 전체 종료와 사람 결정 관문(UD2 API 키 정책, G9 계약 개정, AWS 예산, SEC-1 잔여 위험 수용) 승인 필요 | 하위 3개 이슈 종료 및 사람 결정 관문 서명 완료 |
| **명시적 이연 (유료 평가·UX/승격 경계)** | `#195` Track C 라이브 힐클라이밍 스튜디오 및 클라우드 온콜 트리거 | 유료 모델 A/B 실행 예산, 오너 서명 핀 교체 UX, `403 promotion_gated_by_m7_g7` 승격 경계 준수 검토 필요 | `#193` 병합, 사람 예산·UX 승인, Ed25519 핀 서명 검증 유지 |

## 4. 결과 (Consequences)

- **장점**:
  - 운영 진단(`desk-doctor`), 모듈 경계 린트(`af-arch-lint` Stage 9), 프롬프트 캐시 계측(`usage_ledger` 6컬럼), QA 노드 보안·내구성(`qa:node` 스코프 + 원자적 아티팩트 + `af-qa-node` 크레이트), 스킬 평가 상한(`MAX_HILL_ROUNDS = 3`)이 모두 유료 모델 호출 0건의 결정론적 검증 경계 안에서 작동한다.
  - `ADR-0001`(5단계 강제 계층·원자적 PR 분할), `ADR-0006`(순수 Rust 전환), `ADR-0014`(외부 어댑터 + 언어 중립 코어), `ADR-0018`(실기기 검증 무대체), `REVIEW.md`(3라운드 상한)가 단일 설계 문서로 일관되게 연결된다.
- **제약과 트레이드오프**:
  - `desk-doctor`는 비밀 비열람 원칙을 지키기 위해 설치 토큰이 필요한 인증 API 내부 상태를 직접 조회하지 않으며, 해당 항목은 공개 헬스·로컬 파일·읽기 전용 DB 프로브로 대체하거나 건너뜀·안내로 보고한다.
  - `af-arch-lint` Stage 9가 활성화되므로 `.agent-flow/arch-rules.toml` 규칙 변경이나 새 어댑터 추가 시 반드시 쌍 픽스처와 `--allow-policy-update` 절차를 거쳐야 한다.
  - `qa:node` 세션 바인딩과 `boot-hold` 확장 경로는 기존 테스트나 수동 호출에서 본문 `nodeId`만 보내던 느슨한 호출을 `403`/`409`로 거부하므로, 모든 QA 노드 클라이언트는 발급된 `qa:node` 베어러 토큰을 사용해야 한다.
  - 외부 인프라·실기기·사람 승인이 필요한 검증은 로컬 모의 실행으로 통과 처리하지 않는다.

## 5. ADR-0002 삭제 전제(Unship / Deletable Harness) 경계

본 ADR이 Wave A·Wave B에서 도입하는 모든 진단·QA·평가·린트·계측 구성 요소는 [ADR-0002](0002-deletable-harness-working-bots-and-rust-core.md)(`docs/adr/0002-deletable-harness-working-bots-and-rust-core.md`)의 **삭제 전제 하네스(Deletable Harness)** 원칙을 따른다. 어떤 구성 요소도 `af` 코어 원장 스키마·중단 의미론(`CONTRACTS.md` §0·§6)·`run.done` 완료 계약을 변경하거나 대체하지 않으며, 모델·런타임 역량이 성숙해 더 이상 필요 없어지면 아래 단일 이음새(removal seam)로 안전하게 제거(unship)할 수 있다.

| 구성 요소 | 성격 | `af` 코어 원장 영향 | 깨끗한 제거 이음새 (Unship Seam) |
| --- | --- | --- | --- |
| `desk-doctor` (`server-rs/crates/af-desk-server/src/bin/desk-doctor.rs`, `af-desk-db-base/src/doctor_probe.rs`) | 읽기 전용 진단 바이너리 | 없음(쓰기 0건) | 바이너리·`doctor_probe` 모듈과 테스트 제거만으로 분리 가능; 서버 런타임·DB 스키마 무영향 |
| `af-qa-node` (`server-rs/crates/af-qa-node/**`) | 독립 Mac QA 노드 CLI 크레이트 | 없음(`af_cli` 비의존) | `server-rs/Cargo.toml` 멤버 목록과 크레이트 디렉터리 삭제만으로 제거 가능; 서버·원장 무영향 |
| `server-rs/crates/af-desk-tools/` + `tools/skill-eval-loop/fixtures/` (`ADR-0019` 순수 Rust 이관) | 오프라인 유계 스킬 평가 하네스 | 없음(오프라인 도구) | `af-desk-tools` 크레이트·`tools/skill-eval-loop/fixtures/` 및 `tools/check-adr-ci.sh` Stage 10 호출 삭제만으로 제거 가능 |
| `control-desk` + Feature Map (`skills/desk/control-desk/`, `docs/qa/desk-feature-map.md`, `af-feature-map-check`, `.github/workflows/feature-map-selectors-ci.yml`) | 사용자 관점 QA 스킬·정적 셀렉터 검증 | 없음(증거 전용) | 번들 디렉터리·`skills/skills.lock.json` 항목·체커 바이너리·워크플로 제거만으로 분리 가능 |
| `.agent-flow/checks/rust-module-graph.sh` + `.agent-flow/arch-rules.toml` 규칙 | `ADR-0014` 외부 모듈 경계 어댑터 | 없음(정적 검사) | 어댑터 파일과 규칙 항목 제거로 분리 가능; `af-arch-lint` 언어 중립 코어는 무변경 유지 |
| `bot_skill_health` (`af-desk-db/src/bot_skill_health.rs`, `GET /api/bots/health-summary`) | 읽기 전용 원장 집계 API | 없음(읽기 전용) | 모듈·단일 GET 핸들러·테스트 제거만으로 분리 가능; 기존 테이블 스키마·쓰기 경로 무영향 |
| `#210` 캐시 계측·프리픽스 위생 (`usage_ledger` 6컬럼, `providers/claude.rs` 스텝 파싱) | 선택적 관측 컬럼·프롬프트 배치 | 없음(`usage_ledger` 보조 열) | 추가 컬럼은 `NULL`/기본값 허용이므로 집계 참조 제거만으로 하위 호환 유지 |
| 서버 배포의 확인 시간과 횟수 (`#2575`, 구현됨. `CONTRACTS.md` §23.1.9) | 조정 가능한 값 | 없음 | 값만 바꾸거나 배포 도구가 같은 전이와 DB 비교를 제공하면 `afdesk-hostctl`의 배포 명령을 제거. 판 배치와 `#2574`의 DB 거절은 유지 |
