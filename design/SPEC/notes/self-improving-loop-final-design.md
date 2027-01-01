---
date: 2026-11-21
consensus_participants:
  - claude-fable-5-2 (high)
  - gemini-4-neon (xhigh)
modelUsage_key: claude-fable-5-2
canonical_model: claude-fable-5-2
provider: firstParty
effort: high
cli_flags: "-p --model claude-fable-5-2 --effort high --no-session-persistence --output-format json --permission-mode plan --permission-prompts none --strict-mcp-config --tools Read,Grep,Glob"
input_tokens: 48
output_tokens: 70057
thinking_tokens: 22284
cache_read_input_tokens: 4452239
cache_creation_input_tokens: 290749
cache_creation_ephemeral_1h_tokens: 290749
cache_creation_ephemeral_5m_tokens: 0
total_cost_usd: 8.345095800000001
duration_ms: 624867
num_turns: 133
---

# AgentFlow Desk 자체 개선 루프(Self-Improving Harness Loop) 최종 합의 설계 (Fable 5.2 High × Gemini 4 Neon XHigh)

- 작성 2026-11-21. 읽기 전용 대조(`Read`·`Grep`·`Glob`)만 했다. 파일 수정, 명령 실행, 모델 호출, `gh` 호출은 0건이다. 로그인 파일은 열지 않았다.
- **표기.** `D`=`design/DESIGN.md`, `C`=`design/SPEC/CONTRACTS.md`, `G`=`design/SPEC/IMPLEMENTER-GUIDE.md`, `M0`/`M2`/`M6`=`design/SPEC/M<n>.md`, `af:`=`agentFlow/crates/`(`main`), `m0:`=`/tmp/convergence-m0/crates/`(`feat/afdesk-m0-integrated`), `v2`=`agentFlow/docs/design/agent-flow-v2-design.md`, `U:D4`=`D4-STOP-RESULT.md`, `U:A31`=`evals_d741c434.md`, `U:A32`=`evals_c03c6e24.md`, `U:CHG`=`evals_2e0d1fdb_CHANGES.md`, `U:RB`=`evals_2e0d1fdb_RUNBOOK-D4.md`, `H2:`=`/tmp/convergence-harness2/`, `F`/`N`=두 초안(`N`은 커밋 `d5cd91b3ba`의 `self-improving-loop-neon-xhigh.md`), `#25`=`/tmp/convergence-fable-result.md`, `#28`=`board_28_neon_step2.md`, `sf`/`cd`/`qa`=병렬 노트 3종.
- **근거 규칙.** 모든 판정에 사유와 직접 근거(이번에 직접 연 `file:line`)를 적는다. 직접 근거가 없는 주장은 `미확인 / 근거 없음 (추론 제외)`로 표시하고 §6에 모은다. 어떤 판정도 그 항목에 기대지 않는다.

---

## 0. 핵심 결론 및 합의 서명 요약 (Executive Consensus)

### 0.1 결론

1. **Harness²의 온라인 `4k` Propose→Probe→Compose 루프는 들이지 않는다.** 들이는 것은 규율 넷이다: 기본 하네스에서 출발, 근거 있는 교훈만 넘김, 편집 표면 화이트리스트, 판정 누출 차단.
   - 사유: run의 하네스는 `start`에서 한 번 해석·pin되고 실행 중 교체할 수 없다.
   - 직접 근거: `v2:105`; `af:af-cli/src/start.rs:371-375`, `:1733-1735`; `H2:harness2/core/ledger.py:26-33`.
2. **표면은 기존 `af skill`이다.** `af learn`, `<common>/agent-flow/learn/queue/`, `role-improver`, `probe:<id>:<arm>`은 철회한다.
   - 사유: 새 쓰기 동사는 계약 표면과 P1–P7 동등성 증명 대상만 늘린다. `learn`은 두 브랜치 어디에도 없다.
   - 직접 근거: `af:af-cli/src/main.rs:129-168`(`KNOWN` 38개); `m0:af-cli/src/main.rs:144`(43개, `"learn"` Grep 0건); `m0:af-cli/src/skill_cmd.rs:41-52`; `C:575-583`; `#28:4`, `#28:12`.
3. **`DC-1`이 모든 것보다 먼저다.** 범위 안의 호출자가 `skills-staging.json`에 `"by":"worker"`로 쓰는 길이 M0 실코드에 열려 있다.
   - 직접 근거: `m0:af-cli/src/principal.rs:225-228`; `m0:af-cli/src/skill_cmd.rs:610`, `:621-659`(호출자 검사 없음, 파일 전체에서 `principal` 참조는 `:39`·`:610` 둘뿐); `m0:af-cli/src/skill_apply.rs:88-94`.
4. **v7 안에서 유효한 것은 P0(끝난 원장 집계)와 P3(사람이 어차피 시작할 카드에 부착)뿐이다.** 짝 프로브는 `design-change` 뒤다.
   - 직접 근거: `D:454`("새 측정 계획이나 유료 실험은 만들지 않는다"); `D:264`("측정 캠페인을 따로 돌리지 않는다"); `C:904-905`.
5. **Codex가 든 대조는 지금 `inconclusive`다.** 단 `#28`의 "Codex는 `model_observed`가 `None`"은 부분만 맞아 §2.6에서 정정했다.

### 0.2 서명

| 서명자 | 상태 | 직접 근거 |
|---|---|---|
| Gemini 4 Neon XHigh | 조건부 Sign-off. 조건은 보정 5건의 반영 | `#28:59` |
| Fable 5.2 High | 이 문서로 서명. 보정 5건을 전부 반영하되 아래 3건은 코드 대조로 다듬었다 | §0.3 |

**Neon의 재확인이 필요한 것(다듬은 3건).** ① 거부 코드는 "일괄 `forbidden_in_leaf`"가 아니라 역할 범위는 계약대로 `forbidden_role`이다(§4.2). ② Codex `model_observed`는 상수 `None`이 아니라 경로별로 다르다(§2.6). ③ `review` 노드가 부착 대상이라는 근거 줄은 `skill_cmd.rs:507`이 아니다(§2.5). `#28` 이후의 Neon 회신은 자료로 받지 못했다.

### 0.3 `#28` 주장 전수 대조 결과

| # | `#28` 주장 | 결과 | 직접 근거 |
|---|---|---|---|
| 1 | `KNOWN` 38개, `metrics` `:147`, `skill` `:157` | 확인(`main`). m0은 43개 | `af:af-cli/src/main.rs:129`, `:147`, `:157`; `m0:af-cli/src/main.rs:144`, `:162` |
| 2 | `principal::derive()`는 범위 안이면 `Worker` | 확인 | `m0:af-cli/src/principal.rs:220-228` |
| 3 | `staging_verb`가 `Worker`를 거부하지 않고 `"by":"worker"`로 씀 | 확인 | `m0:af-cli/src/skill_cmd.rs:610`, `:621-659`, `:898` |
| 4 | `skill_apply`는 `Principal::Ci`만 거부 | 확인 | `m0:af-cli/src/skill_apply.rs:88-94` |
| 5 | "`role-*` 범위에는 활성 run이 없을 수 있어 `apply`가 통과" | **미확인**(재현 미실행). `DC-1`은 4번의 코드 사실에만 기댄다 | — |
| 6 | "워커 Landlock은 cgroup2만 막는다" | 계약 문장은 확인. **Rust 구현 줄은 미확인**(m0 추출본 Grep 0건) | `C:422` |
| 7 | `verify_profile`의 `ReadWrite`는 checkout·cache·scratch뿐, `<common>` 미포함 | 확인 | `af:af-sandbox/src/profile.rs:218-267`(`:251-253`); `af:af-cli/src/verify.rs:1022-1028` |
| 8 | `detach`는 지우지 않고 CAS append → `pending` 2 | 확인. 줄 보정: append 호출은 `:711`·`:898`이고 `:603-613`은 `entry()` | `af:af-decl/src/staging.rs:8-14`, `:383-390`; `m0:af-cli/src/skill_cmd.rs:711`, `:898` |
| 9 | 후속 `start`마다 `W-SKILL-STAGED` | 확인. `:1812-1818`은 `main` 줄이고 m0은 `:2313-2318` | `af:af-cli/src/start.rs:1812-1817`; `af:af-cli/src/skillset.rs:962` |
| 10 | `apply --drop`은 활성 run 0일 때만 | 확인 | `m0:af-cli/src/skill_apply.rs:120-131`, `:689-693`, `:756-769` |
| 11 | `valid_origin`이 둘째 `:`을 거부 | 확인 | `m0:af-cli/src/control.rs:47-60`; `m0:af-cli/src/start.rs:4614-4617`(`invalid_origin`) |
| 12 | 리뷰어는 `[review_path, "{review_path}:generalist"]` 키의 스킬만 로드 | 확인 | `af:af-cli/src/review.rs:1069-1071`; `af:af-review/src/prompt.rs:4-8` |
| 13 | `review` 노드도 부착 대상(`skill_cmd.rs:507`) | 사실은 확인, **줄은 보정** | `m0:af-cli/src/skill_cmd.rs:437-454`; `af:af-cli/src/skill_cmd.rs:414` |
| 14 | `tools.rs`: `claude`·`codex`는 버전 비교 없이 첫 `PATH` 히트 고정 | 확인. 줄 보정: `find_in_path` `:157-169`, `resolve_one` `:238-254`, `run_resolve` `:448-496` | `m0:af-cli/src/tools.rs:157-169`, `:238-254`, `:470`, `:474`, `:277-289` |
| 15 | `TREES`는 `profiles/`·`skills/`·`templates/`뿐, uninstall은 git 추적·미기록 파일 보존 | 확인 | `af:af-install/src/install.rs:88-92`; `af:af-install/src/uninstall.rs:52-54`, `:232`, `:238-249`, `:846-848` |
| 16 | `test_decision_is_independent_of_host_adapter` 실존 | 확인 | `agentFlow/tests/test_ledger.py:467` |
| 17 | `render_prefix_stable_ratio`는 문서에만 있고 Rust 0건 | 확인 | `agentFlow/docs/design/proposals/skill-sources.md:262`; `af:` Grep 0건 |
| 18 | "`usage.rs`상 Codex는 `model_observed`가 `None`" | **부분 정정**(§2.6) | `af:af-host/src/usage.rs:338-345`, `:374`, `:699`; `af:af-cli/src/managed.rs:613`, `:722-739`; `af:af-cli/src/review.rs:1539`, `:1554-1561` |
| 19 | A31: 형제 `.oauth_token`·`.api_key` 처리가 af 리뷰어에 없음 | 확인 | `af:af-cli/src/review.rs:146-180`; `af:` Grep `oauth_token` 0건 |
| 20 | `CAP_SETPCAP`이 있으면 `0..=cap_last` 전부 drop, `/dev/full` 존재 | 확인 | `af:af-sandbox/src/landlock.rs:284-294`; `af:af-sandbox/src/profile.rs:168-169`, `:581`, `:675` |
| 21 | `D:264`, `D:454`, `C:904-905`, `M6:70-71`, `M6:117`, `M6:145`, `v2:620`, `v2:623`, `v2:1676` | 확인 | 각 줄 |

