# `web-qa-skill` · `app-qa` 기반 AgentFlow Desk E2E QA 통합 참조 안내

- **작성일**: 2026-11-21
- **대상 저장소**: `agentflow-desk` (설계 7판 최종본 기준)
- **연계 저장소(읽기 전용 참조)**:
  - `/Users/namdoo/Developer/Aiproject/web_qa_skill/skills/web-qa/` (`SKILL.md`, `scripts/check-run.mjs`, `scripts/strict-json.mjs`, `references/{cli-verification,localhost,mobile-and-browsers,sources}.md`)
  - `/Users/namdoo/Developer/Aiproject/app-qa/` (`README.md`, `skills/architecture/{SKILL.md,references/design.md}`, `bin/qa.ts`, `apps/web-demo.yaml`, `src/report/webqa.ts`, `src/drivers/desktop.ts`, `src/cli/display.ts`)
- **표기 원칙**: `[스킬 확인]`은 `web-qa`·`app-qa` 로컬 소스에서 직접 확인한 사실, `[문서 확인]`은 `agentflow-desk` 설계 문서(`DESIGN.md`, `SPEC/`)에서 직접 확인한 사실이다.

---

## 0. 핵심 요약 및 스킬 설치 정책

1. **스킬 설치 결과 (30/30 검증 완료)**:
   - 전역 설치: `/Users/namdoo/.gemini/antigravity-cli/skills/web-qa` → `/Users/namdoo/Developer/Aiproject/web_qa_skill/skills/web-qa` 심볼릭 링크 생성 완료(기존 29개 스킬 심볼릭 링크 전원 보존, 총 30개 `SKILL.md` YAML frontmatter `name`·`description` 및 `web-qa/scripts/check-run.mjs` 읽기/실행 가능 확인).
   - **전역 링크 제외**: `app-qa/skills/architecture`는 `app-qa` 저장소 전용 아키텍처 계약이므로 전역 `~/.gemini/antigravity-cli/skills/`에 연결하지 않는다(다른 프로젝트 `agentFlow`/`agentflow-desk`의 `architecture` 스킬을 가리는 충돌 방지).
2. **역할 분담**:
   - **`web-qa-skill`** → **M1 `C9`/`C13`, M2 `C20`, M3 `C22`, M5 `C27` 데스크톱 UI E2E** 및 **M6 `P-web`**에서 실제 화면 탐색·요소/행동 목록화·실입력 시나리오·증거 무결성 검증(`check-run.mjs`)·음성 대조(negative control) 절차의 표준 운영 지침으로 쓴다.
   - **`app-qa`** → fail-closed 판정 대수(`ERROR > FAIL > INCONCLUSIVE > PASS`), 보정된 Jev 게이트 경계, macOS 데스크톱 브라우저 오염 가드(`display_unknown` + 디스플레이 잠금), `web-qa/{plan,result}.json` 내보내기 불변식을 참조해 **M6 (`K30`/`K31`/`P-web`/`P-android`/`P-rn`) 및 M5/M6 실제 제품 QA**에 적용한다.
3. **절대 경계 (`IMPLEMENTER-GUIDE.md` §3)**:
   - 어떤 QA 도구의 JSON(`.qa/runs/`, `web-qa/{plan,result}.json`)도 AgentFlow Desk의 카드·run·보류 상태 원본이 될 수 없다(상태 변경·원장은 `af` 동사만).
   - `af verify` 내부의 **J부류 게이트(`M6` `P-*`)는 결정적 검사만** 실행한다(`network: none`). 외부 LLM/Jev 호출은 `af verify` 게이트 안에 넣지 않는다.

---

## 1. `web-qa-skill` 핵심 메커니즘과 AgentFlow Desk 매핑

### 1.1 `web-qa` 6단계 파이프라인 및 핵심 불변식 `[스킬 확인]`

`web-qa/SKILL.md`는 사전 테스트 케이스가 없더라도 **실제 UI 관찰 → 요소·행동 인벤토리 → 시나리오 → 실행 가능 테스트 → 환경별 실행·증거 정합 → 갭 대조 보고**의 6단계를 따른다.

