---
status: accepted
date: 2026-12-03
scope: agentflow-desk (server-rs, crates, experiments/desk-gpui, app/apps/web, mobile/android, mobile/ios, tools, .github/workflows)
---

# ADR-0019: 플랫폼 공식 기술 스택 확정(Rust · GPUI · Web · 네이티브 모바일) 및 제품 Python 금지 정책

소유자 아키텍처 결정에 따라 AgentFlow Desk의 전 계층 공식 기술 스택을 본 ADR로 고정한다. 서버·CLI·실행 코어·개발 도구·린트·오프라인 평가 하네스는 Rust를 공식 스택으로 고정하고, macOS 데스크톱 앱은 Rust GPUI로 고정한다. 웹 클라이언트는 TypeScript + React + TanStack Query + Zod를 사용하며, 모바일 앱은 Android(Kotlin + Jetpack Compose)와 iOS(Swift + SwiftUI) 네이티브 스택을 유지한다. 앱에 들어가거나 제품이 실행 중에 부르는 Python은 금지한다. 개발과 시험에만 쓰는 Python 스크립트는 §2.1의 정확한 경로만 허용하고, 검사는 그 밖의 추적 `.py`가 있으면 실패한다. `core/`의 시험과 평가용 Python은 이 검사에서 빠지며 코어의 자체 기준(`core/AGENTS.md`, ADR-0045)을 따른다.

본 결정은 [`AGENTS.md`](../../AGENTS.md), [`ADR-0001`](./0001-coding-and-design-principles.md)(5단계 강제 계층 및 코드 품질 원칙), [`ADR-0002`](./0002-deletable-harness-working-bots-and-rust-core.md)(삭제 가능한 하네스와 순수 Rust 코어), [`ADR-0006`](./0006-end-codeden-upstream-and-strangler-rust-api-migration.md)(Rust 서버 워크스페이스 이관), [`ADR-0008`](./0008-design-system-ssot-and-shared-components.md)(디자인 시스템 SSOT)과 함께 적용한다.

## 1. 공식 플랫폼 기술 스택

| 영역 | 경로 | 공식 스택 | 금지·경계 규칙 |
|---|---|---|---|
| **코어·서버·DB·실행기·도구·린트·평가** | `core/`, `server-rs/` | **100% Rust** (`edition = "2024"`). `unsafe`는 두 곳의 기준이 다르다(표 아래) | 제품 코드의 Python 금지. 개발·시험 전용 `.py`는 §2.1 허용 목록만 두고, `tools/` 셸 스크립트의 인라인 `python3` 호출은 새로 더하지 않는다. 코딩 상태 소유자는 `af` CLI 단일 진입점으로 유지한다. |
| **macOS 데스크톱 앱** | `experiments/desk-gpui/` | **Rust GPUI** (`theme.rs`·`ui_components.rs` SSOT 준수) | Electron·Tauri·Python 기반 데스크톱 래퍼를 도입하지 않는다. UI 레이아웃 변경은 `ADR-0001` 실측 검증 기준을 따른다. |
| **웹 앱** | `app/apps/web/` | **TypeScript + React + TanStack Query (`@tanstack/react-query`) + Zod (`zod`)** | `app/apps/web` 안에서 두 번째 코어를 만들지 않는다. 서버 응답은 Zod로 검증하고 데이터 상태는 TanStack Query로 관리하며, `ADR-0008` 디자인 토큰(`design-system.ts`)을 따른다. |
| **Android 모바일 앱** | `mobile/android/` | **Kotlin + Jetpack Compose** | 크로스플랫폼 런타임(React Native·Flutter)으로 대체하지 않는다. |
| **iOS 모바일 앱** | `mobile/ios/` | **Swift + SwiftUI** | 크로스플랫폼 런타임으로 대체하지 않는다. |

`unsafe` 기준은 작업 공간마다 다르다.