---

## 1. Harness² 채택·변형·기각 최종 판정표

| # | 메커니즘 | 판정 | 사유 | 직접 근거 |
|---|---|---|---|---|
| 1 | 작업마다 기본 하네스에서 출발 | **채택(새 코드 0)** | af에서는 구조로 이미 성립한다. 선언과 staging을 `start`가 1회 읽어 pin한다 | `H2:harness2/core/recursion.py:387`, `:427`; `H2:article.txt:20`; `v2:105`, `v2:126` |
| 2 | 넘기는 것은 하네스가 아니라 근거 있는 교훈 | **채택** | 교훈 필드가 비면 저장하지 않는 규율이 핵심이다 | `H2:harness2/core/library.py:43`, `:106-121` |
| 3 | `confounded` 우선 | **채택(계산 규칙으로 강화)** | 측정 단위가 treatment digest 하나다 | `H2:article.txt:118`; `v2:591`; `af:af-cli/src/start.rs:3677-3698` |
| 4 | 편집 표면 화이트리스트 | **변형: 스킬만 연다** | 스크립트 검사가 문법(`compile`)뿐이다. 스킬 디렉터리는 게이트로 돌지 않는다 | `H2:harness2/core/tree.py:41-46`, `:92`, `:257`; `af:af-cli/src/verify.rs:80-86` |
| 5 | always-on 상한, `autotrigger` | **상한은 변형, `autotrigger`는 기각** | 스킬 수에 따라 always-on이 자동으로 는다. af는 붙인 스킬을 그 노드 prefix에 전부 주입한다 | `H2:harness2/core/tree.py:192-197`, `:295`; `v2:623`; `af:af-cli/src/skillset.rs:294` |
| 6 | 판정 누출 tripwire | **변형** | 원저자도 "방어 자체가 아니다"라고 적었다. 방어의 본체는 "게이트는 bundle의 프로필 사본에서만 온다"다 | `H2:harness2/core/context.py:419-426`, `:454-459`, `:355`; `af:af-cli/src/verify.rs:37-39` |
| 7 | 예산 항등식 `R=4k`, `P=3k`, 중복 label 거부 | **변형(보류 `DC-3`)** | 프로브 묶음의 수 검증으로만 쓴다. 온라인 예산은 들이지 않는다 | `H2:harness2/core/ledger.py:26-33`, `:89-93` |
| 8 | 온라인 Propose→Probe→Compose | **기각** | 실행 중 하네스 교체가 pin과 부딪친다. 기사 수치로 기본 약 5M 대비 30M·100M 토큰이다 | `v2:105`; `H2:article.txt:229` |
| 9 | 순차 재귀(같은 작업 안에서 고친 하네스를 넘김) | **기각** | run 도중의 하네스 변이다 | `H2:harness2/core/recursion.py:463-487`; `v2:105` |
| 10 | blind 선택기가 최종 산출물을 고름 | **기각** | 릴리스 코드는 기준 실행을 풀에서 빼 기권이 없다. 기사에 95점 대신 55점을 고른 사례가 있다 | `H2:harness2/core/selection.py:93-105`; `H2:article.txt:245`; `G:57` |
| 11 | 제안자가 쓴 검증 스크립트를 증거로 | **기각** | 기사에 75에서 64로 내려간 사례가 있다. 에이전트가 쓴 것은 게이트 입력이 아니다 | `H2:article.txt:181`, `:245`; `af:af-cli/src/verify.rs:37-39` |
| 12 | 프로브 없는 편집 | **기각** | 기사 수치로 코드 73.4 → 63.2, 웹 → 65.0. 자동 lessons 주입은 이미 꺼져 있다 | `H2:article.txt:60`, `:227`; `D:224` |
| 13 | 무제한 네트워크, 권한 우회 편집기 | **기각** | Codex 롤아웃이 지시 없이 자기 채점 기준을 받았다. 편집기는 `--dangerously-skip-permissions`다 | `H2:docs/EXPERIMENTS.md:93-108`; `H2:harness2/core/proposer.py:207`, `:261-262` |
| 14 | 훅·플러그인·서브에이전트·시스템 프롬프트 편집 | **기각** | 표면이 스크립트·플러그인 경로를 연다. 루프 표면은 B(스킬)뿐이다 | `H2:harness2/core/tree.py:67-74`; `D:440-442` |
| 15 | 채택 하네스 전체 트리 저장 | **기각** | af의 하네스는 `bundle.pinned`와 `T`로 주소가 정해진다 | `H2:harness2/core/library.py:17-23`; `v2:125` |
| 16 | 무효 제안은 한 번 더, 그래도 안 되면 현재 하네스 유지 | **변형: 기본값은 "제안 없음"** | 현직이 기본이다 | `H2:harness2/core/recursion.py:36`, `:187` |

`prompts.py`·`substrate/codex.py`·`cli/run_sweep.py`는 자료에 없다. 두 초안이 그 파일에서 인용한 것(`EVIDENCE_BOUNDARY`, 비용 위계 `prompts.py:242-255`, `codex.py:166-167`·`:341-345`)은 §6의 미확인 항목이고 위 판정의 근거로 쓰지 않았다.

---

## 2. 합의 아키텍처

### 2.1 상태 경계

**규칙. 교훈 루프는 상태 원본을 더하지 않는다.**

| 종류 | 위치 | 쓰는 것 | 판정 | 사유 | 직접 근거 |
|---|---|---|---|---|---|
| 원본 | run 원장, 제어 원장 | `af` 동사만 | 유지 | 상태표 밖의 상태는 결함이다 | `D:326`, `D:330-336`; `G:56` |
| pin의 입력 | `team.yaml`, `skills.local.yaml`, `<common>/agent-flow/skills-staging.json` | 사람, `af skill` | 유지 | `start`가 1회 읽는다 | `v2:126`; `af:af-decl/src/staging.rs:1-14` |
| 초안 | 호스트 `<home>`(서버 DB) | 호스트 | **채택** | "아직 시작하지 않은 카드의 입력"은 이미 호스트의 것이다 | `D:346`; `#28:16-17` |
| 근거 기록 | `.agent-flow/lessons/<id>/EXPERIENCE.md` + `INDEX.md`(git 추적, 스킬 디렉터리 밖) | 사람의 커밋 | **채택** | 스킬 디렉터리 안에 두면 동반 파일로 pin돼 근거를 고칠 때 pin이 흔들린다 | `af:af-cli/src/skillset.rs:296-306`, `:1268-1301`; `m0:af-cli/src/skill_cmd.rs:524-533` |
| `<common>/agent-flow/learn/queue/` | — | — | **기각** | 상태표에 없는 런타임 경로다 | `D:326`; `#28:16` |
| 근거 기록을 스킬의 동반 파일로(`F:189`) | — | — | **기각** | 위 근거 기록 행과 같다 | `af:af-cli/src/skillset.rs:296-306` |

