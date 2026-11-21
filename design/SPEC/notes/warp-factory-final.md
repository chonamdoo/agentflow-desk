<!--
date: 2026-11-21
participants: claude-fable-5-2 (high) — warp-factory-fable52.md; gemini-4-carbon-high via agy — warp-factory-carbon-high.md
method: same frozen input bundle, independent passes, verdict diff by script, disagreements settled against source (no majority vote)
baselines: agentflow-desk@e74bfed (design v7 + design changes #62–#65); agentFlow feat/afdesk-m0-integrated@b78dbc44; feat/afdesk-m0-k6-abort@c17c1d81 (pre-integration)
-->

# Warp "Engineer Your Coding Agents Like Any Other System" — 주장별 판정과 클라우드 목표 기준 재판정 (최종)

**현재 설계 기준: 채택 0건, 일부 14건, 이미 있음 5건, 거부 9건, 범위 밖 1건, 판정 없음 11건.**
**클라우드 최종 목표 기준(§5): 채택 후보 3건(T14 원격 af 호출, W14 원격 러너 승격, T10 워커 대화 보관). 셋 다 사람 결정 필요.**
**부수 발견: `CONTRACTS.md` §2.3(취소 의사 표지와 commit gate)의 본문이 v7에서 §23 본문으로 덮였다. 두 모델이 각자 찾았고 원문으로 확인했다(§6.1).**

## 0. 결론

1. **Warp에서 새로 들일 메커니즘은 현재 설계 기준으로 없다.** Warp 고유의 핵심(LLM-as-a-judge Scorer, 실패 임계치로 발동하는 자기 개선 PR, 과거 과제 유료 재실행 벤치, 권고형 리뷰, 자연어 전이, 자연어 모델 라우터)은 모두 거부했다. 거부 근거는 이미 있는 결정(`run.done` 원칙, `DESIGN.md` §0.8의 지표 규칙, self-improving-loop 합의)이다. Fable이 낸 채택 2건(T19, S02)의 차이점(제안마다 근거 run 연결)은 이미 합의본의 `evidence` 필수 필드(`desk/design/SPEC/notes/self-improving-loop-final-design.md:329`)에 있다.
2. **Warp가 드러낸 desk의 약점은 넷이다(§4.1).** 병합 뒤 결과 지표가 없다(14일 revert). 판정에 들어가는 리뷰어 LLM 2명을 사람 판정과 대조하는 절차가 없다. 시험 통과 뒤의 과잉 변경을 기계로 견제하는 장치가 관찰 전용뿐이다. `DC-1a`(#65)가 아직 통합본 코드에 없다.
3. **desk가 구조적으로 강한 곳은 중단이다(§4.2).** Warp 문서는 pending run 취소에 409를 돌려주고 "기다렸다 다시 하라"고 한다(`docs:177-188`). desk는 genesis 전 요청도 묘비로 즉시 취소한다. 클라우드로 가도 이 차이는 지켜야 할 핵심이다.
4. **클라우드 목표와 7판 구조는 방향이 맞다(§5).** Claude·Codex의 "어디서든 같다"는 "실행 코어 하나 + 상태는 한 곳 + 클라이언트는 같은 프로토콜"이다. desk는 앞의 둘(af 단일 코어, P5 상태 뿌리 고정)을 이미 갖고 있다. 빠진 것은 af 동사를 원격으로 나르는 길, 그 길이 끊길 때의 중단 규칙, 서버에서의 인증(UD2) 셋이다.

## 1. 원재료와 방법

- **원재료.** 발표정리 HTML(2차 자료)은 색인으로만 썼다. 판정의 근거는 다음 원본이다.
  - YouTube `0LeT996Hz3E` 자동 자막(en-orig, 18:30, 2026-11-20 공개, AI Engineer Code Summit)
  - 발표 화면 1920×1080 프레임 18장
  - Warp 공식 문서 전체 `https://docs.warp.dev/_llms-txt/factories.txt`(2026-11-21 받음, 962 KB). 인용은 `docs:<줄>`
  - 공개 예제 `github.com/warpdotdev/warp-factory-examples@76f0f06f`. 인용은 `ex:<경로>`
  - `warp.dev/factories` 제품 페이지와 블로그 6편. 인용은 `www:<파일>`
  - 클라우드 비교용: Claude Code 문서 `code.claude.com/docs/en/claude-code-on-the-web`(`sources/claude_web.md`), OpenAI "Unlocking the Codex harness"(`sources/codex_harness.md`)
- **주장 원장.** 40개(발표 T01–T21, 화면 S01–S05, 문서 W01–W14). `warp-factory-claims.md`에 있다. 그 파일의 `transcript.md`·`screenshots/`·`sources/` 경로는 분석 묶음(`/tmp/warp-af/`) 기준이다. 자막 전문과 문서 사본은 제3자 저작물이라 커밋하지 않았다.
- **독립 분석 둘.** 같은 프롬프트와 같은 고정 입력을 주고 서로의 결과를 보지 않게 했다. 둘 다 읽기 전용이다.

| 모델 | 플래그 | 시간 | 인용 | 깨진 인용 |
|---|---|---|---|---|
| Fable 5.2 high | `claude -p --model claude-fable-5-2 --effort high --permission-mode plan --tools Read,Grep,Glob` | 651초, $9.05 | 251 | 0 |
| Carbon high | `agy -p --model gemini-4-carbon-high --effort high --mode plan` | 1,355초, 출력 116,388 토큰 | 481 | 0 |

- **합치기.** `check.py`로 두 판정표를 비교했다. 40건 가운데 35건이 같았다. 어긋난 5건은 다수결이 아니라 원문으로 정했다(§3).
- **인용 표기.** `desk/` = 이 저장소 `e74bfed`, `af-int/` = agentFlow `b78dbc44`, `af-k6/` = agentFlow `c17c1d81`(통합 전).

## 2. 최종 판정표

| ID | 최종 | Fable | Carbon | 요지 | prior |
|---|---|---|---|---|---|
| T01 | NA | NA | NA | 의견(사람 처리량 한계) | — |
| T02 | NA | NA | NA | 의견(조직 거버넌스) | — |
| T03 | NA | NA | NA | 정의의 부정형 | — |
| T04 | NA | NA | NA | 정의. 구성 요소는 T05, T17–T20에서 판정 | — |
| T05 | PARTIAL | PARTIAL | PARTIAL | 흐름 그래프·프로필·정책은 선언 파일이고 시작 때 pin한다(`af-int/assets/compositions/core-stage1/1.yaml:4-23`). 트리거 선언은 꺼 뒀고(`desk/design/DESIGN.md:224`) 저장소 목록은 선언이 아니라 제어 원장 레코드다(`desk/design/SPEC/CONTRACTS.md:750`) | graphs-distraction X1 |
| T06 | PARTIAL | PARTIAL | PARTIAL | git 추적 + run마다 pin이라 분기·되돌리기는 커밋으로 된다. 에이전트가 정의 변경을 제안하는 길은 M7이고 SPEC이 없다(`desk/design/DESIGN.md:256`) | self-improving §1 |
| T07 | NA | NA | NA | 의견 | — |
| T08 | NA | NA | NA | 의견. 측정 부재는 §4.1 | — |
| T09 | NA | NA | NA | 도구 목록. Warp도 A/B는 아직 없다고 적는다(`www:…warpbench.md:63`) | — |
| T10 | PARTIAL | PARTIAL | PARTIAL | 단계·증거·리뷰 사본·verify 영수증·비용은 원장에 남는다. 워커 대화는 호스트 것이고 없어져도 된다(`desk/design/DESIGN.md:345`). 화면·영상 증거는 없다. **클라우드 기준 재판정 §5.3** | — |
| T11 | PARTIAL | PARTIAL | PARTIAL | verify·리뷰어는 Landlock, 워커는 cgroup 수명 범위뿐이고 파일 격리는 M7 `DC-1b`(`desk/design/SPEC/CONTRACTS.md:44`). 등급 C·D는 보증이 내려간다 | — |
| T12 | HAVE | HAVE | PARTIAL | §3 | graphs-distraction X24·X25 |
| T13 | NA | NA | NA | 의견 | — |
| T14 | PARTIAL | PARTIAL | PARTIAL | JSON CLI와 board가 API 노릇을 하고 PM은 MCP 도구로 af를 부른다. 원격 접속·Slack·Linear는 없다. **클라우드 기준 재판정 §5.3** | software-factory §3.4 |
| T15 | PARTIAL | PARTIAL | PARTIAL | T05와 같다. 여러 저장소를 한 정의에 묶는 선언은 없다 | — |
| T16 | OUT | OUT | OUT | 팀 실시간 보기는 단일 사용자 제품의 범위 밖(`desk/design/DESIGN.md:201`, `desk/design/DESIGN.md:224`) | — |
| T17 | PARTIAL | PARTIAL | PARTIAL | `af cost`는 있다(`af-int/crates/af-cli/src/cost.rs:21-32`). `af metrics`는 이름만 예약(`af-int/crates/af-cli/src/main.rs:163`)이고 M7이다. 호출 하나라도 `usd`가 없으면 합계가 `null`이다(`af-int/crates/af-cli/src/cost.rs:216-221`). 구독형 실행이 그 경우라는 것은 Carbon의 주장이고 확인 안 함 | self-improving §4.1 |
| T18 | REJECT | REJECT | REJECT | 온라인 LLM 채점을 신호로 쓰지 않는다. 판정은 실행된 게이트와 `run.done`, 지표는 원장 fact만 | self-improving §2.6 |
| T19 | REJECT | ADOPT | REJECT | §3 | self-improving §2.2·§4 |
| T20 | PARTIAL | PARTIAL | REJECT | §3 | self-improving §2.7 |
| T21 | NA | NA | NA | 홍보 | — |
| S01 | PARTIAL | PARTIAL | PARTIAL | 7층 중 05 Orchestration은 상태 기계로 더 엄격하게 있다. 03 LLM 라우팅·04 Scorer는 거부, 01 RBAC·벡터 메모리는 단일 사용자라 밖 | — |
| S02 | PARTIAL | ADOPT | PARTIAL | §3 | self-improving §2.1·§4.2 |
| S03 | NA | NA | NA | 수치. 어긋남 둘: 제목 "review rate" vs 본문 "14일 안 revert"; $55→$18(병합 PR당) vs WarpBench 글 $80→$30. 독립 근거 없음 | — |
| S04 | REJECT | REJECT | REJECT | LLM 사후 채점이라 T18과 같다. 화면 3행은 `Insufficient evidence`(0.5)가 `Pass`로 표시된다(`screenshots/14_14-18_scorers-redundant-tests.jpg`). desk의 "미실행은 통과가 아니다"와 반대 방향이다 | self-improving §2.6 |
| S05 | NA | NA | NA | 수치. 과제 29개, 2개 모델은 28/29 채점, 세로축 87.2–97.2%. 모델 간 차는 과제 2개 남짓이다 `[추정]` | — |
| W01 | REJECT | REJECT | REJECT | 권고형 리뷰. desk의 리뷰는 판정기이고 승인 2건 미만이면 done 전제가 안 선다(`af-int/crates/af-core/src/next.rs:2175-2177`) | — |
| W02 | HAVE | PARTIAL | HAVE | §3 | — |
| W03 | HAVE | HAVE | HAVE | 그래프·스킬·프로필·정책을 시작 때 pin(`af-int/crates/af-core/src/record.rs:1409-1424`) | self-improving §2.3 |
| W04 | PARTIAL | PARTIAL | PARTIAL | "스스로 채택하지 않는다"는 규칙 4(`desk/design/DESIGN.md:451`)로 있다. 제안 자체는 M7이고 대상은 B로 좁다 | self-improving §2.2 |
| W05 | REJECT | REJECT | REJECT | 재실행 벤치의 채점이 LLM-as-a-judge(`www:…warpbench.md:47`). 수치(69%→87%, $80→$30, $2,130.57)는 판정 없음 | self-improving §2.6·§2.7 |
| W06 | REJECT | REJECT | REJECT | 사후 LLM 분류기. "PR 자기 설명이 아니라 이슈 본문으로 판정"은 리뷰어 입력 구성으로 이미 강제된다(`af-int/crates/af-review/src/prompt.rs:10-14`) | self-improving §2.6 |
| W07 | REJECT | REJECT | REJECT | 예약 검사가 run을 시작하는 방식은 출처 규칙(`desk/design/SPEC/CONTRACTS.md:912-916`) 위반 | self-improving §4.2 `DC-6` |
| W08 | REJECT | REJECT | REJECT | 자연어 전이. `next()`는 원장 바이트만 읽는 순수 fold(`af-int/crates/af-core/src/next.rs:27-28`) | — |
| W09 | HAVE | HAVE | HAVE | 사람 대기 셋(승인·결정·spec), 승인은 범위 밖의 사람만, 병합도 사람(`desk/design/SPEC/CONTRACTS.md:406`) | — |
| W10 | HAVE | HAVE | HAVE | 프롬프트 지침이 아니라 구조다. 못 돌린 것은 `unavailable` fact로 남는다(`af-int/crates/af-cli/src/verify.rs:25-26`) | — |
| W11 | PARTIAL | PARTIAL | PARTIAL | observe → 사람이 올림 → 내림 순서는 있다(`desk/design/SPEC/M6.md:115-118`). Scorer 대조 단계와 후보 벤치는 없다 | self-improving §4.3 |
| W12 | PARTIAL | PARTIAL | PARTIAL | 리뷰어 2명·두 프로바이더(`af-int/crates/af-review/src/launch.rs:17`). "구현 모델과 달라야 한다"는 명시 규칙은 없다 | — |
| W13 | REJECT | REJECT | REJECT | 자연어 라우팅 대신 이름 붙은 프리셋과 고정된 `exec_args`(`desk/design/SPEC/CONTRACTS.md:756`) | — |
| W14 | PARTIAL | PARTIAL | PARTIAL | run마다 통합 워크트리와 cgroup 범위. Docker·원격 러너는 M7. **클라우드 기준 재판정 §5.3** | — |

## 3. 불일치 5건의 해소 (원문으로 정함)

| ID | Fable | Carbon | 최종 | 원문 확인 |
|---|---|---|---|---|
| T12 | HAVE | PARTIAL | **HAVE** | 어댑터가 있는 호스트는 다섯 다다: `ADAPTERS = KNOWN_HOSTS`(`claude`, `codex`, `omp`, `pi`, `generic`, `af-int/crates/af-host/src/lib.rs:26-44`). 주장은 "여러 모델·하네스를 지원하라"이고 지원은 있다. Carbon의 지적(`omp`·`pi`는 미측정이라 기본 풀 밖)은 "시험할 자유도"의 문제로 T20에 속한다 |
| T19 | ADOPT | REJECT | **REJECT** | Warp의 형태(에이전트가 정의에 PR을 연다, 예약 검사가 run을 시작한다)는 두 모델 다 계약 충돌로 봤다. Fable이 채택한 변형(B 한정 글 제안 + 사람이 옮김)은 이미 합의본에 있고, Fable이 새 차이로 든 "제안마다 근거"도 합의본의 필수 필드 `evidence`(`desk/design/SPEC/notes/self-improving-loop-final-design.md:329`)에 있다. 새로 들일 것이 없다. Fable의 시험 `test_proposal_without_ledger_evidence_is_not_listed`는 M7 SPEC을 쓸 때의 후보로만 남긴다 |
| S02 | ADOPT | PARTIAL | **PARTIAL** | T19를 따른다. INBOX는 M1에 있고(`desk/design/SPEC/M1.md:305`), 제안함은 M7 합의본에 설계돼 있다 |
| T20 | PARTIAL | REJECT | **PARTIAL** | 고정 과제에 arm을 바꿔 비교하는 평가 하네스가 코드에 있다: 스킬 `on`/`native`/`off` 세 arm(`af-int/evals/skills/corpus/AUTHORING.md:4-7`), 예산 없이는 거부하는 midrun(`af-int/evals/midrun/__main__.py:9-18`). 없는 것은 "자기 과거 run을 재실행하는 벤치"이고, 이것은 거부가 아니라 **보류**(`DC-3` + 사용자 예산 승인, `desk/design/SPEC/notes/self-improving-loop-final-design.md:253`)다. `desk/design/DESIGN.md:454`("새 측정 계획이나 유료 실험은 만들지 않는다")는 v7 범위의 규칙이다 |
| W02 | PARTIAL | HAVE | **HAVE** | board는 `pr_merged`일 때만 `MERGED`이고 `run.done`은 `READY_TO_MERGE`까지다(`af-int/crates/af-cli/src/board.rs:65-73`). "handoff만으로는 완료가 아니다"는 계약과 코드에 있다. `pr.merged`를 쓰는 `af merge`는 M2 계약(`desk/design/SPEC/CONTRACTS.md:849-855`)이고 통합본에는 아직 없다. 의미 차이: Warp의 완료는 병합 알림이고, desk의 run 완료는 그보다 앞선 검증된 `run.done`이다 |

## 4. 반대 방향

### 4.1 Warp가 드러낸 desk의 약점

1. **병합 뒤 결과 지표가 없다.** 계획된 지표(`desk/design/DESIGN.md:261`)는 채택된 변경, 재작업, 비용, 사람 개입 횟수다. `run.done`이 맞았는지를 사후에 재는 것이 없다. Warp가 쓴 "14일 안 명시적 revert 비율"(S03 ②)은 LLM 없이 git으로 계산된다. M7 지표를 정할 때 후보로 둔다(두 모델 공통).
2. **판정에 들어가는 LLM을 검증하는 절차가 없다.** `run.done` 전제에 리뷰어 승인 2건이 있다(`af-int/crates/af-core/src/next.rs:2175-2177`). Warp는 Scorer를 쓰기 전에 "직접 몇 건 채점해 판정과 대조하라"고 한다(`docs:2623`, W11). desk의 리뷰어에는 같은 대조가 없고, 평가는 UD5(c)로 미뤄져 있다(`desk/design/DESIGN.md:207`). (Fable)
3. **시험을 통과하는 과잉 변경을 기계로 견제하지 못한다.** LLM 채점은 거부했지만 그 자리를 메울 기계 장치가 관찰 전용 `write_scope_violation`뿐이고(`af-int/crates/af-cli/src/summary.rs:63-74`), diff 크기 게이트는 없으며, #149도 미병합이다(`desk/design/SPEC/M6.md:25`). (Carbon)
4. **`DC-1a`(#65)가 통합본에 없다.** `skill_apply::ready()`는 여전히 `== Principal::Ci`만 거부한다(`af-int/crates/af-cli/src/skill_apply.rs:88-94`). 계약은 `desk/design/SPEC/CONTRACTS.md:408-411`에서 닫았다. M0 구현 쪽 작업 항목이다(두 모델 공통).
5. 그 밖에 한 모델만 든 것: 워커 대화·화면 증거가 개선 루프의 원재료로 좁다(Fable, §5.3 T10에 반영). 여러 저장소에 걸친 작업 단위가 없다(Carbon, `desk/design/SPEC/M3.md:22`. 의도적 제외).

### 4.2 desk·agentFlow가 구조적으로 강한 곳 (이전 노트에 없는 것만)

| 축 | Warp (원문) | desk·agentFlow |
|---|---|---|
| 시작 전 취소 | pending task 취소는 409, "in progress가 될 때까지 기다려 다시 하라"(`docs:177-188`). 외부 오케스트레이터 모드에서는 워커를 멈춰도 외부 런타임이 받은 task는 취소되지 않는다(`docs:3129`) | `start.requested` 선할당과 묘비로 genesis 전 요청도 즉시 취소·수거(`desk/design/SPEC/CONTRACTS.md:204-209`, `af-int/crates/af-cli/src/abort_request.rs:141-198`). 실행 중 취소는 표지 + commit gate(`af-k6/crates/af-cli/src/store.rs:126-187`, 통합 전) |
| 리뷰의 지위 | "Its verdict is advisory"(`docs:2352`). 사람 병합 강제는 제품 밖 branch protection에 맡긴다 | 리뷰는 done을 지배하는 판정기(`af-int/crates/af-core/src/graph.rs:1680-1688`). 병합 요청에 기대 sha(`desk/design/SPEC/CONTRACTS.md:854`) |
| 교차 모델 리뷰 | 리뷰어 프롬프트는 "You run on a different model"이라 쓰지만 설정은 `model: auto-genius`, 구현자는 팩토리 기본 `model: auto`(`ex:examples/02-sdlc-issue-to-pr/agents/reviewer/agent.md:4`, `ex:…/factory.yaml:21`). 실제로 다른 모델이 되는지는 라우터에 달렸다 `[추정]` | 리뷰어 풀이 두 프로바이더(`af-int/crates/af-review/src/launch.rs:17`), 승인 2건 미만 그래프는 등록 거부(`af-int/crates/af-core/src/graph.rs:1725-1743`) |
| 미실행의 처리 | "unrun check를 통과라 하지 말고 보고하라"는 프롬프트 지침(`docs:2147`). Scorer 화면에서 `Insufficient evidence`가 `Pass` | 영수증 없으면 `Error`, 실행 시험 0건이면 `Fail`(`af-int/crates/af-evidence/src/gate.rs:70-139`) |
| 전이와 라우팅 | "first transition whose prose condition matches"(`docs:2336`), 자연어 라우터 | 순수 fold `next()`(`af-int/crates/af-core/src/next.rs:1-30`), 고정된 `exec_args` |
| 외부 에이전트 접근 | "Factory MCP has no read-only or per-factory scopes"(`docs:1618`). Direct backend는 경로 이탈을 프롬프트 지시로 막는다(`docs:2961`, `docs:3050`) | 역할별 동사 화이트리스트(`desk/design/SPEC/CONTRACTS.md:892`), 워크트리 cwd 강제 |

## 5. 클라우드 최종 목표 기준 재판정 (2026-11-21 사용자 지시)

사용자 지시(원문): "cli형태 맥앱 형태 최종은 서버에서 돌아가게 하는게 목표야", "클라우드 환경이라는거지", "어디서든 동일하게 동작해야해 클로드 코덱스가 그러잖아".

지금 설계(`desk@e74bfed`)는 이것을 **M7 북극성의 한 요소**("원격 러너 = VM 검증 환경", `desk/design/DESIGN.md:266`)로만 두고, 착수 조건에 UD2 재결정을 걸어 두었다. 이 절은 그 지시를 기준으로 위 판정을 다시 본 것이다. **계약을 바꾸지 않았다.** 바꿔야 할 곳은 §5.4에 "사람 결정 필요"로 모았다.

### 5.1 Claude·Codex는 "어디서든 같다"를 어떻게 만드는가 (원문 확인)

| 제품 | 방식 | 근거 |
|---|---|---|
| Codex | 웹, CLI, IDE, macOS 앱이 **같은 harness**를 쓴다. 클라이언트와는 App Server(JSON-RPC, 양방향)로 말한다. thread는 서버 쪽에 남아 다시 붙으면 같은 타임라인을 그린다 | `sources/codex_harness.md:38`, `:52-54`, `:63` |
| Claude Code | cloud session은 클라우드 VM에서 도는 **같은 Claude Code 세션**이다. 노트북을 닫아도 돌고, 어느 기기에서든 보고 조종한다. 터미널의 `--cloud`로 시작하고 `--teleport`로 터미널에 당겨 온다. **넘기기는 한 방향**(클라우드 → 터미널)이고, VM은 로컬 체크아웃이 아니라 GitHub 원격의 현재 브랜치를 clone한다 | `sources/claude_web.md:13-15`, `:86`, `:96` |
| Warp Factories | 정의 파일이 같고 runner만 바뀐다(Warp-hosted, self-hosted Direct·Docker·Kubernetes). 도는 일은 시작할 때의 Blueprint를 끝까지 쓴다 | `docs:2681`, `docs:2765`, `docs:2352`(W03) |

공통 형태: **실행 코어 하나 + 상태는 코어가 있는 곳 한 군데 + 클라이언트는 어디서든 같은 프로토콜.** 세션은 이동하지 않거나 한 방향으로만 넘어간다.

### 5.2 desk 구조와의 대응

desk는 이미 같은 형태의 절반을 갖고 있다.

| 공통 형태 | desk의 대응 | 상태 |
|---|---|---|
| 실행 코어 하나 | "상태를 바꾸는 것은 af 동사뿐", 코어는 af 하나(`desk/design/SPEC/IMPLEMENTER-GUIDE.md:11`) | **있음** |
| 상태는 한 군데 | P5: 저장소는 자기를 등록한 상태 뿌리를 기억하고 다른 뿌리의 호출을 거부한다(`desk/design/SPEC/CONTRACTS.md:590`) | **있음.** Claude의 "세션은 한 곳에 산다"와 같은 규칙이다 |
| 같은 프로토콜 | P1: 화면 조작 = af 호출 하나, 같은 `argv`를 터미널에서 치면 같은 바이트(`desk/design/SPEC/CONTRACTS.md:586`) | **같은 기계에서만.** 호출기는 로컬 프로세스를 띄운다(`desk/design/SPEC/CONTRACTS.md:548-563`) |
| 클라이언트가 원격 | 서버는 127.0.0.1에만 바인딩하고 원격 접속은 끈다(`desk/design/DESIGN.md:224`, `desk/design/DESIGN.md:1221`, `desk/design/SPEC/M1.md:318`) | **없음(의도적으로 끔)** |
| 코어가 서버에서 무인으로 돈다 | UD2: 구독 로그인은 본인 컴퓨터에서 공식 CLI로만, 무인 서버는 설계에서 막는다(`desk/design/DESIGN.md:201`) | **막혀 있음(사용자 결정)** |
| 실행 환경 | 고장 모델은 등급 A(cgroup v2, Landlock, 로컬 FS, 같은 uid)를 가정한다(`desk/design/SPEC/CONTRACTS.md:30`) | **클라우드 Linux가 오히려 맞는 곳이다.** macOS는 등급 C로 내려간다. 일반 사용자 등급 A 설치는 M4 K16(`desk/design/SPEC/M4.md:17`) |

결론: **af를 코어로 둔 7판 구조는 클라우드 목표와 방향이 맞다.** 새로 필요한 것은 코어가 아니라 (1) af 동사를 원격으로 나르는 길, (2) 그 길이 끊길 때의 중단 규칙, (3) 서버에서의 인증, 셋이다.

### 5.3 Warp 주장의 재판정 (클라우드 기준에서 바뀌는 것만)

| ID | 지금 판정 | 클라우드 기준 | 이유 |
|---|---|---|---|
| T14 | PARTIAL | **ADOPT (사람 결정 필요)** | "API first"가 선택이 아니라 전제가 된다. 형태는 Codex App Server처럼 **af 동사 `argv`를 그대로 나르는 원격 호출 하나**여야 P1이 유지된다. 새 동사나 서버 쪽 해석을 만들면 IMPLEMENTER-GUIDE §3의 "두 번째 코어 금지"에 걸린다 |
| W14 | PARTIAL | **ADOPT (M7 → 목표 경로로 승격, 사람 결정 필요)** | 원격 러너가 북극성의 한 요소에서 최종 배치가 된다. 이미 정한 규칙(VM 안팎 af 같은 판, 컨테이너보다 VM 먼저)을 그대로 쓴다(`desk/design/DESIGN.md:266`) |
| T10 | PARTIAL | **ADOPT 후보** | 워커 대화는 "호스트의 것, 없어져도 된다"(`desk/design/DESIGN.md:345`). 클라우드에서는 VM을 지우면 대화도 사라진다. 판정에는 필요 없지만(원장이 판정한다) 개선 루프와 사람의 사후 확인에는 남겨야 한다. 원장 밖의 보관으로 두고 판정 입력으로 쓰지 않는다 |
| T16 | OUT | OUT 유지 + "어느 기기에서든 보기"는 범위 안 | 팀 실시간 보기는 단일 사용자라 그대로 범위 밖이다. 본인이 휴대폰·다른 컴퓨터에서 보는 것은 RESEARCH U4가 미결로 남긴 항목이고, 클라우드 목표에서는 필수가 된다 |
| T11 | PARTIAL | PARTIAL, 무게 증가 | 서버의 Linux는 등급 A가 자연스럽다. 워커의 파일 격리(`DC-1b`, M7 `G7`, `desk/design/SPEC/CONTRACTS.md:44`)는 클라우드에서 같은 uid의 다른 프로젝트까지 닿을 수 있어 선행 조건이 된다 |
| W03 | HAVE | HAVE | run pin은 위치와 무관하다. Claude의 "VM은 원격 브랜치를 clone한다"와 대응하려면 run의 기준 sha가 서버 쪽 체크아웃에 있어야 한다(로컬에서 커밋한 것은 push가 먼저다) |

### 5.4 사람 결정 필요 (계약과 충돌하는 곳)

1. **UD2 재결정.** 서버에서 무인으로 도는 워커의 인증 수단. 선택지: (a) API 키(호출별 과금), (b) 사용자 소유 서버를 "본인 컴퓨터"로 보고 구독 로그인(약관 확인 안 함, `desk/design/DESIGN.md:201`이 피하려던 위험). 이 설계가 법률 판단을 하지 않는다는 원칙은 그대로다.
2. **원격 경계의 중단 규칙.** 지금의 접수는 "원장이 있는 기계에서 표지 공개 + 디렉터리 `fsync`"다(`desk/design/SPEC/CONTRACTS.md:490`). 클라이언트와 서버 사이가 끊기면 클라이언트는 접수할 수 없다. DESIGN은 이것을 "화면에 미접수 + 대역 밖으로 VM 정지"로 적었고 모델 변이 하나로 확인한다고만 했다(`desk/design/DESIGN.md:266`). **AGENTS 규칙 5에 따라 코드 전에 `design/model/abort_model.py`에 네트워크 분리를 넣고 반례 0을 봐야 한다.**
3. **원격 접속 켜기.** T9·G9(127.0.0.1 고정)를 뒤집는다. 인증 방식(CodeDen의 비밀번호 + PWA, t3code의 Tailscale·페어링, RESEARCH U4)을 고른다.
4. **M7의 순서.** 지금 "원격 러너"의 착수 조건은 M4·M6 종료와 UD2 재결정이다(`desk/design/DESIGN.md:266`). 최종 목표라면 M0–M3을 바꿀지, 착수 조건만 앞당길지 정한다. **M0의 계약(중단·범위·동일성)은 클라우드에서도 그대로 쓰인다. 그래서 M0를 멈출 이유는 없다.**

### 5.5 확인하지 않은 것

- Claude cloud session이 구독 사용량으로 과금된다는 것(`sources/claude_web.md:15`)은 Anthropic 자신의 인프라 얘기다. 제3자 서버에서 구독 로그인을 쓰는 것의 허용 여부와는 별개이고 확인하지 않았다.
- Codex App Server의 원격 전송(stdio 외)은 이 글에서 다루지 않았다. 원문은 "JSON-RPC over stdio"만 적는다(`sources/codex_harness.md:94`).

## 6. 부수 발견 (Warp와 무관)

### 6.1 `CONTRACTS.md` §2.3 본문 유실 — 사람 결정 필요

- **현상.** `desk/design/SPEC/CONTRACTS.md:111-118`은 제목이 "### 2.3 취소 의사 표지와 commit gate"인데 본문이 §23 설치본의 배치와 갱신 본문(`desk/design/SPEC/CONTRACTS.md:1023-1030`)과 같다. 표지 공개 절차, commit gate의 범위, gate를 못 잡았을 때의 등급별 처리, 승자 규칙의 정의가 계약 본문에 없다.
- **언제.** v7 커밋 `89f1a38`부터다. v6.1 `2517769`의 §2.3에는 정의가 있었다(`git show 2517769:design/SPEC/CONTRACTS.md`). 그 뒤 `333a48b`, `1c2286e`, `e74bfed` 모두 같은 상태다.
- **영향.** SPEC 안에서 §2.3을 가리키는 곳이 15곳이다. 진행 중인 K6(중단 패키지, `c17c1d81`)가 바로 이 절을 구현한다.
- **복원 근거.** v6.1 원문 + v7에서 바뀐 것: 접수는 `link()`가 아니라 gate를 쥔 채 디렉터리 `fsync`가 돌아온 때(`desk/design/SPEC/M0.md:342`, `desk/design/SPEC/M0.md:679`, `desk/design/DESIGN.md:158`, `desk/design/DESIGN.md:1672`).
- **처리.** 계약 수정이라 `IMPLEMENTER-GUIDE.md` §8 설계 변경 절차를 탄다. 이 노트는 고치지 않았다.
- **확인.** 두 모델이 각자 찾았다(Fable §2 부수 발견, Carbon §2.1 1번). 원문으로 다시 확인했다.

### 6.2 확인했고 문제가 아닌 것

- `desk/design/DESIGN.md:205`(Codex 리뷰어 1인 대체 경로)와 `af-int/crates/af-core/src/next.rs:2006`(`.max(2)`)의 어긋남은 이미 `desk/design/SPEC/M0.md:447`과 `desk/design/SPEC/M0.md:738`이 "1인 대체 경로는 지금 코드로 실행할 수 없다"로 정리했다. 계약이 이기는 옛 서술이다.
- Carbon이 S03에 더한 어긋남 ③("랜딩 페이지의 1,422 PRs shipped")은 제품 페이지의 장식 애니메이션 숫자라 비교 대상이 아니다. 뺐다.

## 7. 검증

- **인용 실재.** `check.py`가 `desk/`, `af-int/`, `af-k6/` 형식의 인용을 전부 파일과 줄 범위로 검사했다. Fable 251개, Carbon 481개, 이 노트의 §5 초안 18개, 깨진 것 0.
- **인용 의미.** 실재 검사는 "그 줄이 주장을 말하는가"를 보지 못한다. 그래서 `check.py --show`로 인용 줄 원문을 뽑아 판정을 지탱하는 인용(거부·채택의 근거 16개)을 직접 읽었다. 그러다 §5 초안의 P1/P5 줄 번호가 하나씩 어긋난 것을 찾아 고쳤다(585→586, 589→590).
- **원문 대조.** 불일치 5건(§3), Carbon이 든 Warp 문서 주장 넷(`docs:177-188`, `docs:3129`, `docs:1618`, 리뷰어 설정), 화면 셋(S03, S04, S05)을 원본에서 직접 봤다. `docs:3129`는 Carbon이 "Command 백엔드"라 적었지만 원문은 외부 오케스트레이터 모드라 좁혀 적었다.
- **정정.** 주장 원장 초판의 두 곳(WarpBench 글 날짜, 과제 수 30→29)을 Fable의 지적대로 고쳤다.

## 8. 확인하지 않은 것

- Warp 수치(S03, S05, W05, T21)의 데이터셋과 통제. 공개 자료에 없다.
- Warp Scorer 판정과 사람 판정의 일치율. 공개 자료에 수치가 없다.
- 포크(CodeDen) 코드. 입력에 없어서 M1 이후의 화면·INBOX는 문서로만 판정했다.
- 제3자 서버에서 Claude 구독 로그인을 쓰는 것의 허용 여부(§5.5).
