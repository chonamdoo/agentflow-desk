<!--
model: claude-fable-5-2 (--effort high, --permission-mode plan, --tools Read,Grep,Glob)
cli_usage: turns=77, duration_ms=585371, duration_api_ms=583816, total_cost_usd=8.129156, inputTokens=38, outputTokens=60406 (thinkingTokens=31619), cacheReadInputTokens=3772180, cacheCreationInputTokens=309886
commit_baseline: agentflow-desk@0aff6a7, agentFlow@e4426127
session_id: 80b5d467-6905-448c-9996-cce9eaa1eb17
-->

# 심층 감사 보고서 — 그래프·주의 분산 주장 대 `agentFlow` / `agentflow-desk`

**결론: 새 장치 채택은 0건이고, 채택은 문서 정합 정정 1건(`DESIGN.md`의 워커 승인 경로 서술)뿐이다. 나머지 32건은 기각이고, 저장소 밖 `~/CLAUDE.md` 1건은 사용자 결정으로 보류한다.**

- 두 HTML의 주장 대부분은 이미 코드·계약이 닫았거나(`graph.rs`, `next.rs`, `render.rs`, 계약 §5.3·§18), 의도적으로 동결·기각된 결정(UD1, T9, T17, R1)과 겹친다.
- Data Graph / GraphRAG는 홉 표 기준으로 오버엔지니어링이다. 계약의 모든 조회가 키 직독이거나 `af status --board` 스냅숏 한 번이다.

표기: `GA`=`/tmp/primary-agent-distraction.txt`, `CR`=`/tmp/primary-context-rot.txt`, `H-G`=그래프 HTML, `H-D`=주의 분산 HTML, `af:`=`agentFlow/crates/`, `D`=`design/DESIGN.md`, `C`=`design/SPEC/CONTRACTS.md`, `M<n>`=`design/SPEC/M<n>.md`.

---

## 0. 읽은 범위와 `미확인 — 추론 제외`

| 구분 | 직접 읽은 것 |
|---|---|
| 외부 1차 | `GA` 전문, `CR` 전문 |
| 색인(2차) | 두 HTML의 텍스트 노드(Grep 추출). 이미지 속 글자는 읽지 않았다 |
| `agentFlow` | `graph.rs` 전문, `comment.rs` 전문, `write_scope.rs` 전문, `next.rs:1-1459`, `render.rs:1-1496`·`:1521-1534`, `budget.rs:1-112`, `launch.rs:1-110`, `prompt.rs:1-110`, `CLAUDE.md`, `AGENTS.md`, `docs/handoff/` 목록, TODO Grep. 머리 주석만: `protect.rs`, `profile.rs`, `render_cmd.rs`, `skill_source.rs`, `claude.rs`, `start.rs`, `verify.rs`, `install.rs`, `uninstall.rs`, `principal.rs` |
| `agentflow-desk` | `D` §0.6–§0.8, §2, §3.4–§3.7, §6, §7. `C` §2, §3.1–§3.2, §3.7, §5.3–§5.4, §7.3, §8–§9, §16.5–§16.7, §18–§20. `M0`–`M6`는 Grep 적중 줄. notes 3종은 목차와 해당 절 |

**미확인 — 추론 제외 (어떤 판정도 여기에 기대지 않는다)**

| # | 항목 | 이유 |
|---|---|---|
| U1 | Google ADK `Workflow(edges=[…])`, Human-in-the-Loop 동작 | 원문 미열람. `H-G:227-246`의 2차 서술뿐 |
| U2 | BigQuery Graph / GQL / `RefundGraph`, "3회 조회 vs 1회 통합" | 원문 미열람 (`H-G:302-342`) |
| U3 | AI LABS "10번 중 9번 낡은 문서 우선", `/sweep`·`sweep-verifier`·`guard-archive.mjs`, "62개 주장" | 영상 미열람 (`H-D:201`, `:247`, `:292-368`) |
| U4 | `H-D:171-173`의 추정 범위(+54~+87% 등) | `GA` 본문에 없다. 도표일 수 있으나 읽지 않았다 |
| U5 | `H-D:153` "후속 행동의 60% 조회·40% 수정" | `GA:37`의 61%/39%는 **열린 버그 부분집합**의 수치다. 전체에 적용한 근거가 본문에 없다 |
| U6 | `H-D:185` "L2540–2627"·"YUV formats", `H-D:189` "Step #112"·"5매치·4파일"·"v2가 배포됐는데" | `GA:44-49`에 없다 |
| U7 | `H-D:204` "컴팩션을 거쳐도 찌꺼기가 남는다" | `CR`에 compaction 언급이 없다 |
| U8 | Claude 리뷰어의 `--safe-mode`가 대상 레포 `CLAUDE.md` 로딩까지 끄는지 | `af:af-review/src/launch.rs:7-8`은 "hooks and extensions off"만 적는다 |
| U9 | `ManagedWorker` Landlock 프로필의 읽기 집합 | `af:af-sandbox/src/profile.rs:19-20`의 종류 선언만 읽었다 |
| U10 | `af decision answer`의 호출자 검사 구현 | 해당 소스 파일을 찾지 못했다 |
| U11 | 워커 워크트리가 `~/CLAUDE.md`의 하위 경로에 놓이는지 | 중앙 ws 루트의 실제 위치 미확인 |
| U12 | notes의 나머지 5개 파일(두 초안 포함) 본문 | 목록만 확인 |

---

## 1. 색인(HTML) ↔ 1차 원문 대조