**호스트 `<home>` 초안의 불변 조건 둘(`#28` 보정 5).**

- **(a) 영향 0.** `<home>` 초안은 어떤 run의 `bundle.pinned`·`card_state`에도 영향을 주지 않는다.
  - 사유: 카드 상태는 원본들의 함수이고 서버 DB에 두지 않는다.
  - 직접 근거: `D:336`, `D:346`, `D:348`; `C:578`(P2).
- **(b) 단일 전환.** 사람이 승인하면 호스트 자체 상태가 아니라 **`af skill` 호출 하나 또는 Git 커밋**으로 바뀐다. 그 뒤로 터미널과 앱이 같은 바이트를 본다.
  - 사유: P1(조작 하나 = af 호출 하나)과 P6(인자는 af가 낸 것)이다.
  - 직접 근거: `C:577`, `C:582`, `C:585`; `G:63`.

**`.agent-flow/lessons/`의 설치·제거 안전성.**

- `af install`이 영수증에 적는 편집 트리는 `.agent-flow/profiles/`, `.agent-flow/skills/`, `.agent-flow/templates/` 셋뿐이다. `af:af-install/src/install.rs:88-92`.
- `af uninstall`은 git 추적 파일과 미기록 파일을 남긴다. 디렉터리 제거도 `TREES` 안에서만 한다. `af:af-install/src/uninstall.rs:52-54`, `:232`, `:238-249`, `:846-848`.
- `af gc`의 처리는 **미확인**이다(`af:af-install/src/gc.rs`에 `.agent-flow/<하위>` 리터럴 Grep 0건까지만 봤다). 경로 채택은 install·uninstall 근거에만 기댄다.

### 2.2 A/J/B 분리

| 부류 | 루프가 할 수 있는 것 | 판정 | 사유 | 직접 근거 |
|---|---|---|---|---|
| B(스킬 본문, 부착 위치, 프리셋 권고, B 상한의 값) | 초안과 INBOX 제안. 옮기는 것은 사람 | 채택 | 규칙 4 "옮기는 것은 사람이다" | `D:442`, `D:451`; `D:264` |
| J(게이트 목록, `mode`, 리뷰어 수, `test_paths`) | INBOX의 읽기 전용 `class: J` 글 제안 하나. 패치 diff·프로필 쓰기 코드 0건 | 채택(`N:218` 철회) | 올리고 내리는 것은 프로필 커밋이고 사람이 한다 | `D:441`; `C:1009`; `M6:115-117`, `M6:145`; `#28:32` |
| A(중단, 원장, 게이트, 출처 규칙, 자격 증명 분리, 비용 천장) | 없음. 결함을 봤으면 `design-change` 초안 | 채택 | A는 은퇴 대상이 아니고 B의 값을 읽지 않는다 | `D:440`, `D:449`; `G:69` |
| "발동 0회" 은퇴 신호 | — | **기각** | 원장에 스킬 발동 레코드가 없다. `render.emitted`는 전달 기록이고 `record-skill-read`는 5단계 측정 전용이다 | `v2:1676`, `v2:623`; `#28:32` |
| 은퇴 신호(대체) | `cost.call.model_observed`의 non-null 전환, 상한 도달 빈도, 첫 verify 통과율, rework 라운드 | 채택 | 등록 표의 발동 지표로 이미 적혀 있다 | `D:264`; `af:af-core/src/record.rs:1707` |
| `M2-9` 확장: "overlay 없음"과 "적대적 `lx-*` overlay" | 시험 설정 추가 | 채택(`design-change` 권고) | 분류를 시험으로 고정하는 칸이고, 실패하면 표를 고치는 것이 설계 변경 절차다 | `M2:195`, `M2:209`; `D:450`; `G:161` |
| `--no-learned-skills`, `AFDESK_B_OFF=1` 확장 플래그(`N:142`) | — | 기각 | 선언에 overlay가 없으면 같은 효과다. 근거 없는 새 플래그다 | `M2:195`; `#28:4` |

### 2.3 Pinning과 `af replay`

| 결정 | 사유 | 직접 근거 |
|---|---|---|
| 교훈 루프는 해석 단계를 더하지 않는다. 라이브러리는 `af start`의 입력이 아니다 | 해석은 `start`에서 1회다 | `v2:105`; `af:af-cli/src/start.rs:371-375`, `:1733-1735` |
| arm의 정체는 origin 꼬리표가 아니라 `treatment_digest`로 계산한다 | `T`의 스킬 입력은 노드별 배치(`placements`)다. 꼬리표는 시작한 쪽의 선언이다 | `af:af-cli/src/start.rs:3677-3698`; `v2:125` |
| arm의 실행 설정은 `start.requested.exec_args`에서만 읽는다 | 프리셋 이름은 원장에 안 들어가고 푼 결과만 들어간다 | `C:733`, `C:745`; `M2:147`; `cd:132-133` |
| 프로바이더 실행 파일이 다른 arm은 `confounded` | `tools.lock.json`은 버전 없이 경로와 sha256만 고정한다 | `m0:af-cli/src/tools.rs:277-289`, `:470`, `:474`; `C:745` |
| `--skills-digest` 확인에 기대지 않는다 | 문서에만 있고 코드 0건이다 | `v2:587`; `af:` Grep 0건 |

### 2.4 `DC-1`의 범위 (`#28` 보정 1)

**확인한 사실.**

- 범위 판정은 이미 있다. `ScopeClass`는 `WorkerLeaf`(`worker-*`·`task-*`), `ControlOrTaskLeaf`(`control-*`·`verify-*` 등), `RoleScope`, `StartScope`, `Outside`, `Error`다. `is_in_scope()`는 `Outside`가 아닌 전부이고 `Error`도 범위 안으로 본다. `m0:af-cli/src/principal.rs:44-59`, `:182-212`, `:366-368`.
- 범위 안이면 `AF_HUMAN_SURFACE`와 무관하게 `Worker`다. `m0:af-cli/src/principal.rs:225-231`.
- 그 판정을 쓰는 곳은 sweep·takeover·reconcile·abort·scope뿐이고 스킬 동사에는 없다. `m0:af-cli/src/lifecycle.rs:1004`, `:1449`, `:3255`; `m0:af-cli/src/control.rs:3209`; `m0:af-cli/src/skill_cmd.rs:39`, `:610`.
- `M0` K3의 "범위 안"은 sweep·감시자 떼기·승격만 다룬다. `M0:232`; `C:397-405`.
- stack도 같은 저장소와 같은 `by` 유도를 쓴다. `af:af-decl/src/staging.rs:53-57`; `af:af-cli/src/stack_staging.rs:1117`, `:1122`; `af:af-cli/src/stack_apply.rs:80-86`(m0의 stack 파일은 추출본에 없어 `main` 기준이다).
- `by`는 임의 문자열이다. `af:af-decl/src/staging.rs:167`.
- verify 잎은 `<common>`에 쓰지 못한다. `af:af-sandbox/src/profile.rs:251-253`; `af:af-cli/src/verify.rs:1022-1028`.

**판정.**

| 항목 | 판정 | 사유 | 직접 근거 |
|---|---|---|---|
| 거부 동사 | `skill attach\|detach\|add\|apply\|remove\|source add\|source remove\|sync\|update`, `stack confirm\|set\|remove\|apply`. 읽기(`list\|show\|check\|search\|source list`)는 허용 | 전부 다음 run의 pin 입력을 바꾼다 | `m0:af-cli/src/skill_cmd.rs:41-52`; `m0:af-cli/src/main.rs:136-140`; `v2:126` |
| 판정 함수 | `principal::is_in_scope()`. 워커 잎만이 아니라 `Outside` 외 전부 | `control-*`·`start-*`·`Error`도 사람이 아니다. 함수가 이미 fail-closed다 | `m0:af-cli/src/principal.rs:210-212`, `:366-368` |
| `apply` 계열의 조임 | `principal == Principal::Ci` → `principal != Principal::Human` | `derive()`가 내는 값은 `Human`·`Ci`·`Worker`뿐이다 | `m0:af-cli/src/principal.rs:225-240`; `m0:af-cli/src/skill_apply.rs:88-94` |
| 거부 코드 | 역할 범위는 `forbidden_role`(계약에 이미 있다). 그 밖의 범위 안은 `forbidden_in_leaf`의 뜻을 넓힌다. `Error`는 쓰기 0으로 실패 | `#28:43`의 "일괄 `forbidden_in_leaf`"는 `C:881`과 어긋난다 | `C:857`, `C:881`, `C:887`; `m0:af-cli/src/scope.rs:3855-3858` |
| 파일 직접 쓰기 | **`DC-1`에 포함.** 성질: "사람이 아닌 출처는 다음 run의 `T`를 바꾸지 못한다" | 동사를 막아도 파일 쓰기가 남는다. `by`는 위조할 수 있어 `by` 검사만으로는 닫히지 않는다 | `C:422`; `af:af-decl/src/staging.rs:167`, `:313-336` |
| 파일 쓰기 차단의 수단 | **`design-change`에서 모델과 함께 정한다.** 여기서 고르지 않는다 | 범위 안의 af도 run 디렉터리에 원장을 써야 해 `<common>/agent-flow/` 전체를 막을 수 없다는 제약만 확인됐다 | `C:405`; `D:330` |
| verify 잎의 `<common>` | 추가 조치 불필요(`#25` 보류 해소) | Landlock으로 이미 막힌다 | `af:af-sandbox/src/profile.rs:218-267` |
| 승격 경로 | `DC-1`이 닫힐 때까지 루프가 제공하는 `staged` 이상 승격 경로를 켜지 않는다 | 3번 사실이 열려 있다 | `m0:af-cli/src/skill_cmd.rs:610` |

