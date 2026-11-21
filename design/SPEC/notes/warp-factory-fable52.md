<!--
model: claude-fable-5-2 (--effort high, --permission-mode plan, --tools Read,Grep,Glob, --strict-mcp-config, --no-session-persistence)
pass: independent (did not see the other model)
input: /tmp/warp-af bundle — desk@e74bfed, agentFlow feat/afdesk-m0-integrated@b78dbc44 (af-int/), feat/afdesk-m0-k6-abort@c17c1d81 (af-k6/), claims.md, PROMPT.md
cli_usage: {"num_turns":83,"total_cost_usd":9.0522764,"duration_ms":651268,"output_tokens":66536,"session_id":"1e81e423-4cfd-43fa-9119-54ebd111a596"}
citation check: 251 citations, 0 broken; 40/40 ids
-->

채택 2건, 일부 14건, 이미 있음 4건, 거부 8건, 범위 밖 1건, 판정 없음 11건

## 3단계: 결론

**새로 들일 것은 사실상 없어요.** `ADOPT` 2건(T19, S02)은 한 묶음이고, 이전 노트가 이미 M7로 정한 "승인형 제안"과 같은 결론이에요. Warp에서 더할 차이는 "제안마다 근거 run을 연결한다" 하나예요.

| 순위 | ID | 마일스톤 | 내용(이전 노트와의 차이만) | 끄면 실패하는 시험 | 비용 `[추정]` |
|---|---|---|---|---|---|
| 1 | T19 | M7 | 제안 항목이 근거 run과 그 `evidence.verify`·`evidence.review` seq를 반드시 담아요(Warp의 "Regressions addressed", `docs:2657`). 나머지는 self-improving-loop §2.2·§4 그대로예요. | `test_proposal_without_ledger_evidence_is_not_listed`(신규): 근거 seq가 없는 초안은 INBOX에 안 나와요. 근거 검사를 끄면 근거 없는 제안이 나와 실패해요. | af 1패키지(`af metrics` P0 집계, 읽기 전용) + 포크 2패키지(초안, INBOX 제안), 시험 약 14건. 반영기 실행당 역할 세션 턴 1회. |
| 2 | S02 | M7 | 같은 패키지의 화면이에요. 제안에 묶은 실패 run 수와 대상 노드를 보여요. | 위와 같음 | 위에 포함 |

- **사람 결정 필요.** Warp 원형(에이전트가 정의에 PR을 열고, 예약 검사가 run을 시작)은 계약과 충돌해요: `desk/design/SPEC/CONTRACTS.md:912-916` (§18.4), `desk/design/SPEC/CONTRACTS.md:44` (§0), `desk/design/DESIGN.md:451`. 그래서 "글 제안 + 사람이 옮김" 변형만 남겨요.
- **계약 영향.** `af-board/1`에 제안 필드를 더하는 것(`desk/design/SPEC/CONTRACTS.md:961-965` (§19))은 설계 변경 절차(`desk/design/SPEC/IMPLEMENTER-GUIDE.md:161-171`)를 타요. M7 착수 조건도 사용자 몫이에요(`desk/design/DESIGN.md:261`).
- **선행 조건이 통합본에 없어요.** `DC-1a` 동사 게이트가 `af-int`에 아직 없어요. `pin_verb_guard`·`forbidden_in_leaf`·`forbidden_role`은 `af-int/crates/af-cli/src`에서 Grep 0건이고, `af-int/crates/af-cli/src/skill_apply.rs:88-89`는 여전히 `== Principal::Ci`, `af-int/crates/af-cli/src/skill_cmd.rs:610`은 호출자 종류를 그대로 `by`에 적어요. 계약은 `desk/design/SPEC/CONTRACTS.md:408-411` (§5.3)에서 닫았어요.
- **중단 경로.** 닿지 않아요(`abort.intent`, commit gate, 범위, 조정 무접촉). `desk/design/model/abort_model.py`에는 영향이 없고, 전제는 `desk/design/model/gates_model.py:612-613`의 모델 11이에요.

## 1단계: 판정표