- `server-rs/`는 모든 크레이트에서 `unsafe`를 금지한다(`server-rs/Cargo.toml`의 `unsafe_code = "forbid"`. 이 설정을 물려받지 않는 크레이트 3개는 자기 `Cargo.toml`에 같은 값을 적는다).
- `core/`는 작업 공간 전체 금지가 없다. 크레이트 10개 가운데 8개가 `#![forbid(unsafe_code)]`를 직접 적는다. `core/crates/af-sandbox`는 운영체제 호출 때문에 `unsafe`를 쓴다. `core/crates/af-review`는 `unsafe` 코드가 없지만 금지 속성도 없다. `core/Cargo.toml`은 `unsafe_op_in_unsafe_fn = "deny"`를 공통으로 건다.

## 2. 저장소 내 Python 제거 현황 및 Rust 도구 치환

1차 이관으로 `tools/` 아래의 모든 `.py` 파일 15개와 `tools/` 셸 스크립트 안의 인라인 `python3` 블록 2건을 `server-rs/crates/af-desk-tools` 순수 Rust 크레이트로 치환하고 원본 `.py` 파일을 모두 삭제했다.

| 기존 Python 도구 | 치환된 Rust 바이너리 (`af-desk-tools`) | 주요 계약 및 보존 범위 |
|---|---|---|
| `tools/check-feature-map-selectors.py` | `af-feature-map-check` | `--repo-root`, `--feature-map`, `--format text\|json`, `--self-test` 플래그와 7종 합성 드리프트 프로브를 동일하게 유지한다. 기존 `routes_batch{1..4}/`뿐 아니라 기능별 공존 경로(`features/{read_api,af_cli,realtime}/`, `desk-gpui/src/features/**`)까지 재귀 스캔한다. |
| `tools/eval-golden/{run_eval.py,test_eval_harness.py}` | `af-eval-golden` | 10개 골든 태스크 × 3회 시도 오프라인 결정론 평가, `FOLD`/`KEEP_SUBAGENT` 판정, 이벤트 리플레이 검증, `--compare`·`--output`·`--json` 출력 스키마와 단위·CLI 시험 전체를 이관했다. 데이터 픽스처(`tools/eval-golden/{tasks.json,fixtures/*.json}`)는 JSON 데이터로 유지한다. |
| `tools/skill-eval-loop/*.py` (12개 파일) | `af-skill-eval-loop` | `evaluate`, `hill-climb`, `verify-sealed`, `seal-benchmark` 하위 명령, `MAX_HILL_ROUNDS = 3` 상한, 봉인 SHA-256 검증, 외부 홀드아웃 Git 경계 차단, 누적 라운드 원장, 블라인드 워크스페이스 정제, 4종 실패 신호·분류 체계를 이관했다. 시크릿 스캔은 중복 접두사 표를 두지 않고 `af-redact::scan_secret_spans` 단일 출처를 fail-closed로 호출한다. |
| `tools/check-skills-ci.sh`, `tools/test-skills-ci-smoke.sh` 인라인 `python3` | `af-skills-ci-helper` (`format-overlap`, `list-skill-versions`) | `tools/` 셸 스크립트의 인라인 `python3` heredoc을 제거하고 Rust 바이너리 호출로 대체했다. |

### 2.1 Python 강제 기준 (`Tier 2: CI`)

- 앱에 들어가거나 제품이 실행 중에 부르는 Python은 금지한다. VM 배포 스크립트(`deploy/vm/`)에 남은 인라인 `python3`는 §2.2의 잔여분이며 Rust로 옮길 대상이다.
- 개발과 시험에만 쓰는 Python 스크립트는 `tools/check-adr-ci.sh`의 `STAGE10_DEV_PYTHON_FILES`에 적은 정확한 경로만 허용한다. 이 배열이 목록의 정본이다. 폴더나 와일드카드로 적지 않는다.
- **VM 배포 도구 예외(소유자 결정 2026-12-23, `#2576`):** `deploy/vm/afdesk-release.py`는 서버 VM에서 root로 도는 도구라 개발용이 아니지만 Python으로 둔다. 예외는 이 파일과 그 시험 `deploy/vm/test-release.py` 두 개뿐이고, 같은 배열에 정확한 경로로 적는다. `deploy/vm/`의 다른 파일로 넓히지 않는다. `ADR-0017` D4에서 `deploy/vm`을 Rust로 바꿀 때 두 파일과 목록의 두 줄을 지운다.

