---
status: accepted
date: 2026-12-03
scope: agentflow-desk (server-rs, crates, experiments/desk-gpui, app/apps/web, mobile/android, mobile/ios, tools)
related:
  - docs/adr/0001-coding-and-design-principles.md
  - docs/adr/0002-deletable-harness-working-bots-and-rust-core.md
  - docs/adr/0008-design-system-ssot-and-shared-components.md
  - docs/adr/0014-declarative-architecture-ci-and-self-improvement-rules.md
  - docs/adr/0017-ops-hardening-cache-hygiene-and-eval-boundaries.md
  - docs/adr/0018-live-mobile-qa-pairing.md
---

# ADR-0020: 프로덕션 런타임 안정성, 이식 가능한 최적화, 경계·장애 시험 및 통합 후 릴리스 검증 관문

**결정 한 줄:** `agentflow-desk`의 모든 프로덕션 코드와 릴리스 경로는 **(D1) 패닉 금지·fail-closed 런타임 안전성(신규 diff 차단 + 1~2단계 래칫 승격)**, **(D2) 이식 가능한 안정 툴체인 최적화만 허용(기능 축소·패커·UB 금지)**, **(D3) 변경 영역에 해당하는 레거시 DB 업그레이드·오류 입력·권한 거절·취소 경로의 결정론적 오프라인 시험 필수**, **(D4) 통합 후 전체 CI·앱 리프레시·라이브 기동·모바일 점검·안전 정리 관문**의 4대 프로덕션 기준을 충족해야 병합·종료할 수 있다. 본 ADR은 [`ADR-0001`](0001-coding-and-design-principles.md)(설계·작성 원칙·5단계 강제 계층), [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md)(삭제 전제 하네스·Unship 경계), [`ADR-0008`](0008-design-system-ssot-and-shared-components.md)(디자인 시스템 SSOT), [`ADR-0014`](0014-declarative-architecture-ci-and-self-improvement-rules.md)(선언적 아키텍처 CI), [`ADR-0017`](0017-ops-hardening-cache-hygiene-and-eval-boundaries.md)(운영 진단·모듈 그래프·평가 상한), [`ADR-0018`](0018-live-mobile-qa-pairing.md)(모바일 실기기/에뮬레이터 연결 QA 무대체), 그리고 동반 브랜치에서 도입되는 `ADR-0019`(`docs/adr/0019-platform-stack-rust-gpui-web-native-mobile-zero-python.md`, 플랫폼 스택 및 Zero-Python 정책)와 함께 적용한다.

---

## 1. 맥락 (Context)

`agentflow-desk`가 멀티 에이전트 병렬 개발과 다중 표면(Rust 서버·CLI·도구, macOS Rust GPUI 데스크톱 앱, TypeScript/React 웹 앱, Kotlin/Compose Android 및 Swift/SwiftUI iOS 앱)으로 확장되면서 다음 4가지 프로덕션 위험이 반복적으로 드러났다.

1. **런타임 패닉과 느슨한 경계 검증**: 프로덕션 실행 경로(`#[cfg(not(test))]`)에 `.unwrap()`, `.expect()`, 범위 미검증 슬라이스 인덱싱(`slice[i]`)이 유입되면 손상된 입력이나 예상치 못한 프로세스 응답 한 건으로 서버·데스크톱 앱 전체가 비정상 종료된다. 입력·인증 스코프·심볼릭 링크·루프백 SSRF·프로세스 승인 경계가 하나라도 fail-open으로 열리면 보안 불변식이 깨진다.
2. **취약한 바이너리 크기 축소·최적화 유혹**: 바이너리 크기 예산(예: `af-provider-exec < 512 KiB`)이나 지연 목표를 맞추기 위해 UPX 같은 실행 파일 패커, 미정의 동작(UB), `nightly` 전용 플래그, 코드 서명·시그널 처리·CI 재현성을 해치는 해킹이나 기능 삭제를 택하면 macOS Gatekeeper/공증·Linux 런타임 안정성이 무너진다.
3. **정상 경로(Happy Path) 위주의 테스트 공백**: 신규 컬럼 추가 시 구버전 SQLite DB 업그레이드 경로, 손상된 JSON·빈 상태·상한 초과 입력·권한 거절·동시 취소 경로를 오프라인 결정론 시험으로 고정하지 않으면 실제 사용자 환경에서 회귀가 터진다.
4. **병합 직후 프로덕트 통합 검증 누락**: 개별 브랜치 단위 테스트만 통과하고 끝내면 브랜치 통합 후 10단계 ADR CI, 스킬 CI, `af-arch-lint`, `desk-gpui`, 웹 빌드, 로컬 앱 번들 갱신·실기동 헬스 확인, 모바일 변경 여부 점검, 잔여 워크트리·임시 캐시 정리가 빠져 프로덕트 수준 동작이 보증되지 않는다.

