---
status: accepted
date: 2026-12-02
revised: 2027-01-01 (PR #4969 / #4957 — 사용자 프로젝트 아키텍처 규칙 자동 제안·생성 경로 영구 제거; 이 저장소 자체 정적 검사·독립 CLI 전용)
scope: agentflow-desk (server-rs/crates/af-arch-lint, server-rs/crates/af-adr-lint, .agent-flow/arch-rules.toml, .agent-flow/checks/)
---

# ADR-0014: 선언형 아키텍처·개발패턴 CI 자동 검증 (`af-arch-lint`)

> **2027-01-01 개정 (`PR #4969`, `#4957`, 소유자 승인):** Desk는 사용자 프로젝트에 아키텍처 린트 규칙이나 `.agent-flow/checks/` 어댑터를 자동으로 생성·제안하지 않는다(영구 제거, §3.4). `af-arch-lint`는 `agentflow-desk` 저장소 자체의 개발 정적 검사(`tools/check-adr-ci.sh` Stage 9)와 사람이 직접 실행하는 독립 CLI(`bootstrap`, `check`, `backtest`, `baseline`) 용도로만 유지한다.

에이전트나 개발자가 이 저장소(또는 사람이 직접 실행하는 대상 저장소)에서 아키텍처 경계 위반과 반복되는 개발 패턴 결함을 결정론적 CI 게이트로 검증하는 **언어 중립 검증 코어(`af-arch-lint`) + 저장소 로컬 어댑터 프로토콜(`af-arch-graph/1`, `af-arch-check/1`)** 아키텍처를 본 ADR로 확정한다.

## 1. 맥락

### 1.1 기존 자산과 한계

- `server-rs/crates/af-adr-lint/`: `Cargo.toml` 외부 의존성 0개(`af-adr-lint` 단독)로 Rust·TS/JS·Kotlin·Swift·Python 다국어 렉서와 `ADR-0001` 규칙(주석 금지, 린트 억제 금지, 테스트 스킵 금지, 비밀 파일 차단 등)을 제공하지만, 이 저장소 전용 규칙이 하드코딩되어 있어 외부 프로젝트의 아키텍처 경계(Hexagonal, Android Modular, FSD, Go/Dart/C# 패키지 경계 등)를 선언적으로 표현할 수 없었다.
- `server-rs/crates/af-desk-server/src/self_improvement/`: `af retro --json` 기반 `Class J` 제안 투영과 `M7/G7` 승격 차단(`403 promotion_gated_by_m7_g7`)을 제공한다. 초기 설계에서는 아키텍처 규칙 제안 브리지(`arch_rule_proposal`, `subtract_arch_rule`)를 두었으나, **2027-01-01 `PR #4969`로 사용자 프로젝트 규칙 자동 제안·생성 경로를 영구 제거했다**(§3.4).
- `server-rs/Cargo.lock`: 오프라인 잠금 빌드(`cargo test --offline --locked`, `cargo build --release --offline --locked`)를 유지해야 하므로 새 서드파티 크레이트 추가 없이 기존 잠금 크레이트(`serde`, `serde_json`, `sha2`)와 워크스페이스 크레이트(`af-adr-lint`)만으로 구성해야 한다.

### 1.2 핵심 설계 통찰: 왜 언어별 파서를 Desk에 하드코딩하지 않는가

초기 대안은 `af-arch-lint` 내부에 Cargo·TypeScript·Gradle·SwiftPM·Python 파서를 직접 내장하는 것이었다. 그러나 실제 소프트웨어 생태계에는 Go, Dart/Flutter, Java/Maven, C#/.NET, Elixir, Ruby 등 수십 개 언어와 동적 빌드 플러그인(Gradle `build-logic` 컨벤션 플러그인, 커스텀 번들러 별칭 등)이 공존한다.

- **핵심 결정**: 언어·빌드 도구 특화 추출기(어댑터)는 `af-arch-lint` 내부에 하드코딩하지 않고, 해당 저장소가 직접 유지하는 `.agent-flow/checks/` 어댑터 프로토콜로 분리한다. AgentFlow Desk(`af-arch-lint`)는 **언어에 완전히 중립적인 검증·그래프 평가·베이스라인 래칫·신뢰 게이트·0-LLM 백테스트 코어**만 한 번 소유한다.
- **사용자 프로젝트 자동 생성·제안 폐기 (`PR #4969`, 2027-01-01)**: 초기 초안은 AgentFlow가 사용자 프로젝트 내부(`.agent-flow/checks/`)에 어댑터와 규칙을 자동 생성·제안하는 방식을 상정했으나, 소유자 승인으로 해당 경로를 영구 제거했다(§3.4). **Desk는 사용자 프로젝트에 아키텍처 린트 규칙이나 `.agent-flow/checks/` 어댑터를 자동으로 생성·제안하지 않는다.** `af-arch-lint`는 `agentflow-desk` 저장소 자체의 개발 정적 검사와 사람이 직접 실행하는 독립 CLI 용도로만 유지한다.

## 2. 아키텍처 선택 비교

| 설계 축 | 선택안 (채택) | 기각안 | 채택 근거 및 트레이드오프 |
| --- | --- | --- | --- |
| 크레이트 경계 | 별도 크레이트 `server-rs/crates/af-arch-lint` (`af-adr-lint`, `serde`, `serde_json`, `sha2`만 의존, 신규 서드파티 0개) | `af-adr-lint`에 병합 | `af-adr-lint`의 외부 의존성 0개 불변식 유지. `Cargo.lock` 신규 서드파티 0개, 릴리스 바이너리 1.3 MB, `env -i` 단독 실행 가능. |
| 언어별 그래프/린트 분석 | 저장소 로컬 어댑터 프로토콜(`af-arch-graph/1`, `af-arch-check/1`) + 언어 중립 코어 평가기 *(사용자 프로젝트 자동 생성·제안은 `PR #4969`로 폐기)* | Desk 내부에 5개 언어 파서 하드코딩 | 모든 언어(Go·Dart·Kotlin·Swift·Rust·TS·Python·.NET 등)에 확장 가능하나, Desk는 어댑터를 자동 생성하지 않는다. 어댑터 품질 보증을 위해 4단계 하드 신뢰 게이트(쌍 픽스처 증명·메타 약화 차단·단조 베이스라인·보안 격리)를 코어에서 강제한다. |
| 로컬 어댑터 신뢰성 | **Stage 1 쌍 픽스처 증명(fail-closed `exit 2`, `AF_ARCH_MODE` 분기 제거)** + **Stage 2 메타 정책 약화 감시** + **프로세스 그룹 격리·경로 격리·심볼릭 링크 차단·환경변수 스크럽·타임아웃** | 어댑터 출력을 검증 없이 신뢰 | 빈 출력(vacuous) 어댑터나 오탐 어댑터, 명시적 모드 분기(`AF_ARCH_MODE`) 변조를 `exit 2` 또는 `ARCH-META-POLICY-WEAKENED`로 기계 차단. |
| 기존 부채 도입 | **Stage 3 단조 감소 베이스라인 래칫(`.agent-flow/arch-baseline.json`, SHA-256 무결성 검증 + `meta_guard`의 base git ref 대비 단조성 강제)** | 기존 저장소 전체를 즉시 `blocking` | 기존 레거시 저장소도 도입 당일 기본 브랜치 차단 0건으로 시작하고, 부채가 늘어나거나 `baseline_file` 경로를 바꿔 우회하면 `meta_guard`가 즉시 차단하며 `baseline --prune`으로만 줄인다. |
| 이력 역추적 | **0-LLM 결정론적 역추적 명령(`af-arch-lint backtest`, `N=100`, 결정론적 총 16 MiB / 커밋당 2 MiB diff 예산, `fpRatio <= 0.05`, `max_dismissal_rate = 0.25`)**. 사람이 직접 실행한다. Desk 자가개선 연결은 §3.4에서 제거했다. | 월클락 타임아웃 또는 LLM 호출 기반 자동 규칙 적용 | CPU 부하와 무관한 100% 바이트 동일 결정론, 0-LLM, 사용자 저장소 무쓰기(0 disk writes) 보장. |

## 3. 확정 설계

### 3.1 `af-adr-lint` 최소 안전 확장 (`[dependencies]` 0개 유지)

- `server-rs/crates/af-adr-lint/src/lexer.rs`에 `Language::Python` 지원(삼중 따옴표 문자열 `"""`/`'''` 및 raw/f-string 접두사, `#` 줄 주석, 정수 나눗셈 `//` 구분)을 추가해, Python 삼중 따옴표 문자열 내부의 `# noqa`·`# type: ignore` 문구가 오탐되지 않도록 개선하고 `af-arch-lint`가 공용 렉서·diff 파서·비밀 파일 판별기를 재사용한다.

### 3.2 선언형 규칙 스키마 (`.agent-flow/arch-rules.toml`, `af-arch-rules/1`)

- `[repo]`: `default_branch`, `baseline_file`, `exclude_globs`.
- `[[rules]]`:
  - **내장 언어 중립 규칙**: `secret_file_hygiene`, `frozen_path`, `diff_token_ratchet` (대칭 렉싱 `net_delta` 지원, `.gitleaksignore`는 `secret_file_hygiene` 규칙 범위에만 한정).
  - **저장소 로컬 어댑터 규칙** *(사용자 프로젝트용 자동 생성·제안 없음, `PR #4969`)*:
    - `kind = "graph_adapter"`: `.agent-flow/checks/` 내부 실행 파일이 표준 출력으로 `af-arch-graph/1` JSON(`{ schemaVersion, nodes, edges: [{ from, to, file, line }] }`)을 출력하면, 코어의 언어 중립 그래프 엔진(`src/graph.rs`)이 `layer_deny`(직접 + BFS 전이 폐포, 경로상 모든 간선 파일 `relatedPaths` 귀속), `no_cycles`(반복형 Tarjan SCC + 사전순 최소 회전 정규 사이클 핑거프린트), `allowed_entries`(퍼블릭 배럴/파사드 우회 차단)를 평가한다.
    - `kind = "check_adapter"`: `.agent-flow/checks/` 내부 실행 파일이 `af-arch-check/1` JSON(`{ schemaVersion, violations: [{ ruleId, path, line, fingerprint, message }] }`)을 출력하면, 코어가 `shadow` / `ratchet_diff` / `blocking` 및 베이스라인 래칫을 동일하게 적용한다.
  - **Fail-Closed 검증 거부**: `graph_adapter`가 아닌 규칙이 그래프 정책 필드를 선언하면 `unsupported_without_graph_adapter`로 즉시 거부한다. 어댑터 규칙은 `fixtures.positive`·`fixtures.negative`와 `.agent-flow/checks/` 격리 경로가 필수다.

### 3.3 4단계 신뢰 게이트와 실행 보안

1. **Stage 1 — 쌍 픽스처 증명 (`src/fixtures.rs`)**: 활성화된 모든 어댑터 규칙(및 픽스처 선언 규칙)을 매 검사마다 `positive`(위반 0건 필수)와 `negative`(동일 `rule_id` 위반 1건 이상 필수)에 대해 실행한다. 명시적 모드 변수(`AF_ARCH_MODE`)는 주입하지 않으며(`AF_ARCH_TARGET_DIR`만 픽스처 디렉터리와 저장소 루트 간에 달라진다), 하나라도 어긋나면 `exit 2 (invalid_rule_fixture)`로 즉시 실패한다.
2. **Stage 2 — 메타 정책 약화 감시 (`src/meta_guard.rs`, `ARCH-META-POLICY-WEAKENED`)**:
   - PR diff에서 규칙 삭제·비활성화, 모드 하향, `kind`/`graph_policy`/`command`/`fixtures` 변경, `exclude_globs` 확장, `scope_globs`·`from_modules`·`deny_targets` 축소, `tokens` 삭제, `net_delta: false -> true` 약화, `allowed_entries` 확장, `transitive: true -> false` 약화, `repo.baseline_file` 변경을 전부 차단한다.
   - `.agent-flow/checks/**` 또는 기준/현재 설정이 참조하는 픽스처 경로의 추가·수정·이름 변경·삭제도 기본 PR 검사에서 `ARCH-META-POLICY-WEAKENED`로 차단한다. `--allow-policy-update`는 어댑터·픽스처 파일 갱신만 허용하며(`policyUpdateAllowed: true` 기록), 베이스라인 확장·`baseline_file` 변경·모드 하향 등 정책 약화는 여전히 차단한다.
   - 신뢰 경계: Stage 2는 `.agent-flow/checks/**`와 참조 픽스처를 직접 보호하며, 어댑터가 호출하는 외부 빌드 스크립트·도구는 저장소 코드 리뷰 또는 별도 `frozen_path` 규칙으로 보호한다.
   - `--config`가 저장소 밖이거나 기준 git 커밋/설정을 해석할 수 없으면 fail-closed(`exit 2`, `config_outside_repo` / `meta_base_unresolved`)로 실패한다.
3. **Stage 3 — 단조 베이스라인 래칫 (`src/baseline.rs`)**:
   - `.agent-flow/arch-baseline.json`의 `sha256`은 파일 손상·비정상 편집을 감지하는 무결성 검사이며(암호학적 변조 방지가 아님), 단조성(확장 금지)은 `meta_guard`가 기준 git 커밋의 `baseline_file` 내용과 현재 베이스라인을 항상 직접 대조하여 강제한다(기준 커밋에 베이스라인이 없었는데 비어 있지 않은 베이스라인을 도입한 경우도 확장으로 차단).
   - `af-arch-lint baseline --prune`은 해소된 부채만 단조 감소시키며 모든 쓰기 경로는 저장소 내부 포함·심볼릭 링크 거부를 거친다.
4. **Stage 4 — 어댑터 실행 격리 (`src/adapter.rs`)**:
   - 실행 경로는 `<repo_root>/.agent-flow/checks/` 하위로 정규화·검증하며 경로 역참조(`..`)와 심볼릭 링크를 전면 거부한다.
   - `env_clear()` 후 최소 안전 환경(`PATH`, `HOME`, `LC_ALL=C`, `LANG=C`, `TZ=UTC`, `AF_ARCH_REPO_ROOT`, `AF_ARCH_TARGET_DIR`, `AF_ARCH_RULE_ID`)만 주입해 비밀 환경변수 유출을 차단한다.
   - Unix 프로세스 그룹(`process_group(0)`)과 비차단 파이프 타임아웃(`mpsc::recv_timeout`)을 적용해 백그라운드 손자 프로세스가 파이프를 열어 둔 채 타임아웃을 우회하지 못하도록 전체 프로세스 그룹을 회수한다.

### 3.4 사용자 프로젝트 자동 제안·생성 및 자가개선 브리지 영구 제거 (`PR #4969`, 2027-01-01, 소유자 승인)

Desk는 사용자 프로젝트에 아키텍처 린트 규칙이나 `.agent-flow/checks/` 어댑터를 자동으로 생성·제안하지 않는다. 소유자가 개발 중에 자동으로 나오는 규칙 제안이 필요 없다고 판단해 **2027-01-01 `PR #4969`(`#4957`)로 영구 제거했다.**

- `POST /api/projects/:id/self-improvement/arch-proposals`를 제거했다. 이 경로를 부르던 앱은 없다.
- `POST /api/projects/:id/self-improvement/refresh`는 `af retro` 기록만 읽는다. `tools_lock_missing`이면 `502`로 끝나며 이력 역추적으로 넘어가지 않는다. 웹과 Mac은 `af` 도구 설정이 필요하다고 안내한다.
- `mode`는 `retro`(기본)와 `auto`를 받는다. `auto`는 이미 설치된 앱을 위한 호환 값이며 `retro`와 똑같이 동작한다. `local`과 `arch`는 `400 invalid_refresh_mode`로 거절한다.
- 저장된 `arch_rule_proposal`, `subtract_arch_rule` 행은 DB에 그대로 둔다. 목록, 단건 조회, 수정, 검토, 내보내기에서는 제외한다.
- `codebase-gardener` 스킬의 `1.0.0`, `2.0.0`에는 규칙 초안 안내가 남아 있다. 배포한 스킬은 바꾸지 않는다. #4936이 이 안내를 뺀 `3.0.0`을 만들어 `skills/skills.lock.json`에 등록했다. 이미 만든 봇은 고정한 버전을 유지한다.
- `af-arch-lint`의 `bootstrap`, `check`, `backtest`, `baseline` 명령과 이 저장소의 `.agent-flow/arch-rules.toml`은 **`agentflow-desk` 저장소 자체의 개발 정적 검사 및 사람이 직접 실행하는 독립 CLI 용도로만** 유지한다. `af-desk-server`와 `af-desk-routes`의 `af-arch-lint` 의존성도 `PR #4969`에서 제거했다.

### 3.5 무인 실행의 하네스 오류 보고 (#754)

- 무인 턴은 `report_harness_issue`로 `category`, `summary`, `evidence`, `tool_name`을 보낸다. 보고 전용 토큰은 해당 도구만 쓸 수 있고 턴이 끝나면 만료된다.
- 호스트는 자격 증명을 가린 뒤 기존 이벤트 저장소에 `self_improvement.harness_issue`를 기록한다. 세션 토큰으로 보낸 보고에는 호스트가 정한 세션 ID를 붙인다.
- 이 도구는 Class B다. `AFDESK_B_OFF=1`은 도구 등록과 호출을 끈다. 프로바이더가 같은 정보를 오류 이벤트로 제공하면 별도 보고 도구와 세션 토큰 역할을 제거할 수 있다.

## 4. 실측 검증 결과 (미지 외부 저장소 3종 + `agentflow-desk`)

릴리스 바이너리(`server-rs/target/release/af-arch-lint`, 1.3 MB, `--offline --locked`)로 4개 실제 저장소를 측정했다.

| 저장소 | 감지 기본 브랜치 | 감지 생태계(매니페스트 수) | 기존 설정 감지 | 초기 베이스라인 | 100커밋 백테스트 (시간 / 결정론) |
| --- | --- | --- | --- | --- | --- |
| `external-repo-a` (Gradle/Hexagonal) | `develop` | Gradle(1) | `.gitleaksignore` | 0건 | 51/100커밋, 437 ms, `llmCallsUsed=0`, `cmp -s` 0 |
| `external-repo-b` (Gradle/Android) | `release/*` | Gradle(2) | 없음 | 0건 | 12/100커밋, 148 ms, `llmCallsUsed=0`, `cmp -s` 0 |
| `external-repo-c` (Polyglot Rust+Gradle+TS+Python, 47 MB) | `main` | Rust(16), Gradle(2), TS/JS(3), Python(2) | `.gitleaks.toml`, `.gitleaksignore`, `web/eslint.config.js` | 9건(기존 픽스처 자동 동결) | 100/100커밋, 989 ms, `llmCallsUsed=0`, `cmp -s` 0 |
| `agentflow-desk` | `main` | Rust(16), Gradle(1), TS/JS(13), SwiftPM(1) | `biome.json` 2건 | 0건 | 100/100커밋, 902 ms, `llmCallsUsed=0`, `cmp -s` 0 |

### 4.1 변이 주입·지연·단독 실행 실측

- **깨끗한 기본 브랜치 + 대조 패치 오탐률**: 4개 저장소 전부 `exit 0`, 차단 0건(0% 오탐).
- **프로젝트 로컬 어댑터 변이 포착률**: 7/7 = **100% 포착**:
  - `external-repo-a` (Gradle/Hexagonal): 빈 어댑터 fail-closed **`exit 2`** (`invalid_rule_fixture`), 직접 `:domain -> :adapters` (`exit 1`), 전이 `:domain -> :application -> :adapters` + 사이클 `:domain <-> :application` 동시 포착(`hexagonal-domain-isolation`, `gradle-no-cycles`, `exit 1`), 메타 정책 약화 `blocking -> shadow` (`ARCH-META-POLICY-WEAKENED`, `exit 1`).
  - `external-repo-b` (Gradle/Android): `:core:ui -> :feature:search` (`exit 1`).
  - `external-repo-c` (Polyglot): TS FSD `shared -> features` (`exit 1`), 비밀 `.pem` 파일 주입 (`exit 1`).
  - `agentflow-desk`: `af-adr-lint -> af-desk-server` (`exit 1`).
- **PR Diff 지연 (`external-repo-c` 47 MB, `HEAD~1..HEAD`)**: **26 ms** (목표 `< 2,000 ms`).
- **Zero-Desk 단독 실행 (`env -i PATH="/usr/bin:/bin" HOME=/tmp/af-empty-home`)**: **`exit 0`** (`fixtures_verified=3, blocking=0`).

## 5. 결과 (Consequences)

- **장점**: `af-arch-lint`는 언어 중립 단일 바이너리로 쌍 픽스처 증명·메타 약화 차단·단조 베이스라인·프로세스 그룹/경로 격리·0-LLM 결정론적 백테스트를 일관 강제한다. **2027-01-01 `PR #4969` 이후 Desk는 사용자 프로젝트에 규칙이나 `.agent-flow/checks/` 어댑터를 자동으로 생성·제안하지 않으며**, `af-arch-lint`는 이 저장소 자체의 개발 정적 검사와 사람이 직접 실행하는 독립 CLI 용도로만 유지한다.
- **이 저장소의 상태**: `.agent-flow/arch-rules.toml`에 규칙이 있고 `tools/check-adr-ci.sh` Stage 9가 검사한다. 동결한 기존 위반이 없어서 `.agent-flow/arch-baseline.json`은 아직 없다.
- **제약**: 사람이 직접 작성·유지하는 저장소 로컬 어댑터가 `af-arch-graph/1` 또는 `af-arch-check/1` 계약을 지키지 않거나 쌍 픽스처를 통과하지 못하면 CI가 `exit 2`로 실패하므로, 어댑터 작성 시 반드시 양/음성 픽스처를 함께 작성해야 한다.
- **보안 경계**: 남은 Desk 자가개선 엔드포인트(`af retro` 기반)는 `M7/G7` 해제 전까지 `proposed` 이상으로 승격하거나 사용자 저장소에 파일을 쓸 수 없다.