| 단계 / 도구 | 핵심 규칙 (`SKILL.md`, `cli-verification.md`, `localhost.md`) | AgentFlow Desk 적용 이유 |
|---|---|---|
| **1. 입력 & 권한 경계** | 전용 테스트 브라우저 세션·합성 데이터·격리 워크스페이스 사용. 개인 로그인 프로필 재사용 금지. URL만 주어졌다고 파괴적 외부 부작용을 허가한 것으로 보지 않음. | `DESIGN.md` §9.3 자격 증명 분리 및 `IMPLEMENTER-GUIDE.md` §3.5 준수. |
| **2. 환경 준비 (`localhost.md`)** | 호스트 `curl` 성공만으로 준비 완료를 가정하지 않고 **실제 대상 브라우저 내부에서** 페이지·에셋·API·WebSocket(HMR)·인증을 확인. `localhost` vs `127.0.0.1` vs `10.0.2.2` origin 차이 구분. `adb reverse --no-rebind`는 자기 소유 매핑만 생성·해제. | `M1 C14`(127.0.0.1 바인딩) 및 `M6 S33` 격리 loopback 서버 기동 검증에 정합. |
| **3. 실제 UI 인벤토리** | DOM + 접근성 트리 + 스크린샷을 병행해 `page/state/element ID`, 역할, 이름, 가시성, 로케이터, 화면 증거 수집. 접힌 메뉴/모달/탭/오프-뷰포트/로딩·오류 상태 포함. 잘린 스냅샷이나 cross-origin iframe을 "없음"으로 단정 금지(unverified 구분). 유한 탐색 상한 초과 시 `BLOCKED/NOT_RUN` 유지. | `M1 C13`·`M2 C20`·`M3 C22` 화면 요소 누락(미연결 버튼·감춰진 경고) 예방. |
| **4. 사용자 행동 시나리오** | 실행 **전에** `scenario_id`, `requirement_source`, `oracle_source`(SPEC/계약 vs OBSERVED/INFERRED 구분), `required_targets`, `cleanup`, `evidence` 고정. 현재 화면 출력을 정답으로 간주 금지. | "보드에 나온 값과 화면이 일치"해야 하는 `E-1`–`E-12`·`C13` 오라클 분리. |
| **5. 생성 & 실입력 실행** | `force: true` 강제 클릭, JS `el.click()`, 직접 DOM 값 주입 금지 — 실제 포인터/키보드/IME 입력만 사용. **행동 전후 관찰**로 기존 상태(이미 있던 토스트/행)와 구분. 부재 단언(`hidden`/`not.toBeVisible`)은 반드시 **기대 화면의 긍정 단언과 짝**을 맞춤(빈 화면/크래시 위 통과 방지). 리셋/정리 **전에** 결과 상태 스크린샷·trace 저장. clipping·overflow·focus·scroll·키보드 탐색 점검. | `M1 C13`("낙관적 표시 금지, 다음 스냅숏 대기")과 `M6 K31` `e2e-only` 결함(핸들러 미연결·라우트 누락) 포착에 필수. |
| **6. 3축 대조 & `check-run.mjs`** | ① 인벤토리↔시나리오 ② 시나리오×환경↔시도(`1..N` 연속, 실패 삭제/재번호 금지) ③ 기대결과↔증거 대조. runner exit 0이나 smoke 부분집합만으로 `PASS` 판정 금지. teardown/격리 해제/증거 유실 실패 시 전체 `PASS` 불가. | `IMPLEMENTER-GUIDE.md` §3.3("미실행·skip·약화 금지")의 UI E2E 실행판. |

### 1.2 `scripts/check-run.mjs` & `strict-json.mjs` 증거 게이트 명세 `[스킬 확인]`

```sh
node ~/.gemini/antigravity-cli/skills/web-qa/scripts/check-run.mjs PLAN.json RESULT.json EVIDENCE_ROOT
```