---

## 2. 4대 핵심 결정 비교표

| 결정 ID | 영역 | 채택 기준 (필수) | 금지·기각안 | 연동 기준 |
| --- | --- | --- | --- | --- |
| **D1** | 런타임 안전성 (`Runtime Safety & Fail-Closed`) | 신규·수정 프로덕션 코드(`#[cfg(not(test))]`)의 `.unwrap()`·`.expect()`·패닉 인덱싱 유입 0건 + 1~2단계 린트/래칫 승격, 구조화된 오류 전파(`Result`/`Option`), 모든 입력·인증·경로·SSRF·프로세스 승인 경계 fail-closed | 프로덕션 경로 신규 패닉 호출, 모호한 입력에 대한 관대한 폴백(fail-open), `#[allow]`/`#[expect]` 우회 | `ADR-0001`, `ADR-0014`, `ADR-0017` |
| **D2** | 안정적 최적화 (`Portable Stable Optimizations`) | 표준 안정 Rust·툴체인 최적화(`opt-level`, `lto`, `codegen-units`, `strip`, 단형화·할당 제거, 핫패스 튜닝, 보조 `[[bin]]` 분리)만 허용 + 기능·동작 100% 동등성 유지 | UPX 등 취약 패커, UB, `nightly` 전용 해킹, 코드 서명·시그널·크래시 결정성·CI 재현성 훼손 플래그, 기능 축소 | `ADR-0002`, `ADR-0019`(동반) |
| **D3** | 실전 경계·장애 시험 (`Edge-Case, Upgrade & Failure Tests`) | 변경 영역에 해당하는 구버전 SQLite 업그레이드, 비정상 입력, 빈 상태, 경계 상한, 인증·스코프 거절, 장애·취소 경로를 결정론적 오프라인 시험으로 사전 고정 | 테스트 약화·`skip`·`xfail`·이슈 미인용 `#[ignore]`, 자동 시험 내 유료 LLM 호출, 모바일 실기기 검증의 모의 대체 | `AGENTS.md §3`, `ADR-0001`, `ADR-0018` |
| **D4** | 통합 후 프로덕트 검증 관문 (`Post-Integration Release Gate`) | 10단계 `check-adr-ci.sh`(Stage 9 `af-arch-lint` 포함), `check-skills-ci.sh`, `desk-gpui` 전체 시험, 웹 검증(변경 시), 로컬 앱 번들·설치 갱신 및 실기동 헬스(`desk-doctor`), 모바일 변경 점검·빌드, 안전 정리 완료 후 종료 | 브랜치 단위 테스트만으로 완료 선언, 실행 중인 설치 앱을 깨뜨리는 거친 정리, 미검증 표면의 암묵적 통과 처리 | `ADR-0002`, `ADR-0008`, `ADR-0014`, `ADR-0018`, `ADR-0019`(동반) |

---

## 3. 확정 결정 상세

### 3.1 D1 — 런타임 안전성 및 Fail-Closed 경계 (Runtime Safety & Fail-Closed Boundaries)

