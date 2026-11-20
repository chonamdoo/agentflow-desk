# 소프트웨어 팩토리 영상 분석 및 AgentFlow Desk 설계 적용 방안

- **작성일**: 2026-11-21
- **대상 저장소**: `agentflow-desk` (설계 7판 최종본 기준) 및 `agentFlow` (Rust v2)
- **분석 원천**: Google Cloud Tech *"Build a 'software factory' that doesn't produce AI Slop"* (발표 Rody Davis, Google DeepMind Antigravity DevRel, 2026-11-19 공개, 9분 32초) 분석 문서 (`/Users/namdoo/Downloads/소프트웨어 팩토리 영상분석/소프트웨어_팩토리_분석.html`)
- **표기 원칙**: `[영상 확인]`은 영상 분석 문서에 기록된 화면·음성 확인 사실, `[코드 확인]`은 `agentFlow` 로컬 소스에서 직접 확인한 사실, `[문서 확인]`은 `agentflow-desk` 설계 문서(`DESIGN.md`, `SPEC/`)에서 직접 확인한 사실, `[추정]`은 정적 분석 기반 추정이다. 로그인 파일·자격 증명(`~/.claude*`, `~/.codex*`, `auth.json`)은 일절 읽거나 접근하지 않았다.

---

## 0. 핵심 결론 (Executive Summary)

1. **기본 판정: 팩토리의 실행·격리·판정 하부구조는 AgentFlow Desk v7이 이미 구조적으로 우위에 있으며, 영상의 "트레일링 엣지 코드 감산(Code Subtraction)"·"선언적 정책 SSOT"·"안정성 보호 주석" 패턴은 v7 계약을 1바이트도 깨지 않고 M2·M6·M7에 선별 수용할 수 있다.**
2. **AgentFlow Desk가 이미 더 강한 지점**:
   - **커널 격리 & 프로세스 0**: 영상은 마크다운 `tools:` 목록과 프롬프트 지침으로 워커/리뷰어를 분리하지만, AgentFlow Desk는 **cgroup v2 실행 범위 + Landlock(cgroup2 쓰기 차단 및 허용 목록 격리)** 로 프로세스 수명과 파일시스템 경계를 커널 레벨에서 강제한다(`CONTRACTS.md` §4–§5).
   - **결정적 완료 판정(`run.done`)**: 영상은 같은 모델군(Gemini 4 Argon) 리뷰어의 `STATUS: PASS / BLOCKED`와 Python 훅에 기대며 Android/iOS 빌드·테스트 실행 기록이 빠져 있다. 반면 `agentFlow`는 해시 체인 원장(`ledger.jsonl`), 순수 전이 함수 `next()`, 지배 정점 검증(`V09`: `verify`가 `review`를 지배), `run.done`만으로 완료를 판정한다.
   - **진짜 읽기 전용 리뷰어**: 영상 리뷰어는 `write_to_file`/`replace_file_content`만 뺐을 뿐 **`run_command` (`commandExecutionPolicy: auto`)를 보유**해 셸 명령으로 파일을 변조할 구멍이 있다. `agentFlow`의 `reviewer_profile`은 Landlock deny-by-default로 체크아웃을 `Access::Read`로 묶어 셸을 실행해도 커널이 쓰기를 차단한다(`crates/af-sandbox/src/profile.rs`).
3. **수용할 고가치 아이디어 5선 (A/J/B 부류 및 마일스톤 정합)**:
   - **선언적 정책 SSOT + 결정적 감사 게이트 (`M6` `K30`/`K31`/`P-web`, J부류)**: 닫힌 `af-decl` 프로필 스키마를 건드리지 않고 프로젝트 내 `platform-targets.yaml`류 정책 파일을 `test_config_paths`(`#149`)로 보호하며 `pre-commit` 감사 게이트(`mode: observe` → 사람 승격 `mode: enforce`)로 연결한다.
   - **트레일링 엣지 감산 프리셋 + Git 신선도 감사 + `@stability`·`@remove-when:` 주석 (`M2` 프리셋 / `M6` 프로필 / `M7` 예약)**: 특히 `agentFlow`의 **A부류 핵심 모듈**(`cgroup.rs`[M0 K1 신설], `supervise.rs`, `store.rs`, `reconcile.rs`[M0 K5 신설], `next.rs`, `landlock.rs`)을 `@stability stable-critical`·`@last-verified`·`@invariants`로 보호해 "오래된 핵심 불변식"을 죽은 코드로 오인·삭제하는 Slop을 원천 차단한다.
   - **결정적 감사 → LLM 리뷰 선행 순서 (`J`부류 게이트) + OS 읽기 전용 리뷰어 강제**: 기계적 위반은 `verify`에서 먼저 막아 불필요한 LLM 리뷰 비용과 거짓 양성을 줄이고, 리뷰어는 OS 수준 읽기 전용 격리를 유지한다.
   - **예약/이벤트 트리거 (`M7` 북극성)**: `af start --origin schedule:<id>`(또는 `schedule` provenance 제안)로 기존 `control.jsonl`, `hold`, `max_live_runs`, `X19` 취소 비부활, 비용 천장을 재사용한다.
   - **공장장 `/learn` 피드백 루프 (`B`부류 한정)**: `IMPLEMENTER-GUIDE.md` §3.14와 `#151 F4`(승인형 교훈)에 따라 B부류 스킬/프롬프트/프리셋 튜닝에만 허용하고, A·J부류 코드는 절대 자동 수정하지 않는다.