- **종료 코드**: `0` = 기록/증거 게이트 통과, `1` = 미완료 또는 비통과(`FAIL`/`FLAKY`/`SKIPPED`/`BLOCKED`/`NOT_RUN`/`QUARANTINED` 등), `2` = 입력 JSON/계약/인자 오류(`gate: "ERROR"`).
- **방어하는 거짓 통과 경로**:
  1. `strict-json.mjs`의 `hasDuplicateKeys`: 일반 `JSON.parse`가 동일 키 중복 시 마지막 값(`FAIL` → `PASS` 덮어쓰기)만 남기는 취약점을 콜론 수 대조로 차단(`ERROR`, exit 2).
  2. `runId`·`buildId` 일치 검증 + `plan.required` 비어 있지 않음 + 모든 필수 `(scenarioId, targetId)` 조합 존재.
  3. `attempt`는 `1`부터 연속 정수(`1..N`)여야 하며, **이전 시도가 `FAIL`이고 재시도가 `PASS`여도 `attempts`에 비-PASS가 하나라도 있으면 게이트는 `FAIL`**(불안정 테스트 세탁 방지, `DESIGN.md` §8.3 `flaky` 분리 원칙과 일치).
  4. `PASS` 시도는 반드시 1개 이상의 `evidence`를 포함하며, 상대 경로가 `realpath` 기준 `EVIDENCE_ROOT` 내부에 있고, 비어 있지 않은 일반 파일이며, 소문자 64자리 SHA-256 다이제스트가 실제 바이트와 일치해야 함.
- **한계(`cli-verification.md` 명시)**: `check-run.mjs`는 **기록과 파일 바이트 무결성**만 검사할 뿐, 어설션의 참/거짓이나 cleanup 성공 여부까지 증명하지 않는다. 따라서 아래 **음성 대조(Negative Controls)** 및 **Step 6 정리 대조**와 반드시 함께 사용한다.

### 1.3 마일스톤·패키지별 `web-qa` 적용 매핑

| 패키지 | 검증 대상 UI / 흐름 | `web-qa` 적용 절차 및 필수 체크 |
|---|---|---|
| **M1 `C9` / `C13`** | 카드 목록, run 패널, INBOX, 제어 버튼(시작·취소·일시정지·재개·승인·결정·spec·PR·reconcile·claim·gc), `cleanup.pending`, 저장소 `hold`(일시정지 기본·취소 2차 확인), 프로젝트 추가·`kit` 판 차이 표시, 상태 뿌리 읽기 전용 경로 | ① `127.0.0.1` 서버 바인딩(`C14`) 준비 확인(`localhost.md`) ② 실제 UI 요소 전수 인벤토리 및 overflow/포커스/모달 닫힘 확인 ③ `pnpm e2e`(`시작→취소→CANCELLED`, `일시정지→재개`, `저장소 보류→해제`)를 **낙관적 UI 없이 `af status --board` 스냅숏 반영 기준**으로 검증 ④ `abort` 시 INBOX `run_failed` 미생성 부재 검사는 반드시 `CANCELLED` 카드 배지 긍정 확인과 짝지음 ⑤ `check-run.mjs`로 trace/스크린샷 해시 검증. |
| **M2 `C20`** | PM 대화창, 프리셋 선택(`K27`), `QUEUED`/`MERGED` 상태, INBOX `conflict`, `merge` 버튼(`--expect <sha>`), 동시 실행 상한(`capacity`) 표시 | ① PM 대화·프리셋 드롭다운·병합 버튼의 실입력 동작 및 `af status --all --board` 반영 확인 ② **음성 대조**: `ledger` 출처 턴에서 PM 시작 차단, `sha_mismatch` 시 병합 실패 UI 노출(거짓 성공 금지) ③ 다중 해상도/스크롤에서 INBOX·대화창 clipping 없음 확인. |
| **M3 `C22`** | 3단 트리(`Orchestrator → 프로젝트·PM → 카드`), 프로젝트별 INBOX 배지, `hold-global` 버튼(일시정지 기본·취소 재확인 모달), 미등록 저장소 살아 있는 범위 알림 | ① `pnpm e2e` `"전체 일시정지 → 해제"`·`"프로젝트 둘의 배지"` 실행 시 3단 트리 전 계층이 실제 DOM/접근성 트리에서 조작 가능하고 배지 숫자가 `af status --all --board`와 일치함을 확인 ② 한 저장소 lock 정체 시에도 다른 프로젝트 UI 상태 갱신이 막히지 않는지 확인. |
| **M5 `C27`** | 설치본 적합성(시험용 번들 `E-8`–`E-12`, 배포용 번들 훅 없는 수락 1–5) | ① 깨끗한 사용자 계정·격리 프로필에서 첫 실행 후 `127.0.0.1` UI 탐색(개인 브라우저 프로필/키체인 미접근) ② 스크린샷·trace·로그에 서명 인증서·자격 증명(`C26` K5)이 노출되지 않도록 최소 수집·마스킹 ③ 번들별 `buildId`를 구분해 `check-run.mjs` 증거 보관. |
| **M6 `P-web`** | `tests/fixtures/profiles/web/` 및 실제 웹 프로젝트의 `npx playwright test` (`mode: observe` → 사람 승격 `enforce`) | ① `good`/`broken`/`e2e-only` 3커밋에 대해 `web-qa` 음성 대조 규율 적용: `e2e-only` 커밋(단위 시험 통과, 버튼 핸들러/라우트 누락)에서 **의도한 비즈니스 어설션 실패**로 `FAIL`이 나는지 확인(셀렉터 타임아웃이 아님) ② Playwright 결과·trace/스크린샷을 `web-qa/{plan,result}.json`으로 내보내고 `check-run.mjs` 게이트가 `FAIL`을 놓치지 않는지 검증. |