- **프로덕션 경로 패닉 금지 및 1~2단계 강제 계층 승격 (`ADR-0001`)**:
  - Rust 서버(`server-rs/`), 독립 크레이트(`crates/`), macOS GPUI 데스크톱 앱(`experiments/desk-gpui/`), CLI 및 도구의 모든 비테스트(`#[cfg(not(test))]`) 런타임 경로에서 신규·수정 코드에 `.unwrap()`, `.expect()`, 범위 검사가 없는 슬라이스·배열 인덱싱(`buf[i]`, `&s[..n]`)을 추가하는 것을 금지한다.
  - UTF-8 경계 분할, 숫자 변환, 직렬화, 락 획득, 파일·소켓 I/O는 `.get(...)`, `try_from`, `?` 연산자, `match` 등 구조화된 오류 전파(`Result`/`Option`)로 처리한다.
  - 테스트 전용 모듈(`#[cfg(test)]`, `tests/`)은 실패 지점을 명확히 드러내기 위해 `.expect("...")`를 사용할 수 있으나, 프로덕션 라이브러리·바이너리 모듈에는 반입하지 않는다.
  - **단계적 강제 수단(Enforcement Ladder & Baseline Ratchet)**: 현재 워크스페이스 `server-rs/Cargo.toml`은 `clippy::all = "warn"`만 활성화돼 있고 기존 프로덕션 코드에 소수의 레거시 호출(예: `server-rs/crates/af-arch-lint/src/graph.rs:342`의 `.expect(...)`)이 남아 있다. `ADR-0001`의 5단계 강제 계층에 따라 문서 선언만으로 끝내지 않고 다음 두 단계로 강제한다.
    1. **즉시 적용 (Diff 게이트)**: 모든 신규·수정 PR/커밋은 리뷰 및 diff 점검에서 비테스트 경로 패닉 호출 유입을 0건으로 차단하고, 기존 레거시 호출이 있는 함수를 수정할 때 함께 제거한다.
    2. **1~2단계 자동 강제 승격 (후속 래칫)**: `.agent-flow/arch-rules.toml`의 `diff_token_ratchet` 규칙 또는 크레이트별 `clippy::unwrap_used`·`clippy::expect_used`·`clippy::indexing_slicing` 경고를 단계적으로 승격해 기존 부채 기준선(baseline)에서 순증가 0건을 CI가 기계적으로 차단한다.
- **모든 신뢰 경계의 Fail-Closed 강제**:
  - **입력 경계**: 알 수 없는 스키마·필드, 크기 상한 초과, 잘못된 UTF-8·제어 문자는 관대하게 무시하거나 묵시적 기본값으로 승격하지 않고 구조화된 오류로 거절한다.
  - **인증·스코프 경계**: 토큰 누락·불일치·스코프 불일치·타 프로젝트/타 노드 스푸핑은 예외 없이 `401`/`403`으로 차단한다.
  - **파일시스템·경로 경계**: 사용자·설정·아티팩트·스킬 경로는 `fs::symlink_metadata` 기반 심볼릭 링크 거부, 정규화 경로 접두사 검증, 원자적 임시 파일 쓰기 + `sync_all` + `rename`을 기본으로 한다.
  - **네트워크·SSRF 경계**: 로컬 진단·루프백 브리지는 명시적 루프백 호스트(`127.0.0.1`, `localhost`, `[::1]`)와 허용 스킴만 수락하고 외부 주소·비허용 스킴을 즉시 거부한다.
  - **프로세스·승인 경계**: 하위 프로세스 실행은 명시적 권한 프로필(`ToolProfile` / `TurnPermissionPolicy`), 출력 바이트 상한, 타임아웃, 취소 시 프로세스 그룹 회수를 유지하며, 승인·격리 정책을 편의상 완화하지 않는다.