---

## 1. 영상의 5단계 소프트웨어 팩토리 & 트레일링 엣지 코드 감산 모델 요약

`[영상 확인]` Google DeepMind의 Rody Davis는 *"에이전트가 사람이 리뷰할 수 있는 속도보다 빠르게 코드를 쏟아내는 문제(AI Slop)"* 에 대응해, 새 기능을 덧붙이는 **리딩 엣지(Leading Edge)** 대신 지원 대상 최신화에 맞춰 불필요한 코드를 체계적으로 지우는 **트레일링 엣지(Trailing Edge)** 소프트웨어 팩토리(`evergreen-factory`)를 시연했다.

### 1.1 5단계 아키텍처 청사진

| 단계 | 구성 요소 | 영상(`evergreen-factory`) 구현 방식 | 역할 |
|---|---|---|---|
| **① Workers** | 플랫폼별 전문 서브에이전트 (`agents/*.md`) | `node-backend-worker.md`, `android-compose-worker.md`, `ios-swiftui-worker.md` (+ `intake-scout.md`) | 담당 디렉터리(`apps/android/**` 등)에 대한 쓰기 도구 보유, 정책에 따라 감산/마이그레이션 수행 |
| **② Factory Lines** | 다단계 공정 절차 (`SKILL.md`) | `skills/evergreen-platform/SKILL.md`의 4단계(Phase 1 접수 → Phase 2 병렬 워커 → Phase 3 읽기 전용 검수 → Phase 4 리포트) | 병렬 디스패치 순서와 산출물 흐름 규정 |
| **③ Jidoka Inspectors** | 읽기 전용 검사관 & 감사 스크립트 | `*-reviewer.md` 3종(`STATUS: PASS` / `BLOCKED`) + `verify_targets_hook.py --audit` | 도요타 지도카(自働化) 원칙: 정책/버전 위반 시 Phase 4 출하 차단 |
| **④ Main Agent Plugin** | 패키지 묶음 (`.agents/plugins/evergreen-factory/`) | `plugin.json`, `hooks.json`, `rules/AGENTS.md`, `platform-targets.yaml`을 한 번들로 묶어 메인 에이전트에 노출 | 모호한 상위 요청만으로도 적절한 라인과 서브에이전트를 자동 선택·호출 |
| **⑤ Triggers** | 정기/이벤트 기반 자동 실행 | Antigravity Automations (`⌘U`): 매월 1일 정기 실행, WWDC·Google I/O 시점 이벤트 실행, MDN 등 외부 호환성 조회 | 사람 호출 없이 주기적으로 팩토리를 가동 |

### 1.2 트레일링 엣지 코드 감산(Code Subtraction) 메커니즘

`[영상 확인]` 이 모델은 에이전트의 자의적 판단("알아서 리팩터링해 줘")을 막기 위해 세 가지 장치를 결합한다.

1. **단일 진실 원천 정책 파일 (`.agents/platform-targets.yaml`)**:
   - 지원 하한(`node_backend.min_supported: "20.12.0"`, `android_compose.min_sdk: 29`, `ios_swiftui.min_os_version: "17.0"`), 스토어 타깃(`google_play_target_sdk: 35`, `app_store_target_sdk: "18.0"`), 대체 가능 패키지 목록(`node-fetch`, `uuid`, `rimraf`, `chalk`, `dotenv`, `glob` → Node 내장 API; `accompanist-*` → Material 3 기본 컴포넌트), DRY 임계치(2개 이상 파일에 12줄 이상 중복 시 추출)를 **숫자와 목록으로 고정**한다.
   - `min_sdk: 29`가 선언되면 `Build.VERSION.SDK_INT <= 29` 분기는 판단 여지 없이 기계적으로 제거 대상이 된다.