| 주장 | 판정 | 직접 근거 |
|---|---|---|
| 노출 13%(약 1/7), 6% 행동·94% 무시, 그중 83% 미요청 | 원문 일치 | `GA:30-33` |
| 미요청 중 41% 닫힌 티켓(32% 수정됨 + 9% 폐기), +2% 중복·제한 | 원문 일치 | `GA:36` |
| 미요청 중 57% 열린 버그, 61% 조회·39% 코드 수정 | 원문 일치 | `GA:37` |
| 스텝 +70%, 토큰 +77%, 대기 +105%, p<0.0001, 다중 고정효과 회귀 | 원문 일치 | `GA:38-41` |
| 정리 에이전트: 6개월, 수천 건, 승인율 95% 초과, 버그·파일·이력 다층 검증 | 원문 일치 | `GA:52` |
| Chroma 18개 모델, 입력이 길수록 성능 저하 | 원문 일치. 단 "Not all 18 models are included in each experiment" | `CR:33`, `CR:155`, `CR:493` |
| Chroma 결과가 코딩 에이전트·`CLAUDE.md`에 그대로 적용된다 | **원문에 없다.** 과제는 NIAH·LongMemEval·반복 단어이고 "not exhaustive of real-world use cases" | `CR:59`, `CR:433` |
| U4·U5·U6·U7 | 미확인 — 추론 제외 | 위 표 |

---

## 2. 감사 1 — Claim-to-Code 역매트릭스

### 2.1 먼저 제거한 중복·충돌

| 묶음 | 이미 있는 것 | 직접 근거 |
|---|---|---|
| 워크플로우 그래프 전부 | 닫힌 kind 15종, 정적 검증기, `next()` 해석기 | `af:af-core/src/graph.rs:45-64`, `:1091-1501`; `af:af-core/src/next.rs:1-22` |
| 데이터·지시 경계, 컨텍스트 조립 | 2계층 render, `DATA_RULE`, 엔티티 이스케이프 | `af:af-core/src/render.rs:16-23`, `:47`, `:257-268` |
| TODO·주석 위생 | 새 주석 판정기 | `af:af-boundary/src/comment.rs:511-531` |
| 병렬·오케스트레이션 패턴 | UD1: `parallel@1`·`orchestrate@1`·라우터는 "쓰지도 고치지도 않는다" | `D:243` |
| 메모리·lessons·자동화 | T9가 끈다. 코어에 메모리 엔진을 넣지 않는다 | `D:224`; `agentFlow/AGENTS.md:46` |
| `/sweep`·`/learn`류 자기 개선 | 표면은 기존 `af skill`. `af learn`·학습 큐는 철회 | `self-improving-loop-final-design.md:38-40`, `:121` |
| 직관에 기댄 승격 | R1 기각(`A1 − A2 = −0.103`, 95% `[−0.167, −0.046]`). 승격에 사전등록 필수 | `self-improving-loop-final-design.md:285` |

### 2.2 워크플로우 그래프 (`H-G`)

| ID | 원자 주장 | 분류 | 사유 | 직접 근거 |
|---|---|---|---|---|
| W1 | 단계와 전환을 코드로 통제해야 한다(Option B) | 이미 충족 | `next()`는 원장 바이트만 읽는 순수 fold다. 전이는 `continue`가 적는 `edge.taken` 하나다 | `next.rs:4-10`, `:16-21`; `agentFlow/AGENTS.md:28-29` |
| W2 | 사람 검토 지점에서 강제 정지 | 이미 충족 | 열린 스펙 변경·결정이 있으면 run 범위의 forward 간선을 보류한다 | `next.rs:656-683`, `:698-716` |
| W3 | Routing(조건 분기) | 이미 충족 | `(node, key)`마다 간선이 정확히 하나다(V04) | `graph.rs:1204-1221`, `:1575-1586` |
| W4 | Loop(되돌아가기) | 이미 충족 | rework는 collector로만, 라운드 상한 필수(V07·V14), fuel 110 | `graph.rs:1265-1337`, `:885-934`, `:1693`; `next.rs:789-815` |
| W5 | Parallel(split → join) | 의도적 동결 | `fan_out`·`integrate`는 3단계 kind이고 1단계 kit이 V12로 거절한다. UD1 동결 | `graph.rs:166`, `:1126-1137`; `D:243` |
| W6 | Tree(부모→자식 위임) | 이미 충족 | PM(M2)·Orchestrator(M3) 역할 범위와 동사 제한 | `C:877-881`; `D:1066-1067` |
| W7 | 노드 3종(code·model·human) | 이미 충족 | verify·spec_check는 제어기, agent_step·review는 모델, 사람 대기는 `WaitOn` | `graph.rs:98-113`; `next.rs:1043-1054` |
| W8 | 모델은 잘하는 곳에만, 조회·분기는 코드가 | 이미 충족 | 에이전트가 쓴 것은 게이트 입력이 아니다. 완료 전제는 kind가 고정한다 | `af:af-cli/src/verify.rs:37-39`; `graph.rs:187-193`, `:1427-1455` |
| W9 | 작은 작업에는 그래프가 과잉 | 도메인 불일치 | 대상은 완료 판정이 걸린 run이다. 채팅 하나는 호스트의 것이다 | `D:233` |
| W10 | ADK로 구현, "그래프 엔지니어링" 도입 | 의도적 기각 | 새 런타임을 만들지 않는다. 1단계는 내장 그래프만 싣는다 | `D:232`; `graph.rs:14-17`, `:1621-1627` |

### 2.3 데이터 그래프 (`H-G`)

