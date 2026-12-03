---
status: accepted
date: 2026-12-03
scope: agentflow-desk (server-rs, crates, experiments/desk-gpui, app/apps/web, mobile/android, mobile/ios, tools, .github/workflows)
---

# ADR-0019: 플랫폼 공식 기술 스택 확정(Rust · GPUI · Web · 네이티브 모바일) 및 저장소 내 Python 전면 제거

소유자 아키텍처 결정에 따라 AgentFlow Desk의 전 계층 공식 기술 스택을 본 ADR로 고정한다. 서버·CLI·실행 코어·개발 도구·린트·오프라인 평가 하네스는 100% Rust로 통일하고, macOS 데스크톱 앱은 Rust GPUI로 고정한다. 웹 클라이언트는 TypeScript + React + TanStack Query + Zod를 사용하며, 모바일 앱은 Android(Kotlin + Jetpack Compose)와 iOS(Swift + SwiftUI) 네이티브 스택을 유지한다. 저장소 안의 모든 Python 스크립트와 테스트 파일(`.py`)은 제거하며, CI에서 `git ls-files '*.py'` 결과가 0건인지 강제한다.

본 결정은 [`AGENTS.md`](../../AGENTS.md), [`ADR-0001`](./0001-coding-and-design-principles.md)(5단계 강제 계층 및 코드 품질 원칙), [`ADR-0002`](./0002-deletable-harness-working-bots-and-rust-core.md)(삭제 가능한 하네스와 순수 Rust 코어), [`ADR-0006`](./0006-end-codeden-upstream-and-strangler-rust-api-migration.md)(Rust 서버 워크스페이스 이관), [`ADR-0008`](./0008-design-system-ssot-and-shared-components.md)(디자인 시스템 SSOT)과 함께 적용한다.

## 1. 공식 플랫폼 기술 스택

| 영역 | 경로 | 공식 스택 | 금지·경계 규칙 |
|---|---|---|---|
| **코어·서버·DB·실행기·도구·린트·평가** | `crates/`, `server-rs/` | **100% Rust** (`edition = "2024"`, `#![forbid(unsafe_code)]`) | 저장소 내 Python(`.py`) 스크립트·테스트·인라인 `python3` 호출 추가 금지. 코딩 상태 소유자는 `af` CLI 단일 진입점으로 유지한다. |
| **macOS 데스크톱 앱** | `experiments/desk-gpui/` | **Rust GPUI** (`theme.rs`·`ui_components.rs` SSOT 준수) | Electron·Tauri·Python 기반 데스크톱 래퍼를 도입하지 않는다. UI 레이아웃 변경은 `ADR-0001` 실측 검증 기준을 따른다. |
| **웹 앱** | `app/apps/web/` | **TypeScript + React + TanStack Query (`@tanstack/react-query`) + Zod (`zod`)** | `app/apps/web` 안에서 두 번째 코어를 만들지 않는다. 서버 응답은 Zod로 검증하고 데이터 상태는 TanStack Query로 관리하며, `ADR-0008` 디자인 토큰(`design-system.ts`)을 따른다. |
| **Android 모바일 앱** | `mobile/android/` | **Kotlin + Jetpack Compose** | 크로스플랫폼 런타임(React Native·Flutter)으로 대체하지 않는다. |
| **iOS 모바일 앱** | `mobile/ios/` | **Swift + SwiftUI** | 크로스플랫폼 런타임으로 대체하지 않는다. |

## 2. 저장소 내 Python 전면 제거 및 Rust 도구 치환

기존에 `tools/` 아래에 있던 15개 `.py` 파일과 셸 스크립트 안의 인라인 `python3` 블록 2건을 `server-rs/crates/af-desk-tools` 순수 Rust 크레이트로 이관하고 원본 `.py` 파일을 모두 삭제했다.