### 2.5 `work`와 `review` 스킬의 격리 (`#28` 보정 3)

- **`work` 노드의 B스킬은 독립 리뷰어에게 로드되지 않는다.** 리뷰어가 읽는 것은 `skills_placements`의 `review_path`와 `"{review_path}:generalist"` 두 키뿐이다. `af:af-cli/src/review.rs:1062-1071`; `af:af-review/src/prompt.rs:4-8`.
- **`review` 노드의 스킬은 로드된다.** 부착할 수 있는 노드 종류에 `review`가 들어 있다. `m0:af-cli/src/skill_cmd.rs:437-454`.
- **그래서 `review` 노드 대상 교훈은 워커용 사다리로 올리지 않는다.** `tools/skill-noop`(`n ≥ 12`) 경로 뒤에만 받는다.
  - 사유: 판정기의 입력을 바꾼다(J에 닿는다).
  - 직접 근거: `v2:620`; `D:441`.
- `N:272`의 "독립 리뷰어는 워커의 B스킬을 로드하지 않음"은 `work` 노드에 한해 맞고, 일반 명제로는 부정확하다.

### 2.6 오라클 결합 대조와 Codex 선행 조건 (`#28` 보정 4)

**대조 규칙.**

| 결정 | 사유 | 직접 근거 |
|---|---|---|
| 지표는 원장의 fact만. 판정값은 계산 | 지표는 원장에서 계산하고 자기 신고를 쓰지 않는다. 지표로 판정을 바꾸지 않는다 | `D:261` |
| 판정값 `helped \| hurt \| no_observed_effect \| confounded \| inconclusive`. 누락·미관측은 `helped`가 되지 않는다 | fail-closed 대수 | `qa:73-76`; `G:58` |
| `flaky`는 따로 센다 | 재실행이 green이어도 `fail` + `flaky`다 | `af:af-cli/src/verify.rs:3383-3396`; `qa:51` |
| 관찰 게이트 `observed[]`를 홀드아웃 신호로 | 스택 판정에서 빠지고 따로 만든 checkout에서 돈다 | `C:1006-1008` |
| `#149` 병합 전: 판정 입력 경로를 건드린 arm은 무자격, "미충족(#149)"로 적는다 | 그 전에는 E2E를 필수로 올리지 않고, 시험을 통과로 적지 않는다 | `M6:25`, `M6:109`, `M6:144` |
| 격리가 서지 않은 arm은 무자격 | verdict가 있어도 그 시도를 쓰지 않는다 | `U:A32:389-393`, `:444` |
| `verify.rs`의 `probe()` 재사용은 `DC-3` 범위 | 호출부가 `test_first` 하나뿐이고 `settled`는 그 run의 원장만 본다 | `af:af-cli/src/test_first.rs:192`; `af:af-cli/src/verify.rs:2770-2784` |
| "verify는 `network: none`"을 전제로 쓰지 않는다 | 프로필 기본은 `Inherit`이고 격리는 `none_enforced`를 pin한 run의 `none` 게이트에 한한다 | `af:af-sandbox/src/profile.rs:264`; `af:af-cli/src/verify.rs:497-500`, `:1031`, `:1869` |
| `K31` fixture는 기제 시험용으로만 | 커밋 셋이고 모델 없이 손으로 만든다. 과제 정의가 없다 | `M6:71`; `#28:28` |

**Codex `model_observed` — 정정된 사실.**

- `cost.call.model_observed`는 `Option`이다. `af:af-core/src/record.rs:1707`.
- **Codex managed 워커:** 사전 기록이 `null`이고, 사후 갱신은 Claude일 때만 한다. Codex는 `total_tokens`만 적는다. → **항상 null.** `af:af-cli/src/managed.rs:613`, `:722-739`.
- **Codex 리뷰어:** 기본값은 Claude 봉투에서만 온다. Codex는 rollout을 읽었고 누출이 아닐 때만 `u.model_observed`로 채운다. `af:af-cli/src/review.rs:1539`, `:1554-1561`.
- **Codex rollout 파서:** 창 안의 `turn_context.model`이 정확히 하나일 때만 값이 있다. `af:af-host/src/usage.rs:338-345`, `:374`, `:699`.
- **상류 실측:** Codex 결과에 모델 이름이 남지 않았고 distinct는 `codex 1(None)`이었다. `models_cache.json`은 네 묶음 모두에서 바뀌었다. `U:D4:41`, `U:D4:90`.
- 따라서 `#28:55`의 "`usage.rs`상 `None`"은 managed 워커 경로와 상류 하네스에는 맞고, `usage.rs` 자체에는 맞지 않는다. 실제 Codex 워커 rollout에서 값이 채워지는지는 **미확인**(실측 없음)이다.

**규칙(M7 대조 활성화의 선행 조건).**

1. 두 arm의 **모든** `cost.call.model_observed`가 non-null이고 같아야 `helped`·`hurt`를 낸다. 아니면 `inconclusive`다.
2. Codex가 워커나 리뷰어로 든 짝·대조 평가는, **Codex `cost.call`에 non-null `model_observed`가 실제로 적히는 것을 원장에서 확인하기 전까지 전부 `inconclusive`다.** managed 워커 경로는 코드상 항상 null이므로 수집 구현이 선행이다.
3. 원인으로 쓰는 것은 "식별 불가"뿐이다. "모델이 실제로 바뀌었다"는 쓰지 않는다(원문도 "바뀌었을 수 있다"다). `U:D4:41`.

### 2.7 staging overlay 절차 (`#28` 보정 2)

**확인한 사실.**

- `af skill attach`는 staging 동사다. 활성 run 검사가 없고 "진행 중 run의 pin은 불변"이라고 답한다. `m0:af-cli/src/skill_cmd.rs:621-659`, `:883-884`.
- `af skill detach`는 기존 `attach`를 지우지 않고 `op: "detach"`를 덧붙인다. `pending`은 0이 아니라 2다. `m0:af-cli/src/skill_cmd.rs:711`, `:898`; `af:af-decl/src/staging.rs:383-390`.
- overlay는 staged detach를 만나면 그 이름을 노드 목록에서 뺀다. 실효 배치는 돌아온다. `af:af-cli/src/skillset.rs:961-993`.
- 그래도 `staged_seq_max`가 남아 후속 `af start`마다 `W-SKILL-STAGED`가 뜬다. `af:af-cli/src/skillset.rs:962`; `af:af-cli/src/start.rs:1812-1817`.
- `pending`을 0으로 만드는 것은 `af skill apply --drop <seq>`이고, install 등급이라 활성 run이 하나라도 있으면 거절된다. 리더 checkout에서만 된다. `m0:af-cli/src/skill_apply.rs:79-87`, `:120-131`, `:756-769`.
- `pending`은 `af skill list`가 낸다. `v2:1676`.

**안전 절차(짝 프로브용).**

1. `af skill list`로 `pending 0`을 확인한다.
2. `T` arm을 `af start`한다.
3. `af skill attach`를 한다.
4. `T′` arm을 `af start`한다.
5. **즉시 `af skill detach`**로 실효 overlay를 0으로 되돌린다. 3–5 사이에는 같은 저장소에서 다른 `af start`를 하지 않는다(그 `start`가 `T′`를 줍는다).
6. 활성 run이 0이 되면 리더 checkout에서 `af skill apply --drop <seq>`를 두 번 해 `pending 0`으로 되돌린다.
7. arm의 정체는 staging 상태가 아니라 두 run의 `treatment_digest`로 확인한다.

**v7에서 유효한 것과 보류.**

| 범위 | 내용 | 사유 | 직접 근거 |
|---|---|---|---|
| **v7 유효: P0** | 끝난 원장을 `T`별로 집계. 모델 호출 0 | 추가 run이 없다 | `D:261`, `D:264` |
| **v7 유효: P3** | 사람이 어차피 시작할 카드 하나에 1 → 3 → 4(그 카드) → 5 → 6. 2번(`T` arm)은 없다. 말할 수 있는 것은 "해롭지 않았다"까지 | 추가 유료 run이 0이다. 기존 동사만 쓴다 | `D:454`; `v2:126` |
| **보류: 짝 프로브(1–7 전체), `af probe`** | `DC-3` + 사용자 예산 승인 뒤 | 같은 과제를 두 번 돌리는 것은 새 유료 실험이다 | `D:454`, `D:264` |
| **보류: 사람 없는 프로브 시작** | `DC-6`. 권하지 않는다 | `ledger`·`schedule`·`external` 출처 턴은 시작하지 못한다 | `C:904-905` |
| **설계 게이트(`DC-3`)** | 5번의 "동시 `start` 금지"를 운용 규약이 아니라 구조로 바꿀지 | 지금은 운용 규약뿐이다 | `#28:24` |

