# Agent Flow 재설계 초안 v0 (리뷰 대상)

작성 맥락: #468 적대적 리뷰 4건 + #409 중간 결과(2026-10-26 23:05Z) 이후. 사용자 요구:
1. 워크플로는 결정론적(정해진 플로우대로 진행).
2. 긴 과제에서 컨텍스트가 압축돼도 과제를 끝까지 수행.
3. codegraph처럼 "상태"를 보고 다음 단계로 갈지 말지 결정.
4. 전체 문제를 받았을 때 병렬로 나눌지는 에이전트가 판단(pstack/superpowers식). 각 작업은 별도 작업 공간, 메인은 merge 전까지 무영향. 작업 수 1..N.
5. 워크플로는 최소화. 맞는 게 없으면 조합.
6. 새 스킬을 쉽게 추가하고 워크플로에 붙일 수 있되, 그 스킬이 유용한지 평가가 돼야 함.
7. 평가 기준은 지금 #409에서 돌고 있는 지표(G, S, 누락, 오동작, 아키텍처, 비용/run, 거짓 완료, integrity).
8. 새 설계는 #409 실험(evals/arm_compare.py)에 arm으로 붙여서 측정한다.

## 원칙 3개
1. 전이는 LLM이 아니라 fact로 결정. LLM은 fact를 만들 수만 있고(hook이 기록한 명령 실행·exit code·diff·리뷰어 verdict), 다음 단계는 `next(ledger) -> Step | Done | Blocked` 순수 함수가 정한다. 같은 ledger면 항상 같은 다음 단계.
2. 모든 단계는 ledger만으로 재진입 가능. 프롬프트 = `render(ledger, step)`의 결정적 투영(남은 criteria·evidence·workspace·현재 task만). 대화 이력 의존 0 → 컨텍스트 압축·세션 교체 내성.
3. 코어는 5단계 고정, 나머지는 전부 탈착식 modifier. 기본 구성은 가볍게, 측정으로 증명된 modifier만 켠다.

## 상태 기계
SPEC -> PLAN -> EXECUTE(task*) -> INTEGRATE -> VERIFY -> DONE
- SPEC->PLAN: spec.criteria[] 확정 + 사용자 승인 fact
- PLAN->EXECUTE: plan 검증 통과(DAG 무순환, write_scope 교차 없음, criteria 전부 할당·중복 없음, N<=cap, 각 task.verify 비어있지 않음)
- EXECUTE task: ready -> running(workspace 할당 + worker 연결 확인) -> evidenced(hook 기록 evidence가 task.acceptance 전부 커버) | unknown(exit code 미수신 → HEAD/diff/transcript 대조 후 재판정)
- EXECUTE->INTEGRATE: 모든 task evidenced (fan-in)
- INTEGRATE->VERIFY: 전용 integration worktree에서 순차 merge + 통합 verify 명령 exit 0
- VERIFY->DONE: criteria 전부 evidence 매핑 + 독립 리뷰 verdict + regression 0
- VERIFY->PLAN: 미충족 criteria → plan_rev+1, downstream fact 무효화
DONE은 에이전트가 선언 불가. `verify-done` 요청 시 제어기가 criteria↔evidence 매핑을 계산해 빠진 목록을 돌려준다(overclaim 차단).

## 구성 요소
| 구성 요소 | 역할 | 재사용 |
|---|---|---|
| Controller (host 세션 밖 프로세스) | ledger 소유, next() 계산, workspace 할당, worker spawn/poll/cancel/collect, fan-in | core/team.py claim·heartbeat·mailbox 흡수 |
| Ledger (runs/<id>/ledger.db, append-only) | spec·plan_rev·task·attempt·evidence·review·integration. 모든 fact 키 = (task, attempt, plan_rev) | runner journal 대체 |
| Renderer | render(ledger, step) → 프롬프트 | adapters/base.py 템플릿 |
| Workspace provider | task당 linked worktree, leader는 merge 전까지 읽기 전용 | worktree_isolation.py, host_write_boundary.py 그대로 |
| Worker | 고유 session id의 CLI 프로세스, hook 활성 (claude -p --session-id, codex exec --json) | multi_review.py launcher(단 --ephemeral/safe-mode 제거) |
| Evidence hook | 명령 실행·exit code·cwd·attempt id를 ledger에 기록. 자기 신고 불가 | record-command-run.py + attempt id |
| Skill registry | manifest 기반 modifier 등록·검증·평가 상태 | skills/ + tools/skill-noop + tools/autoresearch |