| ID | 판정 | 대응 위치 | 근거 | prior |
|---|---|---|---|---|
| T01 | NA | — | 의견(사람 처리량 한계) | new |
| T02 | NA | — | 의견(조직 거버넌스) | new |
| T03 | NA | — | 정의의 부정형 | new |
| T04 | NA | — | 정의. 메커니즘은 T05, T17–T20에서 판정 | new |
| T05 | PARTIAL | 있음: `af-int/assets/compositions/core-stage1/1.yaml:4-23`, `af-int/crates/af-core/src/next.rs:5-10`, `desk/design/SPEC/M6.md:19-20`. 없음: `desk/design/DESIGN.md:224`, `desk/design/DESIGN.md:267` | 흐름과 게이트 프로필은 선언 파일이고 시작 때 pin해요. 트리거는 꺼 뒀고(M7 구독은 "af 동사로 만들지 않는다"), 저장소 목록은 선언 파일이 아니라 원장 레코드예요(`desk/design/SPEC/CONTRACTS.md:750`). | graphs-distraction-final §4 X1(그래프 부분만) |
| T06 | PARTIAL | 있음: `af-int/crates/af-core/src/next.rs:5-10`, `desk/design/SPEC/CONTRACTS.md:1020` (§22). 없음: `desk/design/DESIGN.md:256` | 설정은 git 추적이고 run마다 pin이라 분기와 되돌리기가 커밋으로 돼요. "에이전트가 정의 변경을 제안"은 M7이고 SPEC이 없어요. | self-improving-loop §1 #1 |
| T07 | NA | — | 의견(SDLC 폐루프) | new |
| T08 | NA | — | 의견. 측정 부재는 2단계 A | new |
| T09 | NA | — | 도구 목록. 메커니즘은 T18–T20 | new |
| T10 | PARTIAL | 있음: `af-int/crates/af-core/src/record.rs:2224-2294`, `af-int/crates/af-cli/src/review.rs:26-33`, `af-int/crates/af-cli/src/verify.rs:31-34`. 없음: `desk/design/DESIGN.md:345`, `desk/design/SPEC/CONTRACTS.md:983` (§20.2) | 단계, 증거, 리뷰 출력 사본, verify 영수증, 비용은 원장에 남아요. 워커 대화는 호스트 것이라 지워져도 되는 것으로 정했고, 영상·스크린샷은 없어요(E2E trace는 M6 예정, `desk/design/DESIGN.md:1159`). | new |
| T11 | PARTIAL | 있음: `af-int/crates/af-cli/src/verify.rs:20-21`, `af-int/crates/af-sandbox/src/profile.rs:294`. 없음: `desk/design/SPEC/CONTRACTS.md:430` (§5.4), `desk/design/DESIGN.md:1223`, `desk/design/SPEC/CONTRACTS.md:295-297` (§4.1) | verify와 리뷰어는 Landlock 격리예요. 워커는 cgroup 수명 범위뿐이고 파일 격리는 M7(`G7`)이에요. 다중 플랫폼은 등급 C·D로 보증이 내려가요. | new (software-factory-analysis §2는 수명·리뷰어 격리만 비교) |
| T12 | HAVE | `desk/design/SPEC/CONTRACTS.md:173` (§3.4), `af-int/crates/af-host/src/lib.rs:26-44`, `desk/design/SPEC/CONTRACTS.md:756` (§15.2) | 프로바이더를 시작 때 고르고 `exec_args`로 고정해요. 어댑터는 claude, codex, omp, pi, generic이에요. "시험할 자유도"로 돌려 보는 부분은 T20이에요. | graphs-distraction-final §4 X24·X25 |
| T13 | NA | — | 의견 | new |
| T14 | PARTIAL | 있음: `desk/design/SPEC/CONTRACTS.md:235-254` (§3.7), `desk/design/SPEC/M2.md:131-133`, `desk/design/SPEC/CONTRACTS.md:268` (§3.8). 없음: `desk/design/DESIGN.md:260`, `desk/design/DESIGN.md:1088` | CLI와 JSON board가 API 역할을 하고, PM은 MCP 도구로 `af`를 불러요. Slack, Linear, Jira는 없고 이슈 받기는 M7 초안까지예요. | software-factory-analysis §3.4 |
| T15 | PARTIAL | 있음: `af-int/assets/compositions/core-stage1/1.yaml:17-23`, `desk/design/DESIGN.md:448`. 없음: `desk/design/DESIGN.md:224` | T05와 같아요. 정책은 `policy.pinned`와 프로젝트 설정에 있고 트리거 선언은 없어요. | graphs-distraction-final §4 X1(그래프 부분만) |
| T16 | OUT | `desk/design/DESIGN.md:201`, `desk/design/DESIGN.md:224`, `desk/design/SPEC/M1.md:318` | 본인 컴퓨터, 단일 사용자, 127.0.0.1 고정, 원격 접속 끔이에요. 한 사람의 전체 보기는 `desk/design/SPEC/CONTRACTS.md:833` (§16.4)에 있어요. | new |
| T17 | PARTIAL | 있음: `af-int/crates/af-cli/src/cost.rs:21-32`, `af-int/crates/af-cli/src/main.rs:363`. 없음: `af-int/crates/af-cli/src/main.rs:163`, `desk/design/DESIGN.md:261` | 비용 집계(`af cost`)는 있어요. `metrics`는 이름만 예약돼 있고 parse 분기가 없어요(M7). 계획된 지표 목록에 cycle time은 없어요. | self-improving-loop §4.1 |
| T18 | REJECT | `desk/design/DESIGN.md:261`, `af-int/evals/midrun/judge.py:1-8`, `desk/design/SPEC/notes/self-improving-loop-final-design.md:201` | 지표는 원장의 fact에서만 계산하고 자기 신고와 LLM 채점을 쓰지 않아요. af 자체 평가도 "no LLM judge"예요. | self-improving-loop §2.6 |
| T19 | ADOPT | 바뀔 것: M7 SPEC 신규(`desk/design/DESIGN.md:256`), `desk/design/SPEC/CONTRACTS.md:961-965` (§19). 선행: `desk/design/SPEC/CONTRACTS.md:408-411` (§5.3), `af-int/crates/af-cli/src/skill_apply.rs:88-89` | 변형만 채택해요: 반영기는 글만 내고 사람이 `af skill`이나 커밋으로 옮겨요. 범위는 B(스킬)뿐이에요. 사람 결정 필요. 시험과 비용은 3단계에 있어요. | self-improving-loop §0.1·§2.2·§4, software-factory-analysis §3.5 |
| T20 | PARTIAL | 있음: `af-int/evals/skills/corpus/AUTHORING.md:4-7`, `af-int/evals/midrun/__main__.py:9-18`, `af-int/crates/af-cli/src/start.rs:4341-4362`. 없음: `desk/design/SPEC/notes/self-improving-loop-final-design.md:251-255`, `desk/design/DESIGN.md:454` | 합성 과제에 arm 셋, 예산 정지, treatment digest를 가진 평가 하네스가 있어요. 실제 과거 run을 재실행하는 벤치는 보류예요(`DC-3` + 예산 승인). | self-improving-loop §2.7 |
| T21 | NA | — | 홍보. 수치가 없어요. | new |
| S01 | PARTIAL | 층별 대응: 00은 T05, 01은 T10, 02는 T11, 03은 T12와 W13, 04는 T17–T20, 05는 W08과 W09, 06은 T14. 대표 인용: `af-int/crates/af-core/src/next.rs:1-10`, `desk/design/DESIGN.md:261` | 05 Orchestration은 상태 기계로 더 엄격하게 있어요. 03의 LLM 라우팅과 04의 Scorer는 거부했고, 01의 RBAC와 vector memory는 단일 사용자라 범위 밖이에요. | new |
| S02 | ADOPT | T19와 같은 패키지. `desk/design/SPEC/M1.md:305`, `desk/design/SPEC/notes/self-improving-loop-final-design.md:345` | INBOX는 계산 항목이라 제안 종류와 board 필드를 더해야 해요(`DC-2`). 차이는 묶은 실패 수와 대상 표시예요. | self-improving-loop §2.1·§4.2 `DC-2` |
| S03 | NA | — | 수치. 어긋남: ① 한 장에 기간이 셋이에요(7주 전후, 4주 대응, 9–10월). ② 제목은 "review rate"인데 본문은 14일 안 revert 비율이에요. ③ $55→$18은 W05의 $80→$30과 다르고, 그 글은 9월 2일자예요(`www:www_warp_dev_factories_benchmarks_warpbench.md:38`). Warp 문서도 Cost per PR을 "comparison metric, not a billing figure"라 적어요(`docs:2629`). | new |
| S04 | REJECT | `desk/design/DESIGN.md:261`, `af-int/crates/af-core/src/next.rs:2196-2199` | LLM 채점 화면이라 T18과 같은 결정이에요. desk의 시험 품질 판정은 결정적 flag(`test_deleted`, `skip_added`, `assert_weakened`, `runner_tampered`)이고 "중복 시험"은 다루지 않아요. | self-improving-loop §2.6 |
| S05 | NA | — | 수치. 화면에 "Some plotted scores are based on incomplete scorer results"와 28/29 tasks scored가 보여요. W05는 30 task라 했어요. 모델 간 correctness 차이는 약 4%p, n=29예요. | new |
| W01 | REJECT | `af-int/crates/af-core/src/next.rs:2175-2177`, `af-int/assets/compositions/core-stage1/1.yaml:22`, `desk/design/DESIGN.md:441` | 리뷰는 권고가 아니라 판정기(J)예요. 승인 2건 미만이면 done 전제가 안 채워져요. | new |
| W02 | PARTIAL | 있음: `af-int/crates/af-cli/src/board.rs:65-73`, `desk/design/SPEC/CONTRACTS.md:268` (§3.8). 없음: `desk/design/SPEC/CONTRACTS.md:849-855` (§16.6), `af-int/crates/af-cli/src/main.rs:145-189` | `READY_TO_MERGE`, `PR_OPEN`, `MERGED`가 구분돼요. `pr.merged`를 적는 `af merge`는 M2라 통합본 `KNOWN`에 없어요. | new |
| W03 | HAVE | `af-int/crates/af-core/src/next.rs:5-10`, `af-int/crates/af-core/src/record.rs:1409-1424`, `desk/design/SPEC/CONTRACTS.md:1056` (§25.1) | 그래프, 스킬, 프로필, 정책을 시작 때 pin하고 최신 정의를 읽지 않아요. | self-improving-loop §2.3 |
| W04 | PARTIAL | 있음: `desk/design/DESIGN.md:451`, `desk/design/SPEC/CONTRACTS.md:1020` (§22), `desk/design/SPEC/M6.md:145`. 없음: `desk/design/DESIGN.md:256` | "스스로 채택하지 않는다" 규칙과 그 검사는 있어요. 제안 자체는 M7이에요(T19). 대상은 앱 코드나 정의 전체가 아니라 B로 좁혀요. | self-improving-loop §2.2 |
| W05 | REJECT | `desk/design/DESIGN.md:261`, `af-int/evals/multi/judge.py:1-2`, `desk/design/SPEC/notes/self-improving-loop-final-design.md:251-255` | 메커니즘: LLM-as-a-judge 채점은 거부, 과거 run 재실행은 보류(T20), 설정 고정은 이미 있어요(W03). **수치 부분은 NA**: 69%→87%는 LLM 판정 점수이고 A/B는 아직 없다고 스스로 적었어요(`www:www_warp_dev_factories_benchmarks_warpbench.md:63`). $80→$30은 S03과 달라요. | self-improving-loop §2.6·§2.7 |
| W06 | REJECT | `desk/design/SPEC/notes/self-improving-loop-final-design.md:201`, `af-int/crates/af-review/src/prompt.rs:10-14` | 사후 LLM 분류기는 들이지 않아요. "자기 설명이 아니라 이슈 본문으로 판정"은 리뷰어 프롬프트에 에이전트가 쓴 문자열을 넣지 않는 구조로 이미 강제돼요. | self-improving-loop §2.6 |
| W07 | REJECT | `desk/design/SPEC/CONTRACTS.md:912-916` (§18.4), `desk/design/SPEC/notes/self-improving-loop-final-design.md:349` | 예약 검사가 run을 시작하는 방식은 출처 규칙(A) 위반이에요. 발동 수치(25건, 7일)도 잰 값이 없어 정하지 않아요. | self-improving-loop §4.2 `DC-6` |
| W08 | REJECT | `af-int/crates/af-core/src/next.rs:16-21`, `af-int/assets/compositions/core-stage1/1.yaml:17-23`, `desk/design/SPEC/IMPLEMENTER-GUIDE.md:7` | 전이는 `(node, key)` 간선 하나이고 `next()`는 원장 바이트만 읽어요. 자연어 조건은 재생과 결정성을 깨요. | new |
| W09 | HAVE | `desk/design/SPEC/CONTRACTS.md:242` (§3.7), `desk/design/SPEC/CONTRACTS.md:406` (§5.3), `desk/design/SPEC/CONTRACTS.md:849-855` (§16.6) | 사람 대기는 승인, 결정, spec 세 종류예요. 승인은 범위 밖의 사람만 하고 병합도 사람만 해요(병합 동사는 M2 계약). | new |
| W10 | HAVE | `desk/design/SPEC/IMPLEMENTER-GUIDE.md:58`, `af-int/crates/af-cli/src/review.rs:7-15`, `af-int/crates/af-cli/src/verify.rs:25-26` | 프롬프트 지침이 아니라 구조예요. 못 돌린 것은 `unavailable` fact로 남고 통과가 되지 않아요. | new |
| W11 | PARTIAL | 있음: `desk/design/SPEC/M6.md:115-118`, `desk/design/DESIGN.md:264`. 없음: `desk/design/SPEC/notes/self-improving-loop-final-design.md:358-365` | 관찰 → 사람이 올림 → 내림의 순서는 게이트에 있어요. Scorer 정의·대조 단계는 없고(T18), 후보 벤치는 보류예요. | self-improving-loop §4.3 |
| W12 | PARTIAL | 있음: `af-int/crates/af-cli/src/review.rs:7-15`, `af-int/crates/af-core/src/next.rs:2160-2177`. 없음: `desk/design/DESIGN.md:1286` | 리뷰어 풀은 claude와 codex CLI이고 서로 다른 리뷰어 2명의 승인이 필요해요. "구현 모델과 달라야 한다"는 명시 규칙은 없어요. 리뷰어 키가 프로바이더 단위인지는 확인 안 함. | new |
| W13 | REJECT | `desk/design/DESIGN.md:232`, `desk/design/DESIGN.md:1288-1290`, `desk/design/DESIGN.md:1294` | 난이도·자연어 라우팅은 하지 않고 이름 붙은 프리셋만 둬요. 막혀도 자동 전환하지 않아요. | new (결정 출처는 DESIGN §10.2) |
| W14 | PARTIAL | 있음: `desk/design/SPEC/CONTRACTS.md:64` (§1), `desk/design/SPEC/CONTRACTS.md:66` (§1). 없음: `desk/design/DESIGN.md:224`, `desk/design/DESIGN.md:266` | run마다 통합 워크트리와 cgroup 범위가 있어요. Docker 백엔드는 껐고 원격 러너는 M7이에요. | new |