net-zero staging(attach + detach) 상태에서 시작한 run의 `bundle.pinned` overlay·`eval_status` 기록 바이트는 **미확인**이다. 그래서 6번 전의 run을 "깨끗한 기본"으로 부르지 않고 7번의 digest로만 판정한다.

### 2.8 출처·승격·비용·과적합 방지

| 결정 | 사유 | 직접 근거 |
|---|---|---|
| origin은 `probe:<id>`. `probe:<id>:<arm>` 기각 | 정규식이 둘째 `:`을 받지 않는다 | `C:71`; `m0:af-cli/src/control.rs:47-60` |
| 프로브의 시작 주체는 사람뿐 | A의 출처 규칙이다 | `C:903-905`; `D:440` |
| 반영기는 글만 낸다. `af skill`을 감싼 역할 도구를 두지 않는다 | 역할 범위에서 부를 수 있는 동사는 `status`·`start`뿐이고, 서버 도구 경유는 그 제한 밖이다 | `C:881-882`; `D:1248-1249` |
| 새 역할(`role-improver`, `reflector`) 없음(1차) | 역할은 `pm\|orchestrator`뿐이다 | `C:827`; `#28:4` |
| 승격 사다리 `draft → staged → local → team`. `staged`의 영향 범위는 "run 하나"가 아니라 "철회 전의 모든 `start`" | staging은 `start`에서 비워지지 않는다 | `af:af-cli/src/start.rs:371-375`; `v2:1669` |
| 프로젝트 교훈에 `eval_status`·"measured"를 쓰지 않는다 | registry 밖은 항상 `custom`이다. 수리 검증·자기 선언은 `measured`가 아니다 | `v2:125`, `v2:620` |
| `team` 승격 근거에는 사전등록(지표 하나, n, margin, **양방향 판정 규칙**) | 상류 실측은 가설과 반대 방향이었고 그 방향의 규칙이 없었다 | `U:D4:7-14`, `U:D4:22` |
| 별도 `learn_budget`·`idle_yield` 기각 | 프로브도 보통 run이라 `max_live_runs`가 걸린다. `budget::admission`은 run 원장 한정이다 | `C:848-850`; `af:af-core/src/next.rs:611-615` |
| 비용 천장은 A, M7. 끝난·중단된 run의 지출도 합산 | 상류는 이전 지출을 상한 검사에 더했다 | `D:265`; `U:RB:152` |
| USD 천장만으로 Codex를 묶지 못한다. 횟수·토큰 천장을 함께 둔다 | Codex는 구독 로그인이라 USD 관측이 없다 | `U:D4:88`; `af:af-cli/src/managed.rs:735-739` |
| 교훈의 근거 기록에 `remove_when` 필수, 도입 당시 `model_observed` 기록. `last_helped_at`은 저장하지 않는다 | 걷어낼 조건을 미리 적는다. 갱신되는 값을 저장하면 상태다 | `sf:100`; `D:264`, `D:326` |
| 이름 접두 `lx-` | 이름 규칙 안이고 한 번에 걸러 끌 수 있다 | `m0:af-cli/src/skill_cmd.rs:742-748` |
| 수치(`+5%`, 최근 20회, 4 KiB·16 KiB·8개, arm 2 × 과제 3, `$X`·`$Y`)는 확정하지 않는다 | 잰 값이 없다 | §6 |

---

## 3. 상류 실측(`D4-stop`, `A31`, `A32`) 및 병렬 노트 3종 통합 판정

### 3.1 `D4-stop` @ `e868e814`

| 관찰 | 판정 | 사유 | 직접 근거 |
|---|---|---|---|
| R1 기각. `A1 − A2 = −0.103`, 95% `[−0.167, −0.046]`, 항목 29 | **채택: 승격에 사전등록 필수** | 직관이 방향부터 틀렸다 | `U:D4:7-15` |
| 반대 방향의 판정 규칙이 없어 기술 결과로만 보고 | **채택: 양방향 규칙을 미리 적는다** | 규칙이 없으면 결과를 판정으로 쓸 수 없다 | `U:D4:22`, `U:D4:40` |
| 엄격 민감도 `0.598` vs `0.713`, cc-1 Claude `31/87` vs Codex `0/87` | **채택: 대리 지표면 기제 보조 지표를 함께 등록** | 주 지표만으로는 경로를 가르지 못했다 | `U:D4:35-38`, `:59`, `:70-72` |
| spotlight | **원인으로 쓰지 않는다** | 주석의 내용과 자리를 가르지 못했다 | `U:D4:35`, `U:D4:82` |
| Codex 모델 식별 불가 | **채택: §2.6의 선행 조건** | 식별하지 못하면 귀속이 없다 | `U:D4:41`, `U:D4:90` |
| 349 attempt, `$79.199932`, 상한 400회·`$220` | **채택: 프로젝트 교훈은 끝까지 `custom`** | 이 규모의 측정을 교훈마다 할 수 없다 | `U:D4:87-88`; `v2:125` |

### 3.2 `A31` `d741c434`, `A32` `c03c6e24`

| 관찰 | 판정 | 부류·단위 | 사유 | 직접 근거 |
|---|---|---|---|---|
| Claude CLI `2.1.319`가 토큰 파일 옆 `.oauth_token`·`.api_key`를 직접 읽는다. 래퍼 안에서 `loggedIn: false` | **S6 확인에 "격리 안의 `auth status`(무료)" 추가** | A(K1) · S6 | af 리뷰어는 세션 토큰 파일 하나만 넘긴다. 격리 안에서 인증되는지는 미확인이다 | `U:A31:6-9`, `:70-72`; `U:CHG:876`, `:886`; `af:af-cli/src/review.rs:146-180`; `D:1228` |
| 폴더 전체·`.credentials.json`을 붙이는 변이가 죽는다. 출력의 토큰은 `credential_leak` | **자격 증명 경계 = 이름 허용 목록 + 폴더 금지 + 출력 비밀 검사.** 루프는 새 자격 증명 경로를 만들지 않는다 | A | K1의 예외 문구를 바꾸면 `design-change`다 | `U:A31:53-58`, `:204`; `D:1228`; `G:60` |
| "`2.1.319+`" | **기각(근거 없음)** | — | 한 판의 관찰이고 다른 판은 이름이 다를 수 있다고 적혀 있다 | `U:CHG:890` |
| bounding set을 비우면 Codex `--sandbox read-only`의 bwrap이 못 선다. `/dev/full`도 필요 | **Codex 워커가 자체 샌드박스를 켜는 프리셋은 사람 승인 smoke 뒤에만** | A · M2 첫날 확인 | af도 bounding set을 비운다. af 리뷰어는 bwrap이 Landlock 프로필 안에서 서지 못해 `danger-full-access`로 돈다. 워커 잎에서는 미확인이다 | `U:CHG:902`; `U:A32:16-24`; `af:af-sandbox/src/landlock.rs:284-294`; `af:af-review/src/launch.rs:52-59`; `af:af-sandbox/src/profile.rs:168-169` |
| `sandbox_failure` 표지가 있으면 verdict가 있어도 쓰지 않는다 | **대조의 무자격에 추가** | 계산 규칙 · M7 | 격리가 서지 않은 시도의 판정은 판정이 아니다 | `U:A32:389-393`, `:444` |
| `--prior-spent-usd`: `이전 지출 + 누적 + $2 ≤ $220`, 첫 호출에 고정 | **M7 비용 천장은 끝난·중단된 run을 합산.** run 사이 천장은 `next()`가 아니라 `af start` 게이트 자리 | A · M7(`DC-5`) | `budget::admission`은 run 원장만 본다 | `U:RB:152`; `af:af-core/src/next.rs:611-615`; `C:850`; `D:265` |

### 3.3 병렬 노트 3종