2. **Git 신선도 감사 (`freshness_scanner.py`) + 보호/예약 주석**:
   - `stale_threshold_days: 365`를 넘는 장기 미수정 파일을 식별한다.
   - 이때 **"오래됨 = 레거시" 오판으로 핵심 보안/불변식 코드가 삭제되는 것을 막기 위해**, `hmac-signature-verifier.ts`(1,314일 미수정) 같은 핵심 모듈에 **`@stability stable-critical`**, **`@last-verified <ISO 날짜>`**, **`@invariants <불변식 설명>`** 헤더를 의무화한다(`require_stability_docs_on_critical: true`).
   - 당장 지원 하한 때문에 남겨 두는 폴백 분기에는 **`@remove-when: node >= 22.0.0`**, **`@remove-when: ios >= 18.0`** 주석을 달아 `FRESHNESS_REPORT.md`의 **Next-Horizon 표**로 자동 집계하고, 다음 정책 상향 시 곧바로 제거 후보로 삼는다.
3. **공장장(Floor Manager) 운영 및 데모 수치**:
   - 사람은 코드를 직접 고치지 않고 ① 단계별 보고·격리 컨텍스트 관측 ② 서브에이전트 직접 메시지 ③ **`/learn`**(실패나 기대 이탈 시 워커·스킬 정의 개선)으로 라인을 튜닝한다.
   - 시연 결과(미리 이슈 3건이 심어진 16개 파일 613 LOC 저장소): **613 → 393 LOC (−220 LOC, −35.9%)**, 파일 16 → 14개, 의존성 8개 제거(npm 6개 + Accompanist 2개), `verify_targets_hook.py --audit` 위반 **13건 → 0건**, `FRESHNESS_REPORT.md` 생성.

---

## 2. AgentFlow Desk v7이 이미 더 강한 영역

AgentFlow Desk(설계 7판 최종본)와 `agentFlow` Rust 코어는 단순 프롬프트 오케스트레이션 데모가 아니라 **적대적 에이전트·비결정성·강제 종료 고장 모델**을 전제로 설계되어 있어, 영상의 팩토리보다 실행·격리·판정 면에서 이미 한 단계 이상 앞서 있다.

| 비교 축 | 영상 (`evergreen-factory` / Antigravity) | AgentFlow Desk v7 (`agentflow-desk` + `agentFlow`) | 우위 근거 (직접 확인) |
|---|---|---|---|
| **프로세스 수명 & 격리** | `[영상 확인]` 마크다운 `tools:` 목록과 프롬프트 지침으로 권한 구분. 서브프로세스·백그라운드 자식 프로세스 정리나 커널 파일시스템 격리 없음. | `[문서 확인]` `[코드 확인]` **등급 A cgroup v2 실행 범위**(`run-<run>/worker-*`, `task-*`, `control-*`, `role-*`) + **Landlock**(`cgroup2` 마운트 전체 쓰기 차단, `af-sandbox/src/landlock.rs`). `af abort` 시 `cgroup.kill = 1`로 손자 프로세스까지 **프로세스 0** 보장. | `CONTRACTS.md` §0, §4–§5; `M0.md` K1–K3; `DESIGN.md` §4.2–§4.8 |
| **완료 판정 & 상태 결정성** | `[영상 확인]` LLM 리뷰어(워커와 동일 모델군 Gemini 4 Argon)가 `STATUS: PASS`를 내고 리포트를 생성하면 완료로 간주. 대화/세션 중심 상태. | `[문서 확인]` `[코드 확인]` 완료는 **해시 체인 원장 `ledger.jsonl`의 `run.done`뿐**(`R-1`). 순수 함수 `next()`가 원장·정책만으로 다음 단계를 결정하며, 동일 시나리오 재생 시 바이트 단위 결정성(`af replay`)과 `flaky: true` 분류(`rerun_on_fail`)를 제공. | `IMPLEMENTER-GUIDE.md` §1, §3.2; `DESIGN.md` §8.3; `af-core/src/next.rs` |
| **리뷰어 읽기 전용 강제** | `[영상 확인]` `ios-appstore-and-swiftui-reviewer.md`와 `node-runtime-and-freshness-reviewer.md`에서 `write_to_file`/`replace_file_content`를 뺐지만 **`run_command`(`commandExecutionPolicy: auto`)는 남아 있음**. 셸 명령(`sed`, `rm`, `git`)으로 워킹트리를 바꿀 수 있는 허점 존재. | `[코드 확인]` `af-sandbox/src/profile.rs`의 **`reviewer_profile()`** 이 Landlock deny-by-default로 동작: `reviewed checkout`과 `input_files`는 **`Access::Read` 전용**, 쓰기는 `scratch`와 격리된 `provider_state`만 허용(`inherit_env: false`, 컨트롤러 토큰·상태 뿌리 차단). `af-review/src/launch.rs`는 Claude `--safe-mode --permission-mode plan`, Codex `--ephemeral --ignore-user-config --sandbox danger-full-access`(외곽 Landlock이 강제 경계) 고정. | `crates/af-sandbox/src/profile.rs:269-333`; `crates/af-review/src/launch.rs:29-60` |
| **실제 빌드·테스트 실행 증거** | `[영상 확인]` 3개 플랫폼 워커 중 **Node 워커만 `node --test` 4/4 실행 기록** 존재. **Android(Gradle 빌드/테스트)·iOS(`xcodebuild`)는 실행 기록이 전혀 없이** LLM 리뷰어 `PASS`와 정적 훅만 통과. 테스트/설정 변조 방어도 없음. | `[문서 확인]` `[코드 확인]` 그래프 불변식 `V09`(`af-core/src/graph.rs:1391`)에 따라 **`verify`가 `done`을 지배**하며 `verify.green` 없이 `review`나 `done`으로 못 감. 격리된 `network: none` 체크아웃에서 실제 테스트/린트/E2E 실행(`M6` `K30` 분리 체크아웃 관찰 모드 + `#149` `test_paths`/`test_config_paths` 변조 감지 + `tree_hash` 결속). | `crates/af-core/src/graph.rs:1391-1421`; `crates/af-core/src/next.rs:1475`; `M6.md` §2, §4 |
| **다중 에이전트 제어 & 재현성** | `[영상 확인]` `Teamwork Preview`, `/boost`, 서브에이전트 직접 메시지 등 Antigravity UI 종속 기능 사용. run 중간 동적 판단 비중이 큼. | `[문서 확인]` **단일 코어(`af` 동사만 상태 변경)** + 3단 운영(Orchestrator–PM–워커) + **역할별 cgroup 동사 제한**(`K21`, `CONTRACTS.md` §18.1) + **run 시작 시 프로바이더·`exec_args` 고정**(`K27`, `T17`) + CLI/데스크톱 바이트 동등성(`E-1`–`E-12`). | `DESIGN.md` §5, §6, §10.2; `M2.md` K21, K27; `IMPLEMENTER-GUIDE.md` §1, §3.1 |