| 기존 Python 도구 | 치환된 Rust 바이너리 (`af-desk-tools`) | 주요 계약 및 보존 범위 |
|---|---|---|
| `tools/check-feature-map-selectors.py` | `af-feature-map-check` | `--repo-root`, `--feature-map`, `--format text\|json`, `--self-test` 플래그와 7종 합성 드리프트 프로브를 동일하게 유지한다. 기존 `routes_batch{1..4}/`뿐 아니라 기능별 공존 경로(`features/{read_api,af_cli,realtime}/`, `desk-gpui/src/features/**`)까지 재귀 스캔한다. |
| `tools/eval-golden/{run_eval.py,test_eval_harness.py}` | `af-eval-golden` | 10개 골든 태스크 × 3회 시도 오프라인 결정론 평가, `FOLD`/`KEEP_SUBAGENT` 판정, 이벤트 리플레이 검증, `--compare`·`--output`·`--json` 출력 스키마와 단위·CLI 시험 전체를 이관했다. 데이터 픽스처(`tools/eval-golden/{tasks.json,fixtures/*.json}`)는 JSON 데이터로 유지한다. |
| `tools/skill-eval-loop/*.py` (12개 파일) | `af-skill-eval-loop` | `evaluate`, `hill-climb`, `verify-sealed`, `seal-benchmark` 하위 명령, `MAX_HILL_ROUNDS = 3` 상한, 봉인 SHA-256 검증, 외부 홀드아웃 Git 경계 차단, 누적 라운드 원장, 블라인드 워크스페이스 정제, 4종 실패 신호·분류 체계를 이관했다. 시크릿 스캔은 중복 접두사 표를 두지 않고 `af-redact::scan_secret_spans` 단일 출처를 직접 호출한다. |
| `tools/check-skills-ci.sh`, `tools/test-skills-ci-smoke.sh` 인라인 `python3` | `af-skills-ci-helper` (`format-overlap`, `list-skill-versions`) | 셸 스크립트의 인라인 `python3` heredoc을 제거하고 Rust 바이너리 호출로 대체했다. |

### 2.1 Zero-Python 강제 기준 (`Tier 2: CI`)

- 저장소 추적 파일 기준 Python 파일은 항상 0건을 유지한다(`git ls-files '*.py'` 출력 없음).
- `tools/check-adr-ci.sh` Stage 10은 `git ls-files '*.py'`가 비어 있는지 먼저 검사해 1건이라도 발견되면 즉시 실패(종료 코드 `1`)하고, 이어서 `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-tools`를 실행한다.
- `.github/workflows/feature-map-selectors-ci.yml`은 Python 대신 Rust 툴체인(`1.94.1`)으로 `af-feature-map-check`를 빌드해 기본 Feature Map, `control-desk` 번들 복사본, `--self-test` 3단계를 실행한다.
- `server-rs/crates/af-desk-tools`는 네트워크 모듈(`std::net`, HTTP 클라이언트)을 의존성이나 코드에 포함하지 않으며, 오프라인 결정론 실행과 `paidLlmCalls == 0` 제약을 유지한다.

### 2.2 외부 CI 도구 예외 추적 (`skillevaluator==1.2.1`)

- `.github/workflows/skills-overlap-ci.yml`의 `uv tool install --python 3.13 "skillevaluator==1.2.1"` 단계는 저장소가 소유한 Python 소스 코드가 아니라 GitHub Actions 러너에 격리 설치하는 외부 서드파티 PyPI CLI다.
- 핵심 오프라인 스킬·MCP 중복 검사는 이미 Rust 바이너리(`desk-skills check-overlap`)가 수행한다. 외부 `skillevaluator` Tier 1 검사는 기존 CI 회귀를 막기 위해 현재 워크플로에서 격리된 외부 실행 단계로만 유지하며, 추후 Tier 1 규칙을 `af-skill-bundle`·`af-skills-mcp`로 완전 이관하면 `skills-overlap-ci.yml`에서 `setup-uv`와 `skillevaluator` 설치 단계를 단독 삭제한다.
- `skills/desk/control-desk/1.0.0/SKILL.md`와 `docs/qa/desk-feature-map.md`의 본문 안내 문구와 `skills/skills.lock.json` 해시는 기존 병렬 PR과의 충돌과 락파일 드리프트를 피하기 위해 본 변경에서 수정하지 않았으며, 후속 `control-desk` 마이너 버전 갱신 시 명령 예시를 `af-feature-map-check`로 동기화한다.

## 3. 삭제 가능한 하네스 및 Unship 경계 (`ADR-0002` 연계)

[`ADR-0002`](./0002-deletable-harness-working-bots-and-rust-core.md) §2.3과 §2.4의 2-레인 규율에 따라 `server-rs/crates/af-desk-tools`와 오프라인 데이터 픽스처는 **Class B 삭제 가능 도구·평가 하네스**로 분류한다. 제품 런타임 코어(`af-desk-server`, `af-desk-db`, `desk-gpui`, `af-provider-exec`, `app/apps/web`, `mobile/*`)는 `af-desk-tools`에 어떠한 컴파일·런타임 의존성도 갖지 않는다.