- **린트·코드 규율 연동**:
  - [`ADR-0001`](0001-coding-and-design-principles.md)의 인라인 주석 금지(공개 API 문서 주석 제외)와 `#[allow(...)]`/`#[expect(...)]` 전면 금지 원칙을 준수하며, [`ADR-0014`](0014-declarative-architecture-ci-and-self-improvement-rules.md)·[`ADR-0017`](0017-ops-hardening-cache-hygiene-and-eval-boundaries.md)의 `.agent-flow/arch-rules.toml` `diff_token_ratchet`(`no-rust-dead-code-allow`, `no-rust-clippy-allow`)와 `cargo clippy -- -D warnings`, `sh tools/lint-diff.sh --staged --check-manifests` 통과를 필수 조건으로 둔다.

### 3.2 D2 — 이식 가능한 안정 최적화만 허용 (Portable Stable Optimizations Only)

- **금지 항목**:
  - **실행 파일 패커 금지**: UPX 등 런타임 자가 압축 해제 패커는 macOS 코드 서명·공증 무효화, 백신/OS 오탐, 메모리 매핑·크래시 덤프 왜곡, 재현성 훼손을 유발하므로 전면 금지한다.
  - **UB·비표준 해킹 금지**: 근거 없는 `unsafe` 단축, 미정의 동작(UB), `nightly` 전용 컴파일러 플래그, 시그널 처리기나 스택 언와인딩·디버그 결정성을 망가뜨리는 비이식 옵션을 금지한다.
  - **기능 축소 금지**: 크기·속도 목표를 달성하려고 계약된 기능, 검증 로직, 오류 메시지 품질, 보안 가드를 삭제하거나 약화하지 않는다.
- **허용 항목 (100% 동작 동등성 유지)**:
  - 표준 안정 Rust 툴체인 프로필 최적화: `opt-level`, `lto`, `codegen-units`, `strip` 등 이식 가능한 Cargo 릴리스 설정.
  - 구조적·알고리즘적 최적화: 불필요한 제네릭 단형화(monomorphization) 및 중복 힙 할당 제거, 핫패스 I/O·파싱 튜닝, 프로덕션 실행 파일과 벤치마크·보조 실행 파일의 별도 `[[bin]]` 타깃 분리(테스트 커버리지와 기능 동등성을 100% 유지하면서 릴리스 바이너리 크기 예산 `< 512 KiB` 준수).
  - 외부 의존성 최소화: `Cargo.lock`에 불필요한 서드파티 크레이트를 늘리지 않으며, zero-deps 계약 크레이트(`af-provider-exec`, `af-adr-lint`)는 `cargo tree`로 의존성 0개 불변식을 유지한다.

### 3.3 D3 — 실전 경계·장애 시험 필수화 (Edge-Case, Upgrade & Failure-Path Testing)

모든 신규·수정 API, DB 스키마·마이그레이션, GPUI 뷰 상태 로직, CLI 도구, 웹 컴포넌트는 병합 전 **변경 대상 영역에 해당하는** 아래 6개 범주의 결정론적 오프라인 테스트를 갖춰야 한다.

1. **레거시·사전 마이그레이션 SQLite DB 업그레이드 (DB 스키마·원장·쿼리 변경 시)**: 새 컬럼이나 인덱스가 없는 기존 DB 파일 픽스처에서 마이그레이션이 멱등하게 적용되고 기존 행 조회·CSV 내보내기·NULL 기본값이 깨지지 않음을 검증한다.
2. **비정상·손상 입력 (API·파서·CLI·UI 입력 변경 시)**: 깨진 JSON, 누락된 필수 필드, 비정상 UTF-8, 음수·0·초대형 경계값, 경로 탈출(`..`)·심볼릭 링크 입력이 패닉 없이 구조화된 오류로 거절됨을 검증한다.
3. **빈 상태(Empty State) (집계·API·GPUI/웹 뷰 변경 시)**: 프로젝트·봇·메시지·원장·QA 요청이 0건인 초기 상태에서 API·집계·UI 모델이 안전하게 렌더링·응답함을 검증한다.
4. **경계 상한(Boundary Limits) (버퍼·예산·동시성·반복 로직 변경 시)**: 호출 횟수 상한, 동시성 세마포어, 출력 크기 상한(예: stdout 1 MiB / stderr 64 KiB), 파일·디스크 쿼터, 최대 재시도/리뷰 라운드(`MAX_REVIEW_ROUNDS = 3`)를 경계값에서 검증한다.
5. **인증·스코프 거절(Auth/Scope Denials) (인증·권한·라우트·MCP 변경 시)**: 미인증, 잘못된 스코프, 타 프로젝트/타 노드 ID 요청이 `401`/`403`으로 거절되고 부수 효과(DB 쓰기·하위 도구 호출)가 0건임을 부정 시험으로 검증한다.
6. **장애·취소·부분 실패 경로 (프로세스 실행·네트워크·복합 출처 변경 시)**: 하위 프로세스 비정상 종료·타임아웃·사전 취소·중간 취소 시 자식 프로세스 정리와 활성 턴 슬롯 반납을 검증하고, 부분 출처 장애 시 정상 출처 사실이 보존됨을 검증한다.