---

## 3. v7 계약을 깨지 않고 채택 가능한 고가치 아이디어 (마일스톤 & A/J/B 부류 매핑)

채택의 절대 전제는 `IMPLEMENTER-GUIDE.md` §3.14와 §8이다:
- **v7 `CONTRACTS.md` 및 `M0.md`–`M6.md`는 변경하지 않는다.**
- **A(영구 장치)** 코드 경로(`abort`, `reconcile`, `scope`, `store.rs`, `next()`)는 **B(능력 보조)** 설정을 읽지 않는다.
- **J(판정기)** 프로필과 게이트 승격(`observe` → `enforce`)은 **오직 사람의 커밋**으로만 바꾼다(`M6.md` §4 c, `#149` 보호).
- **B(능력 보조)** 로 분류된 장치는 전부 끄더라도 결함 주입 행렬이 100% 통과해야 한다(`M2-9`).

### 3.1 선언적 타깃/정책 SSOT (`platform-targets.yaml` 모델) → **M6** verify 프로필 (`K30` / `K31` / `P-web`, **J부류**)

`[코드 확인]` `crates/af-decl/src/profile.rs:28-74`는 프로필 YAML을 **닫힌 스키마(Closed Schema)** 로 검증한다(`TOP`, `GATE_KEYS: id, command, required, phase, timeout_s, execution, ci_check, network`, K30에서 `mode` 추가). 따라서 `af-decl` 스키마 자체에 `node_backend` 같은 임의 필드를 추가해 계약을 흔들 필요가 없다.

- **채택 구조 (무계약 변경)**:
  1. 대상 저장소가 `.agent-flow/platform-targets.yaml`(또는 팀 정책 경로)에 런타임 하한(`node.min_supported`, `browserslist`, `target_sdk`, `forbidden_packages`, `stale_threshold_days`)을 선언한다.
  2. 이 정책 파일을 `.agent-flow/profiles/<id>.local.yaml`의 **`test_config_paths`** 에 등재한다(`#149` 결속 대상 — 워커가 정책 파일을 임의로 낮춰 게이트를 통과시키는 변조를 제어기가 즉시 탐지).
  3. 같은 `.local.yaml`의 `gates[]`에 **결정적 감사 게이트**를 추가한다:
     - `id: policy-audit`, `phase: pre-commit`, `network: none`(로컬 파일·AST/grep·Git 이력만 검사), `timeout_s: 30`.
     - **도입 순서 (`M6` K30 준수)**: 초기에는 **`mode: observe`**(필수 스택 판정 확정 뒤 분리된 버려지는 체크아웃에서 실행)로 넣어 오탐률과 체크아웃 오염 영향을 관측하고(`M6.md` §4 c), 열 번 이상 안정적임이 확인된 뒤 **사람이 직접 `mode: enforce`, `required: true` 커밋**을 낸다.