| 구성 요소 | 분류 | 런타임 제품 의존성 | Unship(제거) 방법 및 제거 조건 |
|---|---|---|---|
| `server-rs/crates/af-desk-tools/` (`af-feature-map-check`, `af-eval-golden`, `af-skill-eval-loop`, `af-skills-ci-helper`) | Class B 오프라인 검증·평가 하네스 | 없음(런타임 크레이트에서 import 금지) | `server-rs/Cargo.toml` 멤버 항목과 `server-rs/crates/af-desk-tools/` 디렉터리, 그리고 각 CI 호출 1줄씩을 삭제해도 제품 서버·데스크톱·웹·모바일 빌드와 실행에 영향이 없다. |
| `tools/eval-golden/{tasks.json,fixtures/*.json}` | Class B 오프라인 골든 데이터 픽스처 | 없음 | 평가 하네스 은퇴 시 디렉터리 통째 삭제 가능. |
| `tools/skill-eval-loop/fixtures/*.{json,sha256}` | Class B 오프라인 봉인 스킬 벤치마크 픽스처 | 없음 | 스킬 평가 하네스 은퇴 시 디렉터리 통째 삭제 가능. |
| `.github/workflows/skills-overlap-ci.yml` 외부 `skillevaluator==1.2.1` | 외부 CI 도구 단계 | 없음 | Rust `desk-skills`가 Tier 1 검사를 대체한 뒤 워크플로 2단계(`setup-uv`, `uv tool install`)와 `check-skills-ci.sh` 3·4단계를 삭제한다. |

### 3.1 제거 트리거 (Unship Criteria)

- `af-eval-golden`은 10개 골든 태스크의 서브에이전트 접기(`FOLD`/`KEEP_SUBAGENT`) 결정이 제품 계약으로 고정되고 더 이상 회귀 추적에 쓰이지 않을 때 제거한다.
- `af-skill-eval-loop`은 번들 스킬 검증이 `af-skill-bundle`·`af-skills-mcp` 상시 린트로 완전히 흡수될 때 제거한다.
- `af-feature-map-check`는 UI 셀렉터·라우트 무결성이 컴파일 타임 타입 코드생성으로 대체될 때 제거한다.

## 4. 버린 대안

- **저장소 도구만 Python으로 남겨 두는 안:** Rust·TypeScript·Kotlin·Swift에 더해 Python 인터프리터·버전·패키징 관리를 CI와 로컬 개발 환경에 상시 유지해야 하므로 기각했다.
- **Python 도구를 Node/TypeScript 스크립트로 옮기는 안:** 서버·CLI·린트·아키텍처 검사(`af-adr-lint`, `af-arch-lint`, `af-skill-bundle`)가 이미 `server-rs/` Rust 워크스페이스에 모여 있다. 평가·검증 도구를 Node로 흩어 놓으면 `ADR-0001` 단일 코어 원칙과 `ADR-0002` 순수 Rust 방향에 어긋나므로 기각했다.
- **`af-desk-tools` 안에 별도 시크릿 접두사 표를 복사하는 안:** `.agent-flow/arch-rules.toml`의 `secret-prefix-ssot` 차단 규칙을 위반한다. `af-redact::scan_secret_spans`를 직접 의존해 단일 출처를 지켰다.

## 5. 결과 및 확인 기준 (Consequences)

- `git ls-files '*.py'`는 0건을 반환하며, `tools/check-adr-ci.sh` Stage 10이 새 `.py` 파일 유입을 CI에서 자동 차단한다.
- `af-desk-tools`는 외부 크레이트를 새로 추가하지 않고 `server-rs/Cargo.lock`에 이미 잠긴 `serde`, `serde_json`, `sha2`, `chrono`와 내부 `af-redact`만 사용한다.
- `cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools`와 `cargo clippy --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools --all-targets -- -D warnings`가 경고 0건·미실행(ignored) 0건으로 통과해야 한다.
- `tools/check-skills-ci.sh`, `tools/test-skills-ci-smoke.sh`, `.github/workflows/feature-map-selectors-ci.yml`은 모두 순수 Rust 바이너리(`af-feature-map-check`, `af-skills-ci-helper`)로 동작한다.