- **절대 불변식**:
  - `AGENTS.md §3`과 `af-adr-lint`의 `ADR-0001-NO-SKIPPED-TESTS` 규칙(`server-rs/crates/af-adr-lint/src/rules.rs:416-435`)에 따라 테스트를 약하게 고치거나 `skip`·`xfail`·이슈 번호 없는 `#[ignore]`로 통과시키지 않으며, 추적 이슈를 명시한 `#[ignore = "... #<n>"]`도 외부·수동 환경 전용 이연 테스트 외에 실패하는 수락 시험을 우회하는 용도로 쓰지 않는다.
  - 자동 시험 경로에서 유료 LLM API를 호출하지 않는다.
  - 모바일 연결·실기기 동작 검증은 단위 시험이나 모의 응답으로 대체하지 않고 [`ADR-0018`](0018-live-mobile-qa-pairing.md) 절차를 따른다.

### 3.4 D4 — 통합 후 프로덕트 검증 관문 (Post-Integration Release Verification Gate)

기능 브랜치를 `main`에 통합한 뒤 작업을 종료하거나 릴리스하기 전에 아래 8단계 관문을 순서대로 통과해야 한다. 일부만 통과한 경우 실행 범위(`verifiedScope`)와 미실행 범위(`unverifiedScope`)를 숨기지 않고 명시적으로 보고한다.

1. **10단계 전체 ADR CI (`tools/check-adr-ci.sh`, Stage 9 `af-arch-lint --base "$BASE_REF"` 포함)**:
   ```bash
   bash tools/check-adr-ci.sh --base main
   ```
   - CI 환경 및 엄격 검증에서는 `--strict`를 적용해 Stage 7·Stage 10 누락을 fail-closed로 차단한다.
   - `ADR-0019`(동반 브랜치) 병합 이후에는 Stage 10의 스킬 평가 자가 시험도 순수 Rust 실행 경로로 일원화된다.
2. **스킬 무결성·겹침 CI (`tools/check-skills-ci.sh`)**:
   ```bash
   bash tools/check-skills-ci.sh
   ```
3. **아키텍처 경계·메타 정책 단독 재검증 (`af-arch-lint`, `ADR-0014`)**:
   - Stage 9에 이미 포함돼 있으나, 정책·모듈 경계를 단독으로 다시 점검할 때는 메타 정책 단조성 검사가 누락되지 않도록 반드시 `--base main`을 함께 전달한다.
   ```bash
   cargo run --locked --manifest-path server-rs/Cargo.toml -p af-arch-lint -- check --repo-root . --config .agent-flow/arch-rules.toml --base main
   ```
4. **macOS GPUI 데스크톱 앱 전체 테스트**:
   ```bash
   cargo test --locked --manifest-path experiments/desk-gpui/Cargo.toml --features desk-gpui/test-support
   ```
5. **웹 앱 검증 (`app/apps/web` 변경 시 필수, [`ADR-0008`](0008-design-system-ssot-and-shared-components.md) 디자인 시스템 SSOT 준수)**:
   ```bash
   pnpm --dir app --filter @codeden/web run typecheck
   pnpm --dir app exec biome check apps/web
   pnpm --dir app --filter @codeden/web run test
   pnpm --dir app --filter @codeden/web run build
   ```