| ID | 원자 주장 | 분류 | 사유 | 직접 근거 |
|---|---|---|---|---|
| D1 | 사실이 여러 연결 레코드에 흩어지면 관계 탐색이 필요 | 도메인 불일치 | 우리 사실은 run 원장 한 파일과 제어 원장에 있고, 연결은 `run`·`origin`·`request_id` 키다 | `D:330-342`; `C:104-106` |
| D2 | 관계를 일급 개념으로 재사용 | 이미 충족(다른 수단) | 카드 상태는 af 안의 순수 함수이고 결과는 `af-board/1` 필드다 | `C:592-608`, `:236-251` |
| D3 | Vector RAG의 한계 | 도메인 불일치 | `D`·`C`·`M0`–`M6`에 vector·RAG·embedding 적중이 0건이다 | §4의 Grep |
| D4 | BigQuery Graph + GQL | 기각 | U2. 상태 원본 표 밖의 저장소는 결함이다 | `D:326` |
| D5 | 홉이 늘수록 지연·비용·노이즈 증가 | 이미 충족(회피) | 호스트 판단은 안정 필드만 쓴다 | `C:950-954` |
| D6 | 3회 조회 vs 1회 통합은 실측으로 결정 | 도메인 불일치 | 화면은 스냅숏 한 번으로 그린다 | `D:1123`; `C:967` |

### 2.4 주의 분산 (`GA`, `CR`, `H-D`)

| ID | 원자 주장 | 분류 | 사유 | 직접 근거 |
|---|---|---|---|---|
| G1 | 낡은 `TODO(bug/…)`가 곁길을 만든다 | 도메인 불일치(자사) / 미충족 실증 공백(대상 레포) | 자사 두 저장소에 `(TODO\|FIXME)\((bug\|b)/` 0건. 대상 레포의 발생률은 잰 적이 없다 | §3.1; `GA:27` |
| G2 | 곁길 비용은 스텝·토큰·대기 | 부분 충족 | 스텝·토큰의 원본은 있다. 노출(읽기) 기록은 확인하지 못했다 | `render.rs:1521-1534`; `agentFlow/AGENTS.md:54` |
| G3 | 범위 밖 수정(Eager Agent) | 부분 충족(의도적) | 범위 밖 경로는 `write_scope_violation`으로 기록되나 1단계는 `enforcement: none` | `af:af-evidence/src/write_scope.rs:1-5`; `render.rs:1167-1196` |
| G4 | 곁길이 거짓 근거로 잘못된 구현을 만든다 | 이미 충족(완료 한정) | verify·리뷰 2인·spec_check가 done을 지배한다. 최악은 재작업과 비용이다 | `graph.rs:1391-1455`; `D:436` |
| G5 | 낡은 TODO를 이력 검증 뒤 지우는 정리 에이전트 | 기각 | 자사 대상 0건. 대상 레포용 감산 프리셋·신선도 감사는 이미 M2/M6/M7 후보다 | `software-factory-analysis.md:100-102` |
| G6 | presubmit 분석기로 새 죽은 TODO 차단 | 이미 충족(범위 한정) | 조건 없는 TODO를 판정한다. 13개 확장자이고 `rs`는 없다. **`TODO(<괄호>)` 꼴은 통과한다** | `comment.rs:44-46`, `:511-531`, `:979` |
| G7 | "에이전트 친화 코드베이스"를 재평가하라 | 기각 | 정성 권고다. 새 측정을 만들지 않는다 | `GA:54-56`; `D:454` |
| C1 | 입력이 길수록 성능이 불균일하게 떨어진다 | 이미 충족 | render는 자르지 않고 상한을 넘으면 `render_overflow`로 막는다. 섹션마다 kit 상한 | `next.rs:1092-1121`; `render.rs:51-65`; `CR:155` |
| C2 | 방해 문장 하나도 성능을 낮춘다 | 이미 충족(af 조립분) / 공백(레포 유입분) | 에이전트·사람이 쓴 문자열은 suffix의 태그 블록에만 들어간다. 레포 파일 읽기는 af 밖이다 | `render.rs:18-21`; `CR:236`; §3.3 |
| C3 | focused(~300토큰)가 full(~113k)보다 낫다 | 이미 충족 | 리뷰어는 SPEC을 id+verifier로만 받는다. 스킬은 index 꼴로 줄인다 | `prompt.rs:10-14`; `render.rs:123-146`; `CR:291-297` |
| C4 | 논리 흐름이 있는 haystack이 섞인 것보다 나쁘다 | 도메인 불일치 | NIAH 검색 과제의 결과다. 코드베이스로 옮길 근거가 원문에 없다 | `CR:264-265`, `CR:433` |
| L1 | 낡은 `CLAUDE.md`를 10번 중 9번 따른다 | 미확인(수치). 사실 표면은 §3.2 | U3 | — |
| L2 | "앱 코드 우선" 규칙을 `CLAUDE.md` 최상단에 | 이미 충족(자사) / 기각(render) | 자사는 정본을 정했다. af 규칙문에 넣으면 treatment 변경이다 | `agentFlow/AGENTS.md:20`; `render.rs:42-44`, `:325-327` |
| L3 | 티켓마다 상태 줄 | 이미 충족 | 상태는 원장의 함수다. 문서에 상태를 적는 것이 오히려 금지다 | `D:326`, `D:336` |
| L4 | 빌드 성공마다 커밋 | 이미 충족 | 깨끗한 새 트리만 `exited`를 낸다 | `next.rs:1408-1438` |
| L5 | 새 작업마다 새 세션 | 이미 충족 | 재개는 새 attempt와 새 워커다 | `D:228` |
| L6 | 만료되지 않는 메모리가 옛 결정을 되살린다 | 이미 충족 | 메모리 엔진·시작 시 recall 금지. `prompt-context` 훅은 기본 미등록 | `agentFlow/AGENTS.md:46`; `af:af-install/src/claude.rs:10-13` |
| L7 | 아카이브 읽기를 PreToolUse 훅으로 차단 | 기각(충돌) | `references/`는 필수 읽기다. 사전 차단 규칙은 둘로 고정이다 | `agentFlow/AGENTS.md:23-24`, `:40` |
| L8 | 선입견 없는 독립 검증 서브에이전트 | 이미 충족 | 리뷰어는 격리 플래그와 Landlock 프로필, "passed 주장은 증거가 아니다" 규칙으로 뜬다 | `launch.rs:29-60`; `prompt.rs:59-61` |
| L9 | `/sweep` 스킬 | 기각 | §2.1 중복. U3 | `self-improving-loop-final-design.md:38-40` |