| 허용 경로 | 쓰는 때 |
|---|---|
| `tools/dev-check.py` | 개발 빌드·시험의 잠금과 대기. 앱을 만드는 스크립트(`experiments/desk-gpui/scripts/bundle-macos-app.sh`, `launch-real-desk.sh`)가 Cargo 빌드에 쓴다. `tomllib` 때문에 Python 3.11 이상이 필요하다. 앱 묶음에는 담지 않는다. |
| `tools/test-dev-check.py` | `dev-check.py` 시험 |
| `tools/reclaim-merged.py`, `tools/test-reclaim-merged.py` | 병합이 끝난 작업 폴더 정리와 그 시험 |
| `tools/generate-bot-profiles.py` | 시안의 봇 프로필 자산 생성 |
| `tools/run-android-shell-approvals-v9.py` | Android 실서버 시험 실행 |
| `native/computer-use-macos/IntegrationTests/background_button.py`, `replay_background.py` | 컴퓨터 사용 도구의 실기기 시험 |
| `deploy/vm/afdesk-release.py`, `deploy/vm/test-release.py` | 위의 VM 배포 도구 예외와 그 시험. 앱 묶음에는 담지 않는다 |

- `tools/check-adr-ci.sh` Stage 10은 `core/` 밖에서 목록에 없는 추적 `.py`가 있거나 목록의 파일이 추적되지 않거나 없으면 즉시 실패(종료 코드 `1`)하고, 이어서 `cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools`를 실행한다.
- `experiments/desk-gpui/scripts/check-mac-signature.sh`는 만든 앱 묶음 안에 `.py`나 `.pyc`(대소문자 무관)가 있으면 실패한다.
- `.github/workflows/feature-map-selectors-ci.yml`은 Python 대신 Rust 툴체인(`1.101.0`)으로 `af-feature-map-check`를 빌드해 기본 Feature Map, `control-desk` 현행 판(지금 `1.0.7`)의 번들 복사본, `--self-test` 3단계를 실행한다.
- `docs/qa/desk-feature-map.md`, `docs/adr/0017`, `skills/desk/control-desk/1.0.1/SKILL.md`(불변 `1.0.0` 보존, `skills/skills.lock.json` 등록. 지금 현행 판은 `1.0.7`이다), `tools/skill-eval-loop/fixtures/control-desk.benchmark.json`의 검증 명령 안내를 모두 `af-feature-map-check`로 동기화했다.
- `server-rs/crates/af-desk-tools`는 네트워크 모듈(`std::net`, `TcpStream`, `UdpSocket`, `tokio::net`, `reqwest`)을 의존성이나 소스에 포함하지 않으며, 오프라인 결정론 실행과 `paidLlmCalls == 0` 제약을 단위 시험으로 검증한다.

### 2.2 잔여 인라인 `python3` 레거시 및 외부 CI 도구 추적

본 PR은 `ADR-0001` 원자적 PR 분할 원칙에 따라 모든 추적 `.py` 파일(15개)과 `tools/` 내 인라인 `python3`를 우선 제거했다. 아래 잔여 항목은 저장소 내 별도 하위 시스템에 속하며 후속 원자적 PR에서 순차 제거한다.