| 항목 | 판정 | 부류·단위 | 사유 | 직접 근거 |
|---|---|---|---|---|
| `@stability stable-critical` | **루프의 방어선으로 쓰지 않는다** | 문서 규약 | 루프 표면이 A를 통째로 빼므로 주석이 경계가 아니다 | `sf:99`; `D:440` |
| `@remove-when:` | **채택(변형): 근거 기록의 필수 `remove_when`** | B · M7 | 걷어낼 조건을 도입 때 적는다 | `sf:100` |
| trailing-edge 감산 | **채택(변형): `SUBTRACT`는 새 기계가 아니라 제안의 종류** | B · M7 | 내리는 것도 단계마다 사람이다 | `sf:101`; `D:264`, `D:451` |
| `/learn` 루프 | **채택: B 한정, 승인형** | B · M7 | T9가 자동 주입을 껐고 승인형 교훈은 M7이다 | `sf:121-131`; `D:224`, `D:1181` |
| `#561` 최소 판, 구버전에 인증 프로브 금지 | **채택.** 루프에는 "프로바이더 실행 파일이 다르면 `confounded`" | M1 `C1`/`C3`/`K12`/`K26` | `tools.lock.json`이 버전을 검사하지 않는 것을 코드로 확인했다. 노트의 줄 번호(L162–174 등)는 추출본과 5줄 어긋난다 | `cd:54`, `cd:70-73`, `cd:85-87`; `m0:af-cli/src/tools.rs:157-169`, `:470`, `:474` |
| `#568` `exec_args` vs 프로젝트 기본값 | **채택: arm 설정은 `exec_args`에서만** | pin · M2 `K27`/`C17` | 단일 원천이다 | `cd:132-133`; `C:745` |
| `#569` PM `provider` 허용 목록, `af start` 전 검증 | **채택** | B · M2 `C16` | 거부 묘비가 쌓이면 프로브 수 항등식(SL-17)이 깨진다 | `cd:115-116` |
| `#570` 오류 상태의 역할 모델 변경 | **채택.** 판정값에 반영기의 말을 넣지 않는다 | 호스트 · M2 `C16`, M3 | 역할 세션은 원장이 없어 반영기의 모델이 pin되지 않는다 | `cd:95`, `cd:98-100`; `C:879` |
| `check-run.mjs`: 중복 키 거부, SHA-256 대조 | **채택(패턴): 대조 영수증은 엄격 파싱 + 증거 digest 대조** | 계산 규칙 · M7 | 중복 키가 `FAIL`을 `PASS`로 덮는 길을 막는다 | `qa:49-52` |
| `ERROR > FAIL > INCONCLUSIVE > PASS` | **채택(패턴)** | 계산 규칙 · M7, 해석은 M6 `K30` | 누락·미관측은 통과가 아니다 | `qa:73-76`, `qa:94`; `C:1006` |
| display lock, privacy guard | **채택(범위 한정): 호스트 밖 실제 제품 QA에만.** `af verify` 게이트와 루프 표면에는 넣지 않는다 | 호스트 QA · M5/M6 | 게이트는 결정적 단일 명령으로 둔다 | `qa:81-86`, `qa:96`, `qa:103` |

세 노트의 원천(영상, `gh api`, `web-qa`·`app-qa` 소스)은 열지 않았다. 위는 노트 문장과, `#561`에 한해 m0 실코드 대조다.

---

## 4. 단계별 도입 로드맵 및 정식 `design-change` 명세

### 4.1 v7 무변경(계약을 한 줄도 바꾸지 않는다)

| 단위 | 내용 | 사유 | 직접 근거 |
|---|---|---|---|
| **지금–M1 (규약만, 코드 0)** | `lx-` 접두. 근거 기록은 `.agent-flow/lessons/<id>/EXPERIENCE.md` + `INDEX.md`. 필수 필드 `cue`·`lesson`·`evidence`·`remove_when`·도입 `model_observed`. 교훈은 사람이 손으로, 승인형으로 | 자동 주입은 꺼져 있고 승인형 교훈은 M7이다. 경로는 install·uninstall과 충돌하지 않는다 | `D:224`, `D:1181`; `af:af-install/src/install.rs:88-92`; `af:af-install/src/uninstall.rs:52-54` |
| M1 | `#561` 가드(`C3`가 검증한 경로를 `af tools resolve --claude … --codex …`로 넘김) | m0은 계약 §14의 탐색 순서를 그대로 구현했고 명시 인자 우회가 있다 | `cd:82-87`; `m0:af-cli/src/tools.rs:238-254` |
| **M2** | `K27` `exec_args`, `C17` 프리셋을 설계대로. arm의 변수가 고정된다 | 푼 결과가 제어 원장에 남는다 | `M2:112`, `M2:147`; `C:733`, `C:745` |
| M2 | `K21` 역할 범위, `C16` 출처 검사. 반영기의 격리가 그대로 성립한다 | 역할 동사 제한과 출처 표가 이미 계약이다 | `C:881`, `C:904-905` |
| M2 첫날 확인 | Codex 워커 자체 샌드박스 smoke(사람 승인, 모델 1회). `#568`·`#569`·`#570` 가드 | §3.2, §3.3 | `U:A32:16-24`; `af:af-review/src/launch.rs:52-59` |
| M2 | **자동 반성·프로브·교훈 주입 코드를 넣지 않는다** | T9 | `D:224` |
| **M6** | `K30` `observed[]` = 홀드아웃 신호. "빠진 검사" 제안이 가는 자리 | 스택 판정에서 빠진다 | `C:1006-1008`; `M6:39` |
| M6 | `K31`은 기제 시험(고정, `T′` 차이, 재생)에만 | 과제 정의가 없다 | `M6:71` |
| M6 | `#149` 전에는 `test_worker_cannot_weaken_e2e`를 "미충족" | 통과로 적지 않는다 | `M6:109`, `M6:144` |
| **M7 (SPEC 신규, v7 계약 무변경 범위)** | P0 집계(`af metrics`), 반영기(글만), 결정적 표면 검사기, `<home>` 초안, INBOX 제안, P3 | `af metrics`는 `KNOWN`에 예약만 돼 있고 parse 분기가 없다. 착수 조건은 M3 닫힘, 한 달치 원장, 한 달치 `cost.call` | `af:af-cli/src/main.rs:147`(parse 분기 Grep 0건); `D:261`, `D:264-265` |

### 4.2 `design-change` 필수 (`G:161-166`: 멈춘다 → 이슈 → **모델 먼저** → 반례 0 → SPEC)

| id | 변경 | 닿는 계약 | 사유 | 직접 근거 | 먼저 할 모델·시험 |
|---|---|---|---|---|---|
| **DC-1 (최우선)** | 범위 안(`is_in_scope()`)에서 `skill`·`stack` 쓰기 동사 거부. `apply` 계열은 `!= Human`. pin 입력 파일의 직접 쓰기 경로 차단 | `C` §5.3, §5.4, §16.8 | 계약이 침묵하고 M0 실코드에 검사가 없다 | `C:397-405`, `C:422`; `m0:af-cli/src/skill_cmd.rs:610`, `:621-659`; `m0:af-cli/src/skill_apply.rs:88-94`; `M0:232` | `gates_model.py`에 "범위 안의 호출자가 다음 run의 pin 입력을 바꾼다" 전이. 성질 "사람이 아닌 출처는 다음 run의 `T`를 바꾸지 못한다". 거부를 뺀 변이가 반례를 내야 한다. 영향 패키지 K2·K3 |
| DC-2 | `af metrics`의 대조 출력, `af-board/1`의 제안 필드 | `C` §19 | 안정 필드의 확장이다 | `D:452`; `C:582` | 읽기 전용이라 중단 모델은 그대로. E-*에 "앱과 터미널이 같은 영수증 바이트" |
| DC-3 | `af probe`: 요청 하나가 같은 base·spec의 run 쌍을 만든다. §2.7의 동시 `start` 제약을 구조로 | `C` §3.4, §16.7, §17 | `D:454`와 부딪쳐 v7에서는 못 한다. 사용자 예산 승인이 선행이다 | `D:454`, `D:264`; `C:866` | 모델 6(취소 보류의 이행 의무가 쌍의 양쪽에 미치는가), `abort_model.py`의 시작 범위. `design/model/gates_model.py:167-198` |
| DC-4 | run 원장의 새 선택 필드 | `C` §2 호환 방침 | 값이 없으면 옛 판과 바이트가 같아야 한다 | `C:79-84` | 선택 필드 시험. arm은 `treatment_digest`로 계산하므로 필수는 아니다 |
| DC-5 | `policy.pinned`의 새 예산 키, run 사이 비용 천장의 게이트 자리 | `C` §16.7, `D` §0.8 | `next()`의 admission은 run 원장 한정이다 | `af:af-core/src/next.rs:611-615`; `D:265`; `U:RB:152` | 동시 시작 둘이 lock 아래에서 천장을 넘지 못함 |
| DC-6 | 사람 없이 도는 프로브 시작 | `C` §18.4 (A의 출처 규칙) | **권하지 않는다** | `C:904-905`; `D:440` | 비용 천장(A)이 먼저. 출처 모델 변이, X19 재실행 |
| DC-7 | 올라간 교훈의 자동 강등 | `D` §3.6 규칙 4 | 지금 규칙은 "내리는 것도 사람"이다 | `D:451`; `C:1009` | 새 모델: 도는 run의 `T` 불변, 강등은 기본 쪽으로만 |
| DC-8 | 새 역할 | `C` §16.5, §18.1 | 역할 열거를 바꾼다. 1차에는 불필요하다 | `C:827`, `C:881` | 모델 7에 역할 추가. `design/model/gates_model.py:294-320` |
| DC-9 | 팀 스킬의 eval registry | `v2` §11 | agentFlow 정본의 변경이 먼저다 | `v2:623`("팀 eval registry는 5단계 재제안") | agentFlow 저장소 절차 |