- **M6 유형별 적용 (`P-web` 우선)**:
  - `P-web`(`typescript` / `nextjs`): 금지된 레거시 패키지·폴리필(`node-fetch`, `rimraf`, `uuid` 등), 구형 브라우저/Node 타깃 분기, `eslint` 금지 API 규칙을 J부류 `pre-commit` 감사 게이트로 강제한다(`DESIGN.md` §8.2의 `lint` 필수화 및 구조 제약 시험 패턴과 일치).
  - `P-backend`, `P-android`, `P-rn`: `targetSdk`/`minSdk`/금지 라이브러리(`accompanist-*`)·DRY/아키텍처 린트(ArchUnit/Konsist/detekt)를 동일 패턴으로 `pre-commit` 게이트에 태우며, `e2e`는 여전히 `pre-push`/`observe` 뒤에 둔다.

### 3.2 트레일링 엣지 "능동적 코드 감산" 프리셋 + Git 신선도 감사 + `@stability` / `@remove-when:` → **M2 / M6 / M7**

단순히 "죽은 코드를 지우라"는 프롬프트는 A부류 핵심 코드를 파괴할 위험이 크므로, **보호 주석(A보호) + 감산 프리셋(B) + 결정적 검증(J)** 을 한 세트로 결합해야 한다.

| 구성 요소 | 부류 | 마일스톤 | AgentFlow Desk 통합 방식 |
|---|---|---|---|
| **`@stability stable-critical` / `@last-verified` / `@invariants`** | **문서/불변식 보호 규약** (정적 감사 게이트 입력 시 **J**) | **M0–M6 즉시 규약 / M6 감사 게이트** | `agentFlow`의 **A부류 핵심 모듈** — `crates/af-sandbox/src/cgroup.rs`(M0 K1 신설), `crates/af-sandbox/src/supervise.rs`(K2), `crates/af-cli/src/store.rs`(K6), `crates/af-cli/src/reconcile.rs`(M0 K5 신설), `crates/af-core/src/next.rs`, `crates/af-sandbox/src/landlock.rs` — 및 대상 프로젝트의 보안/결제/불변식 모듈에 이 헤더를 표준화한다. 신선도 스캐너가 `> 365일` 파일을 찾더라도 `@stability stable-critical`이 있으면 삭제 후보가 아니라 **"불변식·검증 날짜 확인 대상"** 으로 분류한다. (`comment-checker` / `comment-authoring-discipline`의 `WHY`/`constraint` 주석 보존 규율과도 정합) |
| **`@remove-when: <조건>` + Next-Horizon 표** | **B** (리포트·작업 후보 도출 보조) | **M6 아티팩트 / M7 정기 감사** | 당장 지울 수 없는 호환 폴백(예: `agentFlow`의 등급 C/D 분기, 구형 `kit` 호환 분기, CodeDen 포크 `app/`의 최소 Electron/Node 버전 분기)에 `// @remove-when: <policy_key >= version>`을 표기해, 감사 리포트 생성 시 Next-Horizon 제거 예정 표를 기계적으로 추출한다. |
| **Trailing-Edge Subtraction 프리셋 / 워크플로** | **B** (프리셋·스킬·프롬프트) | **M2 (`C17`/`K27`) / M6 (`P-*`)** | CodeDen 포크의 `<home>/presets.json`(`M2.md` C17)에 감산 작업용 프리셋(모델·노력 수준을 `exec_args`로 핀 고정)을 두고, `agentFlow`에서는 기존 `refactor@1` 발상("기준 커밋의 통과 케이스 전수 보존" 차분 검증, `DESIGN.md` §8.3) 및 `verify`(필수 테스트 + E2E)를 통과한 변경만 `run.done`에 도달하게 한다. |
| **Git 신선도 스캐너** | **J**(읽기 전용 감사 스크립트) 또는 **B**(intake 보고) | **M6 (`observe` 게이트) / M7 (월간 트리거)** | `git log` 기반 경과일 탐색은 `policy-audit` 게이트(`mode: observe`)나 M7 정기 감사의 읽기 전용 입력으로만 돌린다. **삭제 판정 자체를 Git 경과일에 맡기지 않는다.** |

### 3.3 결정적 감사 → LLM 리뷰 순서 (J부류 게이트 선행) 및 검증된 OS 수준 읽기 전용 리뷰어 격리