## 2단계: 반대 방향

### Warp가 드러내는 약점

**A. 측정이 지금은 없어요.**
- `metrics`는 이름만 있어요(`af-int/crates/af-cli/src/main.rs:163`). 계획은 M7이고 "한 달치 원장"이 착수 조건이에요(`desk/design/DESIGN.md:261`, `desk/design/DESIGN.md:246`).
- 계획된 지표(`desk/design/DESIGN.md:261`, `desk/design/DESIGN.md:1189`)에 **병합 뒤의 결과**가 없어요. `run.done`이 맞았는지 사후에 재는 수단이 설계에 없어요.
- Warp의 "14일 안 명시적 revert"(S03 ②)는 수치와 별개로 LLM 없이 git에서 계산되는 결과 지표예요. 근거 ID가 수치 주장이라 판정표에는 올리지 않았고, M7 지표를 정할 때 볼 후보로만 적어요.

**B. run 기록이 개선 루프의 원재료로는 좁아요.**
- 워커 대화는 호스트 것이고 사라져도 돼요(`desk/design/DESIGN.md:345`, `desk/design/SPEC/CONTRACTS.md:983` (§20.2)). 원장의 render 기록은 digest와 참조예요(`af-int/crates/af-core/src/record.rs:1641-1664`).
- 그래서 M7 반영기가 보는 것은 fact, 리뷰 출력, verify 영수증까지예요. 의도한 경계(`desk/design/DESIGN.md:233`)지만 "왜 그렇게 했나"는 못 봐요.
- "사람 개입 횟수"도 반쪽이에요. 메시지, steer, 도구 승인은 `af`를 부르지 않아요(`desk/design/SPEC/CONTRACTS.md:576` (§7.4)). 표면 정보는 데스크톱 호출기 로그에만 남아요(`desk/design/SPEC/CONTRACTS.md:418` (§5.3), `desk/design/SPEC/CONTRACTS.md:564` (§7.1)).