---

## 2. `app-qa` 아키텍처·불변식과 AgentFlow Desk 적용

### 2.1 `app-qa` 핵심 설계 요약 `[스킬 확인]`

`app-qa`는 **단일 선언 DSL(`apps/<id>.yaml` + `tests/**/*.e2e.yaml`)** 로 Android/iOS 앱과 웹사이트(`desktop-chrome`, `desktop-safari`, `android`, `ios`)를 검증하는 자동화 플랫폼이며, AgentFlow Desk에 직접 이식할 가치가 큰 다섯 가지 불변식을 갖추고 있다(`skills/architecture/SKILL.md`, `references/design.md`).

1. **엄격한 Fail-Closed 판정 대수 (`ERROR > FAIL > INCONCLUSIVE > PASS`)**:
   - 결정적 검사 또는 보정된 Jev 게이트만이 `PASS`를 낸다.
   - 누락·스키마 오류·미보정(`uncalibrated`, `commit_check_unavailable`)·전송 타임아웃/불확실(`uncertain` — 재시도 금지)·무변화(`no_effect`)·잘린 관찰(`observation_truncated`)은 **절대 `PASS`로 완화하지 않고 `ERROR` 또는 `INCONCLUSIVE`** 로 남긴다.
   - `src/report/webqa.ts` (`writeWebQa`)는 웹 대상 실행 완료 시 원자적으로 `<run>/web-qa/{plan,result}.json`을 출력하며, `INCONCLUSIVE → FAIL`, `ERROR → BLOCKED`로 보수 매핑해 `web-qa/scripts/check-run.mjs`가 거짓 통과를 내지 못하게 막는다.
2. **행동 전후 Freshness & Real-Input 규율**:
   - 행동 직전 `observe → normalize(터치 가능 노드만 가림 후보, 반복 행 비병합) → risk policy → freshness(재관찰 + refind + hit-test: WDA hittable / elementFromPoint)` → 저널 `fsync` → 실제 W3C 포인터/키 입력 → `settle(변화 → 연속 안정)` → `health`(blank_screen / crash / RedBox / LogBox / page_load_error) 순서를 강제한다.
3. **보정된 Jev 게이트 경계 (`jev-1.13.0`)**:
   - LLM/Jev는 좁은 typed 판단(`Choice` / `Noul`)만 수행하며 임계값은 `calibration/<model>/<questionVersion>.json` 홀드아웃 검증 후 기록된 값만 사용한다. 모델 응답 검증 실패나 미보정 표면은 즉시 `ERROR`다.
4. **macOS 데스크톱 브라우저 오염 가드 (`display_unknown`)**:
   - `src/drivers/desktop.ts`·`src/cli/display.ts`·`src/drivers/lock.ts`: macOS 데스크톱 Chrome/Safari는 화면과 키보드/마우스 포커스를 공유하므로 실행 내 직렬 레인 + 서버 큐 `desktop:display` + 사용자 호스트 잠금(`~/Library/Application Support/app-qa/desktop-display.lock`)으로 **동시에 1개 브라우저만 실행**한다.
   - 데스크톱 브라우저를 열기 전에 `display-unknown.json` 표지를 먼저 기록하고, **열었던 모든 브라우저 세션 종료가 확인된 뒤에만** 지운다. 프로세스가 죽거나 종료 확인이 실패하면 모든 체크아웃의 데스크톱 작업(테스트/스모크/캡처/inspect)이 **`ERROR` (`display_unknown` / `qaStatus: BLOCKED`)** 로 차단되며, 사람이 남은 창을 닫고 `qa setup --browsers`를 실행하기 전까지 재개되지 않는다.
   - Safari 26 실측 대응: 매 입력 전 `document.hasFocus()` 확인 및 `raiseWindow()` 선행, 스크롤마다 고유 `wheel-<n>` 입력원 ID 생성.
