---
status: accepted
date: 2026-12-02
scope: agentflow-desk (server-rs/crates/af-arch-lint, server-rs/crates/af-adr-lint, server-rs/crates/af-desk-server)
---

# ADR-0014: 선언형 아키텍처·개발패턴 CI 자동 검증 및 자가개선 규칙 제안 (`af-arch-lint`)

에이전트나 개발자가 프로젝트에서 작업할 때 아키텍처 경계 위반과 반복되는 개발 패턴 결함을 결정론적 CI 게이트로 승격하고, 저장소 이력 기반 0-LLM 역추적(backtest) 결과를 `Class J` 텍스트 제안(`maxAllowedStage = "proposed"`)으로 자가개선 루프에 연결하는 **언어 중립 검증 코어(`af-arch-lint`) + 프로젝트 로컬 어댑터 프로토콜(`af-arch-graph/1`, `af-arch-check/1`)** 아키텍처를 본 ADR로 확정한다.

## 1. 맥락

### 1.1 기존 자산과 한계

- `server-rs/crates/af-adr-lint/`: `Cargo.toml` 외부 의존성 0개(`af-adr-lint` 단독)로 Rust·TS/JS·Kotlin·Swift·Python 다국어 렉서와 `ADR-0001` 규칙(주석 금지, 린트 억제 금지, 테스트 스킵 금지, 비밀 파일 차단 등)을 제공하지만, 이 저장소 전용 규칙이 하드코딩되어 있어 외부 프로젝트의 아키텍처 경계(Hexagonal, Android Modular, FSD, Go/Dart/C# 패키지 경계 등)를 선언적으로 표현할 수 없었다.
- `server-rs/crates/af-desk-server/src/self_improvement/`: `af retro --json` 기반 `Class J` 제안 투영과 `M7/G7` 승격 차단(`403 promotion_gated_by_m7_g7`)은 갖추고 있으나, 저장소의 구조적 아키텍처·패턴 규칙을 역추적하고 규칙 추가/폐기(`arch_rule_proposal`, `subtract_arch_rule`) 제안을 산출하는 브리지가 없었다.
- `server-rs/Cargo.lock`: 오프라인 잠금 빌드(`cargo test --offline --locked`, `cargo build --release --offline --locked`)를 유지해야 하므로 새 서드파티 크레이트 추가 없이 기존 잠금 크레이트(`serde`, `serde_json`, `sha2`)와 워크스페이스 크레이트(`af-adr-lint`)만으로 구성해야 한다.

### 1.2 핵심 설계 통찰: 왜 언어별 파서를 Desk에 하드코딩하지 않는가

초기 대안은 `af-arch-lint` 내부에 Cargo·TypeScript·Gradle·SwiftPM·Python 파서를 직접 내장하는 것이었다. 그러나 실제 소프트웨어 생태계에는 Go, Dart/Flutter, Java/Maven, C#/.NET, Elixir, Ruby 등 수십 개 언어와 동적 빌드 플러그인(Gradle `build-logic` 컨벤션 플러그인, 커스텀 번들러 별칭 등)이 공존한다.

- **핵심 결정**: 언어·빌드 도구 특화 추출기(어댑터)는 AgentFlow가 해당 사용자 프로젝트에서 작업할 때 그 프로젝트의 네이티브 도구(`cargo metadata`, Gradle, `go list`, Python AST, TypeScript 컴파일러 등)로 **사용자 프로젝트 내부(`.agent-flow/checks/`)에 생성**하고, AgentFlow Desk(`af-arch-lint`)는 **언어에 완전히 중립적인 검증·그래프 평가·베이스라인 래칫·신뢰 게이트·0-LLM 백테스트 코어**만 한 번 소유한다.

## 2. 아키텍처 선택 비교

| 설계 축 | 선택안 (채택) | 기각안 | 채택 근거 및 트레이드오프 |
| --- | --- | --- | --- |
| 크레이트 경계 | 별도 크레이트 `server-rs/crates/af-arch-lint` (`af-adr-lint`, `serde`, `serde_json`, `sha2`만 의존, 신규 서드파티 0개) | `af-adr-lint`에 병합 | `af-adr-lint`의 외부 의존성 0개 불변식 유지. `Cargo.lock` 신규 서드파티 0개, 릴리스 바이너리 1.3 MB, `env -i` 단독 실행 가능. |
| 언어별 그래프/린트 분석 | 프로젝트 로컬 어댑터 프로토콜(`af-arch-graph/1`, `af-arch-check/1`) + 언어 중립 코어 평가기 | Desk 내부에 5개 언어 파서 하드코딩 | 모든 언어(Go·Dart·Kotlin·Swift·Rust·TS·Python·.NET 등)에 즉시 확장 가능. 단, 어댑터 품질 보증을 위해 4단계 하드 신뢰 게이트(쌍 픽스처 증명·메타 약화 차단·단조 베이스라인·보안 격리)를 코어에서 강제한다. |
| AI/프로젝트 생성 어댑터 신뢰성 | **Stage 1 쌍 픽스처 증명(fail-closed `exit 2`)** + **Stage 2 메타 정책 약화 감시** + **경로 격리·심볼릭 링크 차단·환경변수 스크럽·타임아웃** | 어댑터 출력을 검증 없이 신뢰 | 빈 출력(vacuous) 어댑터나 오탐 어댑터가 CI를 통과하는 문제를 `exit 2 (invalid_rule_fixture)`로 기계 차단. |
| 기존 부채 도입 | **Stage 3 단조 감소 베이스라인 래칫(`.agent-flow/arch-baseline.json`, SHA-256 무결성)** | 기존 저장소 전체를 즉시 `blocking` | 기존 레거시 저장소(`ai_bot_trading` 등)도 도입 당일 기본 브랜치 차단 0건으로 시작하고, 부채가 늘어나면 즉시 차단하며 `baseline --prune`으로만 줄인다. |
| 자가개선 브리지 | **Stage 4 0-LLM 결정론적 역추적(`N=100`, 10초 예산, `fpRatio <= 0.05`, `max_dismissal_rate = 0.25`)** + `Class J` 읽기 전용 투영(`403 promotion_gated_by_m7_g7`) | LLM 호출 기반 자동 규칙 적용 | `design/SPEC/CONTRACTS.md` (§0, §5.3, §5.4, §18.1) 준수. 0-LLM·바이트 동일 결정론·사용자 저장소 무쓰기(0 disk writes) 보장. |

## 3. 확정 설계

### 3.1 `af-adr-lint` 최소 안전 확장 (`[dependencies]` 0개 유지)

- `server-rs/crates/af-adr-lint/src/lexer.rs`에 `Language::Python` 지원(삼중 따옴표 문자열 `"""`/`'''` 및 raw/f-string 접두사, `#` 줄 주석, 정수 나눗셈 `//` 구분)을 추가해, Python 삼중 따옴표 문자열 내부의 `# noqa`·`# type: ignore` 문구가 오탐되지 않도록 개선하고 `af-arch-lint`가 공용 렉서·diff 파서·비밀 파일 판별기를 재사용한다.

### 3.2 선언형 규칙 스키마 (`.agent-flow/arch-rules.toml`, `af-arch-rules/1`)

- `[repo]`: `default_branch`, `baseline_file`, `exclude_globs`.
- `[[rules]]`:
  - **내장 언어 중립 규칙**: `secret_file_hygiene`, `frozen_path`, `diff_token_ratchet` (`net_delta` 지원, 지원 언어는 렉서 `code_no_strings`로 주석·문자열 오탐 배제).
  - **프로젝트 로컬 어댑터 규칙**:
    - `kind = "graph_adapter"`: `.agent-flow/checks/` 내부 실행 파일이 표준 출력으로 `af-arch-graph/1` JSON(`{ schemaVersion, nodes, edges: [{ from, to, file, line }] }`)을 출력하면, 코어의 언어 중립 그래프 엔진(`src/graph.rs`)이 `layer_deny`(직접 + BFS 전이 폐포), `no_cycles`(Tarjan SCC + 사전순 최소 회전 정규 사이클 핑거프린트), `allowed_entries`(퍼블릭 배럴/파사드 우회 차단)를 평가한다.
    - `kind = "check_adapter"`: `.agent-flow/checks/` 내부 실행 파일이 `af-arch-check/1` JSON(`{ schemaVersion, violations: [{ ruleId, path, line, fingerprint, message }] }`)을 출력하면, 코어가 `shadow` / `ratchet_diff` / `blocking` 및 베이스라인 래칫을 동일하게 적용한다.
  - **Fail-Closed 검증 거부**: `graph_adapter`가 아닌 규칙이 그래프 정책 필드를 선언하면 `unsupported_without_graph_adapter`로 즉시 거부한다. 어댑터 규칙은 `fixtures.positive`·`fixtures.negative`와 `.agent-flow/checks/` 격리 경로가 필수다.

### 3.3 4단계 신뢰 게이트와 실행 보안

1. **Stage 1 — 쌍 픽스처 증명 (`src/fixtures.rs`)**: 활성화된 모든 어댑터 규칙(및 픽스처 선언 규칙)을 매 검사마다 `positive`(위반 0건 필수)와 `negative`(동일 `rule_id` 위반 1건 이상 필수)에 대해 실행한다. 하나라도 어긋나면 `exit 2 (invalid_rule_fixture)`로 즉시 실패한다.
2. **Stage 2 — 메타 정책 약화 감시 (`src/meta_guard.rs`, `ARCH-META-POLICY-WEAKENED`)**: PR diff에서 규칙 삭제·비활성화, 모드 하향(`blocking -> ratchet_diff|shadow`, `ratchet_diff -> shadow`), `exclude_globs` 확장, `transitive = true -> false` 약화, `.agent-flow/arch-baseline.json` 항목 증가, 픽스처·어댑터 삭제를 감지해 차단한다.
3. **Stage 3 — 단조 베이스라인 래칫 (`src/baseline.rs`)**: `(ruleId, path, fingerprint)` 정렬 목록 + SHA-256 다이제스트로 무결성을 검증하며 변조 시 `exit 2`로 차단한다. `af-arch-lint baseline --prune`은 해소된 부채만 단조 감소시킨다.
4. **Stage 4 — 어댑터 실행 격리 (`src/adapter.rs`)**: 실행 경로는 `<repo_root>/.agent-flow/checks/` 하위로 정규화·검증하며 경로 역참조(`..`)와 심볼릭 링크를 전면 거부한다. `env_clear()` 후 최소 안전 환경(`PATH`, `HOME`, `LC_ALL=C`, `LANG=C`, `TZ=UTC`, `AF_ARCH_*`)만 주입해 비밀 환경변수 유출을 차단하고, 타임아웃(기본 15초, 상한 60초)과 출력 상한(stdout 8 MiB, stderr 64 KiB)을 강제한다.

### 3.4 자가개선 브리지 (`POST /api/projects/:id/self-improvement/arch-proposals`)

- `settings.selfImprovement.enabled == false`이면 `409 self_improvement_disabled`를 반환한다.
- 요청 본문에 `apply: true`, `promote: true`, `autoApply: true`, `writeFiles: true`, 또는 승격 단계(`staged`, `local`, `team`, `promote`, `auto_promote`)가 포함되면 `403 promotion_gated_by_m7_g7`로 즉시 거부한다.
- 사용자 저장소에는 단 하나의 파일도 쓰지 않으며(0 disk writes), `bootstrap` 발견 매니페스트(`af-arch-discovery/1`)와 `backtest` 결과(`llmCallsUsed: 0`, `fpRatio > 0.05` 시 `shadow` 상한 고정, `max_dismissal_rate = 0.25` 초과 시 `subtract_arch_rule` 제안)를 `Class J` (`deviceClass: "J"`, `applyCandidate: false`, `maxAllowedStage: "proposed"`, `provenance: "git_history"`)로만 DB에 영속화한다.

## 4. 실측 검증 결과 (미지 저장소 3종 + `agentflow-desk`)

릴리스 바이너리(`server-rs/target/release/af-arch-lint`, 1.3 MB, `--offline --locked`)로 4개 실제 저장소를 측정했다.

| 저장소 | 감지 기본 브랜치 | 감지 생태계(매니페스트 수) | 기존 설정 감지 | 초기 베이스라인 | 100커밋 백테스트 (시간 / 결정론) |
| --- | --- | --- | --- | --- | --- |
| `chonamdoo/chatbot-be` | `develop` | Gradle(1) | `.gitleaksignore` | 0건 | 51/100커밋, 437 ms, `llmCallsUsed=0`, `cmp -s` 0 |
| `chonamdoo/kakaobank` | `release/kakaobank-assignment` | Gradle(2) | 없음 | 0건 | 12/100커밋, 148 ms, `llmCallsUsed=0`, `cmp -s` 0 |
| `chonamdoo/ai_bot_trading` (47 MB) | `main` | Rust(16), Gradle(2), TS/JS(3), Python(2) | `.gitleaks.toml`, `.gitleaksignore`, `web/eslint.config.js` | 9건(기존 픽스처 자동 동결) | 100/100커밋, 989 ms, `llmCallsUsed=0`, `cmp -s` 0 |
| `agentflow-desk` | `main` | Rust(16), Gradle(1), TS/JS(13), SwiftPM(1) | `biome.json` 2건 | 0건 | 100/100커밋, 902 ms, `llmCallsUsed=0`, `cmp -s` 0 |

### 4.1 변이 주입·지연·단독 실행 실측

- **깨끗한 기본 브랜치 + 대조 패치 오탐률**: 4개 저장소 전부 `exit 0`, 차단 0건(0% 오탐).
- **프로젝트 로컬 어댑터 변이 포착률**: 7/7 = **100% 포착**:
  - `chatbot-be`: 빈 어댑터 fail-closed **`exit 2`** (`invalid_rule_fixture`), 직접 `:domain -> :adapters` (`exit 1`), 전이 `:domain -> :application -> :adapters` + 사이클 `:domain <-> :application` 동시 포착(`hexagonal-domain-isolation`, `gradle-no-cycles`, `exit 1`), 메타 정책 약화 `blocking -> shadow` (`ARCH-META-POLICY-WEAKENED`, `exit 1`).
  - `kakaobank`: `:core:ui -> :feature:search` (`exit 1`).
  - `ai_bot_trading`: TS FSD `shared -> features` (`exit 1`), 비밀 `.pem` 파일 주입 (`exit 1`).
  - `agentflow-desk`: `af-adr-lint -> af-desk-server` 금지 의존성 (`exit 1`).
- **PR Diff 지연 (`ai_bot_trading` 47 MB, `HEAD~1..HEAD`)**: **26 ms** (목표 `< 2,000 ms`).
- **Zero-Desk 단독 실행 (`env -i PATH="/usr/bin:/bin" HOME=/tmp/af-empty-home`)**: **`exit 0`** (`fixtures_verified=3, blocking=0`).

## 5. 결과 (Consequences)

- **장점**: 어떤 언어·빌드 시스템의 프로젝트라도 에이전트가 프로젝트 로컬 어댑터(`.agent-flow/checks/*`)를 생성해 즉시 연결할 수 있으며, `af-arch-lint`가 쌍 픽스처 증명·메타 약화 차단·단조 베이스라인·보안 격리·0-LLM 백테스트를 단일 바이너리로 일관 강제한다.
- **제약**: 프로젝트 로컬 어댑터가 `af-arch-graph/1` 또는 `af-arch-check/1` 계약을 지키지 않거나 쌍 픽스처를 통과하지 못하면 CI가 `exit 2`로 실패하므로, 어댑터 작성 시 반드시 양/음성 픽스처를 함께 작성해야 한다.
- **보안 경계**: Desk 자가개선 엔드포인트는 `M7/G7` 해제 전까지 `proposed` 이상으로 승격하거나 사용자 저장소에 파일을 쓸 수 없다.