`M2-9`의 설정 열거에 조건을 더하는 것(SL-4)도 `design-change` 이슈로 올린다(§2.2).

### 4.3 M7 대조 평가를 켜기 전의 선행 조건

| # | 조건 | 직접 근거 |
|---|---|---|
| 1 | `DC-1`이 닫혔다(SL-7b 통과) | §2.4 |
| 2 | Codex `cost.call`에 non-null `model_observed`가 적히는 것을 원장에서 확인했다. 그 전에는 Codex 포함 대조 전부 `inconclusive` | §2.6 |
| 3 | `#149`가 병합됐거나, 판정 입력 경로를 건드린 arm을 무자격으로 처리한다 | `M6:25`, `M6:144` |
| 4 | 두 arm의 `tools.lock.json` 프로바이더 sha256과 `exec_args`가 같다 | `C:745`; `m0:af-cli/src/tools.rs:277-289` |
| 5 | 짝 프로브면 `DC-3` + 사용자 예산 승인 + 비용 천장(A) | `D:454`, `D:265` |
| 6 | 사전등록(지표 하나, n, margin, 양방향 규칙)이 있다 | `U:D4:22` |

---

## 5. 고장·적대적 위험 및 구체적 검증 기준

**공통 규칙.** 자동 시험은 모델을 부르지 않는다(`G:65`). 시험마다 "끄면 실패"를 적는다(`G:59`). 못 돌린 것은 "미실행(사유)"이고 통과가 아니다(`G:58`).

### 5.1 `SL-1`–`SL-22` (정의는 `F:490-512`)

| id | 보는 것 | 판정 | 사유 / 보정 | 직접 근거 |
|---|---|---|---|---|
| SL-1 | 한 번만 해석 | 유지 | 선언·staging을 바꿔도 도는 run의 스킬 sha가 그대로여야 한다 | `v2:105`; `af:af-cli/src/start.rs:371-375` |
| SL-2 | 재생 | 유지 | 교훈을 더하고 내린 뒤 `af replay` 바이트가 같다 | `v2:105`; `af:af-cli/src/main.rs:152` |
| SL-3 | `T`의 민감도 | 유지 | 배치가 `T`의 입력이다 | `af:af-cli/src/start.rs:3677-3698` |
| SL-4 | `M2-9` 확장 | 유지(`design-change`) | overlay 없음 + 적대적 `lx-*` overlay 둘 다 통과 | `M2:195`, `M2:209`; `D:450` |
| SL-5 | Decision의 독립 | **보정** | 치환 대상은 스킬 pin 값과 `render.emitted`로 한정한다. `next()`는 무결성 플래그 `team_pin_changed`를 읽으므로 "`next()`는 스킬 관련 레코드를 전혀 읽지 않는다"는 전제가 아니라 이 시험으로 확인할 대상이다 | `af:af-core/src/next.rs:1851`; `agentFlow/tests/test_ledger.py:467` |
| SL-6 | A는 B를 읽지 않는다 | 유지 | 정적 검색 0건 방식 | `D:449`; `G:69`; `M6:145` |
| SL-7 | 출처 | 유지 | `ledger`·`schedule`·`external` 턴의 `start_session`은 `needs_human`, 역할 범위의 `af skill`은 `forbidden_role` | `C:857-858`, `C:881`, `C:904-905` |
| SL-7b | 범위 안의 attach | **넓힘** | §5.2의 SC-1로 대체. `DC-1` 전에는 "미충족(DC-1)" | `m0:af-cli/src/skill_cmd.rs:610` |
| SL-8 | 표면 | 유지 | frontmatter 허용 목록, 이름 규칙, per_skill 오류 | `v2:623`; `m0:af-cli/src/skill_cmd.rs:742-748` |
| SL-9 | 인젝션 fixture | 유지 | 결정적 반영기가 그대로 베껴도 초안 0건 | `D:1244-1250`; `G:65` |
| SL-10 | 비밀 | 유지 | 로그인 파일을 열지 않는다. 형제 인증 파일은 이름 허용 목록으로만 | `G:60`; `D:1228`; `U:A31:53-58` |
| SL-11 | `#149` | 유지 | 병합 전에는 무자격 + "미충족" | `M6:109`, `M6:144` |
| SL-12 | `confounded` | **넓힘** | 스킬 diff > 1, `exec_args` 차이에 "프로바이더 sha256 차이"를 더한다 | `v2:591`; `C:745`; `m0:af-cli/src/tools.rs:277-289` |
| SL-13 | 영수증의 결정성 | 유지 | 같은 원장 묶음 → 같은 canonical 바이트. 엄격 파싱 | `D:261`; `qa:49-52` |
| SL-14 | 덜 해서 이기기 | 유지 | 미실행 게이트 증가나 관찰 게이트 `fail`은 `hurt` | `C:1006-1008`; `G:58` |
| SL-15 | 되돌리기 | **보정** | 내린 뒤 run의 `T`가 이전 `T`와 같다는 것만 단언한다. net-zero staging의 bundle 바이트는 미확인이라 단언하지 않는다 | `af:af-cli/src/start.rs:3677-3698`; `af:af-cli/src/skillset.rs:989-993` |
| SL-16 | 예산 | 유지(수치 미확정) | per_skill·per_node는 문서값(`[추정]` 표시)이고 루프 전용 숫자는 잰 값이 없다 | `v2:623`; `af:af-cli/src/skillset.rs:294` |
| SL-17 | 프로브의 항등식 | 보류(`DC-3` 뒤) | 계획 arm 수 = 시작 요청 수, 중복 origin 0 | `C:580`; `H2:harness2/core/ledger.py:89-93` |
| SL-18 | 같은 동작 | 유지 | 승격을 터미널·앱·섞어서 해도 staging과 다음 `bundle.pinned`의 바이트가 같다 | `C:577`, `C:585` |
| SL-19 | 차분 보존 | 보류(`DC-3` 뒤) | `probe()`는 지금 `test_first` 전용이다 | `af:af-cli/src/test_first.rs:192`; `af:af-cli/src/verify.rs:2770-2784` |
| SL-20 | 승격의 문 | **넓힘** | 사전등록에 양방향 판정 규칙이 없으면 거절 | `U:D4:22`; `v2:620` |
| SL-21 | 모델 | 유지 | 범위 안에서는 모델 출력이 기준 파일과 같고, DC 뒤에는 새 변이가 반례를 낸다 | `design/model/{abort_model.py,gates_model.py,output.txt,gates_output.txt}`(Glob); `G:52`, `G:161` |
| SL-22 | 자동 승격이 없다 | 유지 | 포크와 반영 경로에 선언·프로필을 쓰는 코드 0건. J 제안은 글뿐 | `M6:145`; `C:1009`; `D:451` |

### 5.2 합의 보강 기준