5. **증거 정제 단일 경계**:
   - 모든 journal/event/SSE/source/elements/log 기록이 단일 sanitizer를 거쳐 `secure-input`, `${ENV}`, `redact`, URL 민감 쿼리 값을 마스킹하고(디렉터리 `0700`, 파일 `0600`), 스텝 라벨에 입력 원문을 남기지 않는다.

### 2.2 M6 (`K30` / `K31` / `P-*`) 및 M5/M6 실제 제품 QA 매핑

`M6.md` §2·§3(`S33`–`S36`)에 따르면 AgentFlow Desk의 `af verify` 게이트는 **네트워크가 차단된(`network: none`) Linux Landlock 격리** 안에서 실행되므로 KVM/그래픽이 필요한 에뮬레이터·시뮬레이터는 돌지 않는다(`K31`은 웹=Playwright, 백엔드=`e2eTest`, Android=Robolectric `screenTest`, RN=RNTL `test:screens`). 따라서 `app-qa`의 요소는 **격리 내부(`af verify` J부류)** 와 **격리 외부(호스트/macOS 실기기·실제품 QA)** 로 엄격히 분리해 적용한다.

| 적용 위치 | 채택하는 `app-qa` 패턴 / 도구 | 금지·경계 사항 |
|---|---|---|
| **M6 `K30` (관찰 모드 게이트)** | • `app-qa`의 fail-closed 결과 구분(`PASS` / `FAIL` / `ERROR` / `INCONCLUSIVE`·`NOT_RUN` 보수적 보존)을 `af verify` 관찰 영수증 및 `observed[]` 요약 해석에 반영(시간 초과·영수증 없음이 `PASS`로 둔갑하지 않으며, K30 규칙대로 스택 판정만 차단하지 않고 `observed[].outcome`에 그대로 노출).<br>• 분리 checkout 실행 + `test_paths`/`test_config_paths`(`#149`) 보호로 관찰 게이트가 필수 checkout 트리를 더럽히거나 시나리오를 약화하지 못하게 함. | • `af verify` 내부에 `app-qa`의 Jev API 호출을 넣지 않는다(`network: none`, 결정적 J부류 유지).<br>• `mode: observe` → `enforce` 승격은 오직 사람 커밋(`M6.md` §4 c). |
| **M6 `K31` & `P-web`** | • `web` fixture 및 실제 웹 프로젝트 Playwright 실행 시 **실입력 기반 시나리오, `observation_truncated` 비단언 원칙, `web-qa/{plan,result}.json` 형식 + `check-run.mjs` 무결성 검증** 패턴을 적용해 "단위 시험은 통과하지만 화면/라우트가 깨진 `e2e-only` 커밋"을 확실히 잡음.<br>• `P-android`(`screenTest` Robolectric)·`P-rn`(`test:screens` RNTL)에서도 가림/미렌더/빈 화면/RedBox·오류 상태를 결정적 어설션으로 점검. | • `K31` fixture와 `P-*` `af verify` 게이트는 전부 **단일 결정적 CLI 명령**(`npx playwright test`, `./gradlew screenTest`, `npm run test:screens`)으로 유지한다(`M6.md` §1). |
| **M5/M6 실제 제품 QA & M7 실기기 검증 (호스트 외부)** | • 사람이 고른 실제 웹/모바일 제품(`M6.md` §5 보고)에서 **macOS Chrome·Safari, Android 에뮬레이터(Chrome/네이티브), iOS 시뮬레이터(Safari/네이티브)** 까지 검증해야 할 때(또는 M7 기기 VM 도입 시), `app-qa`를 **호스트/QA 실행 하네스**로 사용해 `apps/<id>.yaml` + `tests/**/*.e2e.yaml` 시나리오를 실행하고 `<run>/web-qa/{plan,result}.json`을 `web-qa/scripts/check-run.mjs`와 연동한다.<br>• macOS에서 데스크톱 브라우저(특히 AgentFlow Desk 웹 UI 또는 `P-web` 실브라우저 확인) E2E를 돌릴 때는 `app-qa`의 **`display_unknown` + `desktop-display.lock` 직렬화** 규율을 채택해 이전 실행의 비정상 종료로 남은 브라우저 창이 다음 테스트 결과를 오염시키지 않게 막는다. | • `app-qa` 실행 결과·`.qa/` 디렉터리를 AgentFlow Desk의 카드/run 상태 코어로 쓰지 않는다(`IMPLEMENTER-GUIDE.md` §3.1).<br>• `app-qa`의 `qa plan` / Jev 기능은 **유료 모델 호출 금지 시험 규칙(`IMPLEMENTER-GUIDE.md` §3.10)** 에 따라 자동 CI·결함 주입 행렬에 넣지 않고 사람/수동 QA 단계 또는 replay 픽스처 시험에만 사용한다. |