- **J부류 게이트 선행 (`verify` → `review`)**: `[코드 확인]` `crates/af-core/src/graph.rs:1578-1580`, `core-stage1/1.yaml`, `bugfix/1.yaml`에서 이미 `work.exited → verify`, `verify.green → review`, `verify.fail → work` 순서를 강제한다. 영상의 Phase 3(`verify_targets_hook.py --audit` 통과 후 리뷰어 확인) 교훈을 반영해, 정책·신선도·`@stability` 누락 검사 같은 **비용 0의 결정적 감사(`phase: pre-commit`)를 `verify` 내부 앞단에 배치**하면 기계적 위반 단계에서 LLM 리뷰어(Claude/Codex 2인)를 호출하지 않고 `work` 재작업으로 바로 되돌릴 수 있다.
- **OS 수준 읽기 전용 리뷰어 격리 유지 및 M4 확인**:
  - Linux 등급 A에서는 이미 `reviewer_profile`(`af-sandbox/src/profile.rs`)이 커널 Landlock으로 `checkout`을 읽기 전용 강제하므로 영상의 `run_command` 우회 문제가 없다.
  - **M4 (`K18`/`K19` macOS 등급 D)** 구현 시에도 Seatbelt 프로필 등 OS 수준에서 리뷰어 체크아웃 쓰기 금지가 실제로 집행되는지 확인하고, 미검증 환경에서는 리뷰어 CLI 플래그(`--permission-mode plan` 등)만으로 완결성을 가정하지 않는다(`DESIGN.md` §8.2 `K19` note와 정합).

### 3.4 예약/이벤트 기반 트리거 → **M7** 북극성 (`af start --origin schedule:<id>`)

`[문서 확인]` `DESIGN.md` §0.8(북극성: *"상시 역할과 지표 루프"*, *"구독(Subscriptions) primitive"*)과 `CONTRACTS.md` §18.4(`schedule`, `external` provenance)가 이미 예약·외부 이벤트 트리거의 자리를 정의해 두었다. 영상의 월간/WWDC/I/O 트리거 아이디어는 여기에 정확히 들어맞는다.

- **계약 정합 아키텍처**:
  1. **실행 진입점 재사용**: 스케줄러나 외부 훅(예: 매월 1일 코드 신선도 감사, Node/Electron/Android SDK 릴리스 감지)은 별도 팩토리 DB를 두지 않고 기존 제어 경로(`control.jsonl`, `hold.set` 검사, `max_live_runs` 동시 실행 상한 `K14`, `af start` 시작 게이트)를 그대로 탄다.
  2. **출처(`provenance`) 불변식 수호 (A부류)**: `CONTRACTS.md` §18.4 표에 따라 `schedule` 및 `external`로 깨어난 역할 턴은 **`user` 턴이 아니므로 PM이 자율적으로 `start_session`을 실행하지 못한다.**
     - 1단계(기본): 예약으로 깬 PM/감사 워커는 **INBOX에 제안 카드(초안)만 생성**하고 사람이 승인 시 `af start --origin schedule:<id>`(또는 `card:<id>`)로 착수한다(`DESIGN.md` §0.8).
     - 2단계(M7 SPEC 수립 후, `DESIGN.md` §0.8): 사전 승인된 무인 읽기 전용 감사/감산 규칙에 한해 `af start --origin schedule:<id>`를 직접 낼 수 있더라도, **취소·중단된 origin 재부활 금지(`X19`, `needs_human`)** 와 **비용 천장(A부류, `DESIGN.md` §0.8)** 및 **저장소/전체 `hold` 우선** 규칙을 우회할 수 없다.

### 3.5 공장장 `/learn` 피드백 루프 → **B부류 능력 보조로 엄격 제한** (`IMPLEMENTER-GUIDE.md` §3.14)

`[문서 확인]` 영상의 `/learn`은 공장장이 결과를 보고 워커 프롬프트(`.md`)와 `SKILL.md`를 고쳐 가는 루프다. `DESIGN.md` §3.4(`T9`)는 CodeDen의 *자동* `lessons` 주입을 껐고, §8.3은 **승인형 교훈(`#151 F4`)을 M7**에 배치했다. 따라서 `/learn` 도입 시 아래 경계를 강제해야 v7 불변식과 충돌하지 않는다.

1. **편집 허용 범위 = 순수 B부류만**:
   - **허용**: 워커/프리셋용 스킬 문서, `render` 프롬프트 보조 지침, 작업자 메모 템플릿, 프리셋 권장 파라미터.
   - **절대 금지**: A부류 Rust 모듈(`cgroup.rs`, `supervise.rs`, `store.rs`, `reconcile.rs`, `next.rs`, `landlock.rs`), J부류 `.agent-flow/profiles/*.yaml`의 게이트·`mode: enforce` 승격·`test_paths`/`test_config_paths` 완화(`M6.md` §4 c, `#149`).
2. **승인형 반사 루프 (`#151 F4`)**:
   - 실행 중 워커나 PM이 자기 스킬/프로필을 조용히 덮어쓰지 못한다. 반복 패턴(예: 2회 이상의 PR 또는 명시적 리뷰 지적)을 `/learn` 후보로 제안해 **사람의 승인(또는 커밋)** 뒤에 반영한다.