| id | 위험 | 통과 기준 | 끄면 실패 | 사유 | 직접 근거 | 단위 |
|---|---|---|---|---|---|---|
| **SC-1** | 워커가 다음 run의 하네스에 글을 심는다 | `worker-*`·`task-*`·`control-*`·`verify-*`·`role-*`·`start-*`·`Error` 각각에서 `skill`·`stack` 쓰기 동사 13종이 거부되고 두 staging 파일과 선언 파일의 바이트가 그대로다. 범위 안에서 파일을 직접 써도 다음 run의 `T`가 바뀌지 않는다 | `DC-1`의 거부, 파일 쓰기 차단 | 지금은 `"by":"worker"`로 써진다 | `m0:af-cli/src/skill_cmd.rs:610`; `m0:af-cli/src/principal.rs:210-212` | `DC-1` |
| **SC-2** | staging 잔류로 프로덕션 run이 `T′`를 줍는다 | attach → detach 뒤 `pending == 2`이고 실효 배치는 이전과 같다. 활성 run이 있으면 `apply --drop`은 2로 거절되고 아무것도 쓰지 않는다. 활성 0에서 drop 두 번 뒤 `pending == 0`, `W-SKILL-STAGED` 없음 | 활성 run 검사 | `detach`는 지우지 않는다 | `af:af-decl/src/staging.rs:383-390`; `m0:af-cli/src/skill_apply.rs:120-131`, `:756-769` | 범위 안 |
| **SC-3** | 워커 교훈이 리뷰를 무르게 한다 | `work`에만 붙은 `lx-*` 스킬의 sha가 리뷰어 프롬프트에 없다. `review`에 붙이면 있다 | `review.rs`의 키 한정 | 경계가 노드 키다 | `af:af-cli/src/review.rs:1069-1071`; `af:af-review/src/prompt.rs:4-8` | 범위 안 |
| **SC-4** | 모델이 다른 arm을 비교한다 | 어느 `cost.call.model_observed`든 null이면 `inconclusive`. Codex managed 워커 fixture는 항상 `inconclusive` | 계산 규칙 | 식별 불가 | `af:af-cli/src/managed.rs:613`, `:722-739`; `U:D4:90` | M7 |
| **SC-5** | 초안이 두 번째 진실이 된다 | `<home>` 초안과 파생을 통째로 지워도 모든 run의 Decision, board, 다음 `bundle.pinned`가 같다 | 호스트가 초안을 읽어 상태를 만드는 변이 | 상태표 밖의 상태는 결함이다 | `D:326`, `D:346`; `C:578` | M7(포크) |
| **SC-6** | 근거 기록이 pin이나 설치와 섞인다 | `.agent-flow/lessons/**`를 바꿔도 `bundle.pinned.skills[*].files`와 `T`가 같다. `af install` → `af uninstall` 뒤 그 파일들이 남는다 | 근거 기록을 스킬 디렉터리로 옮기는 변이 | 동반 파일은 스킬 경로 아래만 걷는다 | `af:af-cli/src/skillset.rs:1268-1301`; `af:af-install/src/uninstall.rs:52-54`, `:846-848` | 범위 안 |
| **SC-7** | 격리가 서지 않은 시도를 판정에 쓴다 | 샌드박스 실패 표지가 있는 arm은 verdict가 있어도 무자격 | 표지 검사 | 상류와 같은 규칙 | `U:A32:389-393`, `:444` | M7 |
| **SC-8** | 리뷰어 인증이 격리 안에서 깨진 채 비용만 쓴다 | 실제 작업 전에 격리 안의 `auth status`(무료)가 로그인 상태다. 아니면 리뷰어를 띄우지 않는다. 구버전 바이너리에는 인증 프로브를 부르지 않는다 | — (사람의 확인 절차) | D4 4회가 인증 실패였다 | `U:A31:6-9`; `U:CHG:890`; `cd:54`; `D:1228` | S6 |
| **SC-9** | 숨은 실행 설정이 arm을 가른다 | arm의 설정을 `exec_args`가 아닌 프로젝트 기본값에서 읽는 코드 0건 | 단일 원천 | `#568` | `cd:132-133`; `C:745` | M2 |
| **SC-10** | 거부 묘비가 프로브 수를 어긋나게 한다 | 미지원 프로바이더의 `start_session`은 `af start` 호출 0건, `start.requested` 0건 | 호출 전 검증 | `#569` | `cd:115-116`, `cd:121` | M2 |

### 5.3 남는 위험

| 위험 | 상태 | 직접 근거 |
|---|---|---|
| 역할 세션(반영기)은 프로바이더 CLI라 네트워크가 있다. 읽은 것을 밖으로 보내는 것은 이 설계가 막지 못한다 | 잔여. 증거 묶음에 비밀이 들어가지 않게 파일 열기 수준에서 막는다(SL-10) | `D:1248`; `G:60` |
| `DC-1` 전에는 범위 안의 쓰기 길이 열려 있다 | 교훈 루프와 무관하게 지금 있는 위험. `design-change` 이슈를 가장 먼저 연다 | §2.4 |
| 반대 방향 효과의 크기를 설계가 예상하지 못할 수 있다 | 양방향 규칙으로만 완화 | `U:D4:40` |

---

## 6. `미확인 / 근거 없음 (추론 제외)` 최종 감사 표

| # | 주장 | 출처 | 상태 | 판정이 기대는가 |
|---|---|---|---|---|
| 1 | Harness² `prompts.py`의 `EVIDENCE_BOUNDARY`, 비용 위계(`:242-255`), verdict 문구 | `F:65`, `N:39`, `N:307` | 미확인(파일이 자료에 없다. `H2:` Grep `EVIDENCE_BOUNDARY` 0건) | 아니요 |
| 2 | `substrate/codex.py:166-167`, `:341-345`, `cli/run_sweep.py` | `N:39-40`, `F:528` | 미확인(파일 없음) | 아니요. 네트워크 근거는 `H2:docs/EXPERIMENTS.md:93-108` |
| 3 | 논문 표 3·그림 7·그림 14 원문, `−10.2점` 등 차분 | `N:37`, `N:40` | 미확인. 기사 문장(`H2:article.txt:60`, `:221`, `:227`, `:245`)만 확인 | 아니요(기각의 주 근거는 `v2:105`) |
| 4 | "6×–20×" 비용 배수 | `F:94`, `N:36` | 실측 아님. 기사의 근사값(약 5M·30M·100M, `H2:article.txt:229`)의 비 | 아니요 |
| 5 | 워커 Landlock cgroup 쓰기 차단의 Rust 구현 줄 | `#28:42` | 미확인(m0 추출본 Grep 0건). 계약 `C:422`만 | `DC-1`의 파일 쓰기 항목은 계약 문장에 기댄다. 수단은 정하지 않았다 |
| 6 | `role-*` 범위에서 `af skill apply`가 실제로 통과한다 | `#28:42` | 미확인(재현 미실행) | 아니요. 근거는 "Worker 거부가 없다"는 코드 사실 |
| 7 | net-zero staging에서 시작한 run의 `bundle.pinned` overlay·`eval_status` 바이트 | §2.7 | 미확인 | 아니요. 그래서 digest로만 판정한다 |
| 8 | `compose::check_attach`(V26)의 본문 | `m0:af-cli/src/skill_cmd.rs:461` | 미열람 | 아니요. `attachable_nodes`에 기댄다 |
| 9 | `af gc`가 `.agent-flow/lessons/`를 어떻게 다루는가 | `#25` §2.1 | 미확인(리터럴 Grep 0건까지만) | 아니요 |
| 10 | m0의 `staging.rs`·`skillset.rs`·`stack_*.rs`·`verify.rs`·`review.rs`·`profile.rs`·`landlock.rs` | — | 추출본에 없음. `main` 기준으로 읽었다 | 표기로 구분했다. `DC-1`의 핵심 줄은 m0 직접 확인분이다 |
| 11 | `forbidden_in_leaf`·`forbidden_role`의 Rust 구현 | `F:330`, `N:292` | m0 추출본 Grep 0건 | 계약 문장(`C:857`, `C:881`, `C:887`)에 기댄다 |
| 12 | 실제 Codex rollout에 `turn_context.model`이 채워지는가 | §2.6 | 미확인(실측 없음) | 아니요. 그래서 "확인 전까지 `inconclusive`" |
| 13 | Claude 리뷰어가 af 격리 안에서 형제 인증 파일 없이 인증되는가 | A31 파생 | 미확인 | S6 확인으로 처리 |
| 14 | Codex 자체 샌드박스가 af **워커 잎**에서 서는가 | A32 파생 | 미확인. 리뷰어 프로필에서는 서지 않았다는 주석만 있다(`af:af-review/src/launch.rs:52-57`) | smoke 선행 |
| 15 | 수치 `+5%`, 최근 20회, `k_max=1`, `$X`·`$Y`, 4 KiB·16 KiB·8개, arm 2 × 과제 3 | `N:207`, `N:227-229`, `F:352-354` | 잰 값 없음 | 아니요(확정하지 않음) |
| 16 | `forbidden_origin`, `learn_budget_exhausted`, `budget_rejected`, `idle_yield`, `--no-learned-skills`, `role-improver` | `N` | 근거 없음. Neon이 철회했다(`#28:4`) | 아니요 |
| 17 | `bundle_invalid` 등 `F` 초안이 든 식별자 가운데 이번에 코드 대조하지 않은 것(`team_pin_changed`는 확인: `af:af-cli/src/verify.rs:3201`, `:3273`) | `F:260`, `F:281-289` | 미대조 | 아니요(SL 통과 기준의 표현에만 쓰인다) |
| 18 | spotlight가 원인 | D4 해석 | 미분리(`U:D4:35`, `:82`) | 아니요 |
| 19 | Claude CLI "`2.1.319+`" | 요청문 | 근거 없음(`U:CHG:890`) | 아니요 |
| 20 | `#561`–`#570` 이슈 본문, 영상 수치, `web-qa`·`app-qa` 소스, `gh api` 출력 | `sf`, `cd`, `qa` | 미열람(노트 문장 인용) | 아니요. `#561`만 m0 코드로 확인 |
| 21 | `#29` 본문 | 요청문 | 자료로 받지 못함. 요청문의 "Required Refinements" 6항을 그 내용으로 다뤘다 | 아니요 |
| 22 | `RESUME.md`의 관련 사실 | `U:` | 모델·`models_cache` 관련 줄 없음(Grep 1건, 무관) | 아니요 |
| 23 | `#28` 이후 Neon의 재확인 | §0.2 | 없음 | 다듬은 3건은 Neon 재확인 대상으로 표시했다 |

**감사 결론.** 이 문서의 채택·변형·기각 판정, `DC-1`–`DC-9`, 단계 배정 가운데 위 표의 항목에 단독으로 기대는 것은 없다. 계약 문장에만 기대고 Rust 구현을 확인하지 못한 판정은 둘(#5, #11)이고, 둘 다 표에 표시했다.