---

## 3. 비고정·금지 사항 체크리스트 (구현자·리뷰어용)

- [ ] **단일 상태 코어 유지 (`IMPLEMENTER-GUIDE.md` §3.1)**: `web-qa`의 `PLAN.json`/`RESULT.json`이나 `app-qa`의 `.qa/runs/*/summary.json`을 읽어 포크 DB나 카드 상태를 갱신하는 코드를 만들지 않는다. 화면 상태는 오직 `af status --all --board`에서 온다.
- [ ] **J부류 게이트 결정성 유지 (`IMPLEMENTER-GUIDE.md` §3.14, `DESIGN.md` §3.6)**: `M6`의 `verify` 프로필(`P-web`, `P-backend`, `P-android`, `P-rn`) 게이트는 `network: none` 환경에서 결정적으로 재현 가능한 시험·린트·빌드·Playwright/Robolectric/RNTL 명령만 사용한다. 비결정적 LLM/Jev 판정을 J부류 게이트에 편입하지 않는다.
- [ ] **자격 증명 분리 유지 (`DESIGN.md` §9.3, `web-qa` §1)**: E2E 실행 시 사용자의 개인 Chrome/Safari 프로필, `~/.claude*`, `~/.codex*`, `auth.json`, 키체인 서명 키를 절대 연결하지 않으며, 스크린샷·trace·`elements.json` 저장 시 민감 입력/토큰을 마스킹한다.
- [ ] **스킬 충돌 방지**: `~/.gemini/antigravity-cli/skills/web-qa`만 전역 심볼릭 링크로 유지하고, `app-qa/skills/architecture`는 프로젝트 로컬 전용으로 둔다.

---

## 4. 참고 자료 및 1차 출처

- **`web-qa-skill` (`/Users/namdoo/Developer/Aiproject/web_qa_skill/skills/web-qa/`)**:
  - `SKILL.md` (6단계 E2E 절차, 실행 계약, 결과 분류 `PASS/FAIL/FLAKY/SKIPPED/BLOCKED/NOT_RUN`)
  - `scripts/check-run.mjs`, `scripts/strict-json.mjs` (`check-run v1` 기록·SHA-256·중복 키 거부 게이트)
  - `references/cli-verification.md` (입력 소유권·음성 대조 절차), `references/localhost.md` (`adb reverse`·origin 격리), `references/mobile-and-browsers.md` (엔진/브랜드/OS 구분, 뷰포트·모바일 키보드·안전 영역)
- **`app-qa` (`/Users/namdoo/Developer/Aiproject/app-qa/`)**:
  - `README.md`, `apps/web-demo.yaml`, `bin/qa.ts`
  - `skills/architecture/SKILL.md`, `skills/architecture/references/design.md` (모듈 경계, fail-closed 불변식, Jev 보정 게이트, macOS 데스크톱 드라이버)
  - `src/report/webqa.ts` (`writeWebQa`: `INCONCLUSIVE → FAIL`, `ERROR → BLOCKED`, `web-qa/{plan,result}.json`)
  - `src/drivers/desktop.ts`, `src/cli/display.ts` (`display_unknown` 가드, Safari 포커스 선행 raising 및 고유 wheel source)
- **`agentflow-desk` 설계 문서**:
  - `design/SPEC/IMPLEMENTER-GUIDE.md` (§1, §3.1, §3.3, §3.10, §3.14)
  - `design/SPEC/CONTRACTS.md` (§22 게이트의 관찰 모드)
  - `design/SPEC/M1.md` (`C9`, `C13`, `C14`, `E-1`–`E-12`), `M2.md` (`C20`), `M3.md` (`C22`), `M5.md` (`C27`), `M6.md` (`K30`, `K31`, `P-web`, `P-backend`, `P-android`, `P-rn`, `#149`)