3. **회귀 불변 조건 (`M2-9`)**:
   - `/learn`으로 축적된 모든 B부류 스킬·메모를 끈 상태에서도 가짜 워커 기반 결함 주입 행렬과 E2E 게이트 판정이 100% 동일하게 통과해야 한다.

---

## 4. 기각 / 비호환 아이디어 (v7 원칙상 채택하지 않는 항목)

| 영상의 요소 | 기각 사유 및 충돌하는 v7 계약/원칙 |
|---|---|
| **1. `af` 외부에 팩토리 상태·이슈 큐·결과 상태 저장** (`.agents/` JSON, CodeDen `factory` / `SlotBoard` / `evaluateChecks` 재활성화) | `[문서 확인]` `IMPLEMENTER-GUIDE.md` §1, §3.1, `DESIGN.md` §3.4(`T9`), §6.6 위반. 상태를 바꾸는 것은 `af` 동사와 `ledger.jsonl`/`control.jsonl`뿐이며, 포크에 두 번째 상태 코어나 DB 원본을 두지 않는다. `FRESHNESS_REPORT.md` 같은 산출물은 **읽기 전용 아티팩트**로만 생성하고 상태 원본으로 쓰지 않는다. |
| **2. 빌드·테스트 실행 증거 없는 LLM-only 리뷰 / 자기 신고 완료** (영상의 Android·iOS 사례처럼 실제 `gradlew test`/`xcodebuild` 없이 `STATUS: PASS`로 통과) | `[문서 확인]` `IMPLEMENTER-GUIDE.md` §3.2(`run.done`뿐, 자기 신고 금지), `DESIGN.md` §8.3(*"검증은 변경을 실제로 실행하는 것"*), `af-core/src/graph.rs` `V09` 위반. 결정적 `verify` 실행이 `review`를 지배해야 하며, 미실행은 통과가 아니다. |
| **3. 셸 실행(`run_command` + `commandExecutionPolicy: auto`)을 가진 무늬만 읽기 전용 리뷰어** | `[영상 확인]` `[코드 확인]` `write_to_file`만 빼고 `run_command`를 열어 두면 셸 명령으로 소스·테스트를 고칠 수 있다. `agentFlow`는 `reviewer_profile` Landlock(`Access::Read` 체크아웃)으로 OS 수준에서 차단하며, 이 경계를 프롬프트 약속으로 대체·완화하지 않는다. |
| **4. 출처 제한 없는 자율 스케줄 시작 · 취소된 작업 재시작 · run 중 동적 모델 전환** (`Teamwork Preview`식 임의 팀/모델 변경) | `[문서 확인]` `CONTRACTS.md` §18.4(`schedule`은 `user` 턴 아님), `X19`(취소 후 재부활 금지), `DESIGN.md` §10.2 `T17`(run 시작 시 `exec_args`·프로바이더 고정, 재개·이어받기는 attempt 회전으로 원장 기록) 위반. |
| **5. Git 경과일(`> 365일`) 단독 기준의 자동 삭제** | `[영상 확인]` `[문서 확인]` 영상 자체도 경고하듯, `cgroup.rs`, `store.rs`, `reconcile.rs`, 암호 검증 같은 **안정화된 A부류 핵심 코드는 정상 상태일수록 커밋 빈도가 낮다.** `@stability` 검증이나 호출 그래프/테스트 게이트 없이 나이만으로 삭제하면 치명적 회귀(AI Slop)를 만든다. |

---

## 5. 종합 매핑 요약표