---

## 3. 감사 2 — 주의 분산 표면

### 3.1 TODO·FIXME 실분포

| 저장소 | 결과 | 직접 근거 |
|---|---|---|
| `agentflow-desk` | `\b(TODO\|FIXME\|HACK\|XXX)\b` **0건** | Grep "No matches found" |
| `agentFlow` | **24건 / 17파일** | Grep count |
| 두 저장소 | `(TODO\|FIXME)\((bug\|b)/` **0건** | Grep count 0 |

`agentFlow` 24건의 성격:

| 묶음 | 건수 | 성격 |
|---|---|---|
| `crates/af-boundary/src/comment.rs` | 3 | 판정기의 시험 문자열(`:959`, `:979`, `:986`) |
| `tests/test_hooks.py` | 3 | 시험 픽스처(`:1140`, `:1148`, `:1163`) |
| `references/v1@b421c977/` | 10 | v1 스킬 문구와 v1 시험 픽스처 |
| `docs/`(design 1, handoff 3, references 1) | 5 | 타 프로젝트 코드의 인용(예: `verify-g3.md:113`의 `TODO(calvin)`) |
| `evals/skills/corpus/` | 3 | 스타일 가이드의 규칙 문장 |

**판정: `crates/`의 실행 코드에 살아 있는 작업 TODO는 0건이다.** 구글의 프록시(`TODO(bug/…)`)에 해당하는 것이 없다.

### 3.2 지침 파일의 신·구 혼재

| 위치 | 관찰 | 판정 |
|---|---|---|
| `agentFlow/CLAUDE.md:3` ↔ `:11` | `:3` "개발 재개… 아래 '중단' 문단은 2026-11-05 기록이며 지금의 지시가 아니다", `:11` "현재 상태는 **사용자 요청으로 중단**" | 혼재하나 표지(`:3`, `:5`, `:11`)로 격리됨 |
| `agentFlow/AGENTS.md:3-9` | 제목 "사용자 중단", `:7` "자동으로 개발·검증·배포를 재개하지 않는다". `:5`가 "당시 기록"이라 표시 | 표지로 격리됨. **잔여: 2026-11-08 재개 줄은 `CLAUDE.md:3`에만 있다** |
| `agentFlow/AGENTS.md:8` ↔ `CLAUDE.md:3` | 기준 `62d3f0c` ↔ "main은 #108–#119가 병합된 상태" | 낡은 값. 기록 표지 아래 |
| `agentFlow/CLAUDE.md:7` | "먼저 … `docs/handoff/2026-11-05-user-stop/CLAUDE_HANDOFF.md`를 읽는다" | 보관 문서를 읽게 하는 지시가 남아 있다(`:5`의 기록 표지 아래) |
| `agentflow-desk/AGENTS.md` | 5개 항목, 신·구 혼재 없음 | 이미 충족 |
| **`D:234`·`D:1065` ↔ `D:148`·`C:397`·`C:404`·`M0:247`** | 워커가 사람이 건넨 토큰으로 승인할 수 있다는 서술이 남아 있다. 같은 문서의 변경 목록과 계약, 시험은 반대다 | **정본 내부의 자기모순 → 채택 A1(§6)** |
| **`/Users/namdoo/CLAUDE.md:3-31`** | v1 `agent-flow` 관리 블록. `:6-13` "Before feature work… `agent-flow status`", `:19`의 `push-pr → pr-watch → merge`. 이 desk 세션에 프로젝트 지침으로 실제 주입됐다 | **desk `AGENTS.md` 3항(CI 금지, PR 전 확인)과 흐름이 다르다. 저장소 밖 → 보류(§7)** |

### 3.3 보관성 문서의 비격리 노출

| 대상 | 관찰 | 판정 |
|---|---|---|
| `agentFlow/docs/handoff/` | 112개 이상. 저장소 루트에 `.claudeignore`·`.ignore`·`.claude/settings*.json`이 없다(Glob은 `.gitignore`만 반환). `AGENTS.md:14`가 "보존된 인계 이력"이라 표시 | 읽기 격리 없음. 표지로만 구분 |
| `agentFlow/references/v1@b421c977/` | 읽기 전용 스냅샷이면서 **모든 개발 전 필수 대조 대상** | 보관이 아니라 하중을 받는 문서다. 읽기 차단은 규칙 위반이 된다 |
| `agentflow-desk/design/SPEC/notes/` | 8개. `AGENTS.md` 1항의 읽기 순서에 notes가 없다. ignore 파일 없음. 초안 2개가 최종본과 같은 폴더에 있다 | 읽기 순서로만 격리. 초안 본문은 U12 |

### 3.4 임의 대상 레포에서 `af scope exec` 워커의 읽기·컨텍스트 경계

**읽기 쪽에는 경계가 없고, 그것은 설계 결정이다.**