| 위치 | 현재 용도 | 구분 | 후속 제거 계획 |
|---|---|---|---|
| `.agent-flow/checks/rust-module-graph.sh` | `af-arch-lint` Stage 9 모듈 의존 그래프 추출기(기본은 `af-arch-lint rust-module-graph` Rust 내장 경로, `$AF_ARCH_LINT_BIN` 미지정 시 인라인 `python3` 폴백) | 저장소 내 잔여 셸-인라인 `python3`(폴백 전용) | `#157`에서 Rust 추출기 이관을 완료했다. 바이너리 없이 셸 스크립트를 직접 호출하는 경로가 사라지면 인라인 `python3` 폴백을 삭제한다. |
| `deploy/vm/{afdesk-hostctl,backup-status.sh,check-sockets.sh,provision.sh,test-bk1.sh,test-gcp.sh,test-static.sh}`, `deploy/vm/gcp/{backup-status.sh,cloud-host.sh,firewall-zero-ingress.sh,restore-volume.sh,snapshot-schedule.sh}` | Ubuntu VM 배포·호스트 상태·소켓 점검 셸 스크립트(인라인 `python3`) | 저장소 내 잔여 셸-인라인 `python3` | `ADR-0017` D4(`deploy/vm` 순수 Rust 전환) 후속 PR에서 Rust CLI로 일괄 치환한다. |
| `.github/workflows/skills-overlap-ci.yml` (`skillevaluator==1.2.1`) | GitHub Actions 러너에 `uv tool install`로 설치하는 외부 PyPI CLI(Tier 1 검사) | 외부 서드파티 CI 바이너리 | 핵심 중복 검사는 이미 `desk-skills check-overlap`(Rust)이 수행한다. Tier 1 규칙을 `af-skill-bundle`·`af-skills-mcp`로 흡수한 뒤 `setup-uv`와 `skillevaluator` 설치 단계를 삭제한다. |

## 3. 삭제 가능한 하네스 및 Unship 경계 (`ADR-0002` 연계)

[`ADR-0002`](./0002-deletable-harness-working-bots-and-rust-core.md) §2.3과 §2.4의 2-레인 규율에 따라 `server-rs/crates/af-desk-tools`와 오프라인 데이터 픽스처는 **Class B 삭제 가능 도구·평가 하네스**로 분류한다. 제품 런타임 코어(`af-desk-server`, `af-desk-db`, `desk-gpui`, `app/apps/web`, `mobile/*`)는 `af-desk-tools`에 어떠한 컴파일·런타임 의존성도 갖지 않는다.

| 구성 요소 | 분류 | 런타임 제품 의존성 | Unship(제거) 방법 및 제거 조건 |
|---|---|---|---|
| `af-eval-golden`, `af-skill-eval-loop`, `af-feature-map-check` (`server-rs/crates/af-desk-tools/`) | Class B 오프라인 평가·셀렉터 검증 하네스 | 없음(제품 런타임 크레이트에서 import 금지) | 각 바이너리와 `tools/check-adr-ci.sh` Stage 10, `.github/workflows/feature-map-selectors-ci.yml`, `tools/check-skills-ci.sh` 2.5단계 호출을 제거해도 제품 서버·데스크톱·웹·모바일 빌드와 실행에 영향이 없다. |
| `af-skills-ci-helper` (`server-rs/crates/af-desk-tools/`) | Class B CI 출력 보조기 | 없음(셸 CI 스크립트 전용) | `tools/check-skills-ci.sh`(릴리스 TSV 생성)와 `tools/test-skills-ci-smoke.sh`(스텁 버전 목록 출력)가 직접 호출한다. `af-desk-tools` 크레이트 전체를 제거할 때는 두 스크립트의 TSV/목록 출력을 `desk-skills` 하위 명령으로 옮기거나 해당 `skillevaluator` 3·4단계와 함께 제거한다. |
| `tools/eval-golden/{tasks.json,fixtures/*.json}` | Class B 오프라인 골든 데이터 픽스처 | 없음 | `af-eval-golden` 은퇴 시 디렉터리 통째 삭제 가능. |
| `tools/skill-eval-loop/fixtures/*.{json,sha256}` | Class B 오프라인 봉인 스킬 벤치마크 픽스처 | 없음 | `af-skill-eval-loop` 은퇴 시 디렉터리 통째 삭제 가능. |
| `.github/workflows/skills-overlap-ci.yml` 외부 `skillevaluator==1.2.1` | 외부 CI 도구 단계 | 없음 | Rust `desk-skills`가 Tier 1 검사를 대체한 뒤 워크플로 2단계(`setup-uv`, `uv tool install`)와 `check-skills-ci.sh` 3·4단계를 삭제한다. |