**C. 완료 판정에도 LLM 판정이 들어가요.**
- `run.done` 전제에 리뷰어 승인 2건이 있어요(`af-int/crates/af-core/src/next.rs:2175-2177`). 그 판정기의 정확도 평가는 미뤄 둔 상태예요(`desk/design/DESIGN.md:207`).
- Warp는 judge를 사람 판정과 먼저 대조하라고 적어요(`docs:2641`). desk에는 리뷰어에 대한 같은 절차가 지금 없어요.
- 실행 근거 쪽도 test, lint, build까지예요. E2E 게이트가 없고(`desk/design/SPEC/M6.md:21`), #149 전에는 워커가 러너 설정을 바꿀 수 있어요(`desk/design/DESIGN.md:1516`).

**D. 제안 경로는 문서뿐이에요.**
- M7은 SPEC이 없고(`desk/design/DESIGN.md:256`), 선행인 `DC-1a`가 통합본에 없어요(3단계 참조).
- Warp는 발동 조건과 근거 연결을 제품으로 갖고 있어요(`docs:2657`).

### desk·agentFlow가 구조적으로 강한 곳 (이전 노트에 없는 것만)

- **권고 리뷰 대 판정기.** Warp는 "Its verdict is advisory"이고 사람 병합 강제를 제품 밖 branch protection에 맡겨요(`docs:2352`). desk는 verify가 done을 지배하고(`af-int/crates/af-core/src/graph.rs:1680-1688`), 병합 요청에 기대 sha를 실어요(`desk/design/SPEC/CONTRACTS.md:854` (§16.6)).
- **LLM 채점 대 기계 판정.** WarpBench 품질 점수는 LLM-as-a-judge예요(`www:www_warp_dev_factories_benchmarks_warpbench.md:47`). af 평가는 최종 트리의 산출물만 보고 글은 보지 않아요(`af-int/evals/skills/corpus/AUTHORING.md:31-32`, `af-int/evals/midrun/judge.py:1-8`).
- **자연어 전이 대 상태 기계.** Warp는 "first transition whose prose condition matches"예요(`docs:2336`). `next()`는 `ts`와 actor조차 읽지 않는 순수 fold예요(`af-int/crates/af-core/src/next.rs:27-28`).
- **취소와 완료의 경합.** Warp 문서는 "A cancellation stops the work early" 한 줄이에요(`docs:2352`). desk는 표지 뒤에 `run.done`이 커밋되지 않게 해요(`desk/design/SPEC/IMPLEMENTER-GUIDE.md:114`, `desk/design/SPEC/CONTRACTS.md:514` (§6.5)). 구현은 `af-k6/crates/af-cli/src/interp.rs:44-61`에 있고 **통합 전**이에요.
- **자연어 라우팅 대 고정.** Warp 라우터는 설명문으로 모델을 골라요(`www:www_warp_dev_factories.reader.md:164-190`). desk는 푼 실행 인자를 원장에 고정해요(`desk/design/SPEC/CONTRACTS.md:756` (§15.2)).