## 병렬: 에이전트가 분해, 제어기가 합법성 판정
PLAN 단계 출력: {"plan_rev":1,"tasks":[{"id":"t1","criteria":["C1","C2"],"write_scope":["src/auth/**"],"depends_on":[],"verify":["pnpm test auth"]}, ...]}
제어기 거부: 순환, write_scope 교차, criteria 미할당/중복, N>cap, verify 비어있음. 통과 시 task마다 worktree+worker. N=1은 같은 경로의 퇴화형(단일/병렬 코드 분기 없음). write_scope는 sandbox 규칙으로 적용(provider sandbox의 common/refs 허용은 닫음).
fan-in: 모든 task evidenced → 전용 integration worktree 순차 merge → 통합 verify → leader branch 갱신은 DONE 이후 1회.

## 세션·압축 내성
- task는 render가 한 화면에 들어갈 크기로 제한(criteria<=5, scope 1-3 디렉터리). 안 들어가면 PLAN에서 분할 강제.
- worker 세션 종료 시 handoff fact(남은 criteria, 마지막 evidence, diff digest)를 ledger에 기록. 다음 세션 첫 프롬프트는 이것만 본다.
- attempt마다 새 session id. 이전 attempt의 늦은 evidence는 키 불일치로 자동 거부.

## 워크플로 = 코어 + modifier 조합
workflow YAML 대신 composition:
```yaml
core: [SPEC, PLAN, EXECUTE, INTEGRATE, VERIFY]
modifiers:
  - skill: tdd             # attach: EXECUTE.before-write, requires: task.verify, produces: evidence.test-first
  - skill: review-security # attach: VERIFY, produces: review.verdict
```
manifest 필드: attach(단계·시점), requires/produces(fact 타입), cost_hint, eval_status. 제어기가 requires/produces 그래프 충족 검증. 라우터(#409 R)는 run 전에 조합을 고르고 plan.json에 동결, 실행 중 변경 불가.

## 스킬 추가와 평가
candidate(manifest 드롭) → measured(skill-noop A/B + autoresearch held-out) → default(G 비열등 ∧ 비용Δ<=예산 ∧ 거짓완료 미증가) | optional(G 비열등 ∧ 비용 초과, 라우터만 선택) | retired(G 열등 or 오동작 증가). default는 릴리스 게이트 회귀 시 optional로.
- candidate는 제어기가 조합에 넣기를 거부.
- 평가 지표는 #409 지표 그대로. 스킬 하나 = arm 하나이므로 같은 harness로.
- run은 조합 전체(코어 버전+modifier 버전+hook+리뷰어 policy)를 digest로 pin.

## 지표 대응표
| #409 지표 | 담당 장치 |
|---|---|
| 거짓 완료 | DONE은 제어기만 계산, criteria↔evidence 매핑 필수 |
| 누락 | criteria 전부 task 할당돼야 PLAN 통과; handoff fact |
| 오동작 | task별 verify evidence + 통합 verify + 독립 리뷰 |
| 아키텍처 | modifier로 분리, 측정 후 default 여부 |
| 비용/run | 코어 5단계 고정, modifier는 측정된 것만 |

## 버림 / 남김
버림: phase별 YAML, marker 기반 gate, LLM 자기 신고 완료, host 세션이 제어기, Temporal·LangGraph·메모리 엔진, clone 기본값.
남김: linked worktree 신뢰 모델, host_write_boundary 2규칙, 리뷰어 subprocess 격리, evals/autoresearch/skill-noop, hook 무결성 검사.

## 열린 위험(작성자 인지)
- PLAN 품질이 전체를 좌우. 제어기는 합법성만 보장.
- Controller daemon 수명. ledger append-only라 재기동 시 next() 재계산이면 되지만 살아있는 worker 회수는 pgid+시작시각 영속 필요.
- 코어 5단계가 full-feature보다 낫다는 건 가설. 웹 L·앱 체인 결과로 검증 필요.