### 3.1 제거 트리거 (Unship Criteria)

- `af-eval-golden`은 10개 골든 태스크의 서브에이전트 접기(`FOLD`/`KEEP_SUBAGENT`) 결정이 제품 계약으로 고정되고 더 이상 회귀 추적에 쓰이지 않을 때 제거한다.
- `af-skill-eval-loop`은 번들 스킬 검증이 `af-skill-bundle`·`af-skills-mcp` 상시 린트로 완전히 흡수될 때 제거한다.
- `af-feature-map-check`는 UI 셀렉터·라우트 무결성이 컴파일 타임 타입 코드생성으로 대체될 때 제거한다.

## 4. 버린 대안

- **저장소 도구(`.py`)를 제한 없이 Python으로 두는 안:** 신규 도구·평가 하네스를 `.py`로 계속 늘리면 Rust 워크스페이스와 별개로 Python 모듈·테스트 하네스를 이중 관리하게 되므로 기각했다. 개발·시험 전용 스크립트는 §2.1의 경로만 예외로 둔다.
- **Python 도구를 Node/TypeScript 스크립트로 옮기는 안:** 서버·CLI·린트·아키텍처 검사(`af-adr-lint`, `af-arch-lint`, `af-skill-bundle`)가 이미 `server-rs/` Rust 워크스페이스에 모여 있다. 평가·검증 도구를 Node로 흩어 놓으면 `ADR-0001` 단일 코어 원칙과 `ADR-0002` 순수 Rust 방향에 어긋나므로 기각했다.
- **`af-desk-tools` 안에 별도 시크릿 접두사 표를 복사하는 안:** `.agent-flow/arch-rules.toml`의 `secret-prefix-ssot` 차단 규칙을 위반한다. `af-redact::scan_secret_spans`를 직접 의존해 단일 출처를 지켰다.

## 5. 결과 및 확인 기준 (Consequences)

- `git ls-files '*.py' ':!core/'`는 §2.1의 목록만 반환하며, `tools/check-adr-ci.sh` Stage 10이 목록 밖의 새 `.py` 파일 유입을 CI에서 자동 차단한다.
- 개발·시험 전용 Python 예외는 Class B다. 같은 일을 Rust 도구나 CLI가 하게 되면 해당 스크립트와 목록의 그 줄을 함께 지운다.
- `af-desk-tools`는 외부 크레이트를 새로 추가하지 않고 `server-rs/Cargo.lock`에 이미 잠긴 `serde`, `serde_json`, `sha2`, `chrono`와 내부 `af-redact`만 사용한다.
- `cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools`와 `cargo clippy --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools --all-targets -- -D warnings`가 경고 0건·미실행(ignored) 0건으로 통과해야 한다.
- `tools/check-skills-ci.sh`, `tools/test-skills-ci-smoke.sh`, `.github/workflows/feature-map-selectors-ci.yml`은 모두 순수 Rust 바이너리(`af-feature-map-check`, `af-skills-ci-helper`)로 동작한다.
- 잔여 셸-인라인 `python3`(§2.2 표의 `.agent-flow/checks/rust-module-graph.sh`와 `deploy/vm/` 스크립트)이 모두 Rust로 이관되면 Stage 10 게이트를 인라인 `python3` 탐지까지 확장한다.