6. **로컬 앱 번들 리프레시·설치 갱신 및 라이브 기동·헬스 검증**:
   - 무서명 로컬 macOS 앱 번들 생성(`experiments/desk-gpui/dist/AgentFlow.app` 출력):
     ```bash
     sh experiments/desk-gpui/scripts/bundle-macos-app.sh
     ```
   - `bundle-macos-app.sh`는 `experiments/desk-gpui/dist/AgentFlow.app`만 생성하며 `/Applications/AgentFlow.app`을 자동으로 덮어쓰지 않는다. 설치된 앱을 갱신할 때는 사용자 데이터 디렉터리(`~/.agentflow-desk` 등)를 건드리지 않고 새 `.app` 번들만 명시적으로 교체·실행하거나, 저장소 기준 라이브 기동 스크립트(`sh experiments/desk-gpui/scripts/launch-real-desk.sh`)로 실제 앱을 기동한다.
   - 기동 후 루프백 헬스 엔드포인트(`GET http://127.0.0.1:<port>/api/health` → `200`)와 읽기 전용 진단을 실측 확인한다:
     ```bash
     cargo run --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --bin desk-doctor -- --port <port> --json
     ```
7. **모바일 변경 점검 및 테스트 빌드 배포 ([`ADR-0018`](0018-live-mobile-qa-pairing.md), `ADR-0019` 동반)**:
   - `git diff --name-only`로 `mobile/android`(Kotlin + Jetpack Compose) 또는 `mobile/ios`(Swift / SwiftUI) 변경 여부를 확인한다.
   - 변경이 있거나 모바일 연결 계약을 건드린 경우 [`ADR-0018`](0018-live-mobile-qa-pairing.md)에 따라 해당 플랫폼 Debug 빌드를 생성·설치하고 실제 Desk 연결·인증 조회를 검증한다(변경이 없으면 미변경 사실을 명시한다).
8. **안전한 작업 공간 정리 (설치 앱 비파괴)**:
   - 통합·검증이 끝난 뒤 임시 빌드 산출물과 임시 캐시를 정리하고, 병합이 완료된 링크드 워크트리는 `git worktree remove <경로>`로 제거한 뒤 `git worktree prune`으로 잔여 메타데이터를 정리한다.
   - 병합 완료된 임시 로컬 브랜치만 `git branch -d <브랜치>`로 정리하며, 미병합 브랜치의 강제 삭제(`-D`)는 사람 확인 없이 수행하지 않는다.
   - 정리 과정은 사용자가 설치해 실행 중인 Desk 앱 번들, 사용자 데이터 디렉터리, 활성 설정·원장 파일을 절대 삭제하거나 손상시키지 않아야 한다.

---

## 4. ADR-0002 삭제 전제(Unship / Deletable Harness) 경계