| 축 | 쓰기·비밀 | 읽기·컨텍스트 유입 | 직접 근거 |
|---|---|---|---|
| 워커 잎(desk) | Landlock이 쓰기 계열 권한만 다룬다(cgroup2 마운트 제외) | 제한 없음 | `C:422` |
| 호스트 설정 | 쓰기 분리를 보이지 못하면 발사 거부 | 해당 없음(쓰기 보호다) | `af:af-sandbox/src/protect.rs:1-21`, `:49-51` |
| verify·리뷰어 | deny-by-default | **열거한 읽기 집합만** | `profile.rs:4-6`, `:17-23` |
| 리뷰어의 레포 지침 | — | Codex는 `project_doc_max_bytes=0`·`skills.include_instructions=false`. 규칙 3이 레포 텍스트를 데이터로 선언. Claude는 U8 | `launch.rs:48-51`; `prompt.rs:61` |
| 워커의 레포 지침 | — | 프로바이더 CLI가 싣는다. 세션 입출력은 호스트의 것이다 | `D:233` |
| af가 조립하는 프롬프트 | — | 에이전트·사람 문자열은 suffix의 태그 블록에만, `&`·`<`·`>` 이스케이프 | `render.rs:18-21`, `:47`, `:257-268` |

**낭비의 상한(코드가 강제하는 것)**

| 낭비 | 막는 것 | 직접 근거 |
|---|---|---|
| 무한 반복 | fuel 상한, rework 라운드, `max_attempts` | `next.rs:642-648`, `:807-813`, `:1349-1356` |
| 같은 명령 반복 | 규칙 4와 명령 힌트(게이트 아님) | `render.rs:301`, `:1422-1425` |
| 범위 밖 수정 | `write_scope_violation` 기록(1단계 `enforcement: none`) | `write_scope.rs:1-5` |
| 워커의 긴 턴 | 30분 뒤 INBOX(B) | `M2:162` |
| 거짓 완료 | 불가(§2.4 G4) | `graph.rs:1391-1455` |

**`budget` 소진 주장은 호스트 세션 워커에는 성립하지 않는다.** `admission`은 `CostKind::Host`를 건너뛰고 "Host-session usage is intentionally outside this controller allowance"라고 적는다(`af:af-core/src/budget.rs:66`, `:83-85`). 곁길이 예산에 닿는 것은 제어기가 띄운 호출(리뷰어, managed 워커)뿐이다. 호스트 세션의 요금 폭주를 막는 장치는 M7의 비용 천장(A)으로 이미 배치돼 있다(`D:265`).

**`render()` 접두사 캐시 불변과의 정합.** prefix는 run id·seq·timestamp를 담지 않고 `(treatment, spec rev, node path)` 안에서 바이트가 같다(`render.rs:16-18`). 영상식 규칙("요청 안 한 TODO를 건드리지 마라")을 `rules()`에 더하면 `protocol_text()`가 바뀌어 treatment가 바뀌고 `RENDER_FORMAT`을 올려야 한다(`render.rs:42-44`, `:325-327`). 승격은 사전등록 가설 통과로만 한다(`agentFlow/AGENTS.md:55`). → 기각.

**판정**

- 읽기·컨텍스트 유입 공백은 실재한다. 근거: `C:422`.
- 메우지 않는다. 사유: ① 대상 레포의 `CLAUDE.md`는 그 레포 사용자의 정당한 지시다 ② 읽기 차단 훅은 "사전 차단 규칙을 두 개 밖으로 늘리지 않는다"(`agentFlow/AGENTS.md:40`)와 충돌한다 ③ 최악이 비용·재작업이라 §3.6의 질문에서 B다(`D:431-436`) ④ 우리 워커에서의 발생률 실측이 0이고 새 측정은 만들지 않는다(`D:454`, `D:264`).

---

## 4. 감사 3 — 엔티티-관계 홉 반증

홉 = 한 조회가 따라가는 관계의 수. 파일 안의 선형 fold는 0홉으로 센다.

| # | 조회 대상 | 최대 홉 | 경로 | 원장·SQLite 직독 | 직접 근거 |
|---|---|---|---|---|---|
| 1 | run의 단계·판정·완료 | 0 | run 원장 fold | 가능 | `D:330`; `next.rs:4-10` |
| 2 | `desired(run)` | 1 | run 원장·표지 → 저장소 제어 원장의 최근 `hold.set` | 가능 | `C:120-128` |
| 3 | attempt | 0 | `attempt.reserved` | 가능 | `D:337` |
| 4 | task 게이트 | 1 | `(task, attempt)` → 같은 이름의 cgroup 잎 | 가능(원장 + 커널) | `C:889` |
| 5 | 재작업 사유 | 1–2(파일 안) | 활성 invocation → 들어온 간선 → from invocation의 창. retry 역추적은 `hops < records.len()` | 가능(메모리 fold) | `render.rs:685-755` |
| 6 | provider 오류의 소유 호출 | 1 | `provider.error.call_id` → `cost.call` | 가능 | `next.rs:457-484` |
| 7 | 카드 ↔ run | 1 | `start.requested`가 `origin`과 미리 만든 `run`을 한 레코드에 담는다 | 가능 | `C:104`; `D:335` |
| 8 | `card_state` | 2 | origin → 최근 요청 → run → `pr.*`·잎(둘 다 run id 키) | 가능. 결과가 `af-board/1` 필드로 나온다 | `C:592-608`, `:236-251` |
| 9 | 프로젝트의 카드 목록 | 0 | `cards` 테이블의 `(project, key)` 한 행에 `run`·`card_state` | 가능(투영 DB) | `C:961-964` |
| 10 | 프로젝트 목록 | 0 | 전체 제어 원장 `project.added/removed` | 가능 | `D:341` |
| 11 | PM의 읽기 | 0–1 | 자기 프로젝트의 `af status`(안정 필드만) | 가능 | `D:1066`; `C:950-954` |
| 12 | Orchestrator의 읽기 | 1 | 프로젝트 목록 → 프로젝트별 board | 가능 | `D:1067`; `C:881` |
| 13 | 깨우기 중복 제거 | 0 | 키 `(project, origin, card_state)` | 가능 | `C:908` |
| 14 | INBOX(af 출처) | 0 | board에서 계산. 해소 동사는 같은 행의 `actions[].argv` | 가능 | `D:1090`; `C:937` |
| 15 | INBOX `conflict` | 0(쌍 비교) | WorkKey 동등. run별 `base_oid..완료 sha` diff의 교집합 | 가능(git) | `D:1080`, `D:1088` |
| 16 | 동시 실행 수 | 0 | 저장소의 살아 있는 run을 센다 | 가능 | `C:850` |
| 17 | GitHub PR | 1 + 외부 1 | run → `pr.opened{run, sha, number}` → GitHub(60초 polling). 병합은 `--match-head-commit` | 가능 | `C:106`, `C:843`; `D:1136` |
| 18 | 역할 세션 생존 | 0 | 역할 범위의 `cgroup.procs` | 가능(커널) | `D:344`; `C:877` |
| 19 | 워크플로우 그래프 | 메모리 | 내장 그래프의 지배자·SCC 계산. `core-stage1`은 노드 7개 | 해당 없음(코드 상수) | `graph.rs:974-1086`, `:1544-1574` |
| 20 | (M7) 이슈 → 카드 | 1 | `--origin issue:<저장소>#<번호>` 키 | SPEC 없음(개요만) | `D:260` |

