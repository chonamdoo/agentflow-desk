# ADR-0029: UI–서버 배선·계약·설정 효과 검증 관문(G1–G5)

- **상태**: 채택 (Accepted)
- **날짜**: 2026-12-06
- **적용 범위**: `server-rs`(`af-desk-server`, `af-desk-db`, `af-protocol`, `af-desk-tools`, `af-journey-runner`, `af-adr-lint`), `experiments/desk-gpui`(`desk-gpui`, `desk-protocol`), `app/packages/contracts`, `app/apps/web`, `tools/`, `REVIEW.md`, `AGENTS.md`
- **관련 ADR**: [`ADR-0001`](0001-coding-and-design-principles.md), [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0008`](0008-design-system-ssot-and-shared-components.md), [`ADR-0014`](0014-declarative-architecture-ci-and-self-improvement-rules.md), [`ADR-0019`](0019-platform-stack-rust-gpui-web-native-mobile-zero-python.md), [`ADR-0020`](0020-production-runtime-stability-and-release-verification.md), [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md), [`ADR-0026`](0026-gpui-screen-gallery-and-layout-gate.md), [`ADR-0027`](0027-desk-capability-flags-and-fail-closed-gate.md)

**결정 한 줄:** 전수 감사에서 드러난 유령 기능 77건의 4대 구조적 원인을 프롬프트 규칙이 아니라 결정론적 코드·실행 검증 관문 `G1`–`G5`(Class A 영구 코어)로 막는다. UI 차단은 [`ADR-0027`](0027-desk-capability-flags-and-fail-closed-gate.md)의 기존 기능 표지(`snapshot.capabilities`)만 그대로 재사용하고, 숨김·비활성화 증명은 [`ADR-0026`](0026-gpui-screen-gallery-and-layout-gate.md)의 갤러리 게이트 또는 단위 시험을 사용하며, 기존 미해소 결함은 `G-id` 키 기반 축소 전용 허용목록으로 0건까지 줄인다.

---

## 1. 배경

2026-12-06 `origin/main` `30937c762`를 대상으로 `experiments/desk-gpui/crates/desk-gpui/src/` 전 화면과 홈(프로젝트 0개 상태의 웹·GPUI)을 임시 `AF_DESK_HOME` 및 오프라인 가짜 프로바이더로 전수 감사한 결과(유료 모델 호출 0회), 실제 동작하지 않는 비-`WORKS` 항목 **77건**이 확인되었다.

| 분류 | 건수 | 영향 높음(high) | 영향 보통(med) | 영향 낮음(low) |
|---|---:|---:|---:|---:|
| `BROKEN` | 33 | 19 | 10 | 4 |
| `STUB` | 20 | 5 | 10 | 5 |
| `DISPLAY-ONLY` | 12 | 3 | 5 | 4 |
| `COPY-MISMATCH` | 10 | 2 | 3 | 5 |
| `FAKE-TESTED` *(주분류; 보조 분류 13건 별도)* | 2 | 0 | 1 | 1 |
| **합계 (비-`WORKS`)** | **77** | **29** | **29** | **19** |

이 77건의 핵심 결함은 네 가지 구조적 원인으로 집약된다(보조 분류를 겸하는 항목 포함).

| # | 근본 원인 | 관측 건수 | 대표 양상 |
|---|---|---:|---|
| 1 | **UI가 `501`/`503` 경로에 그대로 연결됨** | 18 | `af-desk-server`의 라우팅 전 기능 표지 관문(`server-rs/crates/af-desk-server/src/server.rs`, `src/capability/`, [`ADR-0027`](0027-desk-capability-flags-and-fail-closed-gate.md))이 30개 넘는 경로를 `501 not_built`·`503 disabled`로 거절하는데, UI가 `snapshot.capabilities`를 읽지 않아 클릭 가능한 진입점을 그대로 노출함 |
| 2 | **UI–서버 데이터 불일치 또는 조용한 필드 누락** | 16 | `desk-protocol` 중복 구조체, `app/packages/contracts` 수기 Web Zod 스키마, `af-desk-server`·`af-desk-db`·`af-desk-tools` 직렬화 형식이 어긋나거나 요청 필드가 서버에서 무시됨 |
| 3 | **설정을 저장만 하고 소비·집행하지 않음** | 9 | 봇·루틴·팩토리·계정·MCP·자동화의 영속 설정·옵션 필드가 DB나 설정 파일에 기록되지만 런타임 소비자가 없어 실제 실행 동작을 바꾸지 못함 |
| 4 | **자체 서버·클라이언트를 가짜로 대체한 시험** | 15 | 시험이 외부 프로바이더가 아니라 우리 `af-desk-server`나 클라이언트를 모의 응답·수기 JSON으로 대체해 실제 배선 결함을 통과시킴(주분류 2건 + 보조 분류 13건) |

[`ADR-0001`](0001-coding-and-design-principles.md)의 5단계 강제 계층(`Codebase / Types > Static Analysis / Lint / CI > Rules > Skills > Style Guide`)과 [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md)의 결정적 강제 원칙에 따라, 이 네 원인은 프롬프트 당부가 아니라 코드·타입·결정론적 실행 관문으로 차단한다.

---

## 2. 결정: 5대 결정론적 검증 관문 (`G1`–`G5`)

### 2.1 G1: UI↔서버 배선 검증 관문 (원인 1·2 차단)

- **Rust 정적 호출 추출 (수기 목록 금지):** Rust 정적 추출기가 `experiments/desk-gpui/crates/desk-gpui/src/backend.rs`(및 GPUI API 호출 경로)와 웹 클라이언트(`app/apps/web/src/lib/api/` 등)의 모든 API 호출을 소스에서 직접 추출해 호출 인벤토리를 생성한다. 사람이 수동으로 적고 관리하는 엔드포인트 목록은 두지 않는다.
- **실제 서버 기동 및 디코더 검증:** 추출한 인벤토리를 바탕으로 오프라인 가짜 프로바이더와 임시 `AF_DESK_HOME`을 사용해 실제 `af-desk-server` 프로세스를 띄우고, 모든 호출 대상 엔드포인트에 유효한 픽스처 요청을 보낸다.
- **실패 조건:** 다음 중 하나라도 발생하면 관문이 실패한다.
  1. HTTP 상태 코드 `404`, `405`, `501`, `503` 반환
  2. 응답 본문이 해당 클라이언트 자신의 디코더(`desk-gpui`·`desk-protocol`의 Rust 역직렬화 타입 또는 `app/packages/contracts`의 Web Zod 스키마)에서 해석 실패
- **유일한 통과 예외 (`ADR-0027` 기능 표지 재사용 의무 + `ADR-0026` 화면 증명):** 서버가 미구현·비활성으로 거절하는 경로가 통과할 수 있는 유일한 경우는 UI가 해당 호출 진입점을 `GET /api/snapshot`의 `capabilities` 뒤로 가렸을 때다.
  - **새 기능 표지 체계 신설 금지:** UI 진입점 차단은 반드시 [`ADR-0027`](0027-desk-capability-flags-and-fail-closed-gate.md)에 정의된 기존 기능 표지(`server-rs/crates/af-desk-server/src/capability/`의 `Capability`, `server-rs/crates/af-protocol/src/capabilities.rs`의 `CapabilityId`, `app/packages/contracts/src/capabilities.ts`의 `capabilityState()`)를 그대로 재사용한다. G1을 위해 별도의 기능 플래그 체계나 클라이언트 독자 표지 집합을 새로 만들지 않는다.
  - **숨김·비활성화 증명:** 해당 `CapabilityId`가 `unavailable`일 때 UI 컨트롤이 실제로 숨겨지거나 비활성화됨을 GPUI에서는 [`ADR-0026`](0026-gpui-screen-gallery-and-layout-gate.md)의 화면 갤러리 게이트(`tools/gallery-gate.sh`, `experiments/desk-gpui/crates/desk-gpui/src/gallery/`) 또는 단위 시험으로, 웹에서는 단위·컴포넌트 시험으로 증명해야 한다.
- **초기 시드:** 현재 감사에서 확인된 배선 실패는 `G-id`를 키로 하는 축소 전용 허용목록으로 시작한다(§3).

### 2.2 G2: 단일 계약 원천 (원인 2 차단)

- **Rust 공유 DTO 단일화:** 요청·응답 타입은 공유 크레이트 `server-rs/crates/af-protocol`에 한 번만 정의하고 `af-desk-server`, `af-desk-db`, `experiments/desk-gpui`(`desk-protocol`·`desk-gpui`)가 함께 사용한다. 클라이언트 크레이트에 서버 응답·요청 구조체를 중복 선언하지 않는다(중복 클라이언트 구조체 0건 목표).
- **Web 계약 생성 및 드리프트 차단:** 웹 클라이언트의 TypeScript 계약과 Zod 스키마는 Rust 계약에서 생성하거나 Rust 계약과 기계적으로 대조한다. `server-rs/crates/af-protocol`의 선택 피처 `ts-gen`(`ts-rs`)과 `server-rs/crates/af-desk-tools`의 `gen-ts-contracts --out app/apps/web/src/generated/contracts --check`(`tools/check-adr-ci.sh` Stage 10)를 확장해 Rust 계약과 웹 계약이 어긋나면 실패시킨다.
- **엄격한 요청 역직렬화:** 요청 DTO에는 `#[serde(deny_unknown_fields)]`를 적용해 오타·구버전·미지원 필드가 서버에서 조용히 버려지지 않고 즉시 거절되도록 한다.
- **쓰기→읽기 왕복 동등성 시험:** 모든 쓰기 엔드포인트는 기록한 값을 다시 조회해 필드 동등성을 검증하는 왕복(round-trip) 시험을 갖춘다.
- **충돌 시 중단 규칙:** 생성된 TypeScript 산출물이 단일 코어·Rust 경계 규칙(`AGENTS.md` §3, [`ADR-0019`](0019-platform-stack-rust-gpui-web-native-mobile-zero-python.md))과 충돌하거나 `design/SPEC/CONTRACTS.md` 개정이 필요하면 임의로 우회하지 않고 멈춰 결정 요청(`decision-needed`)을 제출한다.

### 2.3 G3: 설정→효과 검증 관문 (원인 3 차단)

- **영속 설정·옵션 등록부:** DB나 설정 파일에 저장되는 모든 설정·옵션 필드(봇, 루틴, 팩토리, 계정, MCP, 자동화)를 등록부에 올리고, 각 필드에 ① 런타임 소비자 위치, ② 값을 변경했을 때 실제 동작이 달라짐을 입증하는 시험(예: 루틴 `dryRun` 활성화 시 `bot_runs` 0건, 일일 예산 도달 시 신규 투입 차단, 보호 경로 변경 시 거부)을 연결한다.
- **결정론적 누락 검사기:** 검사 도구가 영속 설정 스키마와 등록부를 대조해 런타임 소비자나 동작 변화 시험이 없는 필드가 있으면 실패시킨다.
- **초기 시드:** 감사에서 미소비로 확인된 기존 필드는 `G-id` 키 기반 축소 전용 허용목록으로 시드한다(§3).

### 2.4 G4: 완료 정의 갱신 (원인 4 차단)

- **`REVIEW.md` 및 PR 수락 기준 개정:** 사용자에게 보이는 기능을 추가·변경하는 PR은 `server-rs/crates/af-journey-runner`(및 `af-desk-tools journey`)로 작성한 여정(journey) 시험을 필수 완료 조건으로 둔다. 이 시험은 실제 `af-desk-server` 프로세스와 실제 클라이언트 경로를 구동해야 한다.
- **가짜 대체 허용 경계:** 여정·기능 완료 수락 시험에서 가짜(fake/stub)는 외부 프로바이더 CLI(예: 오프라인 테스트 프로바이더 바이너리)나 외부 서비스에만 허용한다. 여정·수락 시험에서 우리 자신의 `af-desk-server`나 우리 클라이언트를 모의 객체·가짜 응답으로 대체하는 것은 금지한다.
- **모의 자체 서버 시험의 지위:** 자체 서버를 모의한 단위 시험은 순수 로직·경계값 보조 검증으로만 쓰고, 기능 완료 수락 근거로는 인정하지 않는다.

### 2.5 G5: 릴리스 검증 관문 (전수 회귀 차단)

- **반복 실행 가능한 감사 작업:** 2026-12-06 수동 전수 감사를 반복 가능한 스크립트·도구 실행 작업으로 고정한다. G1(UI↔서버 배선)과 G3(설정→효과)의 핵심 부분집합, G4의 여정 시험 묶음, 비-`WORKS` 현황 보고서 생성을 한 관문으로 묶어 [`ADR-0020`](0020-production-runtime-stability-and-release-verification.md)의 통합 후 릴리스 검증 관문(D4)에 연결한다.
- **릴리스 통과 기준:** 릴리스는 비-`WORKS` 항목이 **0건**이거나, 남은 항목 전부가 [`ADR-0027`](0027-desk-capability-flags-and-fail-closed-gate.md)의 기능 표지(`snapshot.capabilities`)로 명시 차단되고 목록에 기재된 상태여야 통과한다.

---

## 3. 축소 전용 허용목록 불변식 (Shrink-Only Allowlist)

G1(배선 실패)과 G3(미소비 설정 필드)의 초기 허용목록은 [`ADR-0026`](0026-gpui-screen-gallery-and-layout-gate.md)의 `gallery-pending-shrink-only`(`server-rs/crates/af-adr-lint/src/rules/gallery_pending.rs`) 패턴을 따라 다음 불변식을 강제한다.

1. **키 규칙:** 모든 허용목록 항목은 감사 항목 키(`G-id`)로 식별한다.
2. **추가·우회 금지:** 허용목록에 항목을 새로 추가하면 관문과 diff 린트가 즉시 실패한다. 허용목록 파일을 통째로 삭제하거나, 이름을 바꾸거나, 바이너리 diff로 교체하는 우회도 실패 처리한다.
3. **수정 시 동시 제거:** 어떤 `G-id` 결함을 수정하면 같은 PR에서 해당 `G-id`를 허용목록에서 제거해야 한다. 이미 통과하는 항목이 허용목록에 남아 있어도 실패한다.
4. **종료 목표 (0건):** 병행 유령 기능 해소 작업이 마무리되는 시점의 최종 감사에서 G1·G3 허용목록 모두 **0건**이 되어야 한다.

### 3.1 CI에서 돌지 않는 시험 목록 (`unrun-tests-shrink-only`)

`tools/ci-unrun-tests-pending.txt`는 `server-rs` 워크스페이스와 `desk-protocol`의 시험 대상 가운데 `tools/check-adr-ci.sh`의 어느 CI 단계도 돌리지 않는 것을 한 줄에 하나씩 적는다. 시험 대상은 `cargo metadata --no-deps --offline`이 알려 주는 대로 센다. 줄 형식은 다음과 같다.

- 통합 시험: 대상 파일의 저장소 기준 경로(예: `server-rs/crates/af-desk-server/tests/foo.rs`).
- 단위 시험: `<크레이트 경로>#lib` 또는 `<크레이트 경로>#bin:<이름>`. 라이브러리나 바이너리의 소스 트리에 `#[test]`, `#[<경로>::test]`, `cfg(test)`가 코드로 있을 때만 대상이 된다(주석과 문자열은 보지 않는다). 소스 트리는 `src/` 아래 파일로 근사하며, `mod`를 따라가지는 않는다.

CI가 도는 시험의 집합은 `bash tools/check-adr-ci.sh --print-ssot`의 `TEST|` 줄에서 읽는다. 이 줄은 단계 실행기가 쓰는 같은 인자 배열(`SERVER_TEST_TARGETS`, `STAGE10_CARGO_TEST_SPECS` 등)에서 만든다. 줄의 인자는 다음처럼 읽는다.

- 인자가 없으면 라이브러리, 바이너리, 통합 시험 전부를 돌린 것이다. `--lib`, `--bins`, `--bin <이름>`, `--test <이름>`은 그 대상만, `--tests`와 `--all-targets`는 전부를 돌린 것으로 센다.
- `--doc`, `--example(s)`, `--bench(es)`는 선택을 좁히기만 하고 시험 대상을 돌린 것으로 세지 않는다.
- `--` 뒤에 시험 이름 필터가 붙은 실행은 그 대상을 온전히 돌린 것으로 세지 않는다.
- `--features`, `--no-default-features`, `--all-features`는 필수 기능(`required-features`) 판정에 반영한다. 필수 기능이 켜지지 않는 시험은 돌지 않는 것으로 본다.
- 알려진 값 없는 플래그(`--locked`, `--offline`, `--frozen`, `--release`, `--quiet`, `--no-fail-fast`) 말고 모르는 토큰, 위치 인자, `--플래그=값` 꼴, 값이 빠진 `--test`는 아무것도 돌리지 않은 것으로 센다(닫힌 쪽으로 실패).
- `cargo metadata`가 `test = false`로 알리는 대상은 `cargo test`가 돌리지 않으므로 돌지 않는 것으로 본다.

규칙은 다음과 같다.

1. 존재하는 시험 대상이 CI 단계에도 목록에도 없으면 실패한다. 새 시험은 CI 단계에 붙이거나, 그 시험을 새로 들이는 같은 diff에서만 목록에 올린다.
2. 목록에 줄을 더하는 diff는, 그 줄의 대상을 같은 diff가 처음 들일 때만 통과한다. 처음 들이는 경우는 다음 넷뿐이다.
   - 통합 시험 파일이 diff에서 새로 추가된 경우.
   - `Cargo.toml`이 새로 추가된 크레이트의 모든 시험 대상(통합과 단위).
   - 기존 `Cargo.toml`에 새로 더한 `[[test]]` 항목이 가리키는 파일 하나. 단, 그 파일이 `tests/<이름>.rs`나 `tests/<이름>/main.rs`처럼 자동으로 찾아지는 위치가 아닐 때만 통과한다. 이미 있던 시험에 `[[test]]`와 `required-features`를 붙여 숨기는 것은 새 대상이 아니다.
   - `src/bin/<x>.rs` 또는 `src/bin/<x>/main.rs`가 새로 추가된 경우의 `<크레이트 경로>#bin:<x>` 하나.
   그 밖의 증가와 줄 바꿔치기는 실패한다. 기존 크레이트의 라이브러리에 첫 시험을 넣는 경우(`#lib`)나 `#[test]` 줄을 더하는 것만으로는 목록에 올릴 수 없다. 그 시험은 CI 단계에 붙여야 한다. 목록 파일을 지우거나 이름을 바꾸거나 바이너리 diff로 바꿔도 실패한다. 목록은 이 규칙의 소스 파일과 같은 diff에서만 새로 만들 수 있다.
3. 목록의 대상을 CI 단계가 이미 돌리거나 대상이 없어졌는데 줄이 남아 있어도 실패한다.
4. 대상을 열거하거나 CI 선언을 읽을 수 없으면(목록·`check-adr-ci.sh`·`server-rs/Cargo.toml`이 빠짐, `--print-ssot` 실패, 선언이 비었거나 형식이 틀림) 통과가 아니라 실패한다. 이 저장소 상태 검사는 `--staged`와 `--base`(작업 트리를 본다), `--check-repo-guards`, `--check-pending-zero`에서 돈다. `--diff`와 `--diff-file`은 작업 트리와 무관할 수 있어 diff 쪽 검사만 돈다. `--staged`는 인덱스가 아니라 작업 트리를 읽는다. 스크립트와 목록 둘 다 없는 저장소는 이 시스템을 쓰지 않는 것으로 보고 넘긴다.
5. 분류: 규칙은 Class A 영구 검사다. 목록의 내용은 이행기 자료이고 목표는 0줄이다.

### 3.2 문서 `파일:줄` 참조 목록 (`doc-ref-shrink-only`, [#669](https://github.com/chonamdoo/agentflow-desk/issues/669) Q5)

`tools/doc-ref-pending.txt`는 지금 깨진 문서 참조를 한 줄에 하나씩 적는다. 규칙 소스는 `server-rs/crates/af-adr-lint/src/rules/doc_refs.rs`다.

- **검사 대상 문서**: Git이 추적하는 `docs/**/*.md`, `design/**/*.md`, 루트와 하위의 모든 `AGENTS.md`. 펜스 코드 블록 안은 보지 않는다.
- **참조 모양**: 백틱 코드 스팬 하나가 통째로 `[<저장소>:]<경로>.<확장자>:<줄>` 꼴인 것. 확장자는 `rs`, `ts`, `tsx`, `mjs`, `sh`, `toml`, `json`, `swift`, `kt`다. `<줄>`은 `12`, `12-30`, `39, 3135-3142`처럼 쓴다.
- **저장소 표시 규약**:
  - 접두사 없음: 이 저장소. 저장소 루트 기준 경로, 문서 위치 기준 `./`·`../` 경로, 또는 추적 파일 하나에만 맞는 경로 접미사(예: `af-skill-bundle/src/registry.rs`)로 쓴다.
  - `agentflow-core:<경로>`: core 저장소. 특정 커밋을 가리키면 `agentflow-core@<7~40자리 소문자 sha>:<경로>`로 쓴다.
  - `external:<저장소>/<경로>`: 그 밖의 외부 저장소.
  - 그 밖의 접두사(기존 약칭 `af:`, `server:`, `db:`, `gpui:` 등)는 모르는 접두사로 보고 깨진 참조로 센다. 약칭은 문서마다 뜻이 달라 기계가 저장소를 알 수 없기 때문이다.
- **이 저장소 참조 판정**: 파일이 Git에 추적되어 있어야 한다. 모든 줄 번호는 1 이상이고 파일 줄 수 이하여야 하며, 범위는 시작이 끝보다 크지 않아야 한다. 접미사가 추적 파일 둘 이상에 맞으면 모호한 참조로 실패한다. 외부 접두사 참조는 검사하지 않는다.
- **목록 줄 형식**: `<문서 경로> <참조 원문>`. 문서의 줄 번호는 넣지 않는다. 문서를 고쳐 줄이 밀려도 목록이 흔들리지 않게 하기 위해서다.

규칙은 다음과 같다.

1. 목록에 없는 깨진 참조가 하나라도 있으면 실패한다. 코드가 줄어 기존 참조가 파일 줄 수를 넘게 된 경우도 같다.
2. 목록에 줄을 더하거나 바꿔치는 diff는 실패한다. 목록 삭제, 이름 변경, 바이너리 diff도 실패한다. 목록은 규칙 소스와 같은 diff에서만 새로 만들 수 있다.
3. 고쳐졌거나 사라진 참조의 줄이 목록에 남아 있어도 실패한다. 참조를 고치면 같은 diff에서 그 줄을 지운다. 문서 이름을 바꾸면 그 문서의 목록 줄을 다시 쓸 수 없으므로, 참조를 먼저 고친다.
4. 저장소 상태 검사는 `--staged`·`--base`(작업 트리를 읽는다)와 `--check-repo-guards`에서 돈다. `--diff`와 `--diff-file`은 목록 diff 검사만 돈다. 목록과 규칙 소스가 둘 다 없는 저장소는 넘긴다. `git ls-files`가 실패하면 통과가 아니라 실패다.
5. `af-adr-lint --print-doc-ref-pending`은 지금 깨진 참조 목록을 출력한다. 목록이 줄었는지 비교할 때 쓴다. 이 출력으로 목록을 늘리면 규칙 2가 막는다.
6. 분류: 이 검사는 Class B 보완이다. 목록의 시작 크기는 1,976줄(2026-12-11)이고 목표는 0줄이다. Unship 조건: 문서 생성 도구나 프로바이더 네이티브 검사가 같은 참조 존재·줄 범위를 보장하면 규칙과 목록을 한 diff로 지운다.

---

## 4. Class A / Class B 경계 및 실행·CI 전환 (`ADR-0002` §2.3, `ADR-0023`)

| 대상 | 부류 | 유지·삭제 조건 (Unship Trigger) |
|---|---|---|
| `G1`–`G5` 관문 자체(정적 호출 추출·실서버 배선 검사, `af-protocol` 단일 계약·드리프트 차단·`deny_unknown_fields`·왕복 시험, 설정→효과 등록부 검사, 실서버 여정 시험 완료 정의, 릴리스 비-`WORKS` 0건 관문) | **Class A (영구 코어)** | 없음. 모델이나 프로바이더 CLI가 진화해도 UI가 없는 라우트를 호출하거나 계약이 어긋나거나 설정이 미소비되는 결함은 사라지지 않으므로 영구 유지한다 |
| `G1`의 UI 차단 기능 표지(`ADR-0027` `capability::gate()`, `snapshot.capabilities`, `capabilityState()`) | **Class A (영구 코어)** | [`ADR-0027`](0027-desk-capability-flags-and-fail-closed-gate.md) §3을 따른다(관문·집합은 영구, 개별 `not_built` 고정 답은 구현 시 제거) |
| `G1` UI 숨김·비활성화 증명에 사용하는 GPUI 화면 갤러리(`ADR-0026`) | **Class B (삭제 가능 하네스)** | [`ADR-0026`](0026-gpui-screen-gallery-and-layout-gate.md) §3–§4를 따른다. 갤러리가 Unship되더라도 G1 관문 자체(Class A)는 유지하며, UI 숨김·비활성화 증명은 단위·컴포넌트 시험으로 계속 강제한다 |
| `G1`·`G3` 축소 전용 허용목록 파일의 항목 목록 | **임시 (이행기)** | 유령 기능 해소 완료 시 0건으로 비운다. 단, "허용목록 추가 금지·미등록 항목 0건" 규칙 자체는 Class A 영구 검사로 유지한다 |
| CI에서 돌지 않는 시험 축소 전용 목록 파일의 항목 (`tools/ci-unrun-tests-pending.txt`) | **임시 (이행기)** | 목록의 모든 시험이 CI 단계에 붙으면 0줄로 비운다. `unrun-tests-shrink-only` 규칙 자체는 Class A 영구 검사로 유지한다 |
| 서버 시험 속도 유지 검사 `server-test-speed`(`server_test_speed.rs`, 목록 `tools/server-test-binaries-pending.txt`·`tools/test-cargo-calls-pending.txt`)와 실행기 시간 요약(`tools/server-test-times.sh`) | **Class B (삭제 가능 보완)** | 끄기: `SERVER_TEST_SPEED_ENFORCEMENT`를 `Off`, 시간 요약은 `SERVER_TESTS_TIMES=off`. 차단 전환: 같은 값을 `Block`(대기 서버 묶음 `server-b`·`server-cd`·`server-e`가 병합되고 경고가 0건인 뒤). 삭제: 새 시험 파일이 자동으로 합친 실행 파일에 들어가고 시험의 `cargo` 호출이 0건이면 규칙·목록·요약을 한 diff로 지운다 |

### 로컬 실행 우선과 향후 CI 배선

- 현재 CI 워크플로 동결 기간에는 `.github/workflows/` 파일을 수정하지 않는다.
- 각 관문(`G1`–`G5`)은 먼저 로컬 실행 명령(`cargo run --manifest-path server-rs/Cargo.toml -p <도구>` 또는 `tools/` 스크립트)으로 제공하고, 모든 PR의 검증 증거에 실행 명령과 결과를 첨부한다.
- 워크플로 동결이 해제되면 동일한 로컬 명령을 CI 파이프라인(및 `tools/check-adr-ci.sh` 단계)에 그대로 배선한다.

---

## 5. 검증 및 Disable-to-Fail 원칙 (`ADR-0001`, `REVIEW.md` §6)

모든 관문 슬라이스(`G1`–`G5`)는 도입 PR에서 실제 결함을 주입했을 때 관문이 반드시 실패함을 보이는 **disable-to-fail 변이 증명**을 제출해야 한다.

| 관문 | 필수 변이 증명 (주입 → 실패 확인 → 복구 → 통과 확인) |
|---|---|
| **G1** | 실제 클라이언트 API 호출 1건을 미존재/`501` 경로나 어긋난 응답 디코더로 바꾸거나, UI의 `snapshot.capabilities` 가드를 껐을 때 G1이 실패함 |
| **G2** | 공유 계약 필드를 하나 어긋나게 하거나 요청 본문에 알 수 없는 필드를 보냈을 때(또는 쓰기→읽기 왕복 필드를 누락했을 때) 빌드·드리프트 검사·`deny_unknown_fields`·왕복 시험이 실패함 |
| **G3** | 등록된 설정 필드의 런타임 소비 분기를 끊거나 등록부에서 항목을 뺐을 때 G3 검사기 또는 동작 변화 시험이 실패함 |
| **G4** | 실제 `af-desk-server` 동작을 하나 깨뜨렸을 때 `af-journey-runner` 여정 시험이 실패함 |
| **G5** | 비-`WORKS` 항목 1건을 만들거나 기능 표지 차단을 제거했을 때 릴리스 관문이 실패함 |

모든 슬라이스는 시험 약화·`skip`·`xfail` 금지, 유료 모델 호출 0회, 신규 코드 주석 0건(`sh tools/lint-diff.sh --staged` 0 위반), 외부 경쟁 제품명 0건([`ADR-0008`](0008-design-system-ssot-and-shared-components.md))을 함께 지킨다.

---

## 6. 버린 대안 비교 (`AGENTS.md` §8)

| 대안 | 영향 범위 | 장점 | 단점 | 판정 |
|---|---|---|---|---|
| **A. 프롬프트·`AGENTS.md` 산문 규칙만 추가** | `AGENTS.md`, 스킬 문서 | 코드·도구 작성 비용이 없다 | 기계 강제력이 없어 병렬 개발·리팩터링 시 UI–서버 불일치와 모의 시험이 재발한다(`ADR-0001`, `ADR-0023` 위배) | 기각 |
| **B. 수동 감사 반복 + 수기 엔드포인트 목록 유지** | 감사 문서, 수기 목록 파일 | 초기 구현 없이 바로 쓸 수 있다 | 경로·설정이 늘어날수록 목록이 낡아 누락이 발생하고, 릴리스마다 수동 점검 비용이 반복된다 | 기각 |
| **C. G1 전용 새 기능 표지 체계 신설** | `af-desk-server`, 클라이언트 전역 | 기존 `capability` 모듈과 분리해 구현할 수 있다 | [`ADR-0027`](0027-desk-capability-flags-and-fail-closed-gate.md)과 이중 진실 공급원이 되어 "된다고 알리고 거절"하는 불일치를 재유발한다 | 기각 |
| **D. `G1`–`G5` 결정론적 관문 + `ADR-0027`/`ADR-0026` 재사용 + 축소 전용 허용목록** | `server-rs`, `experiments/desk-gpui`, `app/packages/contracts`, `app/apps/web`, `REVIEW.md` | 4대 원인을 1~2단계 기계 검증으로 차단하고, 기존 기능 표지·갤러리·`af-protocol` `ts-gen`·`af-journey-runner`를 그대로 재사용하며, 축소 전용 허용목록으로 기존 결함을 0건까지 안전하게 줄인다 | 초기 관문 도구·계약 이관 비용이 들고, 동결 해제 전까지는 로컬 명령 실행 증거로 집행해야 한다 | **채택** |