[`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md)(§2.2 소유권 경계, §2.3 Ship & Unship 적합성, §2.4 2-레인 품질 규율)에 따라 본 ADR의 요구 사항을 **지속 유지하는 Class A 프로덕션 기준**과 **언제든 교체·삭제할 수 있는 Class B / Lane 2 검증·진단 하네스**로 구분한다.

| 구성 요소 | `ADR-0002` 계층 구분 | `af` 코어 원장 영향 | 깨끗한 제거 이음새 (Unship Seam) 및 제거 트리거 |
| --- | --- | --- | --- |
| D1·D2·D3 런타임 안전성·안정 최적화·오프라인 경계 시험 규율 | Class A 지속 기준 | 없음(품질 불변식) | 삭제 대상이 아닌 영속 기준; 모든 Rust·GPUI·Web·Mobile 프로덕션 코드에 상시 적용 |
| 검증 셸 하네스 (`tools/check-adr-ci.sh`, `tools/check-skills-ci.sh`, `tools/lint-diff.sh`, `tools/test-skills-ci-smoke.sh`) | Class B / Lane 2 검증 하네스 | 없음(오프라인 게이트) | 단일 스크립트 및 CI 호출 제거로 분리 가능. 순수 Rust 통합 검증기(`ADR-0019` 동반)나 컴파일러·Clippy 기본 규칙이 동일 불변식을 상위 계층에서 완전 대체하면 사람 승인 하에 Unship |
| 읽기 전용 진단·실기동 가드 (`server-rs/crates/af-desk-server/src/bin/desk-doctor.rs`, `experiments/desk-gpui/scripts/test-launch-real-desk-guard.sh`, `.agent-flow/checks/rust-module-graph.sh` + `.agent-flow/arch-rules.toml`) | Class B / Lane 2 진단·가드 하네스 | 없음(읽기 전용·정적 검사) | 바이너리·어댑터 파일·단일 CI 단계 제거만으로 서버 런타임·원장 무영향 분리 가능. 1단계 컴파일 타임 경계 또는 네이티브 플랫폼 헬스 체크가 완전 흡수 시 사람 승인 하에 Unship |
| 벤치마크·평가 하네스 (`app/scripts/bench-desk-memory.mjs`, `app/scripts/bench-bots-memory-scenarios.mjs`, `tools/skill-eval-loop/` 및 향후 분리되는 별도 `[[bin]]` 벤치마크 타깃) | Class B / Lane 2 측정 하네스 | 없음(프로덕션 경로 분리) | 스크립트·하네스 디렉터리 또는 `[[bin]]` 타깃 삭제만으로 프로덕션 바이너리·계약 무영향 제거. 성능·평가 게이트가 불필요해지거나 상위 통합 도구로 대체 시 사람 승인 하에 Unship *(Unship 이력: `app/scripts/bench-bots-memory-scenarios.mjs`는 `tsr-unused-scripts`에서 제거)* |

- 어떤 검증·진단 하네스도 `af` 코어 원장 스키마·중단 의미론·`run.done` 완료 계약을 변경하거나 대체하지 않는다.
- 하네스 삭제(Unship)는 단순 호출 부재만으로 자동 수행하지 않고, 대체 1~2단계 강제 수단(타입·컴파일러·CI 규칙)이 동일 불변식을 보존함을 확인한 뒤 **사람 승인 하에** 수행한다.

---

## 5. 결과 (Consequences)

- **장점**:
  - 서버·GPUI 데스크톱 앱·CLI 전역에서 신규 패닉 호출과 취약한 최적화 해킹을 구조적으로 배제하고 1~2단계 린트/래칫으로 승격해 프로덕트 수준의 런타임 안정성과 크로스 플랫폼 재현성을 확보한다.
  - 구버전 DB 업그레이드·오류 입력·권한 거절·취소 경로가 변경 영역별로 병합 전 결정론적 검증을 거쳐 통합 후 현장 장애를 크게 줄인다.
  - 10단계 CI, 스킬·아키텍처 린트, GPUI/Web/Mobile 점검, 로컬 앱 번들·설치 갱신 및 `desk-doctor` 실기동 확인, 안전 정리가 단일 체크리스트로 고정되어 `ADR-0001`·`ADR-0002`·`ADR-0008`·`ADR-0014`·`ADR-0017`·`ADR-0018`·`ADR-0019`(동반)가 하나의 릴리스 규율로 완결된다.
- **제약과 트레이드오프**:
  - 프로덕션 코드에서 `.unwrap()`/`.expect()` 대신 명시적 오류 전파를 작성하고 해당 경계 시험을 추가하는 초기 작업량이 늘어난다.
  - 통합 후 로컬 앱 리프레시와 전체 관문 실행에 수 분의 검증 시간이 필요하지만, 부분 통과를 완료로 오인하는 회귀 비용보다 작다.
  - 모바일 실기기/에뮬레이터 검증과 외부 인프라 검증이 필요한 변경은 자동 모의 통과로 닫을 수 없으며, `verifiedScope` / `unverifiedScope`를 투명하게 분리해 기록해야 한다.