### 부수 발견 (Warp와 무관, 확인 필요)

- **계약 §2.3의 본문이 §23과 같은 글이에요.** `desk/design/SPEC/CONTRACTS.md:111-118`은 제목이 "취소 의사 표지와 commit gate"인데 내용은 `desk/design/SPEC/CONTRACTS.md:1025-1030`과 같은 설치본 설명이에요. 표지 공개 절차의 정의가 이 판에 없어요.
- **M0 대체 경로와 코드가 어긋나 보여요.** `desk/design/DESIGN.md:205`는 "Codex 리뷰어 1인으로 M0를 닫는다"인데 `af-int/crates/af-core/src/next.rs:2006`은 최소 승인을 2로 올려요.
- **claims.md의 두 곳이 원문과 달라요.** WarpBench 글은 "같은 날"이 아니라 9월 2일자이고, 벤치 화면의 과제 수는 30이 아니라 29예요.

### 확인 범위

- `M3.md`–`M5.md`는 제목만 봤고 인용하지 않았어요. `M0.md`, `M1.md`, `M2.md`는 인용한 절만 읽었어요.
- 포크 코드는 입력에 없어 M1 이후의 화면과 INBOX는 문서로만 판정했어요.
- 스크린샷은 17번과 18번만 직접 봤어요. S01, S02, S04는 claims.md의 기술을 따랐어요.