**반증 결과**

- 최대 홉은 2이고(#8), 그 결과도 af가 계산해 평평한 필드로 낸다.
- 호스트의 저장은 테이블 4개와 `sessions`의 표시용 열 셋이 전부다(`C:960-965`, `C:971`). 채우는 법은 스냅숏 통째 교체 하나다(`C:967`).
- 의미 유사도 검색이 필요한 조회는 0건이다. Grep 적중은 cgroup `join`과 기각된 SQLite 체크포인트(`D:1295`)뿐이었다.
- 그래프 저장소는 `D:326`("이 표에 없는 곳에 상태를 두면 결함")에 걸리고, 투영이라면 T7(`D:222`)의 기존 투영 DB와 중복이다.

**판정: Data Graph / BigQuery Graph / GraphRAG는 오버엔지니어링이다. 기각.**

---

## 5. 감사 4 — 제어 경계 (Option A 대 Option B)

### 5.1 `af` 내부

| 제어 | A/B | 직접 인용 |
|---|---|---|
| 다음 단계 결정 | B | "`next()` reads ledger bytes and nothing else" (`next.rs:10`) |
| 사람 확인 대기 | B | "A pending spec delta withholds the run-scope forward edges" (`next.rs:696-697`). 구현 `:698-716` |
| 침묵은 승인이 아니다 | B | "silence is not 'no open decision'" (`next.rs:1428`) |
| revision 상한 뒤 진행 | B | 상한을 넘으면 `Blocked::RevisionCap`, ack만 올린다 (`next.rs:980-984`, `:956-964`) |
| 워커의 "끝났다" | B | 규칙 1은 문장이지만 강제는 `next()`다: 깨끗하고 sha가 바뀐 트리만 `exited` (`render.rs:296`; `next.rs:1408-1438`) |
| 완료 | B | done의 전제는 kind가 고정. "the done premise cannot be edited" (`graph.rs:187-193`, `:1432`) |
| 리뷰어 독립 | B + A 보조 | 격리 플래그와 Landlock이 경계다. 규칙문은 보조 (`launch.rs:29-60`; `prompt.rs:59-61`) |
| **사람 주체의 유도(`agentFlow` main)** | **A 잔여** | "a host session marker … (claude `CLAUDECODE`…) is the human at the chat" (`af:af-cli/src/principal.rs:5-7`). 환경 표지로 사람을 정한다 |
| **자기 결정에 답하지 않기** | **A 잔여** | "never answer your own decision"은 프롬프트 문장이다 (`render.rs:76`). 구현 검사는 U10 |

### 5.2 `af` 바깥 호스트 (desk 스펙)

| 주체 | 제어 | A/B | 직접 인용 |
|---|---|---|---|
| 사람 주체(M0) | cgroup 소속을 환경 표지보다 먼저 본다 | B | "환경 변수의 표지보다 먼저 본다" (`C:393`). 워커 잎은 "사람 주체가 아니다" (`C:397`) |
| 승인(M0) | 잎 안의 승인 거절 | B | "워커가 건네받은 토큰으로 대신 승인하는 길은 없다" (`C:404`). 시험 `test_worker_leaf_is_not_human` (`M0:247`), `test_surface_marker_ignored_in_scope` (`M1:154`) |
| Runner(M1) | 워커는 `af scope exec` 게이트를 지난다 | B | 상태 줄은 "자식의 `exec`를 허용하기 **전에**" 쓴다 (`C:160`) |
| 붙이기 루프(M1) | 상태 없는 반복. 대상은 투영의 `IDLE` 카드 | B | `C:563`; `M1:285`. 시험 `approval is not skipped`, `no continue string` (`M1:294-295`) |
| PM의 시작(M2) | 턴 출처를 처리기에서 검사 | B | "`provenance` 하나를 본다: `user`이고… 아니면 `needs_human`" (`M2:138`). 입력 경로는 lint `no-role-input-outside-wake` (`M2:137`) |
| PM의 직접 호출(M2) | cgroup으로 동사 제한 | B | `role-pm-*` 아래는 `status`·`start`뿐, "환경 변수로는 이 제한이 풀리지 않는다" (`C:881`). 시험 `M2:64`, `M2:66` |
| 진행 루프(M2) | `waiting.argv`를 그대로 부른다 | B | "무엇을 할지는 af가 정한다" (`M2:161`) |
| Orchestrator(M3) | `status`만. 출처를 실어 보낸다 | B | `C:881`; `M3:82`. 시험 `forbidden-role`, `turn-provenance`, `turn-cap-is-shared` (`M3:84`) |
| INBOX | af 출처 항목은 계산이다 | B | "'닫기'로 없앨 수 없고, 투영 DB를 지워도 다시 생긴다" (`D:1090`). 버튼은 `actions[].argv`를 그대로 부른다 (`C:937`) |
| 능력 보조에 기대지 않음 | — | B | B를 전부 끈 설정으로도 통과해야 한다(M2-9) (`M2:195`, `M2:209`) |
| **워커 잎의 `decision answer`** | "사용자의 말을 적는" 호출 허용 | **A 잔여(의도적)** | `C:405`. `D:1078`은 "`af decision answer`. **사람만.**" |

### 5.3 판정

- **M1–M3 스펙의 코드 전이가 Option A 위험을 닫았다.** 승인, 시작, 전이, 완료, 역할 동사 모두 코드와 cgroup 소속으로 강제되고 "끄면 실패" 시험이 붙어 있다.
- **잔여 1: `agentFlow` main의 사람 주체 유도.** 환경 표지 기반이다(`principal.rs:5-7`). desk M0의 계약 §5.3이 닫는다. M0 브랜치의 구현은 읽지 않았다.
- **잔여 2: 워커 잎의 `decision answer`.** 모델이 "사용자가 이렇게 말했다"고 적을 수 있는 길이 계약에 남아 있다(`C:405`). M-15로 좁힌 의도적 결정이다(`D:1570`). 답 뒤에는 새 트리가 있어야 노드를 떠난다는 코드 조건만 확인했다(`next.rs:1417-1427`). → **의도적 동결, 제안 없음.** 단 `D:1078`의 "사람만"과 `C:405`의 문구가 나란히 읽히지 않는다는 점은 A1의 범위에 넣는다.

---

## 6. 채택 권고 A1 — `DESIGN.md`의 워커 승인 경로 서술 정정 (문서만)

**사실**

| 줄 | 내용 |
|---|---|
| `D:148` (§0.2 변경 목록) | "워커가 건네받은 토큰으로 승인할 수 있다 → 승인은 잎 밖에서 사람이 부른다(기준 코드가 그렇다)" |
| `C:397`, `C:404` | 워커 잎이 할 수 없는 것에 "승인". "워커가 건네받은 토큰으로 대신 승인하는 길은 없다" |
| `M0:247`, `M1:154` | 잎 안의 `af continue --approve <잎 밖에서 받은 토큰>`이 거절되는 시험 |
| **`D:234` (T19 근거)** | "사람이 채팅으로 건넨 토큰으로 워커가 승인을 적는 기존 흐름은 막지 않는다(M-15)" |
| **`D:1065` (§6.3 권한 표)** | 워커가 할 수 있는 동사에 "사람이 건넨 토큰으로 `continue --approve`" |
| `D:1078` ↔ `C:405` | "`af decision answer`. 사람만" ↔ 워커 잎 안에서 되는 것에 `decision answer` |

**사유.** 같은 문서의 변경 목록·계약·시험이 한 방향이고 `D:234`·`D:1065` 두 줄만 반대다. 대상은 A부류 경계다. `AGENTS.md` 3항 때문에 구현 에이전트가 이 줄을 만날 때마다 멈추고 묻는다. `D:1570`은 리뷰 반영 이력 표라 손대지 않는다.

**필수 4항**

1. **`§3.6` 분류.** 새 장치가 아니다. 서술 대상인 "워커 잎은 사람이 아니다(T19)"는 **A**(`D:440`).
2. **B 제거 트리거.** B가 아니므로 해당 없음.
3. **배치와 무충돌.**
   - 배치는 **M0**(계약 §5.3, K3의 `M0:247`). 절차는 "7판 뒤의 변경"(`D:1748`, 선례 #63 = `1c2286e`).
   - 계약·코드·모델 무변경이라 `abort_model.py`·`gates_model.py` 재실행 대상이 아니다.
   - `render()` prefix 바이트와 `RENDER_FORMAT`(`render.rs:44`)에 영향이 없다.
   - UD1(`D:236-250`), R-1(`D:1036`), R1(`self-improving-loop-final-design.md:285`)과 무관하다. 측정 주장이 아니다.
4. **외부 검증 기준.**
   - 정답을 고정하는 자동 시험이 이미 있다: `test_worker_leaf_is_not_human`(`M0:247`), `test_surface_marker_ignored_in_scope`(`M1:154`).
   - 문서 불변량: `DESIGN.md`에서 `건넨 토큰` Grep 적중이 `:148`(변경 목록)과 §13 이력 표 밖에서 0건.

---

## 7. 결론 요약표

**채택 1건, 기각 32건, 보류 1건.**

| # | 항목 | 판정 | 사유 한 줄 | 직접 근거 |
|---|---|---|---|---|
| A1 | `DESIGN.md` 승인 경로 서술 정정 | **채택** | 정본 안의 자기모순. 계약과 시험이 이미 정답을 고정 | `D:148`, `D:234`, `D:1065`; `C:404`; `M0:247` |
| R1 | Option B 코드 강제 전이 도입 | 기각 | 이미 충족 | `next.rs:4-22` |
| R2 | 사람 검토 강제 정지 노드 | 기각 | 이미 충족 | `next.rs:656-716`; `C:404` |
| R3 | Routing·Loop 패턴 | 기각 | 이미 충족 | `graph.rs:1204-1221`, `:1265-1337` |
| R4 | Parallel 패턴 | 기각 | UD1 동결, V12가 거절 | `D:243`; `graph.rs:1126-1137` |
| R5 | Tree(역할 계층) | 기각 | M2·M3에 배치됨 | `C:877-881` |
| R6 | Google ADK / 그래프 엔지니어링 | 기각 | 미확인(U1), T17, V19 | `D:232`; `graph.rs:14-17` |
| R7 | Data Graph | 기각 | 최대 홉 2, 전부 직독 | §4; `C:592-608` |
| R8 | BigQuery Graph / GQL | 기각 | 미확인(U2), 상태 원본 표 위반 | `D:326` |
| R9 | GraphRAG / Vector RAG | 기각 | 유사도 조회 0건 | §4 |
| R10 | 그래프 투영 저장소 | 기각 | 기존 투영 DB와 중복 | `D:222`; `C:960-967` |
| R11 | 자사 저장소 낡은 TODO 정리 | 기각 | 대상 0건 | §3.1 |
| R12 | 대상 레포 TODO 정리 에이전트 | 기각 | 감산 프리셋·신선도 감사 후보와 중복 | `software-factory-analysis.md:100-102` |
| R13 | presubmit TODO 분석기 | 기각 | 이미 충족 | `comment.rs:511-531` |
| R14 | `TODO(<괄호>)` 꼴도 판정하도록 강화 | 기각 | 소유자 있는 TODO 통과는 유지 계약(원장 #39) | `comment.rs:523-528`; `tests/test_hooks.py:1140` |
| R15 | render 규칙에 "미요청 TODO 무시" 추가 | 기각 | treatment 변경. 사전등록 없이 승격 불가 | `render.rs:325-327`; `agentFlow/AGENTS.md:55` |
| R16 | "앱 코드 우선" 규칙 | 기각 | 자사는 정본을 정함. 대상 레포는 사용자 것 | `agentFlow/AGENTS.md:20`; `D:233` |
| R17 | 티켓 상태 줄 | 기각 | 상태는 원장의 함수 | `D:326`, `D:336` |
| R18 | 빌드마다 커밋, 작업마다 새 세션 | 기각 | 이미 충족 | `next.rs:1408-1438`; `D:228` |
| R19 | 메모리 만료·정리 장치 | 기각 | 메모리 엔진 자체가 없다 | `agentFlow/AGENTS.md:46`; `D:224` |
| R20 | 아카이브 읽기 차단 훅 | 기각 | 필수 읽기와 충돌, 사전 차단 규칙은 둘 고정 | `agentFlow/AGENTS.md:23-24`, `:40` |
| R21 | `/sweep` 스킬·검증 서브에이전트 | 기각 | 미확인(U3). 표면은 기존 `af skill` | `self-improving-loop-final-design.md:38-40` |
| R22 | 워커 잎 읽기 경계 | 기각 | 최악이 비용(B). 발생률 실측 0 | `C:422`; `D:431-436` |
| R23 | 워커용 "레포 텍스트는 데이터" 규칙 | 기각 | 대상 레포 지침은 정당한 지시. R15와 같은 treatment 문제 | `render.rs:47`; `prompt.rs:61` |
| R24 | `write_scope_violation` enforce 승격 | 기각 | 프로필 변경 절차로만 올린다. 근거 실측 없음 | `write_scope.rs:4-5`; `D:441` |
| R25 | 곁길 발생률 측정 캠페인 | 기각 | 새 측정 금지. M7의 원장 집계로 충분 | `D:454`, `D:264` |
| R26 | 호스트 세션 토큰을 controller budget에 포함 | 기각 | 의도적 제외. 비용 천장은 M7에 A로 배치됨 | `budget.rs:66`, `:83-85`; `D:265` |
| R27 | Context Rot 대응 추가 장치 | 기각 | render 상한과 overflow 차단으로 충족 | `next.rs:1092-1121`; `render.rs:51-65` |
| R28 | haystack 구조(섞기) 결과 적용 | 기각 | 도메인 불일치 | `CR:264-265`, `CR:433` |
| R29 | `agentFlow` `AGENTS.md`·`CLAUDE.md` 혼재 정리 장치 | 기각 | 표지로 격리됨. 잔여(`AGENTS.md`에 11-08 재개 줄 없음)는 안전 방향이고 자동 검증 기준이 없다 | `agentFlow/CLAUDE.md:3`, `:11`; `agentFlow/AGENTS.md:5-7` |
| R30 | `docs/handoff/`·`notes/` 격리 장치 | 기각 | 표지와 읽기 순서로 구분. 차단은 R20과 같은 충돌 | `agentFlow/AGENTS.md:14`; desk `AGENTS.md` 1항 |
| R31 | `agentFlow` main의 사람 주체 유도 변경 | 기각 | desk M0 계약 §5.3이 이미 닫는다 | `principal.rs:5-7`; `C:393-404` |
| R32 | 워커 잎 `decision answer` 차단 | 기각 | M-15의 의도적 결정. 구현은 U10 | `C:405`; `D:1570` |
| H1 | `/Users/namdoo/CLAUDE.md:3-31`의 v1 `agent-flow` 블록 | **보류** | 두 저장소 세션에 실제 주입되는 다른 흐름의 지시. 저장소 밖이고 다른 프로젝트의 의존 여부를 모른다 | `/Users/namdoo/CLAUDE.md:6-13`, `:19`; desk `AGENTS.md` 3항 |

**결정 요청 (H1):** `~/CLAUDE.md`의 `<!-- agent-flow:start -->` 블록을 홈에 그대로 둘지, v1을 쓰는 프로젝트 폴더로 옮길지 정해 주세요.
