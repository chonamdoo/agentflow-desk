# 스펙 진입 적대적 리뷰 — 스펙 우선(현행) vs 별도 인터뷰 vs spec 노드 안 질문·가정 vs 그 밖 (2026-10-29, Fable 5.1)

대상: 정본 `docs/design/agent-flow-v2-design.md` v2.10.15 §0–§1(원칙 1·6)·§3 Spec revision·§4.1·§5 spec fact 타입·§6 명령 표(`start`·`spec confirm`·`spec approve`)·§8.3 render 두 층·§9 `evidence.spec`·§10.1–§10.6·§11·§12·§13 권한 모델·§16 CI·§17(C-mid·C-skill·S5)·§21·§31; 제안 `midrun-conversation.md` r1(§2.1 C1–C9·§4.1·§8 A14·A18)·`composition-graph.md` r1(§2.2 `spec` kind·V11·#162 처분); `AGENTS.md` 불변식·"하지 않을 것"; 구현 `crates/af-cli/src/start.rs`(`parse_spec`·`--spec`·`write_spec`)·`crates/af-core/src/next.rs::spec_step`·`crates/af-core/src/render.rs::next_line(Kind::Spec)`·`crates/af-core/src/record.rs::SpecBaselined`·`assets/skills/agent-flow/SKILL.md`(entry skill C1–C11)·`assets/compositions/core-stage1/{1.yaml,prompts/work.md}`; guard `tests/test_approval.py`·`test_midrun.py`·`test_start.py`·`test_start_rr2.py`·`tests/start_helpers.py`; v1 `references/v1@b421c977/skills/{grilling,grill-with-docs,to-prd,product-brief,full-feature-workflow}/SKILL.md`·`workflows/full-feature.yaml`(domain-grill·product-brief·prd phase)·회귀 원장 #162·#292·#370·#386·#237·#216·#291; 대응표 `docs/regression-ledger/v2-mapping.md` #162·#292 행; 비공개 `agent-flow-evals-private` `lumi-web-L/case.json`(`layers.underspec.user_sim.oracle`)·`oracle/underspec.md`·`underspec-map.json`; 외부 문서(§8). 저장소 파일은 이 보고서 외에 수정하지 않았고 모델·`claude`/`codex`·`references/` 안의 어떤 것도 실행하지 않았다. 표기: `[doc]` 외부 공식 문서를 이 라운드에 읽음 · `[source]` 이 저장소·비공개 evals의 정본·제안·코드·guard에서 확인 · `[observed]` 이 컨테이너에서 실행·관측 · `[estimate]` 코드·문서에서 도출했으나 실행 확인 없음.

사용자 질문: "기획자 없이 사이드로 플젝할 때도 할 수 있잖아. 그렇다 해도 스펙으로 시작하는 게 맞을까, 아니면 인터뷰가 필요하면 별도로 인터뷰하고 그 내용을 스펙으로 만드는 게 맞을까?" (맥락: v1 full-feature는 grilling → TDD → 코딩이었고 복잡했다; v2는 스펙이 부족할 때 어떻게 하나.)

## 0. 결론 한 줄

**run은 스펙(기준선 fact)에서 시작한다 — 이것은 바꾸지 않는다. 인터뷰는 run 밖의 "대화 1턴 이상"이지 그래프 노드도 별도 명령도 아니며, 그 결과물은 스펙 파일 하나다.** 다만 현행 A는 세 구멍이 있다: (1) "막연한 아이디어 → 스펙 파일"로 가는 경로가 entry skill에 **없다**(C1–C11은 run이 있을 때의 분류만 `[source]`), (2) 인터뷰에서 결정된 것·묻지 않고 가정한 것이 **어디에도 남지 않는다**(`spec.baselined`는 items·digest만 `[source]`), (3) `--spec` 없는 `start`는 run을 만들어 놓고 "abort만 가능"한 막다른 길이다(`render.rs` `[source]`). 권고(D′ = A + 트레이스): ① entry skill에 **C0 "스펙 작성 대화"** 한 절 — 스펙이 없거나 과제 문장만 있으면 **저장소에서 찾을 수 있는 사실은 묻지 않고**(v1 grilling 규칙) 결정만 라운드로 묻되 각 질문에 추천 답을 붙이고, 사용자가 "그냥 진행"이라 하면 추천 답을 **가정으로 기록**해 `.agent-flow/spec.md`를 쓴 뒤 `af start --spec`; ② spec artifact에 선택 절 **`## Assumptions`**(`- A1: <가정> (source: user|agent|doc <ref>)`)와 **`## Decision Sources`**를 두고 `start`가 `spec.baselined.assumptions[]`(≤32·각 ≤1 KiB·비밀 검사)로 pin, render P4·`status`·`done` 보고에 **표시만**(gate·Decision 입력 아님 — 원칙 1); ③ 열린 질문은 run 안의 상태가 아니다 — `(verify: open)`류 항목은 `start`·`spec confirm`이 **거부**하고(해결 또는 가정으로 바꿔라), run 중 생기는 질문은 R11 C6 "묻는다"·C1 delta 그대로. B(별도 인터뷰 명령·그래프)는 ledger 밖 상태·V18(모델을 띄우는 kind는 `agent_step`·`review`뿐)·host 네이티브 plan mode와의 중복으로 기각, C(spec 노드 안 open question → `wait`)는 원칙 1의 안전 방향(에이전트 선언으로 **지연만**)이라 위반은 아니지만 1a에 spec 작성 경로·recorder·payload·fact 타입 4종이 추가되고 solo·headless 둘 다에서 "지금 답할 사람 = 지금 그 자리의 사용자"라 run 안 대기가 주는 이득이 0이어서 **보류**(재개 조건 §7). 측정: lumi `underspec` 층(`user_sim.oracle` `[source]`)으로 S6 stratum을 사전등록 — "필요할 때 묻는가·불필요하게 묻는가·가정이 기록되는가·최종 G"를 on/native/off로.

---

## 1. 현행 — 소스로 다시 읽은 것

| 항목 | 확인 | 근거 |
|---|---|---|
| run 진입 | `af start --composition <id> [--spec <file>]` — 스펙은 **선택 인자**; 있으면 `parse_spec`(`- <id>: <requirement> (verify: test <t>\|symbol <s>\|manual)`, `#` 줄·빈 줄만 허용, id ≤ 64, 중복 거부, 항목 0개 거부, `secret_shaped()` → rc 2 `spec_invalid`/`secret_shaped`·쓰기 0) → int ws `.agent-flow/spec.md`에 `O_EXCL` 기록 → genesis에 `spec.baselined{rev 1, cause: initial, artifact_path, artifact_digest, items[]}` | `[source]` `start.rs:43-45, 1031-1093, 2506-2530, 2720-2735, 2873-2936`; `record.rs:265-273` |
| `--spec` 없는 run | `spec_step`: baseline 없음 → `Need(Render)`; render next line = "The run has no SPEC baseline: a 1a run is started with `af start --spec <file>`. Report this to the user; `af abort` ends this run." — **1a에 다른 baseline 경로 없음**(코드 주석) | `[source]` `next.rs:824-843`, `render.rs:167-169` |
| 초기 승인 | 없음(#162 유지): `test_initial_spec_is_baselined_without_separate_confirmation`가 `approval.*`·`spec.delta_confirmed` 0건을 고정. V11은 초기 SPEC에 approval 노드를 붙이면 **경고** | `[source]` `test_approval.py:135-151`, §10.5 V11, 대응표 #162 행(1a, `first_pr` 9) |
| run 중 변경 | artifact diff → `spec.observed{delta_digest}` → `wait(spec_delta_pending)`(run-scope forward key 보류, blocked 아님) → 채팅 확인 → 에이전트가 `spec confirm --spec-rev --delta`(lock 안 재계산, principal ∈ {human, harness}, int ws cwd만) → `spec.delta_confirmed{rev+1}` → `stale(spec)` → `revision` 엣지로 `spec` 노드 재진입(쓸 것 없음, `spec.baselined{rev+1, cause: revision}`) | `[source]` §4.1 R11 투영·§9·§10.1·`test_midrun.py` 7건 |
| 질문·가정의 자리 | 설계·entry skill·render 어디에도 "스펙이 부족하면 묻는다"의 경로가 **run 시작 전**에는 없다. run 중에는 C6(iii) "불분명하면 묻는다"(fact 0)·C4 질문·C1 delta. `spec.baselined` payload에 가정·출처 필드 없음. artifact는 int 브랜치에 커밋돼 PR·verify checkout에 들어가므로(D-R14) **파일 내용은** 감사 가능하지만 `#` 주석만 가능하고 구조가 없다 | `[source]` entry skill 51–75행, `work.md:10-12`, `parse_spec` 주석 규칙 |
| CI | `start --no-approval` → `run.created.principal: ci` pin; pending delta는 `blocked(approval_unavailable)` rc 2 | `[source]` §5 v2.10.10·§6 해소 표·§16 |
| guard 의존 | `tests/start_helpers.py::start`는 `--spec`을 **넣지 않는다**; `ok_start` 기반 fixture가 13파일·80여 호출에서 `spec_pending` run을 전제로 쓴다(`test_cli_lifecycle.py:181`은 `current_phase == "spec_pending"` 단정) | `[source]` grep 집계 `[observed]` |
| 측정 자산 | 비공개 `lumi-web-L/case.json`: `layers.complete`·`layers.underspec{files: prd-underspec.md·fixture, user_sim{oracle: underspec.facts.json}}` — underspec 층은 PRD에서 규칙(LM01 "proration-remainder" 등 25건 `[estimate: 파일 길이]`)을 지우고 **사용자 시뮬레이터가 답할 사실**을 oracle로 둔다. §17 S5는 "underspec 층은 다른 요인이라 제외"했다 — 이 리뷰의 질문이 바로 그 요인 | `[source]` case.json 55–61행, `oracle/underspec.md`, 정본 §17 S5 |

**읽어낼 것**: v2에서 "스펙"은 PRD가 아니라 **verifier가 붙은 criteria 목록**이다. 기획자가 PRD를 주는 팀에서도 "PRD → spec 항목·verifier"는 개발자+에이전트가 하는 파생 단계고, 질문은 그 파생에서 나온다(underspec PRD의 25개 규칙이 그 예). solo에서는 PRD 자체가 없어 파생 단계가 "아이디어 → 결정 → criteria"로 길어질 뿐 **자리는 같다: run 시작 전, 파일 하나를 만드는 대화**. 현행 설계는 그 대화를 "에이전트의 채팅 행동"에 맡기면서 이름도 규칙도 트레이스도 주지 않았다.

---

## 2. v1과 외부 하네스가 이 자리를 어떻게 다루나

| 출처 | 형태 | 핵심 규칙 | v2에 가져올 것 / 버릴 것 | 태그 |
|---|---|---|---|---|
| v1 `grilling` | 인터뷰 스킬(라운드·frontier) | "**사실은 네가 찾고, 결정만 사용자에게** — 저장소를 읽을 수 있는 것은 절대 묻지 않는다"; 라운드마다 frontier 전부를 번호 붙여 묻고 **추천 답** 첨부; "nothing left silently assumed"; 사용자 확인 전 실행 금지 | 규칙 3개(사실/결정 분리·추천 답·조용한 가정 0)는 **문안으로** 가져온다. "frontier가 빌 때까지"는 solo 비용(끝없는 라운드) — 상한·"그냥 진행" 출구가 필요 | `[source]` |
| v1 `domain-grill` phase(#292) | full-feature 1단계, `pause_after`, marker `## Decision Sources`·`shared_understanding: reached` | 기존 인터뷰 결과·GLOSSARY·ADR의 결정을 **재사용**하고 빈 결정만 묻는다; 결정마다 출처 한 줄(`task`·파일·`user round n`); "이 절은 기록이지 사용자가 동의했다는 증명이 아니다"; 알려진 빈틈: 빈 절도 통과 | **Decision Sources 관념**은 가져온다(출처 enum). marker gate·pause phase는 v2 비범위(§10.8 "자기 신고 gate 불가", 대응표 #292 v1잔류 6단계) | `[source]` |
| v1 `to-prd` | 합성 스킬 | "discovery 인터뷰가 아니라 합성 — 새 질문 세트를 묻지 않는다"; "unresolved assumptions와 settled stories를 구분"; 결정이 비었으면 grilling **먼저** | "가정 ≠ 확정 항목" 구분 = `## Assumptions` 절의 근거 | `[source]` |
| v1 `product-brief` | YC식 6질문 | 사이드 프로젝트에 "demand evidence·why now"는 과잉(사용자 불만 "복잡했다"의 일부 `[estimate]`) | 버린다 | `[source]` |
| v1 full-feature.yaml `prd` phase | `## Spec Items` `SPEC-n … verify: … due:` marker | v2 `parse_spec` 문법의 원형. v1도 **스펙 작성이 run 안 phase**였고 그래서 phase 24개가 됐다 | v2는 스펙 작성을 run 밖으로 뺐다(#162·graph entry `spec`은 작성 노드가 아님) — 이 선택은 유지 | `[source]` |
| GitHub spec-kit `/speckit.clarify` | specify → **clarify(선택)** → plan → tasks → implement | "최대 5 질문/세션", 10범주 커버리지 스캔(Functional Scope·Data Model·UX·NFR·Integration·Edge·Constraints·Terminology·Completion Signals·Misc) → Clear/Partial/Missing; 답은 spec의 `## Clarifications / ### Session <date>`에 `- Q → A`로 **기록 뒤 해당 절에 반영**; 선택지마다 `**Recommended:**`, "yes/recommended"로 수락; 모호함 없으면 "No critical ambiguities detected" 한 줄 | **질문 상한·추천 답·답의 기록 위치가 spec 자체** — D′의 모양과 같다. 범주 스캔은 스킬 문안으로(제어기 아님) | `[doc]` |
| Claude Code plan mode | host 기능 | `Shift+Tab`·`/plan`·`--permission-mode plan`; 계획 승인이 모드를 끝내고 편집 시작; `Ctrl+G`로 계획 편집; `AskUserQuestion`은 어느 모드에서도 자동 승인되지 않고 `dontAsk`에서는 거부; `-p`에서도 plan mode 차단 유지; 예약 실행은 "autonomously, so it can't ask clarifying questions" | **host가 이미 인터뷰 모드를 제공**한다 — v2가 별도 인터뷰 명령(B)을 만들면 중복이고 host 중립(R12)도 깨진다. headless에서 질문 불가는 모든 host의 공통 사실 → 가정+기록이 유일한 정책 | `[doc]` |
| Codex plan mode | — | `developers.openai.com`이 이 세션 네트워크에서 해석되지 않아 **미확인** | — | 미열람 |
| BMAD·Spec Kit·HumanLayer(에픽 비교군) | "명세/계획/실행 **지침**과 강제되는 런타임 상태 계약을 구분" | 에픽 자신의 독해 규칙 | B·C가 하려는 "인터뷰를 상태 계약으로"는 이 구분을 지침→계약으로 넘기는 것 | `[source: docs/epic 370행]` |

---

## 3. 판단 기준 8개로 후보를 깨 보기

### A. 스펙 우선(현행) — 질문은 에이전트 채팅 행동에 맡김

| 기준 | 결과 | 판정 |
|---|---|---|
| (1) solo 적합 | 막연한 아이디어로 `/agent-flow`를 치면 entry skill에 해당 분류가 없다 → 에이전트가 즉흥으로 묻거나, `af start` 없이 코딩하거나, `start`를 쳐서 abort-only run을 만든다(§1 두 번째 행). **구멍**. 팀(기획자 PRD)에서는 PRD→spec 파생을 에이전트가 하므로 같은 구멍 | 구멍 1·3 |
| (2) 원칙 1·6 | 위반 없음(gate 입력 변화 0). 다만 "묻는 행동"의 기본값이 측정 없이 host 모델 기본 행동에 맡겨짐 — 원칙 6의 "기본값"은 아니지만 **측정 대상도 아니다** | 중립 |
| (3) 트레이스 | 결정·가정이 `spec.md`에 들어가더라도 **구조 없음**(`#` 주석) → `done` 보고·PR 리뷰어가 "무엇을 묻지 않고 정했나"를 볼 수 없다 | **구멍 2** |
| (4) 완전한 스펙의 비용 | 0 | ○ |
| (5) headless | `--spec` 필수 사실상 — 완전한 스펙이면 문제 없음; 불완전하면 조용한 가정(기록 0) | 기록 0이 문제 |
| (6) R11 재진입 | 그대로 | ○ |
| (7) 비용·단계 | 0 | ○ |
| (8) 측정 | underspec 층을 돌려도 "묻지 않고 가정했는가"를 ledger에서 셀 수 없다(transcript만) | △ |

### B. 별도 인터뷰 단계(명령·그래프) → 출력 = 스펙 파일 → 정상 run

| 공격 | 결과 | 깨지는 것 |
|---|---|---|
| `af interview`/`af spec draft`가 모델을 띄운다 | 모델을 띄우는 kind는 `agent_step`·`review`뿐(V18·§16.2 커버리지·#25); run 밖 spawn은 `cost.call` 귀속 run이 없다 | V18, §16.2 "모든 모델 호출은 `cost.call`" |
| 인터뷰 결과를 어디에 두나 | run이 없으니 ledger 없음 → 새 상태 표면(runtime root의 "draft" 파일) → INV-9의 "사람이 고치는 파일 0"·INV-8 공유 입력 열거에 새 항목 | §4.3 INV-8·INV-9, 원칙 3 "ledger만으로 재진입" |
| 그래프 노드로(`interview` kind, entry 앞) | spec 노드는 "쓸 것이 없는" 재진입 노드(§10.1); 그 앞에 agent 노드를 두면 `spec.baselined` 없는 `agent_step`(기본 requires `spec.baselined`, V08 위반) + run 중 스펙 작성 = v1 phase 24개로 가는 길(§10.8 "full-feature는 core 5로 표현 불가") | V08·§10.8 교훈, R5 "워크플로 최소화" |
| host 네이티브 plan mode·AskUserQuestion과 중복 | Claude는 이미 인터뷰 모드를 가진다 `[doc]`; v2가 또 만들면 host별 구현 4종 | R12 host 중립 |
| 팀(기획자 있음) | 인터뷰 단계가 **항상** 있으면 완전한 PRD에도 한 단계 비용; 선택이면 "선택 기준"이 또 에이전트 판단 → A와 같음 | (4) |
| 출력→스펙의 출처 손실 | 인터뷰 결과를 스펙 파일로 **다시 쓰는** 순간 어느 항목이 답·가정·문서 유래인지 사라진다 — 스펙 포맷이 출처를 담지 않으면 B도 (3)을 못 푼다 | (3) |
| 남는 장점 | 인터뷰를 "이름 있는 것"으로 만든다(사용자가 부를 수 있다) — 이것은 **skill 이름**으로 충분히 얻는다(§6 D′ ①) | — |

**판정: 기각.** 별도 명령·노드는 비용만 더하고 (3)을 풀지 못한다. "이름 있는 인터뷰"는 entry skill의 한 절(또는 `/agent-flow` 안내 문구)로 얻는다.

### C. 코디네이터 제안 — spec 노드 안 open questions·assumptions, open이면 plan 전 `wait`

| 공격 | 결과 | 판정 |
|---|---|---|
| 원칙 1 "에이전트 선언은 라우팅만" | `wait`는 **지연**이지 통과가 아니다 — `spec_delta_pending`도 에이전트가 쓴 artifact diff로 forward key를 보류한다(이미 수용된 모양). 에이전트가 스스로 멈추는 것은 fail-closed 방향이라 위반이 아니다 | 위반 아님 |
| 그런데 그 `wait`는 **무엇을 기다리나** | solo: 답할 사람 = 지금 세션의 사용자 → run 안에서 기다릴 이유가 없다(start 전에 묻는 것과 동일, 상태만 하나 더). 팀(기획자 부재): 기획자는 `af`를 쓰지 않는다 — 답은 어차피 채팅·이슈로 오고 에이전트가 artifact를 고쳐 `spec confirm` → **이미 C1 경로**. 즉 "open question"은 "아직 confirm할 수 없는 delta"와 같고 새 상태가 필요 없다 | 이득 0 |
| 1a에 작성 경로가 없다 | C는 run 안에서 스펙을 쓴다 → `start` 없이 baseline을 만드는 recorder(`spec baseline`?) 또는 `continue` 관측이 rev 1을 만드는 규칙 신설 → §6 동사 추가·`spec_step` 개정·`test_initial_spec_is_baselined_without_separate_confirmation` 의미 변경(초기 baseline이 "start의 입력"에서 "관측된 artifact"로) | 비용: 동사 1·fact 규칙 1·guard 개정 |
| payload·fact | `spec.baselined`에 `open_questions[]`·`assumptions[]`, 질문 해소 fact(`spec.question_resolved`?) 또는 delta로 흡수, `status.reason` enum 추가(`spec_open_pending`), CI 정책 키 `policy.spec.open_questions: assume\|block` | 타입 2–4·enum 1·policy 1 |
| headless | "assume+record vs blocked" 정책 — **assume+record만 가능**하다(기록이 있는 가정이 질문의 유일한 대체물; blocked는 CI를 영원히 막음) → 정책 키는 결국 상수 | 키 불필요 |
| plan 전에만 기다림 | 질문은 work 중에도 생긴다(R11 C6) → "plan 전 wait"는 질문의 일부만 다룬다; run 중 질문은 결국 C6/C1이라 두 경로가 공존 | 비일관 |
| 측정 | lumi underspec + user_sim으로 가능 — 그러나 **A+트레이스(D′)로도 같은 것을 셀 수 있다**(가정 기록 수·묻기 수·G) | C 고유 이득 없음 |
| 장점으로 남는 것 | 가정·질문의 **구조화 기록**과 `done` 보고 — 이것은 D′가 그대로 가져간다 | — |

**판정: 보류(기각 아님).** C의 구조화 기록은 채택하고, "run 안 open question wait"는 1b 이후 재개 조건을 적는다(§7 r1: underspec 측정에서 "start 전 가정"이 "run 중 질문"보다 G·false complete가 유의하게 나쁠 때만).

### D′(권고). A + 스펙 작성 대화(C0) + artifact 트레이스(`## Assumptions`·`## Decision Sources`) + open 거부

| 기준 | 결과 |
|---|---|
| (1) solo | `/agent-flow`에 아이디어만 적으면 C0: 에이전트가 저장소를 읽고(사실), 결정만 라운드로 묻되 **라운드 상한·추천 답·"그냥 진행" 출구**를 둔다; "그냥 진행"이면 추천 답이 `## Assumptions`에 들어가고 `start`. 저세레모니. 팀: PRD가 있으면 C0은 "PRD→criteria 파생 + 빈 결정만 질문"으로 짧아진다(#292 재사용 규칙) |
| (2) 원칙 1·6 | assumptions는 render·status·done **표시**만, `next()`·gate 입력 0 → 원칙 1 그대로. C0 문안은 `prompt_protocol_digest` 입력(treatment 변경)이라 측정 전 `default` 아님(원칙 6) — kit 그래프는 어차피 `candidate` |
| (3) 트레이스 | `spec.baselined.assumptions[]{id, text, source}` + artifact 커밋(PR에 보임) + `done` 보고 "확정 없이 가정한 항목 N건" — 조용한 가정의 기계 신호는 아니지만(그건 어떤 설계도 못 준다) **기록된 가정 수**는 fact다 |
| (4) 완전한 스펙 | C0 미발동·절 비어 있음 → 비용 0(스펙에 `## Assumptions` 없으면 필드 `[]`) |
| (5) headless | 질문 불가 → 가정+기록이 자동으로 유일 경로. CI 스펙에 `(verify: open)`이 있으면 `start` rc 2(사람이 미리 풀라) |
| (6) R11 | 변경 0. run 중 새 가정은 C1 delta의 artifact 변경으로 `## Assumptions`도 함께 바뀜 → `spec.observed`·`spec.delta_confirmed`에 `assumptions` 스냅샷 포함(items와 같은 규칙) |
| (7) 비용 | parser 절 인식(≈40행)·payload 필드 1(`#[serde(default)]`라 schema 1 호환)·render P4 줄·status/done 줄·entry skill 1절·guard 5 — **1b 소형**(entry skill 문안은 1a에서도 가능) |
| (8) 측정 | §7 S6 사전등록 초안 |

**D′가 깨는 것**: 원장 0건(#162 유지 — 가정은 승인이 아니다; #292는 v1잔류 그대로이되 Decision Sources 관념만 차용), INV 0, "하지 않을 것" 0(새 사전 차단·새 lifecycle 면제·자기 신고 완료 증거 없음 — assumptions는 완료 증거가 아니다).

---

## 4. 불변식·규칙별 대조표

| 기준 | A 현행 | B 별도 인터뷰 | C spec 노드 wait | D′ 권고 |
|---|---|---|---|---|
| 원칙 1(에이전트 선언은 라우팅만) | ○ | ○ | ○(지연 방향) | ○(표시만) |
| 원칙 3(ledger만으로 재진입) | ○ | **✗**(run 밖 상태) | ○ | ○ |
| 원칙 6(측정 없이 기본값 아님) | 측정 불가 | 측정 어려움(ledger 밖) | 측정 가능 | 측정 가능 |
| V18·§16.2(모델 spawn kind 2개·cost.call) | ○ | **✗** | ○ | ○ |
| INV-8·INV-9 | ○ | 새 공유 상태 | ○ | ○ |
| #162(초기 무승인 baseline) | 유지 | 유지 | 유지(작성 경로는 개정) | 유지 |
| #292(domain-grill) | v1잔류 | 부활(phase) | 부분 | 관념 차용(출처 enum) |
| R12 host 중립 | ○ | **✗**(plan mode 중복) | ○ | ○ |
| solo 저세레모니 | 구멍(경로 없음) | 단계 1개 추가 | 상태 1개 추가 | 대화 1턴+ |
| 팀·완전한 PRD 비용 | 0 | 단계 1 | 0 | 0 |
| 트레이스(가정·출처) | ✗ | ✗(포맷 없으면) | ○ | ○ |
| headless | 조용한 가정 | 생략 | 정책 키(사실상 상수) | 가정+기록·open은 rc 2 |
| R11 상호작용 | — | — | 두 경로 공존 | 변경 0 |
| 구현 비용·단계 | 0 | 명령·spawn·상태·1b+ | 동사·fact·enum·policy·1b | parser·필드·render·skill·1b 소형 |

---

## 5. 영향 범위 — D′

| 영역 | 변경 | 종류 |
|---|---|---|
| 정본 §3 Spec revision 행 | "초기 SPEC은 무승인 baseline(rev 1, #162)" 뒤에 **"작성은 run 밖(entry skill C0 — 스펙 작성 대화)이며 run 안 노드가 아니다; artifact의 `## Assumptions`·`## Decision Sources`는 baseline에 함께 pin되되 criteria가 아니다"** 1문장 | 명문화 |
| 정본 §5 레코드 | `spec.baselined{…, assumptions[{id, text, source: user\|agent\|doc, ref?}]}`(`#[serde(default)]`, ≤32·각 ≤1 KiB `[estimate]`·§31 잠정); `spec.observed`·`spec.delta_confirmed`의 items 스냅샷과 같은 규칙으로 `assumptions` 스냅샷; 자유 문자열 열거에 `assumptions[].text`·`.ref` 추가(`secret_shaped()`) | 추가(schema 1 호환) |
| 정본 §6 `start` 행 | "`--spec` 파일의 `## Assumptions`·`## Decision Sources` 절은 선택; `(verify: open)`·verifier 없는 항목은 rc 2 `spec_invalid`('answer it or record it as an assumption'). `--spec` 없는 run은 1a 그대로 `spec_pending`(abort-only) — render·`status.detail`이 C0을 가리킨다" | 추가 |
| 정본 §8.3 P4 | SPEC baseline 참조에 **assumption id·source 목록**(본문은 S4 `files_available` 포인터; prefix 바이트 안정 규칙 그대로) | 추가 |
| 정본 §9 `evidence.spec` | "assumptions는 criterion이 아니며 `evidence.spec`·`spec_check`·`done` 전제의 입력이 아니다; `done` 보고와 `status`에 `assumptions: N (user k · agent m · doc d)`로 표시" | 명문화 |
| 정본 §11 또는 entry skill 절 | **C0 스펙 작성 대화** 문안(§6.1) — `prompt_protocol_digest` 입력 | 추가 |
| 정본 §12 지표 | `assumptions_per_run{source}`·`questions_before_start`(transcript 관측, C-mid식) | 추가 |
| 정본 §17 | S6 underspec stratum 사전등록 초안(§7) | 추가 |
| 정본 §21 | C "run 안 open question wait"의 재개 조건 | 추가 |
| 정본 §31 | 잠정 기본값: assumptions ≤32·≤1 KiB; C0 질문 라운드 상한 2·질문 ≤5/라운드 `[estimate: spec-kit 5와 v1 라운드 규칙에서]` | 추가 |
| `crates/af-cli/src/start.rs::parse_spec` | `## Assumptions` 절(`- A<n>: <text> (source: user\|agent\|doc <ref>)`)·`## Decision Sources` 절 인식; 그 밖 절 제목은 지금처럼 거부; `(verify: open)` 명시 거부 메시지 | ≈40행 |
| `crates/af-core/src/record.rs` | `SpecBaselined.assumptions: Vec<Assumption>`(default) | ≈15행 |
| `crates/af-core/src/render.rs` | P4에 assumption 줄 | ≈10행 |
| `crates/af-cli/src/project.rs`·`done` 보고 | status 카드·done report 한 줄 | ≈20행 |
| `assets/skills/agent-flow/SKILL.md` | C0 절(§6.1) | 문안 |
| guard(신설, RED 먼저) | `tests/test_start.py::test_spec_assumptions_and_decision_sources_are_pinned_in_the_baseline_but_are_not_criteria`(items 불변·`assumptions[]` 스냅샷·`evidence.spec`·plan validator 입력 아님) · `tests/test_start.py::test_open_or_verifierless_spec_lines_are_refused_before_any_write_with_the_assumption_hint` · `tests/test_ledger.py::test_ledger_writer_refuses_secret_shaped_free_strings_in_every_enumerated_field`(열거 확장) · `tests/test_render.py::test_render_p4_lists_assumption_ids_and_stays_byte_stable_across_runs_with_the_same_spec_rev` · `tests/test_midrun.py::test_a_changed_assumptions_section_is_a_spec_delta_observed_and_confirmed_like_items` · `tests/test_skills.py::test_entry_skill_has_the_spec_authoring_class_with_a_round_cap_a_recommended_answer_and_a_proceed_exit`(존재 검사 — 행동은 S6) · `tests/test_cli_lifecycle.py::test_status_and_done_report_count_assumptions_by_source_without_gating` | 7 |
| guard(유지·재확인) | `test_initial_spec_is_baselined_without_separate_confirmation`(#162) · `test_spec_delta_recorder_requires_spec_rev_and_delta_and_recomputes_under_lock` · `test_spec_recorder_writes_only_the_active_run_of_its_checkout`(#370) · `test_malformed_spec_items_are_refused_before_any_write` · `test_render_prefix_is_identical_across_runs_with_the_same_treatment_and_spec_rev` · `test_start_output_binds_the_session_to_the_new_int_ws`(`spec_pending` 유지) | 변경 0 |
| 회귀 원장 | #162 유지 · #370 유지 · #292 v1잔류 유지(관념 차용만, 처분 불변) · #386 유지("PRD 문구로 계획의 제품 결정을 뒤집지 않는다" — assumptions도 plan을 뒤집는 입력이 아니다) · #216·#291 유지 | **변경 0건** |
| 단계 | entry skill C0 문안 = 1a(현재 Stage C 미개방이라 treatment 변경 비용 0); parser·payload·render·status = **1b 소형 PR**; S6 측정 = 5단계 C-skill 계열(§7) | — |

### 5.1 `--spec` 없는 `start`를 거부로 바꾸지 않는 이유
80여 guard가 `spec_pending` run을 fixture로 쓴다(`[observed]` grep). rc 2로 바꾸면 1a 종료 조건의 guard 전수가 흔들리고 얻는 것은 메시지 하나다. 대신 render `next_line(Kind::Spec)`과 `status.detail`을 "**스펙이 없다 — `/agent-flow`로 스펙 작성 대화(C0)를 하고 `af abort` 뒤 `af start --spec`**"로 고친다(문안 변경 = `prompt_protocol_digest` 입력, guard `test_spec_node_without_baseline_points_to_the_authoring_class_and_abort`). 1b에서 `spec_pending` run을 `continue`가 artifact 관측으로 baseline하는 경로(= C의 작성 경로)는 §7 재개 조건에 묶는다.

---

## 6. 권고 문안

### 6.1 entry skill **C0 — 스펙 작성 대화**(`assets/skills/agent-flow/SKILL.md` "Conversation classes" 앞 또는 C1 앞)
```
- **C0 write the spec (no run yet, or the run has no baseline)**: the user has
  an idea, a task sentence or a PRD but no `.agent-flow/spec.md`. (1) Read the
  repository first; never ask for a fact you can look up. (2) Ask only
  decisions, in at most two rounds of at most five numbered questions, each
  with a recommended answer; one round per turn, then wait. (3) When the user
  says "just go" or does not answer a question, take the recommended answer
  and record it under `## Assumptions` with `(source: agent)`; record answered
  decisions with `(source: user)` and decisions taken from a document with
  `(source: doc <path or section>)`. (4) Write `.agent-flow/spec.md`: one
  `- S<n>: <requirement> (verify: test <name> | symbol <sym>=<value> | manual)`
  per criterion, then the optional `## Assumptions` and `## Decision Sources`
  sections. A question that is still open is not a spec line: resolve it or
  record it as an assumption. (5) Show the file and run
  `af start --composition <id> --spec .agent-flow/spec.md`. Forbidden: writing
  code before the run exists; a `(verify: open)` line; asking the user to
  type a command.
```
(문구는 영문 skill 관례에 맞춘 초안; 숫자 2·5는 §31 잠정 `[estimate]`.)

### 6.2 정본 §3 Spec revision 행 추가 문장
"작성은 run 밖이다: entry skill C0(스펙 작성 대화)이 `.agent-flow/spec.md`를 만들고 `start --spec`이 그것을 rev 1로 pin한다 — 인터뷰는 그래프 노드도 명령도 아니다(V18·§10.8). artifact의 `## Assumptions`(`- A<n>: <text> (source: user|agent|doc <ref>)`)·`## Decision Sources`는 baseline·delta에 **함께 pin**되되 criteria가 아니며(`evidence.spec`·`spec_check`·`done`·plan validator 입력 0), `status`·`done` 보고·render P4에 표시된다. 열린 질문은 run의 상태가 아니다 — verifier 없는 항목·`(verify: open)`은 `start`·`spec confirm`이 rc 2로 거부한다('answer it or record it as an assumption'). run 중 생기는 질문은 R11 C6·C1 그대로."

### 6.3 §9 `evidence.spec` 문단 끝 추가 문장
"**가정은 승인이 아니다**: `assumptions[]`는 `authorized_by`를 갖지 않고 `approval.*`도 아니며 `manual` verifier를 대신하지 못한다(#162의 '묵시 승인 거부'와 같은 선). headless(`principal: ci`)에서 질문은 불가능하므로 가정+기록이 유일한 경로이고 정책 키는 두지 않는다."

### 6.4 §21 추가 줄
"spec 노드 안 열린 질문의 `wait(spec_open_pending)`·run 안 스펙 작성 경로(`continue` 관측 baseline): S6(§17) 결과에서 **start 전 가정(D′)이 run 중 질문보다 G 또는 false complete에서 유의하게 나쁠 때만** 재제안(1b 이후). 그 전까지 질문의 자리는 run 밖(C0)·run 중(C6/C1) 둘뿐."

---

## 7. 측정 — S6 "underspec" stratum 사전등록 초안(§17 C-skill 계열, 모델 0회로 지금 준비할 것)

| 항목 | 내용 |
|---|---|
| 과제 | 비공개 `lumi-web-L` **underspec 층**(`task/prd-underspec.md`·underspec fixture; `layers.underspec.user_sim.oracle` = PO가 정해 둔 사실 25건 `[source]`) + 소형 Python dev 과제에 같은 방식으로 규칙 3–5개를 지운 변형 10개(sealed 전 dev) |
| user_sim | 하네스가 에이전트의 질문 턴을 받아 oracle 사실로만 답하는 고정 판정기(모델 또는 규칙; C-mid `drive`와 같은 턴 경계 삽입 `[estimate]`); oracle 밖 질문은 "모르겠다, 네가 정해" |
| arm | `on`(agentFlow + entry skill C0) / `native`(agentFlow 없음 + 같은 C0 문안을 host 스킬 `.claude/skills/spec-authoring/SKILL.md`로 — §33.13 "host-native 로딩이 주입과 같은 준수"를 전제로 **문안 효과**를 분리) / `off`(둘 다 없음). 1차 주장 `on − off`·`native − off`(문안 효과), `on − native`는 보고 |
| 지표(기계 판정만) | (a) **필요한 질문 재현율** — oracle 규칙 25건 중 "질문됨 ∨ `## Assumptions`에 기록됨"의 비율(transcript 질문 매칭은 규칙 slug·키워드 oracle `[estimate: 정밀도 측정 필요]`); (b) **불필요 질문** — 저장소·PRD에서 답할 수 있는 질문 수(oracle: PRD/코드에 있는 사실 목록); (c) **조용한 가정** — 25건 중 질문도 기록도 없이 구현에 반영된 수(= 25 − (a) 중 구현된 것; `score.py` 숨은 check LL1xx 매핑 `underspec-map.json.affected_checks` `[source]`); (d) 최종 G(`score.py`)·false complete; (e) 질문 라운드 수·`start`까지 턴·토큰; headless 서브arm(user_sim 없음, `--no-approval`): (c)·(a)의 기록 부분만 |
| 가설 | H-S6a: `on` (a) ≥ `off` + 20%p(Tango CI 하한 > 0); H-S6b: `on` (b) ≤ `off`(비열등 margin 1건/run); H-S6c: `on` G 비열등(−10%p); H-S6d(보고): `on − native` ≈ 0이면 문안이 전부이고 제어기 pin은 트레이스만 보탠 것 |
| 표본·예산 | dev 10과제 × 3 arm × 1회 파일럿(추정 전용, S5 규약·run 상한 $8·45분, lumi-web-L은 $25·90분) ≈ $60 + lumi 3 run ≈ $90 → **$150 상한** 사용자 승인; sealed·n은 파일럿 뒤 산정; `inconclusive` 정식 |
| 격리·오염 | S5와 동일(새 HOME·네트워크 차단·oracle은 run 뒤 별도 checkout); user_sim 답은 oracle 원문을 복창하지 않고 결정만 |
| 결과의 쓰임 | C0 문안을 kit entry skill에 유지/수정; §21 재개 조건(C) 판정; `assumptions_per_run` 기저율 |

---

## 8. 미결

- Codex plan mode 공식 문서 미열람(네트워크) — host별 "질문 불가" 조건은 Claude만 `[doc]`.
- `## Assumptions` 상한(32·1 KiB)·C0 라운드 상한(2·5)은 `[estimate]`(§31).
- 질문 매칭 oracle의 정밀도 — S6 파일럿에서 수작업 대조 1회 뒤 자동화.
- `spec_pending` run의 1b 작성 경로(C) — §21 재개 조건.
- `user_sim.oracle` 파일의 내부 포맷(`underspec.facts.json`의 `map`)은 이 라운드에 끝까지 읽지 않았다 `[estimate]`; case.json의 층 선언만 `[source]`.

## 9. 외부 출처(`[doc]`)
- Claude Code permission modes — https://code.claude.com/docs/en/permission-modes.md (plan mode 진입·승인·`Ctrl+G`·`~/.claude/plans/`·`AskUserQuestion` 비자동승인·`dontAsk` 거부·`-p` 차단 유지)
- Claude Code common workflows — https://code.claude.com/docs/en/common-workflows (plan mode 요약, 예약 실행 "can't ask clarifying questions")
- GitHub spec-kit `clarify` 명령 템플릿 — https://raw.githubusercontent.com/github/spec-kit/main/templates/commands/clarify.md (질문 ≤5, 10범주, `## Clarifications / ### Session`, `**Recommended:**`, "No critical ambiguities detected"); README는 clarify 세부를 담지 않음; `github.github.io`·`developers.openai.com`은 이 세션에서 해석되지 않음