| 영상 기법 / 개념 | AgentFlow Desk 현황 | 채택 판정 & 목표 단계 | A/J/B 부류 | v7 계약(`CONTRACTS.md` / `M0–M6`) 영향 |
|---|---|---|---|---|
| **Workers + 도구 권한 분리** | `af scope exec` + cgroup v2 잎 + Landlock + 역할 범위(`K21`) | **이미 더 강함 (유지)** | **A** | 없음 |
| **Jidoka 4단계 + `PASS/BLOCKED`** | `next()` 순수 상태기계 + `V09`(`verify`→`review`→`done`) + `run.done` | **이미 더 강함 (유지)** | **A / J** | 없음 |
| **읽기 전용 리뷰어** | `reviewer_profile` Landlock 체크아웃 읽기 전용 (영상 `run_command` 구멍 없음) | **이미 더 강함 (M4 macOS Seatbelt만 확인)** | **A** | 없음 |
| **`platform-targets.yaml` SSOT** | 닫힌 스키마 프로필 + `.local.yaml` + `#149` `test_config_paths` | **채택 → M6** (`K30`/`K31`/`P-web`) | **J** (정책·게이트) | **없음** (닫힌 스키마 변경 없이 `.local.yaml` 게이트 + `test_config_paths` 활용) |
| **결정적 감사 훅 → 리뷰어 순서** | `verify.green → review` 이미 구현 | **채택 → M6** (`phase: pre-commit`, `mode: observe`→사람 승격) | **J** | **없음** (`K30` 설계 범위 내) |
| **트레일링 엣지 코드 감산 프리셋** | `refactor@1` 발상 + `M2` `presets.json`(`C17`/`K27`) | **채택 → M2 / M6** | **B** (프리셋·프롬프트) + **J** (`verify`) | **없음** |
| **`@stability` / `@last-verified` / `@invariants`** | `comment-checker` 주석 규율 보유, A부류 모듈 보호 태그는 미도입 | **채택 → 즉시 규약 / M6 감사 연동** | **문서 규약 (감사 입력 시 J)** | **없음** |
| **`@remove-when:` Next-Horizon 표** | 미도입 | **채택 → M6 리포트 / M7 정기 감사** | **B** | **없음** |
| **월간/이벤트 Triggers (`Automations`)** | `DESIGN.md` §0.8 구독 primitive · `CONTRACTS.md` §18.4 `schedule` 예약 | **채택 → M7** (`af start --origin schedule:<id>`, INBOX 제안 우선) | **A** (출처·`hold`·비용 천장) / **B** (주기값) | M0–M6 없음 (M7 SPEC 시 `IMPLEMENTER-GUIDE.md` §8 절차) |
| **공장장 `/learn` 개선 루프** | 자동 `lessons` 끔(`T9`), 승인형 교훈 M7(`#151 F4`) | **채택(제한적) → M7** (B부류 스킬·프롬프트 한정, 사람 승인, `M2-9` 준수) | **B** | **없음** |
| **외부 팩토리 상태·LLM-only 판정·쓰기 가능 리뷰어 셸** | `T9`(Factory 끔), `R-1`, Landlock | **기각** | — | — |

---

## 6. 참고 자료 및 1차 출처 목록

- **영상 분석 원천**:
  - `/Users/namdoo/Downloads/소프트웨어 팩토리 영상분석/소프트웨어_팩토리_분석.html` (*"AI Slop 없는 '소프트웨어 팩토리' 만들기 — 영상 분석"*, 원제 *Build a "software factory" that doesn't produce AI Slop*, Google Cloud Tech, Rody Davis, 2026-11-19)
- **로컬 설계 기준 문서 (`agentflow-desk`, 읽기 전용 참조)**:
  - `design/DESIGN.md` (§0.8 북극성, §3.4 CodeDen 끄는 것 `T9`, §3.6 A/J/B 장치 부류, §6 3단 운영·INBOX, §8 verify 프로필·`observe`, §9 보안·자격 증명 분리, §10–§11 M0–M7 계획)
  - `design/SPEC/IMPLEMENTER-GUIDE.md` (§1 단일 코어, §3.1·§3.2·§3.14 금지 규칙, §8 설계 변경 절차)
  - `design/SPEC/CONTRACTS.md` (§0 고장 모델, §2 원장, §4–§5 실행 범위·Landlock·게이트, §15.2 `exec_args`, §16.7 동시 실행 상한, §18.1·§18.4 역할 범위·깨우기 출처, §21 등급 C·D, §22 관찰 모드)
  - `design/SPEC/M0.md` (K1 `cgroup.rs`, K2 `supervise.rs`, K5 `reconcile.rs`, K6 `store.rs`)
  - `design/SPEC/M2.md` (K14, K21, K27, C16, C17 프리셋)
  - `design/SPEC/M6.md` (K30 관찰 모드, K31 fixture/E2E 틀, P-web/P-backend/P-android/P-rn, `#149` 보호)
  - `design/SPEC/notes/code-mode-research.md` (노트 서식 및 Class B 분리 패턴)
- **로컬 코드 확인 (`agentFlow`, 읽기 전용 참조)**:
  - `crates/af-sandbox/src/profile.rs` (`ProfileKind::Reviewer`, `reviewer_profile` Landlock 읽기 전용 체크아웃 & `inherit_env: false`)
  - `crates/af-review/src/launch.rs` (`CLAUDE_ISOLATION`, `CODEX_ISOLATION`, `FORBIDDEN_FLAGS`)
  - `crates/af-core/src/graph.rs` (`V09` `verify` 지배 규칙, `verify.green → review`), `crates/af-core/src/next.rs`
  - `crates/af-decl/src/profile.rs` (`TOP`, `GATE_KEYS`, `OVERRIDABLE` 닫힌 프로필 스키마)
  - `assets/profiles/{node,typescript,android}.yaml`, `assets/compositions/{core-stage1,bugfix}/1.yaml`