```json
[{"id":"T01","verdict":"NA","cites":[]},
{"id":"T02","verdict":"NA","cites":[]},
{"id":"T03","verdict":"NA","cites":[]},
{"id":"T04","verdict":"NA","cites":[]},
{"id":"T05","verdict":"PARTIAL","cites":["af-int/assets/compositions/core-stage1/1.yaml:4-23","af-int/crates/af-core/src/next.rs:5-10","desk/design/SPEC/M6.md:19-20","desk/design/DESIGN.md:224","desk/design/DESIGN.md:267","desk/design/SPEC/CONTRACTS.md:750"]},
{"id":"T06","verdict":"PARTIAL","cites":["af-int/crates/af-core/src/next.rs:5-10","desk/design/SPEC/CONTRACTS.md:1020","desk/design/DESIGN.md:256"]},
{"id":"T07","verdict":"NA","cites":[]},
{"id":"T08","verdict":"NA","cites":[]},
{"id":"T09","verdict":"NA","cites":[]},
{"id":"T10","verdict":"PARTIAL","cites":["af-int/crates/af-core/src/record.rs:2224-2294","af-int/crates/af-cli/src/review.rs:26-33","af-int/crates/af-cli/src/verify.rs:31-34","desk/design/DESIGN.md:345","desk/design/SPEC/CONTRACTS.md:983","desk/design/DESIGN.md:1159"]},
{"id":"T11","verdict":"PARTIAL","cites":["af-int/crates/af-cli/src/verify.rs:20-21","af-int/crates/af-sandbox/src/profile.rs:294","desk/design/SPEC/CONTRACTS.md:430","desk/design/DESIGN.md:1223","desk/design/SPEC/CONTRACTS.md:295-297"]},
{"id":"T12","verdict":"HAVE","cites":["desk/design/SPEC/CONTRACTS.md:173","af-int/crates/af-host/src/lib.rs:26-44","desk/design/SPEC/CONTRACTS.md:756"]},
{"id":"T13","verdict":"NA","cites":[]},
{"id":"T14","verdict":"PARTIAL","cites":["desk/design/SPEC/CONTRACTS.md:235-254","desk/design/SPEC/M2.md:131-133","desk/design/SPEC/CONTRACTS.md:268","desk/design/DESIGN.md:260","desk/design/DESIGN.md:1088"]},
{"id":"T15","verdict":"PARTIAL","cites":["af-int/assets/compositions/core-stage1/1.yaml:17-23","desk/design/DESIGN.md:448","desk/design/DESIGN.md:224"]},
{"id":"T16","verdict":"OUT","cites":["desk/design/DESIGN.md:201","desk/design/DESIGN.md:224","desk/design/SPEC/M1.md:318","desk/design/SPEC/CONTRACTS.md:833"]},
{"id":"T17","verdict":"PARTIAL","cites":["af-int/crates/af-cli/src/cost.rs:21-32","af-int/crates/af-cli/src/main.rs:363","af-int/crates/af-cli/src/main.rs:163","desk/design/DESIGN.md:261"]},
{"id":"T18","verdict":"REJECT","cites":["desk/design/DESIGN.md:261","af-int/evals/midrun/judge.py:1-8","desk/design/SPEC/notes/self-improving-loop-final-design.md:201"]},
{"id":"T19","verdict":"ADOPT","cites":["desk/design/DESIGN.md:256","desk/design/SPEC/CONTRACTS.md:961-965","desk/design/SPEC/CONTRACTS.md:408-411","af-int/crates/af-cli/src/skill_apply.rs:88-89","af-int/crates/af-cli/src/skill_cmd.rs:610","desk/design/SPEC/CONTRACTS.md:912-916","desk/design/SPEC/CONTRACTS.md:44","desk/design/DESIGN.md:451","desk/design/SPEC/IMPLEMENTER-GUIDE.md:161-171","desk/design/model/gates_model.py:612-613"]},
{"id":"T20","verdict":"PARTIAL","cites":["af-int/evals/skills/corpus/AUTHORING.md:4-7","af-int/evals/midrun/__main__.py:9-18","af-int/crates/af-cli/src/start.rs:4341-4362","desk/design/SPEC/notes/self-improving-loop-final-design.md:251-255","desk/design/DESIGN.md:454"]},
{"id":"T21","verdict":"NA","cites":[]},
{"id":"S01","verdict":"PARTIAL","cites":["af-int/crates/af-core/src/next.rs:1-10","desk/design/DESIGN.md:261"]},
{"id":"S02","verdict":"ADOPT","cites":["desk/design/SPEC/M1.md:305","desk/design/SPEC/notes/self-improving-loop-final-design.md:345"]},
{"id":"S03","verdict":"NA","cites":[]},
{"id":"S04","verdict":"REJECT","cites":["desk/design/DESIGN.md:261","af-int/crates/af-core/src/next.rs:2196-2199"]},
{"id":"S05","verdict":"NA","cites":[]},
{"id":"W01","verdict":"REJECT","cites":["af-int/crates/af-core/src/next.rs:2175-2177","af-int/assets/compositions/core-stage1/1.yaml:22","desk/design/DESIGN.md:441","af-int/crates/af-core/src/graph.rs:1680-1688","desk/design/SPEC/CONTRACTS.md:854"]},
{"id":"W02","verdict":"PARTIAL","cites":["af-int/crates/af-cli/src/board.rs:65-73","desk/design/SPEC/CONTRACTS.md:268","desk/design/SPEC/CONTRACTS.md:849-855","af-int/crates/af-cli/src/main.rs:145-189"]},
{"id":"W03","verdict":"HAVE","cites":["af-int/crates/af-core/src/next.rs:5-10","af-int/crates/af-core/src/record.rs:1409-1424","desk/design/SPEC/CONTRACTS.md:1056"]},
{"id":"W04","verdict":"PARTIAL","cites":["desk/design/DESIGN.md:451","desk/design/SPEC/CONTRACTS.md:1020","desk/design/SPEC/M6.md:145","desk/design/DESIGN.md:256"]},
{"id":"W05","verdict":"REJECT","cites":["desk/design/DESIGN.md:261","af-int/evals/multi/judge.py:1-2","desk/design/SPEC/notes/self-improving-loop-final-design.md:251-255","af-int/evals/skills/corpus/AUTHORING.md:31-32"]},
{"id":"W06","verdict":"REJECT","cites":["desk/design/SPEC/notes/self-improving-loop-final-design.md:201","af-int/crates/af-review/src/prompt.rs:10-14"]},
{"id":"W07","verdict":"REJECT","cites":["desk/design/SPEC/CONTRACTS.md:912-916","desk/design/SPEC/notes/self-improving-loop-final-design.md:349"]},
{"id":"W08","verdict":"REJECT","cites":["af-int/crates/af-core/src/next.rs:16-21","af-int/assets/compositions/core-stage1/1.yaml:17-23","desk/design/SPEC/IMPLEMENTER-GUIDE.md:7","af-int/crates/af-core/src/next.rs:27-28"]},
{"id":"W09","verdict":"HAVE","cites":["desk/design/SPEC/CONTRACTS.md:242","desk/design/SPEC/CONTRACTS.md:406","desk/design/SPEC/CONTRACTS.md:849-855"]},
{"id":"W10","verdict":"HAVE","cites":["desk/design/SPEC/IMPLEMENTER-GUIDE.md:58","af-int/crates/af-cli/src/review.rs:7-15","af-int/crates/af-cli/src/verify.rs:25-26"]},
{"id":"W11","verdict":"PARTIAL","cites":["desk/design/SPEC/M6.md:115-118","desk/design/DESIGN.md:264","desk/design/SPEC/notes/self-improving-loop-final-design.md:358-365"]},
{"id":"W12","verdict":"PARTIAL","cites":["af-int/crates/af-cli/src/review.rs:7-15","af-int/crates/af-core/src/next.rs:2160-2177","desk/design/DESIGN.md:1286"]},
{"id":"W13","verdict":"REJECT","cites":["desk/design/DESIGN.md:232","desk/design/DESIGN.md:1288-1290","desk/design/DESIGN.md:1294","desk/design/SPEC/CONTRACTS.md:756"]},
{"id":"W14","verdict":"PARTIAL","cites":["desk/design/SPEC/CONTRACTS.md:64","desk/design/SPEC/CONTRACTS.md:66","desk/design/DESIGN.md:224","desk/design/DESIGN.md:266"]}]
```
