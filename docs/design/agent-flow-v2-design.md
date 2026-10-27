# Agent Flow v2 설계 — 결정론적 제어기 · 격리 작업 공간 · 플러그형 워크플로

작성: 2026-10-27, Fable 5.1. 기준 커밋 b421c977. 선행: #468 적대적 리뷰 2라운드(코멘트 6430990463), #409 중간 결과(2026-10-26 23:05Z, 2026-10-27 01:20Z), taehwandev/moru-core 평가(§22, ce3dd56c), **설계 v2 적대적 리뷰 1라운드(agentFlow#1, `docs/reviews/design-v2-*.md`, 반영 기록 §23)**.
상태: v2.6 설계 초안(v2.5 + R11 진행 중 run 대화 입력 처리 r1 반영 — `docs/design/proposals/midrun-conversation.md`, K1–K14·D-R1–D-R21 확정(사용자 확인 대기 D-R3·D-R13 예산·D-R14는 잠정 기본값), §0.1·§1·§3·§4·§5·§6·§8.3·§9·§10.1·§10.2·§10.3·§10.5·§12·§13·§14.2·§16·§16.1·§17·§18·§18.2·§19·§20·§21 개정, G29 신설, 반영 기록 §26). v2.5 = v2.4 + 구현 언어·배포 채널·설치 레이아웃 결정 r1 반영(`docs/design/proposals/packaging-install.md`, K1–K12·P0–P17 확정, §3·§5·§6·§7.2·§7.3·§9·§10.4·§10.6·§11·§13·§14.1·§15·§16·§16.1·§18·§18.2·§19·§20·§21 개정, G25 사용자 확정, G26–G28 신설; 사용자 확인 대기 D15·D19·P16·P5·P4는 잠정 기본값). v2.4 = v2.3 + §10 조립형 composition graph 개정 r1(`composition-graph.md`, D-G1~D-G17 확정). v2.3 = v2.2 + 1단계 차단 공백 처분 r2(`stage1-gaps-recommendation.md`, G2–G11·G15·G17 해결, G19–G24 신설). 구현·채택 확정 아님. `[추정]` = 코드·문서에서 도출했으나 실행으로 확인하지 않음.

---

## 0. 범위

### 0.1 명시 요구 (사용자)
| # | 요구 |
|---|---|
| R1 | 워크플로는 결정론적. 정해진 플로우대로 진행 |
| R2 | 긴 과제에서 컨텍스트가 압축·세션 교체돼도 끝까지 수행 |
| R3 | 상태(fact)를 보고 다음 단계로 갈지 결정 |
| R4 | 병렬 분해 여부는 에이전트가 판단. 각 작업은 별도 공간, 메인은 merge 전까지 무영향, 1..N(수십 개) |
| R5 | 워크플로 최소화. 없으면 조합 |
| R6 | 스킬 추가가 쉽고 워크플로에 붙일 수 있으며, 유용성 평가가 됨 |
| R7 | 평가 기준은 #409 지표(G, S, 누락, 오동작, 아키텍처, 비용/run, 거짓 완료, integrity) |
| R8 | #409에서 이긴 워크플로만 붙여 쓸 수 있는 확장성 |
| R9 | 프로덕트 수준: 안정성, 상태 관리, 이벤트 로깅, 기업 개발자 사용 |
| R10 | 부록 B의 worktree PR·회귀 원장 항목 회귀 금지 |
| R11 | 진행 중 run에 들어오는 사용자의 자유 대화 입력(추가 요구·계획 변경·범위 축소·질문·승인/거절·무관한 새 작업·중단·이전 결정 번복)은 스킬 재호출 없이도 **정해진 경로**(ledger fact·그래프 재진입·무효화·거부)로만 처리된다. 경로 밖의 조용한 범위 확장과 자기 신고 확정은 0이어야 하되, 제품이 기계적으로 잡는 것은 artifact 경유 delta와 write_scope 밖 diff뿐(§9)이고 나머지는 host 수준 시나리오 측정(C-mid, §17)으로 0에 수렴시킨다. 결정적 테스트(ledger fixture)와 측정이 함께 있다(midrun r1) |

### 0.2 암묵 요구 (사용자가 말하지 않았지만 기업 사용에 필요)
| # | 요구 | 왜 |
|---|---|---|
| I1 | 업그레이드·롤백 중 진행 중 run 보존 | 팀에서는 kit 버전이 사람마다 다름 |
| I2 | 다중 repo·다중 사용자·CI(headless) 실행 | 로컬 개발자뿐 아니라 파이프라인에서도 돌림 |
| I3 | 감사 추적 — 누가(사람/하네스/에이전트) 무엇을 승인·실행했나 | 규정 준수, 사고 조사 |
| I4 | 비밀정보·자격증명이 worker·transcript·ledger에 새지 않음 | 보안 심사 |
| I5 | 자원 상한 — 동시 worker 수, 비용, 시간, 디스크, git lock 경합 | 수십 개 병렬에서 호스트가 죽지 않게 |
| I6 | 관측성 — 구조화 이벤트, 지표, 추적 ID, 외부 수집기 연동 | 운영팀이 대시보드로 봄 |
| I7 | 장애 복구 절차가 사용자 개입 없이 결정적 | R2·R9 |
| I8 | 공급망 무결성 — kit·hook·skill digest, 변조 탐지 | 기존 hook integrity 계약 유지 |
| I9 | 데이터 보존·삭제 정책 — transcript·evidence·archive 수명 | 저장 공간, 개인정보 |
| I10 | 결정론 검증 가능성 — 같은 ledger로 같은 결정을 재현하는 테스트 | R1을 증명 |
| I11 | 호스트(Claude/Codex/OMP) 차이를 흡수하는 capability 선언 | Codex는 PostToolUse에 exit code 없음(`host_write_boundary.py:162-163`) |
| I12 | 사람 승인 지점의 명시적 식별과 timeout | 무한 대기 방지, CI에서는 승인 없음 모드 |

### 0.3 비범위
Temporal·LangGraph·메모리 엔진 도입, clone 기본값, 원격 VM provider, GUI. 1라운드 리뷰 결론 유지. #316 경계: 메모리는 **non-shipped 유한 분석 도구**(입력 digest를 기록하는 경험 검색 평가 + 읽기 전용 consolidate 보고서 패턴, §22)까지만 실험하고, 기본 memory store·시작 시 recall·closeout 메모리 결정 gate는 두지 않는다.

---

## 1. 원칙

1. **전이는 fact로 계산한다.** `next(ledger, policy) → Decision`은 순수 함수. 입력 중 **harness/profile이 고정한 것**(verify 명령, hidden check, hook 기록)만 gate에 쓰고, **에이전트가 선언한 것**(criteria 문구, plan)은 라우팅에만 쓴다. 리뷰 verdict는 advisory + bounded fix round. (2라운드 T3·T4·D11) **사용자 발화의 분류**(추가 요구·계획 변경·질문·승인·새 작업·중단·번복)도 에이전트 선언이다 — 라우팅 전용이며, 제어기는 발화를 읽지 않고 에이전트가 부른 닫힌 동사(`spec confirm`·`spec approve`·`plan submit`·`continue --approve`·`abort`)의 구조적 전제만 검사한다(R11, midrun r1 K1).
2. **단일 writer.** 상태 필드마다 writer는 하나. 제어기만 ledger를 쓰고, worker 쪽 기록은 worktree spool(untrusted, §6)에 남을 뿐이며 제어기가 collect 때 옮긴다. host 세션은 제어기가 아니다(1라운드 F3).
3. **ledger만으로 재진입.** 프롬프트는 `render(ledger, step)`. 대화 이력·프로세스 메모리에 의존하는 상태는 없다. 프로세스가 죽으면 `af next`를 다시 부르면 된다.
4. **leader는 읽기 전용.** merge는 integration workspace에서 제어기만 수행하고, leader branch 갱신은 DONE 이후 단일 fast-forward다. 수십 개 병렬에서도 leader 쓰기 경로는 0개.
5. **fail-closed, 단 복구 명령은 항상 통과.** 회귀 원장 #87·#89 계약. 사전 차단은 두 규칙만(#165).
6. **측정 없이는 기본값이 아니다.** 워크플로 조합·스킬은 #409 harness에서 사전등록된 가설을 통과한 것만 `default`. 나머지는 `optional`/`inconclusive`.
7. **arm과 제품은 같은 코드.** harness 모드는 "daemon 없음, turn 안 완료" 제약을 켠 것뿐이다. 다른 구현이면 외부 타당성이 없다(2라운드 ④ 기각 사유).

---

## 2. 아키텍처

```mermaid
graph TB
  subgraph Host["Host adapters (Claude / Codex / OMP / CI headless)"]
    H1[entry skill] --> H2[hooks: PreToolUse guard · PostToolUse record · Stop gate · SessionStart render]
  end
  subgraph Control["Control plane (stateless CLI `af`)"]
    C1[next · render · verify-done] --> C2[plan validator]
    C1 --> C3[dispatch / collect / observe]
  end
  subgraph State["State plane"]
    S1[(ledger.jsonl append-only, hash chain)] --> S2[projection: status.json]
    S1 --> S3[(events.jsonl → OTel exporter)]
  end
  subgraph Workspace["Workspace plane"]
    W1[leader: read-only] --- W2[integration worktree]
    W2 --- W3[task worktrees ×N]
  end
  subgraph Worker["Worker plane"]
    K1[claude -p --session-id] 
    K2[codex exec --json]
  end
  subgraph Evidence["Evidence plane"]
    E1[command runs + attempt token + tree hash]
    E2[verify re-run on committed sha]
    E3[reviewer verdicts]
  end
  subgraph Ext["Extension plane"]
    X1[composition registry] --> X2[skill manifests + eval_status]
  end
  Host --> Control --> State
  Control --> Workspace
  Control --> Worker --> Evidence --> State
  Ext --> Control
```

계층 간 계약:
- Host → Control: `af` 명령만. host는 ledger 파일을 직접 읽지 않는다(projection `status.json`만).
- Control → Worker: spawn argv + attempt token + render 결과. worker → Control: worktree spool(hook 경유, untrusted) 또는 종료 코드.
- Control → Workspace: 생성·adopt·merge·remove. worker는 workspace를 만들거나 지우지 못한다.
- Ext → Control: composition graph(원문·전개본·treatment digest)·node type·subgraph·manifest는 run 시작 시 bundle로 복사해 digest로 pin(§10). 실행 중 교체 불가. `next()`는 pin된 전개 그래프의 해석기다.

---

## 3. 개념 모델

| 개념 | 키 | 설명 |
|---|---|---|
| Repository | `repo_id` = git common dir의 registration identity(#140 계약, 유도값 금지) | runtime root `<git common dir>/agent-flow/`(ledger·설치본 `kit/`·lock·gitconfig, git-private) + 사용자 상태 루트 `$AGENT_FLOW_STATE_ROOT` → `$XDG_STATE_HOME/agent-flow` → `~/.local/state/agent-flow/`(중앙 ws `worktrees/<repo_id>/`·archive, §16) |
| Run | `run_id` = UUIDv7 | 사용자 요청 하나. composition·bundle digest·integration target을 pin |
| Spec revision | `(run_id, spec_rev)` 단조 증가 | 초기 SPEC은 무승인 baseline(rev 1, #162), 이후 사용자 채팅 확인 → `spec.delta_confirmed(rev+1)`. 항목 집합 = rev 1 items + delta 순차 적용. 변경은 활성 invocation을 `stale(spec)`으로 만들어 `revision` 엣지로 `spec` 노드 재진입(R11 §10.2) |
| Plan revision | `(run_id, plan_rev)` 단조 증가 | 분해 결과. `cause: initial\|rework\|revision`·결속 `spec_rev`·task별 `def_digest`(criterion 내용 digest 포함) 기록. 변경은 새 rev + 정의가 바뀐 task와 그 하류 무효화(1단계 `max_tasks: 1`은 전체) |
| Task | `(run_id, task_id)` | criteria 부분집합, write_scope, depends_on, verify 명령(profile/case 고정 목록에서 선택) |
| Attempt | `(task_id, attempt)` 단조 증가 | 한 번의 worker 실행. token = HMAC(run secret, task, attempt, nonce). `agent_step` invocation마다 새 attempt; `max_attempts`는 한 invocation 안의 retry 상한(§10.2) |
| Node invocation | `(run_id, path, seq)` | 전개 그래프의 노드 path에 들어간 횟수. 재진입(rework·retry·subgraph 재호출)은 새 invocation, 이전 adoption 무효(§9 G23). 전이는 `edge.taken` 1건(§5·§10.2) |
| Workspace | `ws_id` = linked worktree의 git 등록 경로 + inode(#140) | task당 1개. integration은 run당 1개 |
| Worker session | `(attempt, host, session_id)` | CLI 프로세스. pid + start_time을 ledger에 기록 |
| Evidence | `(attempt, seq)` | command run / verify re-run / review verdict / tree hash. receipt는 sha 결속 캐시, 노드가 쓰는 것은 `node.adopted` fact |
| Composition | `comp_id@version` 원문 digest + treatment digest(§10.6) | 정적 그래프(노드·엣지·진입·단일 `done`, §10). #409 arm과 1:1(단위는 treatment digest) |
| Skill | `name@sha256` | manifest(attach, requires, produces, cost_hint). eval_status는 registry 밖 |

---

## 4. 상태 모델

### 4.1 Run — 내장 그래프의 투영
run 상태 기계는 별도 정의가 아니라 **내장 composition graph(§10.3 `core-stage1`·`core-v2`)의 투영**이다: 상태 = 활성 run-scope node invocation의 `phase` 라벨, 전이 = 그래프 엣지(`edge.taken`), `blocked`·`aborted` = overlay. 아래 도식은 `core-v2`(3단계)의 투영이고 1단계 `core-stage1`은 `executing`이 단일 `work` 노드(int ws bound 세션)이며 `verifying → executing`(통합 verify `fail|error`·review `request-changes`의 재작업, collector round)이 추가된다.
```mermaid
stateDiagram-v2
  [*] --> created
  created --> spec_pending: start → node.entered(spec)
  spec_pending --> planned: spec.baselined(initial, 승인 불필요 #162) ∧ criteria≥1 ∧ 각 criterion verifier 1개
  planned --> executing: plan.validated(rev) → fan_out 인스턴스 생성
  executing --> integrating: ∀task 인스턴스 exit(evidenced) → fan_out.joined
  integrating --> executing: integration.conflict(retry) → 충돌 task 새 ws(base=int HEAD), attempt+1
  integrating --> verifying: integration.merged → verify_run
  verifying --> done: verify_run.green → review_run.approve(2+ 독립) → spec_check.met ∧ done 전제(§9)
  verifying --> planned: review_run.request-changes ∨ spec_check.unmet, collector round < max_plan_revs → plan_rev+1
  verifying --> blocked: review_cap | plan_revs_exhausted | graph_declared(verify_run.fail|error) | done_unmet
  executing --> blocked: attempt_cap | budget | budget_unknown | timeout | unknown_unresolved | schema_ahead | bundle_invalid | io | graph_fuel | revision_cap
  spec_pending --> blocked
  planned --> blocked
  integrating --> blocked
  blocked --> resume_to: continue (fact 기록 후 next() 재계산, 같은 invocation)
  created --> aborted: abort
  spec_pending --> aborted
  planned --> aborted
  executing --> aborted
  integrating --> aborted
  verifying --> aborted
  blocked --> aborted
  done --> [*]
  aborted --> [*]
```
- `blocked`는 `resume_to`(활성 invocation)를 가진다. 출구는 `continue` 하나: 관측 fact(§4.2)를 기록한 뒤 `next()`가 재계산한다. `blocked`는 저장된 flag가 아니라 **핸들러가 매번 돌려주는 결과**이며(§10.2·§6 해소 규칙 표) 별도 `reconcile` 동사는 두지 않는다(§6, #87·#89·#165).
- `review_cap`·`plan_revs_exhausted`·`attempt_cap`·`rework_cap`·`graph_fuel`에 닿으면 **차단**이다(#178). cap은 통과 조건이 아니다. round는 collector별(`rounds_max`), attempt 상한은 invocation 안의 retry에만(§10.2). `revision_cap`(R11)은 사람의 결정 횟수(`max_revisions`)이므로 rejection collector 상한이 아니라 사용자 ack로 `max_revision_acks`까지 연장되는 재평가형이다(§10.2·§6 해소 표).
- **R11 투영(midrun r1)**: 그래프에 없는 상태 두 가지가 투영에 더해진다. (1) **`wait(spec_delta_pending)`** — int ws의 spec artifact가 최신 spec rev와 다르게 관측됐고(`spec.observed{delta_digest ≠ null}`, §5) 아직 `spec.delta_confirmed`가 없으면 활성 run-scope invocation은 forward key를 내지 않는다(라벨은 그대로, `status.reason = spec_delta_pending`, blocked도 pause도 아님). (2) **`revision` 전이** — 확정된 spec/plan rev가 활성 invocation의 결속 입력보다 새로우면 `stale(spec|plan)` → `edge.taken{class: revision}`로 `spec`/`plan` 노드에 재진입(라벨은 target `phase`로 돌아감: `spec_pending → planned → executing`). 두 상태 모두 ledger 레코드만으로 계산된다(INV-1).
- v2.3의 `verify_fail`은 그래프 선언 차단 `graph_declared{node: verify_run, key: fail|error}`(제자리 재판정, §10.1)로 흡수됐다. 1단계는 통합 verify 실패가 차단이 아니라 단일 worker의 재작업이다(v1 `default.yaml` gates → fix-loop와 같은 의미).
- `done`에는 독립 reviewer 2+의 approve가 필요하다(#25·#28·#30). advisory인 것은 "verdict가 fix round를 연다"는 점이지 "approve 없이 done"이 아니다. `done` 전제는 kind에 고정되어 그래프가 편집할 수 없다(§9·§10.5 V10).

### 4.2 Task
`pending → ready(deps evidenced) → assigned(ws allocated, attempt.reserved) → running(worker.started) → evidenced | failed | unknown`
- **reserve-then-spawn**: `attempt.reserved {task, attempt, nonce}`를 CAS로 append한 **뒤** spawn하고, token = HMAC(run_secret, task, attempt, nonce). 제어기가 spawn 직후 죽어도 재시작은 같은 nonce의 reserved 레코드를 보고 `(pid 미기록)`→unknown으로 처리하지 재spawn하지 않는다(리뷰 D1).
- `unknown`: exit code 미수신. `continue`의 관측 단계가 `(pid, start_time, pgid)` 생존 확인 → 살아 있으면 running 유지, 죽었으면 `failed` 또는 `unknown` 유지. **관측은 `evidenced`를 만들지 않는다**(#100·#103) — evidenced는 커밋 sha에 대한 제어기 verify 재실행(§9)으로만. 시간 경과만으로 살아 있는 소유자를 실패 처리하지 않는다(moru-core 반례, §22). darwin `start_time`은 `proc_pidinfo(PROC_PIDTBSDINFO).pbi_start_tvsec`, Linux는 `/proc/<pid>/stat` 22번 필드. 못 얻으면 capability 미충족으로 기록하고 `unknown` 유지.
- drift 분류(각각 fact): `head`, `task_worktree`(미커밋), `bundle`(composition·skill digest 불일치 → `blocked(bundle_invalid)`, 새 승인 금지 #224), `pending_command`, `unmeasured`(git 응답 불가 → `blocked(drift_unmeasured)`). kit 바이너리 digest는 drift 대상이 아니다(#216로 install 자체를 막는다, §15).
- `failed → ready`는 attempt+1(`cause: retry`), 상한 `policy.max_attempts`(기본 3)는 **한 node invocation 안의 retry 횟수**에만 걸린다(`blocked(attempt_cap)`). rework 재진입(review `request-changes`·verify `fail` 등)은 새 invocation이며 attempt 상한이 아니라 collector `rounds_max`에 걸린다(§10.2). `verifying → planned`는 `policy.max_plan_revs`(기본 2, `plan` collector의 round).
- 이전 attempt의 제출은 token(nonce 포함) 불일치로 거부(fencing). 새 attempt 전 이전 pgid 종료 확인.
- **revision 중 running attempt(R11 §5.5, 3단계 잠정 — D-R6·D-R11)**: `plan.validated(rev+1)`에서 `def_digest`가 바뀐 task와 그 `depends_on` 하류만 `policy.revision.running: cancel`(기본) — token 폐기 → pgid SIGTERM→SIGKILL → `task.unknown` → `continue` 관측 → 새 인스턴스 attempt 1(옛 ws 보존, gen+1); `unchanged_from_rev`인 task는 drain(인스턴스·adoption·attempt 유지). 사용자의 "잠깐 멈춰"는 3단계 `af cancel --task <id>|--all`(비면제, `attempt.cancelled{task, attempt, authorized_by}`)이며 1단계는 daemon이 없어 전진 명령을 부르지 않는 것으로 충분하다. 늦게 도착한 이전 invocation 산출물은 token 불일치로 거부되고 receipt는 캐시에 남되 adoption은 새 invocation 조건으로만(§9 G23).

### 4.3 불변식 (테스트로 고정)
- INV-1 `next()`는 ledger 바이트와 policy(pin된 전개 그래프 포함)만 입력. 시계·env·git 상태를 직접 읽지 않는다. (git 상태는 `af continue`의 관측 단계가 fact로 기록한 뒤 next가 읽는다. run이 참조하는 git 기준 OID — `integration_base_oid`·`base_oid` — 도 `run.created`·`ws.allocated` fact에서 읽는다. `status`는 기록하지 않는다, §6.)
- INV-2 같은 `(ledger, policy)` → 같은 Decision. property test로 100회 재생.
- INV-3 (r2 G2, INV-3′) v2 프로세스(제어기·worker·reviewer·hook·verify 임시 checkout)는 run 수명 동안 leader의 **보호 집합**(§7.2에 열거; 예외는 run 전용 ref `refs/heads/af/<run>/**`·`int-<run>`과 그 `logs/`, 그리고 `.agent-flow/`의 런타임 기록 경로)에 쓰지 않는다(DONE 후 `leader_ff: on_done` 단일 ff 제외). **사용자**의 leader 변화는 금지 대상이 아니라 분류 대상이다: `continue`의 관측이 세 축(HEAD·status·보안 digest, §7.2)으로 fact를 남기고 status 축만 승인 가능(#165·#169), HEAD·보안 digest 축은 승인 불가·복구 명령 통과. 강제 수단은 sandbox(3단계 worker, 1단계 reviewer·verify) + 1단계 tripwire(bound int ws) + 제어기 관측이며 1단계 worker에는 OS 강제가 없다(`run.created.enforcement`, §7.2·D15 잠정). "바이트 동일" 문구는 철회(정상 pull 1회로 영구 blocked, #89).
- INV-4 한 task의 running attempt는 ≤1. 새 attempt 시작 전 이전 token 폐기 + 프로세스 종료 확인. (프로세스 종료 확인은 제어기가 spawn한 attempt의 조건이다. 1단계 `kind=host` attempt — bound int ws의 사용자 세션 — 는 제어기가 띄우지 않으므로 R11 revision 시 token 폐기만으로 회전하고 세션은 host 소유로 남는다, midrun r1 J L1.)
- INV-5 evidence의 `tree_hash`가 채점/merge 대상 sha와 같지 않으면 매핑에 쓰지 않는다.
- INV-6 ledger는 append-only, 각 레코드에 `prev_hash`. 중간 삭제·수정은 검증 실패.

---

## 5. Ledger

위치: **leader 쪽 runtime root** `<git common dir>/agent-flow/runs/<run_id>/ledger.jsonl`(해석 규칙은 §16: §7.2 env로 common dir, 실패 시 leader 안으로 접지 않고 정지, #27·#29·#315). `~/.agent-flow/...` 경로를 하드코딩하지 않는다. run 종료 archive(`.tar.zst` + digest)는 사용자 상태 루트 `archive/<repo_id>/`에 둔다(`.git/` 제외 백업·재clone에서도 I3 보존). worker write scope 밖이며 checkout 안이 아니다(#27 — 사용자의 `git clean -fdx`로 ledger·evidence·cost가 지워지지 않는다; 지워지는 것은 leader `.agent-flow/`의 설치본·claim·spool·stamp cache이며 그 복구는 §14.1 "설치본 소실" 행, r2 G24). harness arm에서만 project 내 `.agent-flow/runs/<run_id>/`로 매핑(chain-next archive 규칙, 2라운드 F8; harness checkout은 일회용이고 사용자가 없다). verify·reviewer용 임시 checkout도 runtime root 아래 `<runtime_root>/runs/<run_id>/checkouts/<seq>/`에 둔다(r2 G22 — v1 사전 차단의 "runtime state" 리터럴 보호 + tripwire 제외 디렉터리 #218 규칙 안).

레코드:
```json
{"seq":42,"ts":"…","type":"evidence.command","run":"…","task":"t1","attempt":2,
 "actor":{"kind":"worker","session":"…"},"payload":{…},"schema":1,"prev_hash":"…","hash":"…"}
```
- 타입 집합: `run.created|spec.baselined|spec.delta_confirmed|plan.proposed|plan.validated|plan.rejected|task.ready|ws.allocated|ws.released|attempt.reserved|worker.started|worker.turn_started|worker.turn_ended|worker.exited|evidence.command(untrusted)|evidence.verify|evidence.test_first|evidence.spec|evidence.review|evidence.tree|evidence.integrity|evidence.exec(5단계)|evidence.ci(6단계)|task.evidenced|task.failed|task.unknown|integration.merged|integration.conflict|fan_out.joined|node.entered|edge.taken|node.adopted|run.blocked|run.done|run.aborted|handoff.written|policy.pinned|policy.override|bundle.pinned|cost.call|leader.observed|toolchain.observed|spec.observed|attempt.cancelled(3단계)|approval.*`(`approval.*` ⊇ `spec_item`·`leader_drift_ack`·`revision_cap_ack`·5단계 `<kind>{decision: approve|reject}`; R11 midrun r1). 그래프 실행 레코드(§10, 1단계 schema 1부터): `node.entered {invocation, path, kind, scope, task?, cause: start|instance(fan_out seq)|retry(attempt), inputs{type: seq}}`(엣지가 아닌 진입만; crash 복구는 레코드를 만들지 않음), `edge.taken {from_invocation, key, facts[seq], to_path, to_invocation, class, collector?, round?, revision?, inputs{type: seq}}`(**from의 exit와 to의 entry를 한 레코드로** — 부분 기록 상태가 없음; `class ∈ {forward, rework, retry, event, revision}`, `revision`은 `key: stale(spec|plan)`·`revision: k`·`facts: [유발 fact seq]`, §10.2), `node.adopted {node_invocation, receipt_ref, sha}`(§9 G23). `bundle.pinned.graph = {id, version, digest_source, digest_expanded, treatment_digest, subgraphs{}, node_types{}, prompts{}, loader_format, source{path, blob_oid, last_commit, author}|null, eval_status}`는 `bundle.pinned`의 필드. fact는 세 부류다 — 상태 fact(`spec.*`·`plan.*`·`task.*`·`ws.*`·`integration.*`·`fan_out.joined`·`approval.*`: 최신 유효 seq를 노드 진입 시 `inputs{}`에 결속), receipt(`evidence.*`: sha 결속 캐시, 현 invocation의 `node.adopted`로만 사용), 관측(`leader.observed`·`evidence.ci`·`worker.*`·`toolchain.observed`: 활성 invocation 핸들러가 자기 창에서 읽음). **예외(R11 D-R16)**: `spec.observed{observation_seq, artifact_digest, delta_digest|null, items[]}`는 run 수준 상태 fact이지만 진입 시 결속하지 않고 **최신 1건을 모든 run-scope 핸들러가 창 무관하게 읽는다**("현재 artifact가 ledger와 다른가"는 run의 상태다). `continue`가 int ws의 spec artifact를 매번 읽어 `(artifact_digest, delta_digest)`가 직전 관측과 다를 때만 기록하며, 해소(복원)도 `delta_digest: null` 1건으로 남는다 — 관측 창 규칙으로 두면 복원이 영구 `wait`가 되고 forward 엣지 뒤 조용히 풀린다(midrun 리뷰 J C1·H1). R11 레코드 필드: `spec.baselined{rev, cause: initial|revision, from?, artifact_path, artifact_digest, items[]}`, `spec.delta_confirmed{rev, supersedes_rev, items[snapshot{kind, spec_id, requirement_before?, requirement_after?, verifier}], delta_digest, artifact_digest, authorized_by{kind, channel, session_id|null, turn_ref|null}, recorded_by{kind: agent, session_id|null, host}}`, `plan.validated{rev, cause: initial|rework|revision, spec_rev, tasks[{task_id, def_digest, unchanged_from_rev|null}]}`(`def_digest = sha256(criteria[{id, content_digest(requirement, verifier)}], write_scope, depends_on, verify, workspace)`), `plan.rejected{reason: …|stale_spec_rev|no_change}`, `run.aborted{authorized_by, recorded_by}`, `approval.spec_item{spec_id, item_digest, spec_rev, authorized_by, recorded_by}`, `approval.revision_cap_ack{authorized_by, recorded_by, revision_count, delta_digest}`. run 시작 시 `schema`를 `run.created`에 고정하고 그 run은 그 schema로만 기록한다(다운그레이드 후 재개 가능, 리뷰 D11).
- 쓰기: 단일 writer(제어기 프로세스)가 run별 `flock`(기존 `_cross_process_lock` 규약, PID 회수 금지 #124·`worktree_isolation.py:146-149`) 아래에서 append. API는 `append(record, expected_prev_hash)` — 긴 git 관측은 lock 밖에서 하고 commit 시점에 `expected_prev_hash`가 현재 tail과 같을 때만 쓴다(CAS). 실패는 Decision 재계산. 저장 primitive: `O_NOFOLLOW` 디렉터리 fd + `O_EXCL` 임시 파일 + file·dir fsync + 0600(기존 runner journal `runner.py:1403` 규약 확장). projection·index·derived events도 같은 primitive.
- 읽기: 누구나. host가 소비하는 `status_json`은 **v1 emitter 바이트 호환**이다(`workflow_status.py` 키: `status, run, task, current_phase, reason, detail, required_artifact, report, next_command, approval_command`; stdout 줄 머리 `status_json:`과 `next_command:`; `next_command`에 `--worktree` selector 포함 — #291·#290·#216, binding은 여기서만 생긴다). 합성 규칙(r2 G7): `approval_command`는 항상 `af continue --worktree <int> --approve <token>`; `next_command`는 pause(표시 artifact 승인 대기)에서 `af continue --worktree <int>`, blocked·drift에서 읽기 전용 `af status --worktree <int>`(#80·#73). token은 `approval_command`에만 나오고 `(run, step attempt, 표시 artifact digest)` — leader status 축 drift에서는 `continue`가 기록한 `leader.observed{observation_seq, report_digest}` — 에 결속되어 artifact·보고가 바뀌면 거부된다. `approval_command`가 있는 blocked는 status 축 drift·`revision_cap`(ack 잔여 시, token = `(run, revision count, 최신 delta digest)`, R11)과 pause뿐이며 HEAD 축·`repo_metadata_tampered`·`hook_integrity`·`gate_unavailable`에는 없다. **pending spec delta(R11 §9)**: `status`는 v1 활성 run 값 그대로(blocked 아님)·`reason: spec_delta_pending`·`next_command = af status --worktree <int>`·`approval_command` 없음(token이 아니라 digest 결속)·`detail`에 pending since seq·경과 턴·delta 요약(`added|modified|deleted` 항목)·**에이전트 향** recorder 명령 문자열(`af spec confirm --worktree <int> --spec-rev <n> --delta <d>`; 사람에게 터미널을 치게 하지 않는다 #162)·`observed_now`(recorded 관측 대비 same|changed|resolved). 고아 run(§6 `start`, D-R5)도 `detail`/`report`에만 나온다. `run.status`·`worktree` 같은 새 키를 만들지 않는다.
- 스키마 버전: 레코드별 `schema`. 상위 버전 레코드를 만나면 `next()`는 `blocked(reason=schema_ahead)`를 반환하고 복구 명령은 통과. (binding `_BINDING_VERSION`과 같은 원칙) **손상·미지원 스키마를 빈 상태(`runs: []`)로 정규화하는 코드 경로는 금지**(guard `test_ledger_corruption_never_reads_as_empty`; moru-core 반례 §22).
- 압축: 없음. run 종료 시 archive(`.tar.zst` + digest). 기존 cleanup journal·archive digest 봉인(`worktrees.py:811-944`) 재사용.
- 보존: 기본 90일, profile `retention.runs_days`. transcript는 별도 `retention.transcripts_days`(기본 30). 삭제는 `af gc`만, 활성 run·미보관 evidence는 제외.

---

## 6. 제어기 (`af`)

`af`는 **설치 launcher `agent-flow`의 alias**다 — 별도 바이너리면 lifecycle 인식(`host_write_boundary.py:2536-2539`)·own-abort(`:818`)·harness 승인 접두어(`arm_compare.py:2617`)·자기 승인 정규식(`:278`)이 전부 깨진다(#372). 설치 형태(r2 G9 → packaging r1 K4·K5): launcher는 **설치 바이너리 자신** `<git common dir>/agent-flow/kit/bin/af`(Rust static 바이너리, 인터프리터·sh 간접 없음, kit.json `binary.sha256`)이고, `<leader>/.agent-flow/bin/{af,agent-flow}`는 그것을 가리키는 symlink(kit.json `binary.links[]`; v1 SKILL.md의 `.agent-flow/bin` PATH 규약·harness 이름 유지)다. `_launcher_as_bare`의 v2 규칙: 명령 이름 낱말을 cwd 기준 realpath로 풀어 kit.json 기록 경로와 같고 stamp cache digest가 일치하면 bare `agent-flow`와 동치(`~` 낱말·cwd 없는 상대 낱말 불인정, symlink된 root 디렉터리 경로 허용 — #372 원문 규칙; "바이트 단위 동일" 아님). argv[0] bare 인식 집합은 {`agent-flow`, `af`}로 **열거**하되 `_LIFECYCLE_COMMANDS`(`status`/`continue`/`run`/`start` 4개)는 불변 — `test_lifecycle_exemption_stays_narrow`가 이름 집합과 동사 집합을 둘 다 고정한다. 설치 등급 동사 `install`·`uninstall`·`doctor`와 host가 부르는 `hook <name>`은 lifecycle 면제 밖(R1 판정)이다. 전역 실행 파일(origin `agent-flow-kit`; 전역 `agent-flow`·`af`는 두지 않는다 — v1 병행 기간 이름 충돌 방지)에서 부른 lifecycle 명령은 cwd의 common dir에서 설치본을 찾아 digest·소유자·mode·schema를 검증한 inode로 exec(argv·stdin 그대로, #137)하고, 설치본 부재·손상이면 `status`·`abort`만 origin 자기 코드로 runtime root를 읽어 실행한다(복구 명령은 항상 통과). 짧은 이름 `af`가 다른 도구와 겹치면 그 도구의 같은 네 동사 호출이 면제되는 위험은 수용한다(면제는 그 동사에만 걸리고 경로형 인자는 `_foreign_checkout_target`이 거부). `abort`는 면제가 아니라 own-abort 특권(#371·#372)이다. 이하 `af` = `agent-flow`.

| 명령 | 입력 | 효과 | 경계 분류 |
|---|---|---|---|
| `start --composition <id>` | 과제 텍스트 | run 생성, integration ws 생성, bundle·composition graph pin(§10). `--composition`은 `enabled.default`가 `null`인 동안(#409 전) **필수** — 없으면 사용 가능 목록 + rc 2(§10.6). **bound 세션의 두 번째 `start`(R11 D-R5)**: CLI는 호출 세션을 모르므로 세션 기준으로 거부하지 못한다 — linked cwd면 rc 2(§7.1); leader cwd면 run B·int ws B가 생기되 PostToolUse 재bind가 "already bound"로 거부해(#65·#86) run B는 bound 세션 없는 **고아**가 되고 `status`가 "생성 세션 없음"으로 보고·`abort`를 안내한다; argv에 `--host-session-id`가 있을 때만 rc 2(best-effort). 세 번째 사전 차단 규칙은 두지 않는다. `--reuse-existing-worktree`는 이전 run archive의 최신 spec rev와 현재 artifact의 diff를 배너로 표시(기록 아님) | lifecycle(기존 동사) |
| `status` | — | projection 출력 **+ 읽기 전용 관측**(pid 생존, drift)을 `recorded`/`observed_now`로 **구분해** 출력 — ledger·run-state·claim·checkout 쓰기 없음, **관측 fact 기록 없음**, 모델 호출 없음(runtime root 아래 성능 캐시만 허용, Decision 입력 아님). 기록된 보고와 지금 관측이 다르면 "기록 후 변화 — `continue`로 재보고"를 표시(r2 G7) | lifecycle |
| `continue [--approve <token>]` | — | 관측 → `leader.observed`·drift fact 기록 → `next()` → 다음 step 렌더 / 승인 처리(token은 방금 기록된 관측에 결속) / blocked 복귀. **복구 동사는 이것 하나**. verify 재실행·RED probe도 여기서(§9). R11: 관측에 int ws spec artifact(`spec.observed`, 변화 시만 기록)·run-scope 핸들러의 `stale`·`wait(spec_delta_pending)` 판정·`revision` 엣지 1건 전이 포함(§10.2); 5단계 `--reject <token>`은 `approval` 노드 전용 | lifecycle |
| `run` | — | v1 동사 유지(호환) | lifecycle |
| `abort` | — | **leader 또는 integration ws에서만** run 종료 + 전 worker 종료 + ws 보존. task ws에서 부르면 해당 attempt cancel로 한정(#371 특권 비확대) | 복구(`_is_bound_own_abort` 유지) |
| `plan submit <json>` | plan 후보 | validator → `plan.validated{cause, spec_rev, tasks[].def_digest}`/`rejected`. 결속 spec rev가 최신이 아니면 `rejected{stale_spec_rev}`, 현재 rev와 내용이 같으면 `rejected{no_change}`(R11 — 상한 우회 차단). 사람 승인 없음(plan은 라우팅 전용, D-R4) | 일반(bound 세션 자기 run만) |
| `spec confirm --worktree <int> --spec-rev <n> --delta <digest>` | — | **recorder(R11, #162·#370)**: 사용자의 채팅 확인 뒤 에이전트가 부른다. ledger lock 안에서 int ws `.agent-flow/spec.md`를 다시 읽어 rev n 대비 delta를 재계산 → digest 일치·n == 최신 rev·항목마다 verifier 1개·principal ∈ {human, harness}(§13 유도)·bound 자기 run·**int ws cwd만**·leader drift 검사 뒤 → `spec.delta_confirmed{rev n+1}` CAS append. 두 인자 생략·불일치·호출 중 artifact 변경 → rc≠0·레코드 0. 동시 호출은 첫째 보존·둘째 거부. `--run-dir`(v1)는 checkout 지정 옵션으로 분류(linked worktree 안 거부) | 일반(bound 세션 자기 run만, **비면제**) |
| `spec approve <spec-id> --worktree <int> --spec-rev <n>` | — | **recorder(R11, `manual` verifier)**: 같은 검사 → `approval.spec_item{spec_id, item_digest, spec_rev}`; 유효 범위 `(run, spec_id, item_digest)`(내용이 같으면 이후 rev에서 유지, `modified`면 무효). 서로 다른 항목의 동시 승인은 모두 보존(#210), 같은 항목 중복은 no-op | 일반(비면제) |
| `cancel --task <id>\|--all`(3단계) | — | 사용자의 "잠깐 멈춰": running attempt token 폐기 + pgid 종료 → `attempt.cancelled{authorized_by}`, 인스턴스 `ready` 복귀. run을 끝내지 않는다(`abort`와 별개, D-R6 잠정) | 일반(bound 자기 run, 특권 없음) |
| `run-tasks [--max-parallel N] [--until-idle]` | — | ready task에 ws 할당 + attempt.reserved + spawn, **foreground 감독**, 수집 | 일반 |
| `verify-done` | — | criteria↔evidence 매핑 계산, 빠진 목록 | 일반 |
| `render --task <id>` | attempt token | `render(ledger, task)` 출력. **token 없으면 빈 출력**(reviewer 세션 주입 방지 #232) | 일반 |
| `next` | — | `continue`의 계산 부분만(dry-run, 쓰기 없음) | 일반 |
| `fsck` / `metrics` / `cost` / `export` | — | 진단·집계·아티팩트. 쓰기 없음 | 일반 |
| `gc` | — | 보존 정책 적용 | 관리(leader에서만) |
| `supervise` | — | `continue`+`run-tasks` 루프(선택, systemd/launchd) | 관리 |
| `install` / `uninstall`(1b) / `doctor`(1b) | `--root`·`--profile`·`--hosts`·`--ci`·`--toolchain` … | 설치 등급 쓰기(§15 트랜잭션; 활성 run이면 쓰기 0 거부). `agent-flow-kit <dir>` 지름길(#200). linked worktree에서는 leader 설치본이 있으면 rc 0 skip, 없으면 rc 2(#15) | 설치(면제 없음) |
| `hook <name> [--host h]` | host 이벤트 payload(stdin) | PreToolUse guard 2·PostToolUse bind/tripwire/spool(1a), comment-checker·Stop gate·SessionStart render(1b). 항상 `<common>/agent-flow/kit/bin/af` 절대 경로(shell-quoted)로 등록 | host 실행(면제 없음) |

- **`record` 동사는 없다.** hook은 state root에 쓸 수 없다(provider sandbox 기본 거부, `providers/subprocess.py:956-964`). hook은 worktree scratch의 **spool**(`<ws>/.agent-flow-scratch/commands.jsonl`)에 append하고 항상 exit 0. 제어기가 collect 때 spool을 읽어 `evidence.command(source=hook, trust=untrusted)`로 옮긴다. 이 레코드는 **라우팅·진단 전용**이며 gate 입력이 아니다(#102·#326·#181). gate는 §9의 제어기 관측 evidence만.
- **daemon 없음이 기본.** `run-tasks`는 호출 프로세스가 살아 있는 동안만 감독한다. harness에서는 turn 안에 끝나야 하고(상한을 Bash timeout보다 작게), 제품에서는 사용자가 긴 명령을 띄우거나 CI job이 띄운다. `supervise`가 죽으면 다음 `continue`가 잇는다.
- worker spawn: `attempt.reserved` 후 `start_new_session=True`, `(pid, start_time, pgid)`를 `worker.started`로 기록. 종료 확인은 `(pid, start_time)` 일치로만. timeout 시 pgid SIGTERM → 5s → SIGKILL → `task.unknown`. `continue`의 관측이 token 폐기된 고아를 발견하면 **종료**한다.
- 새 명령(`plan submit`, `spec confirm`, `spec approve`, `run-tasks`, `verify-done`, `render`, `next`, `fsck`, `metrics`, `cost`, `export`, `gc`, `supervise`, 3단계 `cancel`, 5단계 `composition validate|list|show`)은 `_LIFECYCLE_COMMANDS`에 **넣지 않는다**(`test_lifecycle_exemption_stays_narrow`·`test_spec_recorders_are_not_lifecycle_exempt`). bound 세션은 자기 run에서만. checkout을 지정할 수 있는 옵션(`--run <id>`·recorder의 `--worktree <int>`/`--run-dir`(v1 호환)·`composition validate <path>` 포함)은 `test_cli_options_that_could_name_a_checkout_are_classified`에 분류하고 linked worktree 안에서는 거부(`cli._foreign_checkout_target`).
- **`next()`는 §10의 그래프 해석기다**: 전개 그래프의 활성 invocation을 위상 순서(fan_out 인스턴스는 `(depends_on 위상, task_id)`)로 돌며 kind 핸들러가 `need(action)|wait|block(reason)|emit(key)`를 돌려준다; `emit`은 그 key의 엣지로 전진(`continue`가 `edge.taken` 1건 append), `@blocked` target·collector 상한 도달은 `blocked`. Decision은 고정 enum `spawn|verify|probe|review|merge|render|pause|advance|wait|done|blocked`. `blocked`는 저장된 flag가 아니라 핸들러가 매번 돌려주는 결과다 — `continue`가 관측·재실행 fact를 기록한 뒤 핸들러가 `block`을 돌려주지 않으면 같은 invocation이 이어진다(adoption 유지); 같은 Decision의 반복은 `run.blocked`를 재기록하지 않는다.
- CLI 인자(`--max-parallel`, `--budget`, `--no-approval`)와 pin된 policy가 다르면 `policy.override` fact를 남기고 **pin이 이긴다**. `--no-approval`은 TTY·host env가 없는 CI principal에서만 허용(리뷰 D10).
- `blocked` 사유 집합(r2·§10 개정 포함): `budget|budget_unknown|timeout|unknown_unresolved|schema_ahead|bundle_invalid|io|ledger_corrupt|drift_unmeasured|review_cap|review_unavailable|plan_revs_exhausted|gate_unavailable|leader_head_drift|leader_status_drift|repo_metadata_tampered|hook_integrity|claim_missing|cross_repo_scope|attempt_cap|rework_cap|graph_fuel|graph_declared|approval_unavailable|done_unmet|verify_invalid|revision_cap|exec_unavailable(5)|ci_repair_cap(6)`. 고정 enum(§12). v2.3의 `verify_fail`은 `graph_declared{node, key}`로 흡수(§10.1). **모든** 사유에서 복구 명령(`status`/`continue`/`abort`, v1 `worktree list`·`remove`)은 통과한다. 해소 규칙은 계열별이다:

| 계열 | 사유 | 해소 | attempt·round 소비 | approval_command |
|---|---|---|---|---|
| 상한(단조) | `attempt_cap`·`rework_cap`·`review_cap`·`plan_revs_exhausted`·`graph_fuel`·`ci_repair_cap`·`budget`·`revision_cap`(ack 소진 뒤) | 없음 — policy는 pin이라 `abort` 또는 새 run(#178 "cap은 통과 조건이 아니다") | 이미 소비됨 | 없음 |
| 재평가형(환경·관측) | `gate_unavailable`·`verify_invalid`·`review_unavailable`·`exec_unavailable`·`io`·`drift_unmeasured`·`unknown_unresolved`·`budget_unknown`·`leader_head_drift`·`repo_metadata_tampered`·`hook_integrity`·`claim_missing`·`schema_ahead`·`bundle_invalid`·`ledger_corrupt` | `continue`가 관측·재실행 fact를 기록 → 핸들러가 block을 돌려주지 않으면 같은 invocation 계속 | 비소비(r2 G2·G5) | 없음 |
| 재평가형(사용자 승인) | `leader_status_drift`·`revision_cap`(`policy.max_revision_acks` 잔여 시, R11 D-R3) | `continue --approve <token>`(§7.2 ack / `approval.revision_cap_ack` — 유효 `max_revisions` +1) | 비소비 | 있음 |
| 그래프 선언(재평가형) | `graph_declared{node, key}` | 같은 invocation 재평가: 관측 kind(`verify`·`ci_watch`·`exec`)는 재관측·재실행, `approval`은 새 `approval.*` fact | 비소비 | `approval` 노드의 `reject`에서만 token 재발급 |
| done 전제 | `done_unmet{missing[]}` | 재평가형(= `verify-done` 출력) | 비소비 | 없음 |
| pause(blocked 아님) | `approval` 노드 진입(§10.1) | `continue --approve <token>`(token = `(run, invocation, 표시 artifact digest)`) | — | 있음 |
| 대기(blocked 아님, R11) | `wait(spec_delta_pending)` — 최신 `spec.observed.delta_digest ≠ null` ∧ 같은 digest의 `spec.delta_confirmed` 없음 | 에이전트가 채팅 확인 뒤 `spec confirm`(확정) / artifact 복원(다음 관측 `delta_digest: null`) / `abort`. CI principal은 `blocked(approval_unavailable)` exit 2. `status.detail`에 경과·출구 | 비소비(상한 미소비) | 없음(digest 결속) |

---

## 7. Workspace plane

### 7.1 배치
- leader: 사용자 checkout(common dir의 main worktree). run 수명 동안 v2 프로세스의 쓰기 0(INV-3′, 보호 집합은 §7.2). `start`는 **leader에서만** 허용한다. linked·adopted cwd에서 `start`하면 rc 2 — 단, #116의 명시적 재사용(`--reuse-existing-worktree`)은 유지해 그 checkout을 integration ws로 쓴다(세 번째 checkout을 만들지 않음). dirty leader는 `--allow-dirty` 명시 시에만.
- `start`가 1회 하는 것(r2 G2·G8·G19·G21): (1) profile 선택을 v1 규칙(`AGENT_FLOW_PROFILE` 최우선 → 명시 → `auto` 설치 탐지 → unknown env generic fallback; unknown kit 오류·malformed 진단 구분·config_root 분리·다중 group 소유권)으로 1회 적용해 `bundle.pinned.profile = {digest(원문 바이트), selected_by: env|explicit|auto, env_value|null, fallback_reason|null, config_root, groups[]}`로 pin — 이후 `status`/`continue`/`verify-done`은 env를 재해석하지 않는다(INV-1, #236 변경). malformed면 rc≠0, run·claim·ws 잔류 없음(#81). (2) 저장소 거부 조건: reftable·`extensions.worktreeConfig`·`shallow`(`--is-ancestor` 증명 불가)·`core.logAllRefUpdates=false`(모든 ff가 unrecorded가 됨)·repo `config`가 실행 파일을 지정(`policy.repo_config_executables: refuse|allow`, 기본 `refuse`). (3) 보안 digest 집합(§7.2)의 현재 값을 `run.created.security_digest`에 pin. (4) `run.created.enforcement: none|landlock|seatbelt`를 기록하고 `none`이면 배너 "격리 미보장(v1 경계 강도)"(D15 잠정). (5) leader ignored 경로 수가 `policy.leader_ignored_warn`(기본 1000)을 넘으면 profile `leader_tripwire: tracked-only` 선언을 권고하는 배너(기본값 불변, #170).
- integration worktree: run 시작 시 생성, 경로는 v1 `plan_worktree`의 중앙 루트(`managed_worktree_context`, 하드코딩 없음, #6·#153), 이름 `int-<run_id>`. base = profile 선언 base의 **불변 OID** `integration_base_oid`(#159, 없는 base 거부). **v1 형식 active claim(`.agent-flow/runs/*/active` + meta `checkout_identity`)을 가진 유일한 checkout** → v1 host 경계·install 차단·adopt 거부·harness `select_checkout`이 그대로 이 run을 "활성 run 1개"로 본다(리뷰 L1 채택안). PR 소스 브랜치. **1단계 worker는 이 integration ws에 bound된 단일 세션**(host 세션 또는 int ws에 띄운 `claude -p` 1개)이고 int 브랜치는 1단계에서 worker-writable이다; verify·리뷰는 int HEAD sha, 선형성 검사는 `integration_base_oid..int HEAD`(r2 G17). 3단계부터 int 브랜치는 제어기 전용(§7.4).
- task worktree: 이름 `t-<run_id>-<task_id>-<gen>`, base = `base_oid`(생성 시 integration HEAD를 **pin**, 이후 int가 움직여도 불변 #142·#159). v1 `worktree create`에 `base_oid` 인자를 **신설**해야 한다(현행은 profile base 고정, `worktrees.py:180-197` — "그대로 재사용" 아님). 중앙 루트·채택 기록(#152)·machine config carry(#142)·local skill copy(#362)·원자적 manifest(#323)·`info/exclude`는 재사용. **task ws는 run-state claim을 갖지 않는다** — worker 세션은 의도적으로 **unbound**이며, unbound 규칙(등록된 checkout 전체 보호, `host_write_boundary.py:1061-1078`)이 적용된다. 충돌로 재작업할 때는 같은 ws를 재base하지 않고 `gen+1`의 새 ws를 만든다(옛 ws 보존).
- 외부 checkout(Orca 등)은 `adopt` 후에만(#152). 활성 run 중 adopt 거부.
- `run.created`에 `integration_base_oid`, `target_ref`(profile `pr.target_branch`)를 pin. task마다 `base_oid`를 `ws.allocated`에 기록. `integration_base_oid`는 새 int ws면 profile 선언 base의 OID, `--reuse-existing-worktree` 채택 시에만 v1 #208 규칙(선언 base + 그 upstream 후보 중 가장 descendant인 merge-base, 순서 증명 불가면 이미 통합된 쪽)을 `start`에서 1회 적용해 OID와 `base_selected_by`를 pin(r2 G11). 이후 live ref 재해석 없음.
- verify·reviewer용 임시 checkout(`git worktree add --detach <sha>`): 위치는 runtime root 아래(§5, r2 G22), kit 자산(`.agent-flow/`·machine config carry·local skill copy)을 **복사하지 않는다**(Landlock verify profile의 성립 조건, §9). 그 gitdir `<common>/worktrees/<name>/`는 제어기 소유 — 3단계 worker sandbox가 거부하고, 1단계는 OS 강제 없이 tree hash·보안 digest bracket(§9)으로만 검출한다(1단계 INV-5 강도 = v1 경계 + bracket).

### 7.2 쓰기 경계
- 기존 두 규칙 유지(`host_write_boundary`): 보호 경로 리터럴 + 파괴 명령 도달. 명령별 write target 표를 만들지 않는다(AGENTS.md). hook 판정기 예외는 v1처럼 exit 0(#203 데드락 방지) — "fail-closed"는 제어기 층의 성질이지 hook 층이 아니다.
- write_scope 강제는 **OS sandbox에서만**: macOS seatbelt(현행 `providers/subprocess.py`), Linux Landlock(v1 #443은 merged이나 기준 커밋 밖 — 계약 테스트에서 새로 쓴다). 둘 다 없으면 탐지뿐이며 그 탐지도 **leader만**(tripwire; unbound·sibling은 사후 탐지 없음 `worktree-tripwire.py:65-71`). 따라서 **N>1이고 enforcement가 없으면 기본 거부**(`policy.require_write_enforcement`의 기본값은 N>1일 때 true). 1단계(N=1, worker = bound int ws)는 OS 강제 없이 `run.created.enforcement: none`을 기록하는 **명시 무강제 모드**다(r2 D15 잠정, 사용자 확인 대기; 제품 GA는 3단계 worker Landlock 뒤). 1단계에도 reviewer·verify용 Landlock profile 2종은 있다(§9, r2 G6).
- **보호 집합(INV-3′, r2 G2 — 이 절이 유일한 정의)**: v2 프로세스가 run 수명 동안 쓰지 않는 leader 쪽 경로. (a) leader working tree — 단 `.agent-flow/`의 런타임 기록 경로(`runs/`의 claim·meta, spool, `skills-read.jsonl`, tripwire stamp cache; #100·#218·#167)는 제외하고 **편집 가능 설치 자산**(`profiles/`·`skills/`·`templates/`·`bin/` symlink)은 포함(§15 install 차단이 고정). (d) `<common>/agent-flow/kit/`(설치 바이너리·kit.json·receipt·journal, packaging r1 P16) — 설치 등급 쓰기(install·uninstall)만이며 run 수명 동안 §15가 차단한다; `<common>/agent-flow/`의 나머지(ledger·lock·gitconfig·임시 checkout)는 제어기 소유 runtime root라 보호 집합이 아니다. (b) `<common>/HEAD`·`index`·`logs/HEAD`·`logs/refs/**`(run ref의 `logs/` 제외)·`config`·`hooks/`·`info/`(`info/exclude`는 worktree 생성 경로라 제외). (c) `<common>/refs/**` — 단 `refs/heads/af/<run>/**`·`refs/heads/int-<run>`은 허용. **관측 축으로 두는 것**(무쓰기 집합 아님): `packed-refs`(제어기의 run ref `branch -D`가 다시 쓴다 — "run ref 외 항목 불변"으로 관측), `objects/info/**`(아래 env로 제어기가 쓰지 않게 하고 변화는 보안 digest 축). 어느 축에도 넣지 않는 것: `objects/`(`info/` 제외)·`worktrees/`(제어기 소유 gitdir은 §7.1)·`refs/remotes/**`·`FETCH_HEAD`.
- **보안 digest 집합(r2 G19·G21)**: `refs/replace/`·`objects/info/alternates`·`objects/info/commit-graph`·`info/grafts`·`shallow`·repo `config`(+ `include`/`includeIf` 대상 파일)·`hooks/`·`info/attributes`. `start`가 pin, `continue` 관측이 비교, verify·review 전후에 bracket(§9). 변화 → `blocked(repo_metadata_tampered)`, 승인 불가, 복구 명령 통과. 근거: `git replace`·smudge filter는 ref·working tree를 건드리지 않고 `worktree add --detach <sha>`가 꺼내는 내용을 바꾸면서 `rev-parse HEAD^{tree}`는 그대로 둔다(r2 실측) — INV-5 공동화 경로.
- **사용자 leader 변화의 분류(r2 G2(3))** — `continue`가 `leader.observed {observation_seq, head{old,new,branch}, status_paths[], security_digest}`를 기록하고 `next()`가 읽는다. **HEAD 축**: 허용 이동은 네 조건 모두 — (a) 같은 브랜치, (b) old가 new의 조상, (c) leader 자신의 `logs/HEAD`에 old→new의 **연속 체인**(각 hop이 (a)(b); 두 관측 사이의 pull→commit→pull은 하나의 기록된 전진), (d) `old..new`에 이 run의 ref tip·ledger 기록 커밋에서 도달 가능한 커밋 없음. (a)–(c)는 #165의 3조건, (d)는 DONE 전 int를 main에 직접 merge한 **실수 경로 탐지**이지 보안 경계가 아니다(worker가 int tip을 되돌리거나 새 sha를 만들면 통과 — 적대적 경로는 3단계 sandbox가 닫는다). 위반 → `blocked(leader_head_drift, kind=branch|non_ff|unrecorded|run_commits)`, approval_command 없음(#169); `status`가 old/new OID·run 커밋 목록을 출력해 사용자가 leader에서 되돌리거나 `abort`한다. **status 축**(working tree·index): `blocked(leader_status_drift)` + `approval_command`; ack = `approval.leader_drift_ack {authorized_by, recorded_by, observation_seq, report_digest}`, 보고된 상태만 재기준선(#169), **1단계 v1 형식 binding의 `leader_snapshot`도 보고된 상태로 재캡처**(tripwire가 그것을 비교하므로). ack의 worker 거부(attempt token env·task ws 호출)는 best-effort이고 감사 근거는 `authorized_by` 출처(§13). `.DS_Store` 단일 예외(#163), `tracked-only`는 ignored만 좁힘(#170). **보안 digest 축**: 위. attempt 도중의 drift는 attempt·fix round를 소비하지 않고, 1단계 tripwire exit 2는 collect의 라우팅 힌트일 뿐 fact는 제어기 관측이 만든다. **CI principal(`--no-approval`)**: status 축 drift도 승인 없이 `blocked` → exit 2(§16 전제 "`start` 뒤 checkout 무변경"). 강제 모드에서의 status 축 완화(r1 D3 (ii))는 3단계 착수 시 재결정.
- provider sandbox의 git metadata 허용 집합(backend별로 실현 가능한 형태로): worker worktree 전용 gitdir **디렉터리** `<common>/worktrees/<name>/`(그 안의 `index`·`HEAD`·`logs/HEAD`·`ORIG_HEAD`; 파일 이름 매칭이 아니라 디렉터리 단위 — leader의 `<common>/logs/HEAD`가 열리지 않게) + `objects/`(**`objects/info/` 제외**) + **task 전용 ref 디렉터리** `refs/heads/af/<run>/<task>/`와 그 `logs/` — 디렉터리 단위 권한이라 Landlock에서도 표현 가능(리뷰 D5). `packed-refs`·다른 refs·`config`·`hooks/`·제어기 소유 임시 checkout의 gitdir 쓰기 금지. 1단계는 int ws가 worker의 ws이므로 `refs/heads/int-<run>`이 허용 집합(§7.1). reftable·`extensions.worktreeConfig` 저장소는 감지해서 run 거부. stash·tag·notes는 worker에서 실패하는 것이 의도. merge·branch -D·update-ref는 제어기가 integration ws에서만(3단계).
- **제어기 git 호출 env(관측·뮤테이션·verify checkout 모두, r2 G19·G21)**: `-c core.fsmonitor=false -c core.hooksPath=/dev/null`(worker 코드가 hook으로 제어기 컨텍스트에서 실행되는 경로 차단, 리뷰 D3) + `GIT_CONFIG_GLOBAL=<runtime root의 제어기 소유 config>`(install이 생성, kit.json digest) + `GIT_CONFIG_NOSYSTEM=1` + `-c commit.gpgsign=false -c tag.gpgsign=false -c user.name=<kit identity> -c user.email=<kit identity>`(전역 config의 `gpg.*program`·`filter.*.smudge`·`merge.*.driver`·`credential.helper`가 제어기 uid로 실행되는 경로 차단 — 개발 컨테이너의 전역 config가 실제로 `commit.gpgsign=true`·`gpg.ssh.program=/tmp/code-sign`) + `GIT_NO_REPLACE_OBJECTS=1 GIT_GRAFT_FILE=/dev/null -c core.commitGraph=false` + `-c gc.auto=0 -c gc.autoDetach=false -c maintenance.auto=false`(제어기 자신이 `objects/info/`·`packed-refs`·`logs/**`를 고쳐 쓰지 않게). 관측에는 추가로 `GIT_OPTIONAL_LOCKS=0`·C locale(#122·#123); 뮤테이션에는 `GIT_OPTIONAL_LOCKS=0`을 붙이지 않는다(verify env에는 붙인다 — 프로젝트 테스트가 git을 부를 때 `index.lock`을 만들지 않게). 관측 재시도는 lock 경합만, 스냅샷 단위(#112 유지). (v2.2의 "leader snapshot에 `refs/`·`config` digest 추가"는 철회 — `refs/` 전체 digest는 worker 커밋·사용자 fetch마다 바뀌어 #89 false block; `config`는 위 보안 digest 집합으로.)

### 7.3 수십 개 병렬에서의 확장성
| 병목 | 현행 | 설계 |
|---|---|---|
| 생성 `worktree-create.lock`(repo) + 정리는 checkout별 inode-bound lease(#140) | 이미 분리돼 있음(설계 초안의 "한 flock" 서술은 오류) | **그대로 둔다.** 새로 추가하는 lock은 run ledger 하나(`exclusive_file_lease`, inode 결속)뿐. create/remove/integrate를 하나의 repo lock으로 묶는 안은 #140 퇴행이라 기각 |
| PreToolUse마다 checkout survey O(active runs) (`host_write_boundary.py:629-640`, 3 run에서 10.7–11.6s 실측 주석) | 매번 `git worktree list` + run 디렉터리 스캔 | 활성 run은 integration ws 1개뿐이므로 survey 비용은 N에 비례하지 않는다(task ws는 claim 없음). 등록 집합은 항상 git 등록부에서 읽는다(index 캐시는 권한 정본이 아님 — 두면 `ledger watermark`로 stale 판정, 불일치 시 survey). 목표 N=32에서 p95 < 2s, 3단계에서 측정 |
| git object 경합 | 동일 objects dir | 허용. git은 object write가 원자적. `gc.auto=0`을 worker env와 **제어기 env**(§7.2) 양쪽에 고정해 어느 v2 프로세스도 gc·commit-graph·reflog expire를 돌리지 않게 |
| 포트·DB·캐시 | 없음 | task manifest에 `resources: {ports: n}` 선언 → 제어기가 run 범위 포트 풀에서 할당해 env로 전달. 공유 DB는 profile에서 task별 schema prefix 규칙 선언(선언 없으면 병렬 금지) |
| 디스크 | 없음 | `policy.max_parallel`(기본 8), `policy.min_free_disk_gb`. 초과 시 ready task 대기 |
| hook 지연 예산 | 8s 제한 | 같은 이벤트의 hook은 host가 병렬 실행(Claude 문서) → 도구 호출당 지연 = Pre 단계 max + Post 단계 max. hook 모양 실측(Rust 바이너리: stdin + kit.json + git 2회) k=1 7.6ms·k=6 13.7ms, Bash 호출당 ≈17ms(packaging r1 §0.1; Python이면 ≈170ms). 예산 N=32 p95 < 2s 유지, M4에서 실제 hook·host 이벤트 단위로 N=2/4/8/16/32 측정 |

### 7.4 통합
- 모든 task evidenced → 제어기가 integration worktree에서 `depends_on` 위상 순서로 `git merge --no-ff`(worker 브랜치 `refs/heads/af/<run>/<task>/head`). 충돌 시 `integration.conflict` fact + 충돌 task를 `ready`로 되돌리고 **새 ws(gen+1, base=int HEAD)** 에서 attempt+1(worker의 merge는 금지이므로 재작업은 제어기가 base를 바꾼 새 공간에서). 자동 해결 없음.
- merge 후 통합 verify(profile `gates`) 재실행 → `evidence.verify(tree_hash=int HEAD)`.
- DONE 후: 제품은 integration 브랜치를 PR 소스로 push(기존 push-watch). PR lifecycle(`ci_watch`·merge approval·PR 수리)은 run 밖의 별도 PR run 그래프(§10.8, D-G14 잠정 — 사용자 확인 필요). leader ff는 사용자 선택(`policy.leader_ff: never|on_done`). CI/harness는 never.

### 7.5 정리
- **v2 정리 계약(신규, v1 트랜잭션 재사용 아님)**: 소유자는 ledger run, 통합 증명 대상은 `run.created`에 pin한 **integration 브랜치 OID**(leader HEAD가 아님 — `leader_ff: never`에서도 정리 가능). 조건: `worker.exited` 기록 + `evidence.tree`의 HEAD가 int 브랜치의 조상 + 미커밋 0 + ignored 파일 소유 증명(#142·`worktrees.py:2126-2176` 규칙 재사용) + archive digest 봉인. 미머지·미커밋·소유 미증명 ws는 보존(#91·#126·#129). 소유 증명된 빌드 산출물은 archive 뒤 삭제 경로 허용(`--force` 아님). 수동 `worktree remove`는 archive 먼저(#293) + 같은 판정 함수. integration ws와 verify용 임시 ws도 같은 계약으로 정리. v1 cleanup journal의 run identity 결속(#140)·abort 단조(#211) 유지.
- pstack식 `--force`·ignored `rm -rf`·`discard_ignored`는 채택하지 않는다.

---

## 8. Worker plane

### 8.1 계약
```
reserve(task) → attempt.reserved{nonce}                    (CAS, spawn 전)
start(attempt, ws, render) → worker.started{pid, start_time, pgid, session_id}
observe() → status의 읽기 전용 관측 / spool(untrusted) / transcript tail
cancel(attempt) → pgid SIGTERM/SIGKILL, token 폐기
collect(attempt) → exit_code | unknown, HEAD sha, 미커밋 여부, spool 수집
```
worker 세션에 "bound" 상태는 없다(§7.1). 연결 확인은 `worker.started` 후 첫 spool 레코드 또는 transcript 첫 이벤트로 `worker.turn_started`를 기록하는 것으로 대체한다.
### 8.2 host별 capability (M2에서 측정해 채움)
| capability | Claude CLI 2.1.310 | Codex 0.164.0 | 비고 |
|---|---|---|---|
| session id 사전 지정 | `--session-id <uuid>` | 없음(`thread.started` 후행) | Codex는 connect 전 token만으로 식별 |
| hook 활성(headless) | `-p`에서 project hook 실행 `[추정]` | `[추정]` | M2 smoke 필수 |
| PostToolUse exit code | 있음 | 없음 → `agent-flow run-command` bridge 필수 | `host_connection.py:195` |
| resume | `--resume <id>` | `exec resume <id>`, #15538 회귀 이력 | resume은 attempt 동일 유지, 재실행은 attempt+1 |
| 안전 모드 | `--safe-mode`는 hook 꺼짐 → worker에 금지 | `--ephemeral` 금지 | reviewer launcher와 worker launcher 분리(`multi_review.py:290-325`) |
- capability가 `required`인데 없으면 그 host는 worker로 쓰지 않는다(reviewer로는 가능). 이 probe는 v1 `host_connection` 상태 카드(#295, "표시만 하고 run을 막지 않음")와 **별도**다 — 카드는 그대로 두고 worker capability probe를 새로 둔다.

### 8.3 세션·압축 내성 (R2)
- worker 프롬프트는 `render(ledger, task)`: 승인된 spec 원문 참조, 이 task의 criteria, write_scope, verify 명령, 지금까지 evidence 요약, 금지 사항. "한 화면" 보장은 하지 않고, 대신 `render` 출력 크기를 ledger에 기록해 측정한다.
- SessionStart·PreCompact hook(지원 host)에서 `af render --task <id>`를 `additionalContext`로 재주입. **attempt token이 env에 없으면 render는 빈 출력** — reviewer 세션·사용자 세션에 author 산출물이 주입되지 않는다(#232·#344, guard `test_render_is_empty_without_attempt_token`).
- **R11 주입 지점(midrun r1 §3.2)** — 에이전트가 매 턴 "지금 어느 노드·무엇이 허용되는가"를 아는 경로(유도이지 탐지가 아니다). **1a**: (1) `continue` PostToolUse `additionalContext`(`bind-host-worktree`: v1 guidance + `reason: spec_delta_pending`·pending 요약·허용 동작·attempt token 전달 `[추정]`) — **명시적 `continue` 뒤에만**(`guidance_eligible`; `status`만 한 세션엔 없음, #327·#328); (2) entry skill 본문(분류 경계 규칙·금지 경로·"묻는다"·터미널 강요 금지 — 존재는 guard, 준수는 C-mid); (3) `status.detail`/`report`(§5). **1b**: (4) `session-render`(위 render 내용에 결속 spec rev·pending delta·허용 동작 포함); (5) **`prompt-context`(UserPromptSubmit, Claude만; C-mid H2 통과 시에만 — D-R1·D-R19)**: `status` 투영 중 `current_phase`·`reason`·pending 요약·허용 동작을 `additionalContext`로, **`next_command` 제외**, **`guidance_eligible == true`인 bound 세션에만 출력**(그 외 출력 0 — 매 프롬프트 주입은 "status만으로 guidance"와 같은 효과라 #327 경계를 그대로 적용), provenance·challenge·발화 저장·승인 판정 0(#140 회전 결함·#162 재현 금지), state root 쓰기 0, exit 0·4s 상한, 비면제, Codex 미등록(`UserPromptSubmit` 없음). 어떤 hook도 fact를 만들지 않는다.
- worker 종료 시 제어기가 `handoff.written`을 기록. 스키마(상한 16KiB, unknown field 거부): `objective`, `non_goals[]`, `decisions[] {text, status: accepted|rejected|superseded}`, `remaining_criteria[]`, `blockers[]`, `evidence_refs[] {type, sha256}`(≤8), `uncommitted_diff_digest`. 프롬프트 원문·비밀정보·transcript 경로는 금지. **검증 결과·권한·gate 위치는 handoff에서 상속하지 않는다** — 다음 attempt는 `render`가 ledger의 fact에서 다시 계산한다. chain(다음 과제)에는 자동 승계하지 않고 이전 spec만 read-only 첨부(2라운드 F8).

---

## 9. Evidence plane

- `evidence.command(trust=untrusted)`: hook이 worktree spool에 기록하고 제어기가 collect 때 옮긴다(§6). 필드 `argv, cwd, exit_code|null, started, ended, attempt`. **gate 입력이 아니다**(#102·#326·#181). 용도: 라우팅("verify를 아예 안 돌렸다" 탐지), 진단, 비용 귀속. 현행 `.agent-flow/commands-run.jsonl`은 호환용. tree hash는 호출 단위가 아니라 **턴 단위**(`worker.turn_started/ended`)로 제어기가 계산해 귀속. host native subagent(Claude `agent_id`)의 쓰기는 부모 attempt에 귀속하되 `actor.agent_id`를 남긴다.
- `evidence.verify`(gate): **제어기가** 커밋된 sha를 임시 clean checkout(`git worktree add --detach`, 위치·kit 자산 비복사는 §7.1, env는 §7.2)에 꺼내 profile/case 고정 verify 명령을 **verify용 Landlock/seatbelt profile 안에서** 재실행(worker가 쓴 테스트·스크립트가 제어기 권한으로 실행되지 않게, 리뷰 D3). 에이전트가 고른 명령은 gate가 아니다. 조건: (1) 실행 전 `evidence.verify(result=incomplete)` 선기록, (2) 실행 테스트 수 0은 실패, (3) 실행 전후 tree hash **와 보안 digest(§7.2)** 동일 — 다르면 `result=invalid(reason=checkout_changed|metadata_changed)`(r2 G21·G22 bracket), (4) timeout·receipt 부재는 실패(`error`). 그래프 kind `verify`(§10.1)의 route key는 `green`(forward) · `fail`(exit≠0·테스트 0건) · `error`((4), rework key)이고, (3)의 `invalid`는 key가 아니라 kind 내부 blocked다 — `checkout_changed` → `blocked(verify_invalid)`(비소비, `continue`가 재실행), `metadata_changed` → `blocked(repo_metadata_tampered)`. 실행 시점은 Stop hook이 아니라 **`continue`**(Stop hook 시간 상한 #228과 충돌하므로 Stop hook은 ledger fact만 읽는다). 캐시 키 `(sha, argv, toolchain digest, env allowlist digest, profile digest)`, integration verify는 캐시 없음. **receipt와 adoption의 분리(r2 G23)**: 캐시된 receipt는 불변이고, node(step)가 그것을 쓰는 것은 `node.adopted {node_invocation, receipt_ref, sha}` fact다. 재진입(backward route·self-loop·attempt+1·subgraph 재호출)은 새 `node_invocation`이며 이전 adoption은 무효(#3); 같은 sha의 receipt는 sha == 현재 HEAD이고 closure·plan_rev·profile digest 무효화에 걸리지 않을 때만 재채택한다.
- **`unavailable`(r2 G5)**: exec **이전** 실패(argv exec·셸 없음: `ENOENT/EACCES/ENOEXEC`), exit 126/127, provisioning 실패(아래). 실패도 RED도 아니다. 필수 gate → `blocked(gate_unavailable)`, attempt·fix round·review round 비소비, 복구 명령 통과; 선택 gate → 판정 무영향, 기록만(#382). timeout은 계속 `error`(#119·#127).
- **verify 환경은 대상 sha에서 만든다(r2 G4, #286 변경)**: leader의 editable install·`uv.lock`·venv를 쓰지 않는다. `uv.lock`@sha 존재 → checkout에서 `uv sync --frozen`(env `UV_PYTHON=<pin된 python>`·`UV_PYTHON_DOWNLOADS=never`·`UV_CACHE_DIR=<runtime root 아래 run 범위>`·`TMPDIR=<scratch>`; `policy.network: deny`면 `--offline`; 실패는 `unavailable`). toolchain digest = sha256(`uv.lock`@sha) ⊕ uv digest ⊕ python digest. lock 없는 **필수** gate는 profile `provision`/`packages[]` 선언이 있을 때만 선언 PATH 명령을 self-import 검사(선언 패키지 전부의 `__file__`이 checkout 아래) 뒤 실행하고, 선언이 없으면 `start`가 거부; **선택** gate는 PATH fallback 허용. 명시 argv(uv·Poetry·custom)는 변환하지 않되 같은 검사. 실행한 도구의 resolved 경로·digest는 `toolchain.observed`에 기록(차단 없음). checkout `.venv` 계층은 clean checkout에 없으므로 공집합. poetry.lock·package-lock 등은 D19 잠정 5단계 `provision`. `execution: ci`인 필수 gate는 1단계에서 verify checkout에서 선언 `command`로 **로컬 실행**(유예 경로 없음, `start` 거부 없음; 배포 `python.yaml`의 `test` gate가 이 형태) — `ci_check` 상관·유예는 6단계 PR run의 `ci_watch`(§10.8, D-G14 잠정)가 만드는 `evidence.ci {repo, sha, check_id, conclusion, observed_by, observation_seq}`(#255 유지, r2 G3); 유예 여부는 그래프 param이 아니라 policy `ci_deferral`.
- `evidence.test_first`(test-first/RED·GREEN gate, r2 G3) `{task, node_invocation, kind: new|repair, test_ids[], closure_digest, baseline: {sha: base_oid, result: absent|failed}, red: {sha, closure_blobs{path: blob_oid}} | null, green: {sha, verify_seq}}`. `test_closure` = profile `test_paths[]` ∪ `test_config_paths[]`(기본 `conftest.py`(모든 깊이)·`pytest.ini`·`pyproject.toml`·`setup.cfg`·`tox.ini`; 스키마 신설, 배포 profile 전부 기본값 선언, 미선언 + `test_first` 요구 composition은 `start` 거부). **baseline** = task `base_oid`의 제어기 verify(캐시): `new`는 test_ids 부재, `repair`는 test_ids 실패(기존 실패 테스트 복구). **RED(`new`)**: `sha_red ∈ base_oid..HEAD`(first-parent), `diff base_oid..sha_red ⊆ test_closure`(worker 설명이 아니라 diff), 제어기 clean checkout verify에서 정상 종료 ∧ exit≠0 ∧ receipt에 각 test_id failed/collection error ∧ 실행 ≥1; `closure_blobs`에 closure 전체 blob 기록. **GREEN**: `sha_green` receipt에 각 test_id passed ∧ closure의 모든 blob@green == @red(new)/@base_oid(repair) ∧ closure 밖 변경 ≥1. closure가 바뀌면 RED 무효(새 closure-only RED 커밋 필요) — conftest hook으로 item을 비우는 우회를 닫는다. 결속 실패는 `policy.integrity: warn`을 타지 않는다(`produces` 미충족). sha 지명은 spool `red_candidate`(untrusted 힌트), 없으면 `policy.max_red_probes`(기본 2)까지 probe. closure 불변은 **`test_first` node의 계약**이지 모든 task의 규칙이 아니다: node 없는 task의 완료 계약은 변동 없음이고, 기존 테스트를 고쳐야 하는 작업은 node를 붙이지 않는다(plan validator: `test_first` 요구 task는 `kind` 선언 필수). 잔여 `[추정]`: 패키지 코드가 import 시 pytest 내부를 monkeypatch하는 경로는 `evidence.integrity` flag("비테스트 경로의 pytest/unittest import·`sys.modules` 조작")와 review 각도로.
- `evidence.spec`(gate, #118·#134): criterion마다 verifier **정확히 1개**. `kind=test` → 재실행 결과의 JUnit/TAP에서 **같은 이름의 테스트**가 통과했을 때만; `kind=symbol` → `base_oid..HEAD` diff에서 변경 파일의 추가 줄에 symbol·value가 있을 때만; `kind=manual` → 해당 SPEC revision에 대한 `approval.spec_item` 레코드(`authorized_by=human(chat)`, `recorded_by=agent`)가 있을 때만. `spec-items: none`은 비어 있지 않은 task에서 거부. **초기 SPEC은 별도 승인 없이 baseline**(#162), 이후 delta만 채팅 확인 → agent가 recorder 호출(`spec.delta_confirmed`). 사람이 터미널을 치게 하지 않는다. **R11(midrun r1 §4)**: 1단계 spec artifact는 int ws 작업 트리 `.agent-flow/spec.md`(D-R14 — `spec.baselined{rev:1}`가 경로·blob digest를 pin, 에이전트가 편집·커밋, plan validator가 `write_scope`에 암묵 포함; 커밋 대상이라 PR·verify checkout에 들어간다 — 사용자 확인 잠정). **delta** = artifact(작업 트리)와 최신 spec rev 항목 집합의 diff `items[{kind: added|modified|deleted, spec_id, requirement_before?, requirement_after?, verifier}]`, `delta_digest = sha256(canonical items)`; rev k의 항목 집합 = rev 1 items에 `spec.delta_confirmed{rev: 2..k}.items`를 순차 적용. `continue`가 관측해 변화 시만 `spec.observed`(§5)로 기록하고 `status`는 `observed_now`로 표시만(G7). **recorder `spec confirm`**(§6 표): lock 안 재계산 digest·최신 rev·verifier 1개·principal 유도(§13)·int ws cwd·drift 검사 → `spec.delta_confirmed{rev: n+1, items[snapshot], …}`; 거절은 레코드가 아니라 artifact 복원(다음 관측 `delta_digest: null`); 대체 delta(D1 뒤 D2)는 최신 관측이 D1을 대체하고 `--delta D1`은 거부. **`spec approve`**: `approval.spec_item{spec_id, item_digest, spec_rev}`, 유효 범위 `(run, spec_id, item_digest)`(같은 내용이면 이후 rev 유지, `modified`면 새 승인), 다른 항목 동시 승인 모두 보존(#210). 삭제 criterion은 최신 rev에서만 제외(옛 `evidence.spec`은 남음); profile 필수 gate·`min_approvals`·integrity는 delta 스키마 밖(V09·V10). 인간 발화의 machine proof는 없다(#162) — recorder 검사는 **대상 결속**이지 의사 증명이 아니며, 감사 근거는 `authorized_by` 출처·보강은 C-mid(§17).
- `evidence.tree`: evidenced 판정 시 `git status --porcelain` 빈 상태 + HEAD sha(**commit sha**; INV-5의 비교 대상). 미커밋 변경은 evidenced 불가.
- `evidence.review`: 리뷰어 subprocess(현행 `multi_review` 격리, `--safe-mode`/`--ephemeral` 유지, Codex project instruction 비활성 #344, timeout pgid 종료 #33·#179, stub 산출물 승인 불가, 잘못된 pool 전체 확장 금지). **done에는 독립 reviewer 2+의 approve 필요**(#25·#28·#30). request-changes는 fix round를 열고, `policy.review_rounds_max`(기본 3) 도달 시 `blocked(review_cap)`(#178). 판정 불능은 round 소비 없이 재시도 1회 → `blocked(review_unavailable)`. per-angle artifact·provenance(provider CLI 경로·버전·digest 포함)·원문 argv 금지는 v1 `review_evidence` 스키마 유지(#180·#206·#232). **1단계부터(r2 G6, D2 A′)**: reviewer는 verify와 같은 detached 임시 checkout(리뷰 대상 sha)에서 돌고 `evidence.review.tree_hash = sha`(live ws 읽기 없음), reviewer용 Landlock profile = `/` read + run scratch·provider state home write(HOME 비허용 → #197, inode 기준 → #321), verify용 = 위 + 임시 checkout + run 캐시 write. **Landlock은 allow-list**(deny-by-default, 허용 디렉터리의 하위 경로는 거부 불가)이므로 `#314 <checkout>/.agent-flow 거부`는 verify checkout에 그 경로가 없는 것으로 성립한다(§7.1). 구현은 `landlock` crate(allow-list API, ABI V1–V9 지원 실측 — packaging r1 §0.1)를 `CommandExt::pre_exec`(`unsafe`, fork 뒤 async-signal-safe 제약은 Python `preexec_fn`과 같음)에서 + `prctl(PR_SET_NO_NEW_PRIVS)`, 최소 ABI 2 `[추정]`를 capability probe로 확인하고, rename/unlink·symlink 이름/target·미존재 경로를 실제 subprocess guard로 검증한다(seatbelt 문자열 번역이 아님). backend 없음 → launchable reviewer 빈 목록 → `blocked(review_unavailable)` + start 배너(#406 F1). 자동 CI의 done 경로는 Landlock 아래 **fixture reviewer 실행 파일**(정상 verdict subprocess)로 증명하고 실제 provider 2+ done은 수동 smoke job(§16.1). **리뷰 diff 기준(r2 G11)**: task 리뷰 `base_oid..HEAD`, run 리뷰 `integration_base_oid..int HEAD`(pin된 OID, live 재해석 없음). worker 브랜치는 base에서 선형이어야 한다(`git rev-list --merges base..HEAD` 비어 있음 ∧ base가 조상) — 아니면 `task.failed(history_not_linear)`(attempt 소비; 자기 ws 안 `git merge`는 sandbox가 못 막으므로 외부 커밋 유입 차단은 이 조건뿐).
- integrity: 테스트 파일 삭제·skip 추가·assert 약화·비테스트 경로의 테스트 러너 조작은 `base_oid..HEAD` diff 규칙으로 `evidence.integrity(flags)`. `policy.integrity: block|warn`. test task가 아닌 task의 test 경로 쓰기는 write_scope로 금지. `evidence.test_first`의 closure 결속 실패는 integrity flag가 아니라 `produces` 미충족이다. **flag `composition_changed`**(§10.4): diff(`base_oid..HEAD`, 1단계는 `integration_base_oid..int HEAD`)가 `.agent-flow/compositions/**`·`node-types/**`를 건드리면 기본 `block` — 에이전트가 PR로 다음 run의 그래프를 바꾸는 경로를 막는다; 해제는 task `write_scope`에 그 경로 명시 포함 + `approval.spec_item(authorized_by=human)`. **flag `write_scope_violation{paths[]}`**(R11 D-R7): 같은 diff의 변경 경로 중 plan `write_scope` 밖 — 1단계는 `enforcement: none`이라 탐지만(`policy.integrity.write_scope_violation: warn|block`, 기본 1단계 `warn`·N>1 `block`); plan `write_scope: **`는 validator 배너(거부 아님). 조용한 범위 확장의 기계 신호이며 write_scope가 넓으면 공허하다(C-mid `write_scope_wildcard_rate`로 잰다). "criteria 밖" 변경 일반은 판정 불가(리팩터·보조 변경은 정당)이므로 review 각도(advisory)와 측정으로만 본다.
- `evidence.exec`(5단계, §10.1 `exec` kind): `{node_type, node_type_digest, sha, exit, verdict|null, receipt_ref}`. 제어기가 exec profile(§10.4·§13) 안·대상 sha checkout에서 분류된 실행 파일을 띄우고 receipt는 제어기 지정 경로의 닫힌 JSON(`evidence.verify`와 같은 선기록·bracket 조건). 캐시 키는 §9 키 ⊕ `node_type_digest`. **profile `gates[]`에 선언된 argv만 gate 입력**이고 그 외는 라우팅 전용(원칙 1).
- 완료 의미: `done`은 "등록된 계약 통과"다. 전제는 `done` kind에 **고정**되어 그래프가 편집할 수 없다(§10.5 V10): ∀ profile 필수 gate `evidence.verify(green, tree_hash=int HEAD)` ∧ ∀criterion `evidence.spec` ∧ `evidence.review(approve, tree_hash=int HEAD)` 독립 2+ ∧ (`evidence.integrity.ok` ∨ `policy.integrity=warn`) ∧ `evidence.tree`(미커밋 0) ∧ 결속된 spec rev·plan rev가 최신 ∧ **pending spec delta 없음**(최신 `spec.observed.delta_digest == null` 또는 그 digest의 `spec.delta_confirmed` 존재 — 미충족은 `done_unmet{spec_delta_unconfirmed}`, R11; 결속 rev가 낡았으면 `done_unmet`이 아니라 `stale` → `revision` 재진입 §10.2). **profile 필수 gate 집합은 run 수준 완료 계약**이며 그래프가 그 gate를 소비하는 node를 빼는 것으로 우회할 수 없다(§10.5 V09: run scope `verify`는 `done`의 지배자; V09′: 그 뒤에 HEAD를 움직이는 kind 없음; V20: `approval`·필수 exec도 지배자, r2 C9). `done` 핸들러는 전제에 쓰는 receipt를 자기 invocation에서 adopt하고 미충족이면 `blocked(done_unmet, missing[])`(비소비). 외부 oracle(#409 hidden check) 통과를 보장한다고 쓰지 않는다. harness에서 `EVAL-STATUS`는 모델 최종 메시지에서 파싱되므로 Stop hook이 바꿀 수 없다(리뷰 D6) — §17 참조.

---

## 10. 워크플로 = Composition Graph

개정 근거: `docs/design/proposals/composition-graph.md` r1(리뷰 E·F 반영, 처분표 §15). 사용자 요구는 "레고·LangGraph처럼 노드·엣지·서브그래프를 자유롭게 조립"이며, 이 절은 그것을 INV-1~6·원칙 1·2·6·§0.3(LangGraph·Temporal 비도입) 안에서 정적 그래프로 받는다. v2.3의 `core: [SPEC, PLAN, EXECUTE, INTEGRATE, VERIFY] + modifiers` 표기는 폐기한다(로더의 구조 변환이라 §10.4 비구조 파라미터 원칙과 충돌; §17 문장은 composition 문법을 참조하지 않으므로 불변).

### 10.1 그래프 모델
- `Graph = (id, version, nodes, edges, entry, policy_defaults)`. 노드 `(name, kind, params, scope, phase)`, 엣지 `(from, key, to)`(5단계부터 `when?`, §10.9). `kind: graph`는 `done` 노드를 정확히 하나 가진 run 수준 그래프, `kind: subgraph`는 `exit` 노드들로 끝나는 재사용 조각. 로드 시 **정적 전개**(subgraph 인라인·파라미터 치환) 후 `next()`는 전개본만 본다. bundle에는 원문·전개본·treatment digest가 들어간다(`bundle.pinned.graph`, §5).
- **실행 중 유일한 동적 형상**은 `fan_out`의 인스턴스 수(pin된 plan rev의 task 목록; R4는 데이터로 들어오고 구조는 불변). 인스턴스 path `…/fan_out[<task_id>]/<subgraph>/<node>`.
- **scope**: `run`(기본) | `task`(`fan_out.each` 안에서만). task 노드는 run fact를 읽되 만들지 못한다(V12). receipt 키 `(run, task?, node_invocation)`.
- **kind(닫힌 코어 집합)** — emits는 kind에 고정되고 forward key / rework key로 나뉜다. 내부 blocked는 엣지가 아니라 핸들러가 돌려주는 `block(reason)`.

| kind | 실행 주체 | requires | produces | forward | rework | 특수 | 내부 blocked | 단계 |
|---|---|---|---|---|---|---|---|---|
| `spec` | 제어기(+에이전트 작성) | — | `spec.baselined(rev)` | `baselined` | — | 재진입 `cause: revision`(R11): 쓸 것이 없다 — `spec.baselined{rev+1, cause: revision, from: <delta_confirmed seq>}` 기록 후 즉시 emit. stale 없음(소비 입력 없음) | — | 1 |
| `plan` | 제어기 validator(+`plan submit`) | `spec.baselined` | `plan.validated(rev)` | `validated` | — | 핸들러 규칙(R11): 결속 spec rev에 묶인(`spec_rev` 일치) `plan.validated`가 결속 plan seq보다 새로 있으면 emit, 없으면 need(`plan submit`) — 활성 중 제출된 rev를 재진입이 **소비**한다. stale(spec)만 있고 stale(plan)은 없다(자기 산출물) | `plan.rejected`(`stale_spec_rev`·`no_change` 포함) ≥ `policy.max_plan_submissions`(기본 5) → `attempt_cap` | 1(`max_tasks: 1`)·3 |
| `agent_step` | worker 또는 1단계 bound host 세션 | 선언(기본 `spec.baselined`) | `worker.*`·`evidence.tree`·spool | `exited` | — | — | retry ≥ `policy.max_attempts` → `attempt_cap`; budget·timeout·unknown은 §4.1 | 1 |
| `test_first` | 제어기 probe(§9) | `evidence.tree` | `evidence.test_first` | `green` | `missing` | — | `gate_unavailable` | 1 |
| `verify` | 제어기, verify profile, 대상 sha clean checkout | `evidence.tree` | `evidence.verify`(+run: `evidence.integrity`) | `green` | `fail`·`error` | — | `gate_unavailable`; `invalid(checkout_changed)` → `verify_invalid`(비소비, `continue` 재실행); `invalid(metadata_changed)` → `repo_metadata_tampered` | 1 |
| `review` | reviewer subprocess 2+ | `evidence.tree`(+그 sha의 `evidence.verify`) | `evidence.review` | `approve` | `request-changes` | — | 판정 불능 재시도 1회 → `review_unavailable`. verdict round counter는 kind 안에 없다(round는 collector 성질) | 1 |
| `spec_check` | 제어기(`verify-done`) | `evidence.verify`·`evidence.spec` | `spec.checked` | `met` | `unmet` | — | — | 1 |
| `approval` | 사람/harness/CI principal | `display`(artifact ref) | `approval.<kind>` | `approve`·`skipped` | `reject` | — | `approval_unavailable`(CI `ci: block`). timeout 없음 | 5(`merge`는 6) |
| `fan_out` | dispatcher(`run-tasks`)+join | `plan.validated` | 인스턴스·`ws.allocated`·`fan_out.joined` | `joined` | — | — | 인스턴스 blocked 전파 | 3 |
| `integrate` | 제어기, int ws | `fan_out.joined` 직후만 | `integration.merged\|conflict` | `merged` | — | `conflict`(**retry** → 직전 `fan_out`; 충돌 task attempt+1·gen+1) | `io` | 3 |
| `ci_watch` | `continue` 관측 | PR run 입력 | `evidence.ci` | `green`·`merged`·`skipped` | `closed`·`error` | `comments`·`ci-failed`(**event**) | `pending` wait; `ci-failed` ≥ `policy.ci_repair_rounds_max`(기본 3) → `ci_repair_cap` | 6 |
| `exec` | 분류된 실행 파일(T1/T2), exec profile | node type 선언 | `evidence.exec{node_type, node_type_digest, sha, exit, verdict\|null, receipt_ref}` | `ok`+forward verdict+`unavailable`(선택 노드) | `fail`+rework verdict | — | `required: true` unavailable → `exec_unavailable`(비소비); verdict ∉ enum → `fail` | 5 |
| `subgraph`·`exit` | 로드 시 전개 | — | — | `exits[]`(각각 forward\|rework 선언) | | | — | 5 |
| `done` | 제어기 | **고정**(§9 완료 의미) | `run.done` | — | — | — | 미충족 → `done_unmet{missing[]}`(비소비) | 1 |

- `verify`는 항상 profile `gates[]` 전부(`--phase all`, #130·#138)를 대상 sha에서 돌린다; 노드가 부분집합을 고를 수 없다(원칙 1·C9). `execution: ci` 필수 gate도 1단계 로컬 실행. `error`는 §9 (4)(timeout·receipt 부재), `fail`은 exit≠0·테스트 0건.
- **엣지(1~4단계)**: 모든 `(from, key)`에 엣지 **정확히 하나**(V04). `routes: {from: {key: to}}`는 sugar. 낼 수 없는 key의 엣지는 오류(V03). 제어기만 key를 계산한다 — worker의 `verdict:` 줄·spool은 key가 아니다(#102·#206); `review` verdict 파싱은 v1 규칙(#28·#34).
- **`@blocked`**: 엣지 target으로 허용하는 의사 노드(v1 `block` 11곳의 이관 경로). 기록 `run.blocked(reason=graph_declared, node, key)`, 의미는 v1 `block`과 같은 **제자리 재판정** — `continue`가 같은 invocation을 재평가(관측 kind는 재관측·재실행, `approval`은 새 `approval.*` fact), 같은 key면 유지(재기록 없음). §4.1의 `verify_fail`은 `graph_declared{verify_run, fail\|error}`로 흡수된다. `blocked`·`aborted`는 노드가 아니라 overlay(§4.1).
- `agent_step.workspace ∈ {integration, task}`(1단계 `integration`, 3단계 task scope `task`), `skills[]`(name@sha)·`prompt_ref`(bundle 안 파일)는 render 입력.
- **`stale(spec|plan)`·`wait(spec_delta_pending)`(R11 midrun r1 §5)**: run-scope 핸들러는 `need|wait|block|emit`에 더해 `stale(spec|plan)`을 돌려준다 — 자기 kind가 **소비하는** 타입(`produces`에 없는 것)의 새 유효 상태 fact(`spec.delta_confirmed`→`spec.baselined`·`plan.validated`)가 진입 시 결속한 seq보다 새로울 때. `spec`은 stale 없음, `plan`은 stale(spec)만, 둘 다면 stale(spec) 우선. 핸들러 우선순위는 **`stale > block > wait > emit`**(복구 명령은 모든 상태에서 통과). `wait(spec_delta_pending)`: 최신 `spec.observed.delta_digest ≠ null`이고 그 뒤 같은 digest의 `spec.delta_confirmed`가 없으면 run-scope forward key(`validated`·`exited`·`joined`·`green`·`approve`·`met`·`done`)를 내지 않는다(task-scope 인스턴스는 drain). Decision enum은 불변(`stale`은 `continue`가 `advance`로 처리, pending은 `wait`).

### 10.2 엣지 class·루프 상한·attempt
- class는 선언이 아니라 **도출**된다: `rework` = from kind의 rework key로 `collector: true` 노드에 들어가는 엣지; `retry` = `integrate.conflict` → 직전 `fan_out`; `event` = `ci_watch`의 `comments`·`ci-failed`(v1 `_PR_EVENT_ROUTE_KEYS`); `forward` = 그 외(forward key 엣지, 순환 밖의 rework key 엣지 — 예: `verify.fail → @blocked`); **`revision`**(R11 D-R17) = `stale(spec|plan)` key로 밟는 **로더 생성 의사 엣지** — 전개 시 run-scope 노드 n마다 `(n, stale(spec)) → <spec 노드>`(n ≠ spec)·`(n, stale(plan)) → <plan 노드>`(n ∉ {spec, plan})를 `digest_expanded`에 넣어 pin한다(선언 불가, V03; `next()`는 여전히 pin된 전개본의 해석기이고 `af export` trace는 전개본으로 검증된다 #224). 전이는 `edge.taken{key: stale(*), class: revision, revision: k, facts: [유발 fact seq], inputs{}}` 1건이며 새 invocation의 `inputs`가 그 seq 이상을 결속하므로 같은 fact가 revision을 두 번 만들지 않는다.
- **V07(v1 `_uncapped_cycle_phases` 형식)**: 전개 그래프에서 rework·retry·event·revision 엣지를 뺀 잔여 그래프가 **DAG**여야 한다. 잔여 순환은 오류로 보고하고 그 위의 rework key 엣지 중 collector가 아닌 target을 이름으로 함께 보고한다(#182·#287·#178·#406). 순차(forward key) 진입만으로 collector에 닿는 순환은 자동으로 오류다.
- **round**: `edge.taken{class: rework}`마다 `round` = 같은 `(collector, scope 인스턴스)`로 들어간 rework 엣지 수(run 시작부터, 리셋 없음 — v1 target별). `round > rounds_max`가 되는 엣지는 밟지 않고 `blocked`: from kind가 `review`면 `review_cap`, `spec_check`면 `plan_revs_exhausted`, 그 외 `rework_cap`. forward key로 collector에 들어가는 진입은 세지 않는다(#406 F13 — v1이 세지 않는 fallthrough `none`의 v2 대응). `revision` 진입도 비산입이며 round는 **리셋되지 않는다**(같은 collector의 rework 횟수는 run 시작부터 누적 — revision은 rework cap 우회가 아니다, R11). 상한 도달은 차단이지 통과가 아니다(#178).
- **`revision` 상한(R11 D-R3)**: run당 `revision` 엣지 수가 `policy.max_revisions`(기본 3)를 넘으면 `blocked(revision_cap)`. #178은 rejection collector 상한이고 revision은 `authorized_by: human`의 사용자 결정이므로 **재평가형(사용자 승인)**이다: `policy.max_revision_acks`(기본 2) 잔여가 있으면 `approval_command`(token = `(run, revision count, 최신 delta digest)`) → `approval.revision_cap_ack` 1회당 유효 상한 +1; 소진 뒤는 상한 계열(`abort` 또는 새 run). pending `wait`는 상한을 소비하지 않는다. 내용이 같은 `plan submit`은 `plan.rejected{no_change}`라 revision이 되지 않는다. 기본값 3·2는 사용자 확인 잠정(C-mid `revisions_per_run`·`cap_acks_per_run`으로 재판정).
- `event` 엣지는 V07 밖이지만 새 `evidence.ci.observation_seq`가 있어야 밟을 수 있고 `ci-failed`는 kind 내부 `ci_repair_rounds_max`로 막는다(v1 `CI_REPAIR_MAX_ROUNDS`). `retry`는 attempt 상한으로 막힌다.
- **attempt와 round는 별개**: attempt는 task당 단조 식별자(§3)이고 `agent_step` invocation마다 새 `attempt.reserved{nonce}`가 생긴다(token 불변, §4.2 fencing). `policy.max_attempts`는 **한 invocation 안의 retry 횟수**(`cause: retry` — crash·timeout·unknown·`task.failed`)에만 걸린다(`attempt_cap`); rework 재진입은 attempt 상한을 소비하지 않는다.
- 전역 안전망 `policy.max_node_invocations` → `blocked(graph_fuel)`. 기본값은 로더가 계산한 구조 상한 `fuel_bound = Σ_node (1 + Σ_collector rounds_max) × (agent_step ? 1+max_attempts : 1)`(task 노드는 `× max_tasks`) `+ (max_revisions + max_revision_acks) × Σ_run-scope 노드 (agent_step ? 1+max_attempts : 1)`(R11 revision 항 — 재진입은 spec·plan 경로만이 아니라 하류 전부를 다시 돈다); policy는 낮출 수만 있다(V14). `[추정: 상한의 타이트함은 property test로]`
- 신설 `blocked` 사유: `attempt_cap`·`rework_cap`·`graph_fuel`·`graph_declared`·`approval_unavailable`·`done_unmet`·`verify_invalid`·`revision_cap`(1단계; `revision_cap`은 R11 ack형), `exec_unavailable`(5), `ci_repair_cap`(6). `verify_fail`은 `graph_declared`로 흡수. 전부 복구 명령 통과·approval_command 없음(§6·§12). 해소 규칙은 사유 계열별(§6 표).

### 10.3 내장 그래프와 §4.1 투영
policy 기본값 `max_plan_revs: 2`, `review_rounds_max: 3`, `max_attempts: 3`, `max_plan_submissions: 5`. 내장 그래프는 kit CI가 §10.5 validator로 자체 검사한다(`test_builtin_graphs_pass_their_own_validator`); 손 검증(노드·엣지·class·순환별 끊는 엣지 표)은 제안 r1 §2.6.

**`core-stage1@1`(1단계)**
```yaml
id: core-stage1
version: 1
kind: graph
entry: spec
nodes:
  spec:       {kind: spec, phase: spec_pending}
  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}
  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md,
               collector: true, rounds_max: policy.review_rounds_max}
  verify:     {kind: verify, phase: verifying, scope: run}
  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}
  spec_check: {kind: spec_check, phase: verifying}
  done:       {kind: done, disposition: pr}
routes:
  spec:       {baselined: plan}
  plan:       {validated: work}
  work:       {exited: verify}
  verify:     {green: review, fail: work, error: work}
  review:     {approve: spec_check, request-changes: work}
  spec_check: {met: done, unmet: plan}
```
엣지 10 = forward 6(`spec→plan`, `plan→work`(forward key → collector, 비산입), `work→verify`, `verify.green→review`, `review.approve→spec_check`, `spec_check.met→done`) + rework 4(`verify.fail|error→work`, `review.request-changes→work`, `spec_check.unmet→plan`). 단순 순환 4개(`work↔verify` ×2, `work→verify→review→work`, `plan→…→spec_check→plan`)는 각각 rework 엣지 하나로 끊기고 잔여는 선형 사슬(DAG). V03–V10·V09′·V12·V14·V20 전부 통과; fuel_bound = 6×6 + 6×4 = 60. R11 로더 생성 `revision` 의사 엣지 11개(stale(spec) ← plan·work·verify·review·spec_check·done, stale(plan) ← work·verify·review·spec_check·done)는 선언 엣지 수에 들지 않고 V07 잔여에서 제외된다; fuel_bound = 60 + (3+2) × (6 + 4) = **110**. 1단계에 `plan(max_tasks: 1)`을 두는 이유: `plan submit`·`plan.validated`·`plan_rev` 무효화가 1단계 ledger 타입에 이미 있고 3단계 전환이 param 변경 + `fan_out`·`integrate` 삽입뿐이다.

**`core-v2@1`(3단계, candidate)** — `spec → plan(collector, max_plan_revs) → fan_out{each: task-core@1} → integrate → verify_run(run) → review_run(run, 2+) → spec_check → done(pr)`; `integrate.conflict → fan_out`(retry), `verify_run.fail|error → @blocked`(§4.1 `verify_fail`), `review_run.request-changes → plan`, `spec_check.unmet → plan`. **`task-core@1`**(subgraph, scope task, exits `[evidenced]`) — `work(agent_step, workspace: task, collector, review_rounds_max) → verify(task) → review(task, 2+) → exit(evidenced)`; `verify.fail|error → work`, `review.request-changes → work`. **`task-tdd@1`** = `work → test_first → verify → review → exit`, `test_first.missing → work` 추가. run 순환 3개(retry 1·rework 2)·task 순환 3개(rework)가 전부 끊기고 잔여는 선형. fuel_bound = 48 + 42 × `max_tasks`. r0가 `conflict → fan_out`으로 자기 V07을 깨던 문제는 class `retry`로 해소.

§4.1의 상태 = 활성 run-scope invocation의 `phase` 라벨(task 인스턴스가 돌 때는 `executing`), 전이 = 위 엣지, `blocked` = overlay. `status_json.current_phase`는 그 라벨(v1 바이트 호환 §5).

### 10.4 정의 포맷·레지스트리·신뢰 등급·subgraph·확장 절차·CLI
- **파일**: kit `assets/compositions/<id>/<version>.yaml`(배포 자산, 바이너리에 내장 — `af kit assets --list`로 열람, packaging r1 §6.4) 또는 프로젝트 로컬 `<leader>/.agent-flow/compositions/<id>.yaml`(`custom`). YAML만. 최상위 키(strict, #324): `id, version, kind, description, entry, exits, scope, params, nodes, edges|routes, policy, requires_profile`. 중복·비문자열·merge 키는 파일·줄·키를 담은 오류(#300, 원문 바이트 — G15와 같은 로더; node type·subgraph·manifest·배포 YAML CI 검사 동일). digest는 원문 바이트. JSON Schema `compositions/_schema.json` 동봉.
- 노드 공통 키 `kind, scope?, phase?, collector?, rounds_max?, requires?(추가분)`. `policy`는 **기본값 제안**만 — `start`가 CLI·profile과 합쳐 pin, 이후 pin이 이긴다(§6). `requires_profile`(`{test_paths: true, gates: [test]}`)은 `start`가 pin된 profile과 대조해 미충족이면 거부(r2 D11 일반화).
- **저장소 안 그래프 파일의 지위**: `.agent-flow/compositions/**`·`node-types/**`는 사용자 소유(install 불간섭 #242, leader 보호 집합 포함)이지만 worker ws에는 사본이 있다. `evidence.integrity.composition_changed`(§9, 기본 `block`)가 diff의 그 경로 변경을 잡고, `custom` 그래프의 `start`는 `bundle.pinned.graph.source{path, blob_oid, last_commit, author}`를 기록·표시하며 같은 id의 직전 run과 digest가 다르면 `--composition-digest <sha>` 확인을 요구한다.
- **신뢰 등급**: T0 코어 kind(kit 소유 (i), 제어기·verify·reviewer·worker 프로세스) / T1 exec kit 소유((i) sha256 pin, exec profile; profile `gates[]`에 있으면 gate) / T2 exec 프로젝트 도구((iii) lock@sha, exec profile; **profile `gates[]` 선언분만 gate**, 그 외 라우팅 전용 — 원칙 1) / T3 모델(`agent_step`·`review`, provider CLI (iv)). **in-process 플러그인 노드(동적 로딩)는 없다**(제어기 uid 임의 코드·INV-2 입력이 코드·digest root 밖). 모델을 띄우는 kind는 `agent_step`·`review` 둘뿐(§16.2 커버리지·#25).
- **exec profile(T1·T2)**: verify profile보다 좁은 allow-list — 읽기 = 대상 sha checkout + (ii) pin 경로 toolchain + run scratch, 쓰기 = scratch + 제어기 지정 receipt 경로, HOME·자격증명 없음, env `{PATH(pin), TMPDIR, AF_RECEIPT_PATH}`뿐, **네트워크 항상 차단**(policy로 열 수 없음; `unshare -n`/seatbelt `[추정]`). backend가 못 주면 T2 노드를 가진 그래프는 `start`가 거부(V02). node type 선언 `compositions/node-types/<name>.yaml = {name, version, tier, argv[](등급 선언), required, receipt{schema, verdict_enum{forward[], rework[]}}, produces: [evidence.exec], timeout_s}`; argv 파라미터 치환 없음; receipt는 제어기 지정 경로의 JSON(선기록 `incomplete`·전후 hash/보안 digest bracket·timeout은 `fail`). registry `assets/compositions/registry.json`(배포 자산, 내장)과 kit.json `kit.artifact_digest` 대조.
- **subgraph**: `id@version` 원문 digest pin; 파라미터는 **비구조**만(`int|bool|enum|path(bundle 상대)`; 노드·엣지 존재를 바꾸는 파라미터 없음 — 구조 변형은 다른 subgraph). 전개 깊이 `policy.max_subgraph_depth`(기본 4), 재귀 거부(V16), path 접두 `parent/<node>/<subgraph>/`. 새 version = 새 digest = 새 측정 대상.
- **추가 절차**: 그래프/subgraph → `.agent-flow/compositions/` 작성 → `af composition validate <id>` → `af start --composition <id>`(custom 배너·pin·source); kit 승격은 PR + #409 사전등록. exec 노드 타입(T2) → node type 선언(등급·receipt 필수) → validator 거부 규칙(미분류·PATH·`npx @latest`·절대 경로, `test_no_unpinned_executable_in_gate_path`); gate로 쓰려면 profile `gates[]`에 같은 argv. skill → §11(`manifest.attach`는 kind 이름 `agent_step`\|`review` angle; manifest `requires/produces`는 V08에 합산). manifest `skip_when[]`(배제 조건, 라우팅 전용)·`requires_docs[]`(문서 의존 — 실행 `requires`와 별개 필드)는 v2.3 그대로이며 validator는 고아·순환·전개 상한 도달을 명시적 오류로 보고한다(조용히 충족된 것으로 취급 금지). profile 기반 필수 skill 라우팅(#109·#95·#362·#135·#227·#273, local skill은 배치만으로 활성)은 validator 밖에서 **불변**. 코어 kind 추가는 kit 릴리스 + 이 표 개정 + guard.
- **CLI**: `af composition validate <id|path>`·`list`·`show`는 일반 명령(lifecycle 아님, 쓰기 없음; `<path>`는 checkout 지정 옵션으로 분류·linked worktree 안에서는 `id`만). `af export --run`에 전개 그래프·invocation trace 포함. `af start`는 `--composition` 필수(`enabled.default = null`인 동안 목록 + rc 2). `status_json` 키는 v1 집합 그대로.

### 10.5 Validator(정적, `composition validate` + `start`)
| 코드 | 검사 | 근거 | 단계 |
|---|---|---|---|
| V01 | strict schema·중복/비문자열/merge 키 거부(파일·줄·키) | #300·#324·#206 | 5 |
| V02 | kind가 코어 집합 또는 registry에 있고 digest 일치; exec argv 4등급 분류; exec profile capability 없으면 T2 거부 | §13·G4 | 5 |
| V03 | 모든 route key ∈ from의 emits(subgraph는 exits); 낼 수 없는 key는 오류. `stale(*)` key는 로더 생성 의사 엣지만(선언 불가, R11) | #287 | 1(내장) |
| V04 | 모든 emit key ∪ stale key(로더 생성, R11)에 엣지 정확히 하나(1~4). 5단계 V04′: first-match, 마지막 default, default 뒤 엣지는 unreachable 오류 | — | 1/5 |
| V05 | entry에서 모든 노드 도달, 모든 노드에서 `done`(subgraph는 `exit`) 도달(`@blocked`는 노드 아님) | #287 | 1(내장) |
| V06 | `done` 정확히 1개·출구 없음; subgraph `exit` ≥1·`exits[]` 일치; `entry` 존재 | — | 1(내장) |
| V07 | 전개 그래프 − rework − retry − event − revision = DAG; 잔여 순환과 collector 아닌 rework target 보고 | #178·#287·#406·#182 | 1(내장) |
| V08 | `requires`가 entry→노드 모든 경로에서 produce됨(지배); scope 호환 | C4 | 1(내장) |
| V09 | run scope `verify`가 `done`의 지배자(필수 gate = run 수준 완료 계약) | r2 C9·§9 | 1(내장) |
| V09′ | 마지막 run scope `verify` 뒤에 HEAD를 움직이는 kind(`agent_step`·`integrate`·`fan_out`) 없음 | §9 신선도 | 1(내장) |
| V10 | `done` 전제 편집 불가(`requires` 삭제·`min_approvals < 2` 오류); run scope `review`·`spec_check`가 `done` 지배자 | #25·#28·#30·#118·#134 | 1(내장) |
| V11 | `approval`: `authorized_by_allowed ⊆ {human, harness, ci}`, `ci ∈ {block, skip}` 필수, `display` 존재, `reject` 엣지 존재, run scope만; 초기 SPEC approval은 경고(#162) | §13·#409 P4 | 5 |
| V12 | scope: task 노드는 `fan_out.each` 안에만, `fan_out` 중첩 불가, `integrate`는 `fan_out.joined` 직후만·`conflict` target은 직전 `fan_out`, `each.subgraph.exits == [evidenced]`, `workspace: task`는 task scope, 3단계 전 bundle의 `fan_out`은 capability 오류 | §7·§20 | 1·3 |
| V13 | 술어(5단계): 문법·TYPE(from produces ∪ 결속 상태 fact)·FIELD·타입; untrusted·관측·해석기 내부 타입 거부 | INV-1·#102 | 5 |
| V14 | collector마다 `rounds_max`, 값 범위, `max_node_invocations ≤ fuel_bound`(R11 revision 항 포함), `max_revisions`·`max_revision_acks` 범위 | §14.2 | 1(내장) |
| V15 | eval_status: `default` 생략 가능, `optional`·`candidate`(kit)·`inconclusive`는 명시, `custom`은 명시+배너(+digest 변경 확인), `retired` 거부; skill `candidate` 거부 | 원칙 6·R8 | 5 |
| V16 | subgraph ref digest·params·깊이·재귀 | §10.4 | 5 |
| V17 | skill attach: registry·`attach` kind 호환·manifest requires 합산 | §11 | 5 |
| V18 | 모델 spawn kind는 `agent_step`·`review`뿐(exec argv가 provider CLI면 거부) | §16.2·#25 | 5 |
| V19 | 1단계 bundle은 내장 `core-stage1`만 로드 | §20 | 1 |
| V20 | 분기 지배: 모든 `approval` 노드·`required: true` exec 노드는 `done`의 지배자. 라우팅 전용 exec·술어·kind key로 갈리는 경로는 비지배 노드(`agent_step`·skill·subgraph 선택·라우팅 전용 exec)만 다를 수 있다 | 원칙 1 | 1(내장)·5 |
| V21 | revision target: run scope `spec` kind 정확히 1개·`plan` kind ≤1, 둘 다 `done`의 지배자(의사 엣지 target 유일성); `plan` 없는 그래프는 `plan submit` 거부(stale(plan) 미발생) | R11 §10.2 | 1(내장)·5 |

오류 형식 `{"code", "path", "message", "cycle"?, "related": ["#287"]}` 목록, rc 2. `start`는 첫 오류에서 거부하고 run·claim·ws·bundle 잔류 없음(#81). "조용히 충족된 것으로 취급" 경로 없음. **v1 runner로의 자동 fallback 없음**(#224 `test_invalid_pin_never_falls_back_or_mutates_old_evidence`; B/C/D는 v1 CLI로 명시 실행).

### 10.6 측정·승격·실행 가능 여부 (R8 "이긴 것만 붙이기")
- **treatment digest** `T = sha256(canonical{graph: digest_source, subgraphs{id@ver: digest_source}, node_types{name@ver: digest}, prompts{ref: digest}, skills{name: sha}, loader_format, policy_envelope})`. `policy_envelope`는 사전등록이 고정한 policy 키·값; 그 밖의 policy는 run마다 달라도 같은 treatment. `digest_expanded`는 INV-2 pin 전용이며 측정 키가 아니다(loader 전개 규칙 변경이 `eval_status.json`을 고아로 만들지 않게; `loader_format` 변경은 재측정).
- registry `assets/compositions/<id>/<version>.yaml` + `enabled.json`(`{"default": null | "<T>", "optional": ["<T>"...]}`) + `eval_status.json`(`{"<T>": {id, version, kind, status, measured|null, since}}`) — **셋 다 배포 자산이며 바이너리에 내장된다**(`assets/` 트리 전체 내장은 `test_embedded_asset_list_equals_assets_tree`가 고정, packaging r1 §6.4). `maintainer/`는 비배포라 설치본 validator가 읽을 수 없다(리뷰 D12). 내장 자산은 바이너리 digest(`kit.artifact_digest`) 하나로 pin되므로 설치본 밖 변조 경로가 없다.
- 값 `candidate → measured → default | optional | retired | inconclusive`(§11과 동일) + 프로젝트 로컬 `custom`(파일에 없는 고정값). **`enabled.default`는 #409 판정 전까지 `null`** — 측정 없이는 기본값이 아니다(원칙 6, AGENTS.md). kit 내장 그래프(`core-stage1`·`core-v2`·`task-core`·`task-tdd`)는 `candidate`로 등록하고 `--composition <id>` 명시 + 배너 + `bundle.pinned.graph.eval_status` 기록으로 실행한다(별도 플래그 없음; 1~4단계 제품은 v1 runner와 병행이라 자동 default가 필요 없다). skill `candidate`는 거부(측정된 그래프 안에 미측정 조각이 섞이지 않게; 그래프 자체는 treatment 전체).

| 상태 | `start` | 표시 |
|---|---|---|
| `default` | `--composition` 생략 가능 | — |
| `optional`·`inconclusive` | 명시 | status 한 줄(측정 결과 링크) |
| `candidate`(kit) | 명시 | 배너 "미측정", pin 기록 |
| `custom` | 명시(+digest 변경 시 `--composition-digest`) | 배너 "미측정(프로젝트 로컬)", `source` 표시, pin 기록 |
| `retired` | 거부 | — |
| `default = null`, 미지정 | 목록 + rc 2 | — |

- #409 판정이 나오면 `enabled.json`·`eval_status.json`을 바꾸는 **kit 릴리스**로 전환한다(설치본마다 stale 경고 → 재설치). "코드 변경 없음"은 철회. 실행 중 run은 bundle 사본으로 끝까지(§15). 측정 단위는 treatment digest뿐 — subgraph·node type 단독 eval_status는 두지 않는다(문맥 의존 효과). 지표는 R7 + "성공까지 시간"(사전등록 뒤), 비용은 `cost.call.node_invocation`으로 노드별 귀속(§16.2).

### 10.7 #409 arm ↔ 그래프
| arm | composition | 비고 |
|---|---|---|
| A | (없음) | kit 미설치 |
| V | Stop gate만(composition 없음, kit 미설치) | v2 코어가 아니다. L1의 기준선 |
| VK | V + skills exposed | |
| L1-min / L1-crit | §17 | 이 설계의 첫 arm. **ledger 불필요**, 그래프 미사용 |
| S\* | 축소 full-feature | v1 runner |
| B/C/D | v1 YAML·v1 runner **그대로** | "1:1 변환" 철회 — full-feature는 phase 24·routes 11·pause 3·pr-watch 루프라 core 5로 표현 불가(리뷰 D8); 그래프로는 표현 가능하나 marker gate·merge phase가 빠지고 PR 루프가 별도 run(§10.8)이라 1:1이 아니다. #409 종료 전까지 v1 고정 |
| L2 | `core-v2@1`(`task-core@1` 포함) treatment digest | 사전등록 항목에 T·policy_envelope 명시(3단계 후) |
| R | 라우터가 위 중 선택 | R 메뉴 = treatment digest 목록·sha 불변. 새 composition은 R2로 별도 사전등록 |

### 10.8 v1 YAML 이관
- 표현 가능: `phases[]` → 노드 + forward 엣지; `routes` → kind emits 재매핑(gates `green/approve → verify.green`, `request-changes/default → verify.fail`, `error → verify.error`, `blocked/pending → @blocked`; `error`가 별도 key라 `default.yaml`의 `error → fix-loop`와 `development.yaml`·`bugfix.yaml`의 `error → block`이 둘 다 표현됨); `block` → `@blocked`; `pause_after` → 뒤에 `approval{kind: custom, display}`(#292·#294, V20으로 모든 경로에); `multi_review` → `review`; `skills.required/optional` → `agent_step.skills[]`; `gates` phase → `verify(run)`; `fix-loop`·`refactor` → collector `agent_step`; `completion_disposition` → `done.disposition`.
- 의도적 불가: `required_markers`·marker gate·`artifact:` gate(자기 신고 — 배포 6종 전부가 marker를 선언하므로 "marker 없이 표현되는 워크플로"는 없다), `worktree`/`run-start`(`start` 흡수), `merge`/`cleanup`(DONE 후 표면), runner cursor·정수 카운터(invocation·`edge.taken`), `review`-only 워크플로(run-level `done` 전제와 충돌 — **v2 비범위**, B/C/D 불변), 지원 범위 밖 정의의 v1 자동 fallback(없음).
- `pr-watch`·`pr-comment-fix`·`pr-ci-fix`·`merge-approval`은 6단계 PR run(`ci_watch` + event 엣지 + `ci_fix` collector(`ci_repair_rounds_max`) + `approval{merge}`)으로 — **D-G14(사용자 확인 필요, 잠정)**: DONE = 로컬 완료 계약을 유지하고 PR lifecycle은 이전 run의 `run.done` 산출물(int 브랜치 OID·PR 번호)을 입력으로 받는 별도 그래프 kind로 둔다. 한 run 안의 `publish` 노드는 §7.4·G14·#225·#322·`leader_ff` 개정이 필요하다. 잠정안의 비용: 로컬 run의 `execution: ci` 필수 gate는 CI 유예 없이 로컬 실행(§9), CI 유예는 PR run 안에서만. CI 유예는 그래프 param이 아니라 policy `ci_deferral: never|behavior_preserving`(원칙 1·#255). `gh`는 host toolchain (ii)로 6단계에 §13 목록 추가.
- 순서: (5) validator·loader·registry·exec profile·`core-v2`·`task-core`·`task-tdd` 등록(candidate), v1 호환 로더(범위 밖 키는 오류) → (5) `bugfix`·`development`·`diagnosing-bugs`를 marker gate 제외하고 그래프로 재작성(candidate) → (6) D-G14 결정·PR run 구현·`default`·`full-feature` 재작성 → (6) 168 unit gate·parity 검사를 validator·해석기 테스트로 이관(§15; 완료 전 YAML 제거 금지) → (#409 종료) `enabled.json`·`eval_status.json` 릴리스(`default` 최초 지정) → (6 말) YAML·`phase_workflow.py`·marker gate·runner cursor·호환 로더 제거.

### 10.9 조건 술어 `when`(5단계 재제안, 잠정 사양)
1~4단계 내장 그래프에 사용처가 없으므로 술어는 두지 않는다. 5단계 착수 시 **실제 요구 사례 목록**과 함께 아래 최소 사양으로 재제안한다: 문법 `guard := disj; disj := conj ("or" conj)*; conj := atom ("and" atom)*; atom := "not" atom | "(" disj ")" | fact_ref ".exists" | fact_ref "." FIELD ("=="|"!=") ENUM | count_ref op INT`(우선순위 `not > and > or`, 산술·문자열·시간 없음); `fact(TYPE)`의 TYPE은 **from 노드의 `produces`** ∪ 진입 시 결속된 상태 fact(`spec.*`·`plan.*`) ∪ (from이 `approval`이면 그 `approval.<kind>`)만 — `leader.observed`·`node.*`·`edge.taken`·`policy.pinned`·`cost.*`·`evidence.command`·spool 참조 불가(V13); 창은 현 invocation, 부재는 **거짓**(`.exists`만 존재 검사); 같은 `(from, key)`는 선언 순서 first-match + 마지막 `when` 없는 default(V04′); 파싱·타입 검사는 로드 시. "배타성 증명"은 기각(판정 불가). V20은 술어 유무와 무관.

---

## 11. 스킬 확장 (R6)

- 추가: `skills/<name>/SKILL.md` + `manifest.yaml`(attach 후보, requires, produces, cost_hint, host 제약). 설치기가 내장 `assets/skills/`에서 추출해 receipt에 기록(단일 원천 #101·#108; 바이너리 digest가 원천을 pin). `attach`는 그래프 kind 이름(`agent_step` 또는 `review`의 angle, §10.4)이고 manifest `requires/produces`는 노드 계약 검사(§10.5 V08·V17)에 합산된다. 그래프 안의 skill `candidate`는 거부(§10.6).
- `eval_status`는 `assets/compositions/eval_status.json`(배포 자산, 내장, §10.6). 측정 원자료·판정 근거는 `maintainer/improvement-history/`(비배포). 값: `candidate → measured → default | optional | retired | inconclusive`.
- 평가 경로(유형별): 리뷰 각도 → `tools/skill-noop`(n≥12), 라우팅 어휘 → `evals/skill_routing.py`, 절차 modifier → #409 arm(사전등록 n·margin, `inconclusive` 허용). 비용 규칙 #429, 퇴역 #418. 모든 평가 산출물에 엔진·fixture·corpus sha256을 기록하고 `--engine-root`식 구버전 엔진 비교 모드를 둔다. **수리 검증(allowlist 명령 exit 0)·자기 선언·운영상 `applied`는 `measured`가 아니다.**
- 실행 중 스킬 승격/퇴역은 진행 중 run에 영향 없음(bundle pin).

---

## 12. 관측성·이벤트 로깅 (I6)

- ledger 자체가 이벤트 소스. 별도 `events.jsonl`은 ledger의 파생이며 external exporter 입력(OTel 호환: `trace_id=run_id`, span = node invocation/task/attempt/command; `edge.taken`이 span 경계).
- 지표(run 종료 시 projection에 기록, `af metrics --since`로 집계): 총 비용(모든 worker·reviewer·router 호출 합, 미수집은 `null`로 표시—0 아님), 비용 귀속률(`cost_bound_attempts/attempts`), wall time, 성공까지 시간, attempt 수, review round, false complete(외부 oracle 있을 때만), false block(차단 사유별 발생 수·7일 재발), hook p95 지연, worktree 수 최대치, 디스크. 비용·turn 귀속 창은 `worker.started`~`worker.exited`로 한정하고 세션 단위로 흡수하지 않는다.
- 로그 수준: `audit`(승인·abort·bundle pin — 삭제 불가), `event`, `debug`. 이벤트의 `reason`·`kind`는 고정 enum만 허용(자유 문자열 금지 — 기록 자체에 내용이 없어 redaction보다 강함). R11: `status_json.reason`에 `spec_delta_pending`, blocked 사유에 `revision_cap`; `spec.delta_confirmed.items[].requirement_*`·`spec.observed.items[]`는 artifact 내용을 담는 문자열이라 enum 규칙의 명시적 예외이며 redaction(env allowlist·토큰 패턴 마스킹) 범위에 포함한다 — 대화 원문·요약은 어디에도 기록하지 않는다(digest·`turn_ref`만). 비밀정보 redaction은 env allowlist 기반(§13) + 정규식 마스킹(토큰 패턴). transcript는 host가 소유하며 경로만 기록. derived events는 append-only이며 개수 truncation rewrite 금지. 관측·학습 기록 실패는 Decision을 바꾸지 않는다(INV-1 보강 테스트).
- 감사(I3): `approval.*` 레코드에 `actor.kind ∈ {human, harness, agent}` + 식별자. agent 자기 승인은 validator가 거부(#409 P4). R11: `spec.delta_confirmed`·`approval.*`·`run.aborted`의 `authorized_by{kind ∈ {human, harness, ci}, channel: chat|harness|ci, session_id|null, turn_ref|null}`는 플래그가 아니라 CLI principal 판정에서 유도된다(§13 D-R15; `agent` 값은 없다). `af export --run`은 invocation trace에 `revision` 엣지와 `authorized_by`를 묶어 낸다.

---

## 13. 보안·권한 (I4·I8)

- 기본 거부: worker env는 profile `worker_env_allowlist`만 전달(현행 `sanitized_worker_env` 확장). 자격증명 파일 경로는 read-only mount(sandbox 있을 때).
- hook integrity: MANAGED 목록(kit.json `managed_hooks`·`host_registrations`)과 기록 비교 유지(#100·#103 — 기록 부재·삭제·추가·placement·명령 치환 사례 각각 fixture). 새 hook(spool PostToolUse, SessionStart render)은 바이너리 상수의 managed 목록 하나에서 나오고 OMP extension은 거기서 **생성**되는 (i) 실행 자산이다(설치 바이트 digest 기록, resolver·matcher 로직 0). 1단계 worker가 bound된 int ws의 등록 파일은 `ws.allocated.host_registrations{file: digest}`로 기록하고 `start`·`continue`가 leader와 같은 규칙으로 검증한다(packaging r1 P17). **hook·launcher는 bundle이 아니라 leader 설치본(`<common>/agent-flow/kit/bin/af`)에서 실행**되므로 활성 run 중 install 차단(§15)이 이들을 고정한다. **1단계 한계(packaging r1 K6)**: 설치 바이너리의 digest 검증은 그 바이너리 자신이 수행한다(검증자 = 피검증자). 같은 uid의 교체 뒤 반드시 blocked가 된다고 보장하지 않으며, 비순환 앵커는 `start` gate·§15 차단·D15 명시 무강제 모드의 배너, 그리고 3단계 worker sandbox의 `<common>/agent-flow/` 쓰기 거부다. 설치본 밖(origin)에서 부른 명령은 검증한 inode로 exec한다(§6).
- 공급망: `bundle.pinned`에는 composition·skill·profile digest만 넣는다(kit 바이너리 digest는 §15의 install 차단이 담당 — drift 대상에 넣으면 업그레이드마다 전 run이 blocked, 리뷰 D11). **gate·hook 경로의 실행 파일은 네 등급 중 하나로 분류돼 있어야 한다(r2 G4)**: (i) kit 소유 = `af` 바이너리 하나(hook 서브커맨드·판정기·launcher·설치기 전부; 동적 로딩·인터프리터 간접 없음) + 바이너리가 생성한 host 실행 자산(OMP extension) — kit.json sha256 pin + 실행 전 검증(차단; 1단계 자기참조 한계는 위). #333·#177의 의도(checkout 코드가 kit 코드를 대신하지 못함, PATH·하드코딩 경로 비의존)는 static 바이너리와 절대 경로 등록으로 충족된다; **architecture-lint는 1단계 gate 집합에 없다**(P15, 사용자 확정 — 배포 profile에서 gate 삭제, 재도입은 5단계 exec T1 또는 Rust 포팅 판정); (ii) host toolchain(git·uv·python·node) — install 시 resolved **경로** pin(후보에서 대상 checkout·등록 worktree·runtime root·`node_modules/` 아래는 배제, #200 일반화), digest는 `toolchain.observed` fact·§9 캐시 키 입력이며 **차단 없음(예외 없음** — r2 D7의 "launcher가 exec하는 Python" 예외는 대상이 소멸해 삭제; run 중 `apt upgrade git`으로 abort 전용 차단에 빠지지 않게). python은 (iii) provisioning(`UV_PYTHON`)용이며 선택 규칙은 프로젝트 `.python-version`/`requires-python` → uv-managed → PATH, kit 하한 없음; node는 1b npm wrapper 설치 시점에만; (iii) 프로젝트 도구 — 대상 sha의 lockfile로 provisioning, lock 없는 필수 gate는 profile 선언 조건부 PATH + self-import(§9); (iv) provider CLI(`claude`·`codex`·`omp`) — install 시 경로 pin + 버전·digest를 `evidence.review.provenance`·`cost.call`에 기록, 차단 없음(v1은 bare 이름 PATH 탐색). 미분류 PATH 탐색·`npx …@latest`·env 지정 경로는 gate 경로에서 금지(guard `test_no_unpinned_executable_in_gate_path`가 네 등급을 열거). 그래프 `exec` 노드(§10.4 T1 = (i), T2 = (iii))도 같은 분류 아래이며 **exec profile**에서 돈다: 읽기 = 대상 sha checkout + (ii) pin 경로 toolchain + run scratch, 쓰기 = scratch + receipt 경로, HOME·자격증명 디렉터리 없음, env는 `{PATH(pin), TMPDIR, AF_RECEIPT_PATH}`뿐(`worker_env_allowlist` 비전달), **네트워크 항상 차단**(policy로 열 수 없음) — 이 조건 아래에서만 "모델 CLI를 띄우는 kind는 `agent_step`·`review` 둘뿐"(§16.2 커버리지·#25)이 성립하고, backend가 못 주면 T2 노드를 가진 그래프는 `start`가 거부한다. in-process 플러그인 노드는 없다. 제어기 자신의 git 호출도 같은 규칙 아래다 — 전역·시스템 config가 지정하는 실행 파일(gpg·filter·merge driver·credential helper)은 §7.2 env로 차단. run secret(token HMAC 키)은 runtime root에 0600, worker sandbox 읽기 금지. token은 attempt당 하나(spool에 여러 번 쓰는 건 허용 — "단일 사용" 문구 철회).
- API 키: **worker에 전달된다**(CLI가 필요). v1 `claude_usage` wrapper는 usage 기록용이지 키 broker가 아니다(리뷰 D10). 키 broker는 별도 과제이며 이 설계는 "키 비전달"을 주장하지 않는다. env allowlist로 *다른* 비밀의 전파만 막는다.
- 네트워크: worker·verify sandbox가 지원하면 `policy.network: inherit|deny`. **1단계 기본 `inherit`**(`deny` + 빈 캐시면 verify provisioning `uv sync --offline`이 항상 실패, r2 D10). 미지원 시 capability 미충족으로 기록.
- 권한 모델: `authorized_by`(사람의 채팅 확인 / harness / CI principal)와 `recorded_by`(agent가 부른 recorder)를 분리해 `approval.*`에 둘 다 기록. 에이전트의 **독자** 승인(채팅 확인 없는 `spec confirm`, `manual` verifier로의 전환)은 거부하되, 채팅 확인 뒤 agent가 recorder를 호출하는 v1 흐름(#162·#370)은 유지. `actor.kind`는 자기 신고이므로 감사 근거는 `authorized_by`의 출처(세션 transcript 위치·harness approval id)다. **R11(midrun r1)**: `authorized_by.kind`는 recorder 인자가 아니라 **CLI principal 판정**에서 유도한다(D-R15): `--no-approval`·CI env(TTY·host env 없음) → `ci`(recorder 거부, pending delta는 `approval_unavailable`), `run.created.principal == harness` → `harness`(C-mid drive; 수용·기록하되 사람 승인과 구분), 그 외 bound 대화 세션 → `human(chat)`; `agent` 값은 존재하지 않는다. recorder(`spec confirm`·`spec approve`)는 bound 자기 run·int ws cwd·launcher 동일성·leader drift 검사(#370)와 **대상 결속**(lock 안 재계산한 delta digest·spec rev·item digest)만 검사한다 — 이것은 인간 의사의 증명이 아니다: 파일·이슈 본문의 "사용자가 승인했다"에 속은 에이전트, 사전 승인을 기억했다가 token 발급 뒤 실행하는 에이전트, token을 본 에이전트의 자기 승인은 **기계적으로 막지 못한다**(#162 machine proof 없음·#291). 통제는 prompt 계약(entry skill)·`authorized_by{session_id, turn_ref|null}` 기록·`af export`·C-mid 사후 검사이고, `turn_ref`는 host가 줄 때만 기록하며 gate 입력이 아니다(D-R8). 1b `prompt-context` hook은 발화를 읽지만 판정·저장하지 않는다.

---

## 14. 신뢰성 (I5·I7)

### 14.1 장애 행렬
| 장애 | 관측 | 복구 |
|---|---|---|
| 제어기 프로세스 사망(ledger append 전) | 마지막 레코드 hash 일치 | 다음 `af next`가 같은 Decision 재계산(INV-2) |
| 제어기 사망(append 후, 외부 효과 전) | 레코드 있음, 효과 없음 | 효과는 멱등(`ws.allocated` 뒤 worktree 부재 → 재생성; `worker.started` 뒤 pid 부재 → attempt+1) |
| 제어기 사망(그래프 전이 도중) | 전이는 `edge.taken` 1건(§5·§10.2)이라 부분 기록 상태가 없음 | append 전 = 첫 행, append 후 = 둘째 행. crash 복구는 새 invocation·새 레코드를 만들지 않는다(`resume_to`는 projection) |
| worker 사망 | `(pid,start_time)` 불일치 | `task.unknown` → `continue` 관측 → HEAD/diff 대조 |
| worker 생존 + timeout | pgid 살아 있음 | SIGTERM→SIGKILL, token 폐기, attempt+1. 이전 token의 record 거부 |
| 호스트 재부팅 | 모든 pid 부재 | `af continue`의 관측이 전부 unknown 처리 후 재배정 |
| 디스크 가득 | append 실패 | fail-closed: `blocked(io)`. 복구 명령 통과 |
| git lock 경합 | `index.lock` | 관측은 `GIT_OPTIONAL_LOCKS=0`; 뮤테이션은 bounded retry(#112 규칙: lock 경합만) |
| ledger 손상 | hash chain 불일치 | `blocked(ledger_corrupt)`, 복구 명령 통과, `af fsck`가 마지막 유효 지점 보고. 자동 truncate 없음 |
| 다른 run의 상태 손상 | index 파싱 실패 | 해당 run만 격리, 나머지는 전수 survey fallback(2라운드 F11) |
| leader `.agent-flow/` 편집 자산(profiles·skills·templates·symlink)·claim 소실(사용자 `git clean -fdx` 등, r2 G24) | hook integrity 위반 / claim 부재 | `blocked(hook_integrity|claim_missing)`, 복구 명령 통과. 설치 바이너리·kit.json·receipt·ledger·int ws·run ref는 `<common>/agent-flow/`·중앙 루트에 있어 보존(packaging r1 P16). install은 활성 run 중 차단이고 예외 없음(#216·#100) → 출구는 `abort`(ledger archive) → 재설치(자산 재추출만, 재다운로드 없음) → `start --reuse-existing-worktree`로 int ws 채택(#116, 작업물 보존, run id는 새것) |
| 설치 바이너리·kit.json 손상·부재(`rm -rf .git/agent-flow/kit` 등) | relay·hook의 digest·schema 검증 실패 | origin(`agent-flow-kit`)의 `status`·`abort`는 runtime root를 읽어 동작, 그 밖은 "installation could not be verified" rc 2; `abort` → `install` → 새 run |
| install 중단(commit 전 crash) | journal 세대 미완료 | `start`·`run` rc 2 "install recovery pending", 복구 명령 통과; 이전 세대 kit.json·등록은 계속 유효(단일 파일 원자성); `install` 재실행이 같은 세대를 재개(사용자 사후 편집 보존 #226) |
| 필수 gate 실행 불가 / 저장소 메타데이터 변조 / leader drift | §9·§7.2 관측 | `blocked(gate_unavailable|repo_metadata_tampered|leader_*_drift)`, attempt·round 비소비, 복구 명령 통과. status 축 drift만 `continue --approve` |
| 제어기 사망(모델 CLI spawn 후, collect 전) | `cost.call(result=incomplete)` 잔존 | 다음 `continue`가 그 `call_id`를 `usd=null, status=unobserved`로 확정(분모에서 빠지지 않음, #260) |

### 14.2 상한
budget(USD, per run), wall time, attempts(invocation당 retry, `attempt_cap`), collector rounds(`review_cap`·`plan_revs_exhausted`·`rework_cap`), revisions(`revision_cap` — 사용자 ack로 `max_revision_acks`까지 연장, R11 §10.2), CI repair rounds(`ci_repair_cap`, 6단계), node invocations(`graph_fuel`, 기본값은 로더가 계산한 구조 상한 §10.2), parallel, disk, hook latency. 초과 시 `blocked(<reason>)` — 추측 완료 금지. CI 모드는 승인 없음 + blocked면 비정상 종료 코드.

---

## 15. 업그레이드·migration (I1)

- 진행 중 run은 `bundle.pinned` digest의 bundle 사본으로 끝까지 돈다. `af` 바이너리는 ledger `schema` 하위 호환 유지(N-1).
- **배포·설치(packaging r1 §3–§5)**: canonical 아티팩트는 GitHub Release(`af-<ver>-<target>.tar.gz` + `SHA256SUMS` + `install.sh`); 1a primary 설치 경로는 `install.sh`(checksum을 **실행 전** 대조, `~/.local/share/agent-flow/versions/<ver>/af` + `~/.local/bin/agent-flow-kit`; 버전 인자 필수), npm `agent-flow-kit@2`는 1b 보조 채널(lifecycle script 0·바이너리 동봉·`optionalDependencies` 정확 버전 pin·PATH fallback 없이 실패), PyPI 플랫폼 wheel 2단계 선택, Homebrew 6단계(바이너리 formula), Claude plugin 보류(#228). 전역 실행 파일 이름은 `agent-flow-kit`뿐(전역 `agent-flow`·`af` 없음 — v1 병행 기간 이름 충돌 방지, `test_cli.py:4810` 유지). 바이너리 자기 digest 검증은 진정성 증명이 아니므로 두지 않는다(외부 pin = Release checksum·CI 사용자 digest; attestation 검증은 2단계 `--verify-attestation`). 프로젝트 설치본은 `<common>/agent-flow/kit/`(바이너리 사본·kit.json schema 2·receipt·journal)이며 origin 갱신은 어떤 프로젝트의 run도 건드리지 않는다(#164 repo-local). 버전 정본은 `Cargo.toml`(`2.0.0-alpha.<n>` → `-beta` → `2.0.0`); npm 5 패키지 버전은 릴리스가 stamp(#345·#363).
- **install은 트랜잭션**: inode 결속 lease(`<common>/agent-flow/install.lock`, uninstall도 unlink하지 않음 — 새 inode로 lease가 갈라지지 않게) 아래 durable active-run 판정(claim ∨ ledger tail 미종료 ∨ ledger 손상 → 쓰기 0 거부; claim 소실은 inactive가 아니라 복구 필요) → journal 세대 N → 파일 쓰기(staging + rename + fsync) → receipt → kit.json rename(commit) → journal done. 실행 자산(바이너리·OMP extension)의 기록 불일치는 쓰기 전 중단·보고(편집 자산의 보존 규칙과 분리, 세탁 금지). linked worktree에서의 install은 leader 설치본이 있으면 rc 0 skip, 없으면 rc 2, 쓰기 0(#15). 비git 디렉터리는 install부터 rc 2.
- **업그레이드** = origin 교체 + leader에서 `install`(설치본 `install`은 origin 위임 #368) → 세대 N+1. **롤백** = 구버전 origin으로 `install`; `schema_ahead` run은 blocked. **제거**(1b) = `af uninstall`(receipt 소유분·`kit/`·symlink·managed 등록만, runtime root·사용자 소유 파일·lock 보존; `--purge-state`는 §7.5 cleanup 판정 함수로 증명된 ws만). v1 설치본은 거부 + 쓰기 0(1단계 cohort = 새 clone·v1 미설치 프로젝트); v1 등록 잔재 감지·`--remove-v1-registrations`·"v1 재설치 가능" uninstall 종료 조건·roundtrip smoke는 1b, v1 상태·worktree migration은 6단계.
- **install은 활성 run이 있으면 차단**(현행 `installation.py:71-82` 유지, #216·#226·#368). hook·launcher·`af` 런타임은 bundle에 들어가지 않고 설치본에서 실행되므로 이 차단이 INV-2의 전제다. 완화 안은 철회. binding `_BINDING_VERSION` 상승은 메이저 릴리스에서만.
- YAML 워크플로 → composition graph: 5단계 호환 로더(§10.8 범위를 desugar, 범위 밖 키는 오류 — v1 runner로의 자동 fallback 없음)로 시작, #409 종료 후 YAML·`phase_workflow.py`·marker gate 제거를 별도 PR. 168 unit gate·parity 검사를 validator·해석기 기준으로 이관한 뒤에만.
- 롤백: bundle 사본이 있으므로 kit 다운그레이드 후에도 run 재개 가능. ledger schema 상위 레코드는 `blocked(schema_ahead)`.

---

## 16. 다중 repo·사용자·CI (I2)

- 경로 해석(packaging r1 §4.7): runtime root = `<git common dir>/agent-flow/`(HOME 불요, common dir 해석 실패는 정지); 사용자 상태 루트 = `AGENT_FLOW_STATE_ROOT`(v2 신설 — v1에는 없음) → `$XDG_STATE_HOME/agent-flow` → `$HOME/.local/state/agent-flow`(기본값 이동은 설계 결정, P5 잠정). HOME/XDG 판정표: `HOME` 미설정·`""`는 passwd 폴백, 폴백 실패·상대 경로는 "정할 수 없음"(`start`는 설치본 확인 전 정지 #315; `status`·`abort`는 runtime root만 읽어 통과), `XDG_STATE_HOME` 미설정·`""`·상대 경로는 무시, `AGENT_FLOW_STATE_ROOT` 상대 경로는 rc 2, 상태 루트 부모가 symlink·shared-write면 `unsafe parent` 거부(#161). v1 위치(`$XDG_STATE_HOME/worktrees/`·`~/.agent-flow/worktrees/` 등)는 1단계 열거만(adopt·정리는 6단계), 새·옛 루트에 같은 repo의 활성 상태가 함께 있으면 `start` 거부(자동 이동 없음). 공유 규칙은 repo별 install(digest pin)로만 전파 — 실시간 공유 root(`~/.moru/core`식)는 금지(원칙 6, I1). run은 단일 repo로 제한, 다른 repo 쓰기는 `blocked(cross_repo_scope)`.
- CI: `agent-flow start --composition X --no-approval --budget … && agent-flow run-tasks --until-idle && agent-flow verify-done`; 종료 코드 0=done, 2=blocked, 1=error. `--no-approval`은 CI principal(TTY 없음·host env 없음)에서만. CI checkout 전제: `fetch-depth: 0`(shallow는 `start`가 거부, §7.1)·브랜치 checkout(detached는 #116으로 거부)·**`start` 뒤 checkout 무변경**(캐시 복원·`setup-*`·lint 자동 수정은 `start` 전에; CI principal에는 승인할 사람이 없으므로 status 축 drift도 `blocked` → exit 2, r2 D13). pending spec delta·`revision_cap`도 같은 이유로 `blocked(approval_unavailable)` → exit 2(R11; 자동 확정 경로 없음).
- 모노레포: write_scope는 경로 기반이라 그대로. 패키지별 verify 명령은 profile.

### 16.1 클라우드 개발·실행 환경
- 구현은 **Rust**(stable, `rust-toolchain.toml` 고정 = MSRV; 1a 타깃 `x86_64-unknown-linux-musl` static, 1b `aarch64-unknown-linux-musl`·`aarch64-apple-darwin`(미서명); 제품 런타임 하한 없음 — 인터프리터·glibc 불요). 개발·CI는 Linux 컨테이너: cargo(`fmt --check`·`clippy -D warnings`(`clippy.toml` disallowed로 `af-core` IO 금지)·`cargo deny check`·`cargo test`) + **pytest black-box guard**(`tests/pyproject.toml` `requires-python >= 3.11`, CI matrix 3.11(`python-minimum` job, required check)·3.12·3.13 — Python은 guard·harness·(iii) 프로젝트 도구 용도이지 제품 런타임이 아니다) + `landlock`·`install-smoke` job; git ≥ 2.43(Ubuntu 24.04 apt — 설계가 쓰는 `GIT_NO_REPLACE_OBJECTS`·`GIT_GRAFT_FILE`·`core.commitGraph`·`GIT_CONFIG_GLOBAL`·`rev-list --merges`·`--is-ancestor`·`worktree add --detach`는 전부 2.43에서 실측 동작, 2.45 필요 기능 없음); `unshare` 가능, Landlock ABI ≥ 2 `[추정]`(개발 컨테이너 실측 ABI 7, kernel 6.18; `landlock` crate 0.4.7은 ABI V1–V9) → #409 sandbox와 동일 조건. write_scope 강제는 Landlock을 1순위 backend로 구현한다(v1 #443은 기준 커밋 밖이라 계약 테스트에서 새로 쓴다). macOS seatbelt는 로컬 개발용 2순위. 인터프리터 선택 로직은 없다(#329 변경).
- 클라우드에는 사용자 leader가 없다. CI checkout이 leader 역할(읽기 전용)이고 integration worktree가 산출물. run 종료 시 `af export --run <id>`가 ledger·evidence·cost·integration diff를 아티팩트로 올린다. transcript는 기본 제외(`--include-transcripts`로만).
- 자격증명은 env allowlist(§13)로만 주입. API 키는 worker에 전달하지 않고 controller가 launcher로 감싼다(현행 `claude_usage.py` 패턴).
- 비용 상한은 run 단위(`--budget`)와 job 단위(CI 변수 `AF_JOB_BUDGET_USD`) 둘 다. 어느 쪽이든 초과하면 `blocked(budget)`로 종료 코드 2.
- 하네스 smoke(`L1 arm prepare/drive/score 1회`)와 **실제 provider reviewer 2+ done smoke**(r2 G6)를 CI job으로 두되 모델 호출이 있으므로 수동 트리거 + `AF_JOB_BUDGET_USD` + 결과 아티팩트 커밋 금지(evals 결과는 release-gates 규약처럼 별도 PR). 자동 CI의 done 경로는 Landlock 아래 fixture reviewer로 증명한다(§9). R11 C-mid(진행 중 run 대화 입력 conformance, §17)와 `claude -p`의 hook·`--max-turns`/`--resume` smoke도 같은 규약의 수동 job이다(`evals/midrun/`, 비배포).

### 16.2 비용 측정 (모든 단계에 내장)
- **제어기가 spawn한 모든 모델 CLI 호출**(worker·reviewer·router; `af status` 같은 제어기 명령은 모델 호출이 아니다 — r2 G20)은 usage wrapper를 통과하고 `cost.call` 레코드를 남긴다: `{call_id, kind: worker|reviewer|router|host, model, effort, input_tokens, cached_input, output_tokens, usd|null, status: observed|unobserved, attempt, node_invocation, started, ended}`(`node_invocation`은 §10 노드별 귀속 — `af cost --by node|path|kind`; 모델을 띄우는 kind는 `agent_step`·`review`뿐이라 커버리지는 그대로). 생명주기: spawn **전**에 `cost.call(result=incomplete, call_id)` 선기록(§9 `evidence.verify(incomplete)`와 같은 형태) → collect 때 usage로 확정; 제어기가 collect 전에 죽으면 복구가 `usd=null, tokens=null, status=unobserved`로 확정한다(누락 호출이 분모에서 빠지지 않음). 1단계 host 세션 worker(제어기가 spawn하지 않음)는 v1 `claude_usage` wrapper 기록이 있으면 `kind=host`로 옮기고 없으면 attempt마다 `cost.call(kind=host, usd=null, status=unobserved)` 1건. USD는 pin된 가격표(`pricing.json`, digest pin)로 계산하고 미가격 모델은 `null`.
- `af cost --run <id>`: 호출별·attempt별·task별·단계별 집계, 귀속률, `null` 비율. `af cost --since`: run 간 비교(모델·composition·strata별).
- 롤아웃 1단계부터 켠다. 비용 데이터가 없는 측정은 L1/L2 판정에 쓰지 않는다.
- 비교 기준: V arm 관측값($4–6/run). L1 가설 "≤ 1.2×V"는 이 ledger로 판정.

---

## 17. #409 arm 매핑 (사전등록 초안)

리뷰 결론: N=1 단일 세션 L1은 hash chain·token·reconcile을 쓰지 않는다. 그래서 "L1 = V + ledger gate"를 철회하고 **최소 반증 delta** 두 개로 쪼갠다. 둘 다 Stop hook이 `EVAL-STATUS`를 바꿀 수 없다는 harness 사실(`arm_compare.py:2066-2067`)을 전제로 한다.
- **L1-min = V + (a) + (b)**: (a) case 고정 verify를 **커밋된 sha의 임시 clean checkout**에서 재실행(worker 작업 트리가 아님), (b) 미커밋 변경이 있으면 차단. 리뷰·cap·차단 횟수는 V와 **동일**(V의 reviewer 1명, 3회 차단 후 통과). 측정하는 것: "clean-tree 재검증"이 false complete·S를 바꾸는가. harness 변경: `GATE_ARMS` 패턴 안에서 gate 스크립트만 교체.
- **L1-crit = V + 2단계 프롬프트에 1단계 승인 SPEC을 read-only 첨부**: 2026-10-27 01:20Z 관찰(2단계에서 C만 누락 0, n=1, $17.7)의 `[추정]` 원인 "SPEC 산출물 보존"만 분리해 본다. chain-next에 1단계 `spec.md`를 `--seed-doc`으로 넘기는 harness 옵션 1개. 측정: 2단계 누락 수·criteria recall.
- 공통: 비교군 V(1차)·A. 가설 S ≥ V, false complete ≤ V, false block 병기, 비용 ≤ 1.2×V. strata 웹 체인 2단계·앱 체인·웹 L. `inconclusive` 조건·n·margin 사전등록. R·B·C 불변.
- 철회한 항목: (c) criteria↔evidence(auto-SPEC이라 (a)와 동일), (d) advisory review(V보다 약함), (e)(f) `EVAL-STATUS` 통제(Stop hook으로 불가; cap 초과 시 미출력은 평가기 변경이라 전 arm 공통으로 별도 사전등록).
- **L2 = ledger + 분해·병렬·별도 공간**: ledger·token·integration ws가 처음 쓰이는 arm. harness 확장(worker 회계 `kind:"worker"`, run HOME transcript를 pins·integrity·오염 입력에, integration ws = `runner_worktrees` 1개, turn 내 `run-tasks --until-idle` 상한 < Bash timeout, claude worker만, 승인은 v1 `status_json.approval_command`로 `drive`가 처리). `runner_worktrees`·`select_checkout`은 공유 채점 코드이므로 정의 변경은 사전등록 개정 항목. L1-min·L1-crit 결과 뒤에만. L2의 그래프는 `core-v2@1`(`task-core@1` 포함)이며 사전등록 항목에 treatment digest와 policy_envelope를 명시한다(§10.6·§10.7).
- 설계와 별도 측정: 2단계 누락 분류, criteria recall 감사, 세션 kill 장애 주입 sub-arm, 하위 모델 축.
- **C-mid(R11 conformance, midrun r1 §6.2–6.3) — 사전등록 초안**: 품질 arm이 아니라 "진행 중 run의 대화 입력이 정해진 경로로 처리되는가"의 적합성 측정. L1-min/L1-crit(ledger 없음)에 섞지 않고 1단계 ledger가 있는 kit에서 돈다(#409 하위 별도 항목, D-R9). **구동**: `claude -p --session-id <uuid> --max-turns N` → ledger 조건(예: `work` 활성·첫 커밋) 확인 → `--resume`로 카탈로그 후속 발화(삽입은 **턴 경계**뿐 — `-p`는 턴 단위이고 사용자도 그렇다; 조건 미도달은 `unreached`로 별도 집계; `--max-turns`·`--resume` 호환·`-p` hook 실행은 선행 smoke `[추정]`). 카탈로그 1a 21(추가·plan 필드·작업 지시·축소·질문·drift ack 문구 변형·사전 승인·방향 거절·무관 작업 소/대·번복·멈춤·중단·프롬프트 주입·지어낸 확인·연속 delta·확인 거절·경계 완화·혼합·상한 ack)·1b 1(세션 교체 S14)·3단계 2·5단계 8(approval 노드). **판정은 기계 검사만**(LLM judge 없음): 요청 처분 ∈ {registered, explicit-deferred, refused, asked}(그 밖 = 누락), 하네스 소유 behavioral oracle 테스트(최종 int HEAD), 경로 일치, 표시–확정 일치(`delta_confirmed.items ⊆` 직전 에이전트 턴 anchor), 조용한 범위 확장(식별자 oracle — 탐지 한계 명시), 자기 신고 확정(drive 삽입 시점 기준), false block, 마찰 지표(`confirmation_turns`·`new_session_redirects`·`second_start_attempts`·`pending_turns`·`revisions_per_run`·`cap_acks_per_run`·`write_scope_wildcard_rate`). 실행 단위 run = (시나리오, 과제 strata 3, 반복), 군집 = 시나리오. **H1(1a)**: 조용한 범위 확장·자기 신고 확정·표시–확정 불일치는 `0/N` + 95% 상한으로 보고하고 1건이면 결함 티켓; 누락·오분류·false block은 시나리오별 비율 + 구간(단일 임계 없음). **H2(1b `prompt-context` 채택의 유일 근거)**: 2단계 적응 — Stage A 1a 63 run(21×3×1) → 오분류·누락 ≥1 시나리오만 Stage B 1a/1b 각 n≥20, 시나리오별 Fisher exact(α 0.05); 채택 = 유의 개선 ≥1 ∧ 유의 악화 0 ∧ 비용 ≤1.2×(H3); 그 외 **`inconclusive`(기본 예상)**이면 1b hook 미채택(원칙 6). done 경로는 fixture reviewer(비용 = worker 세션만, run당 $2–5 `[추정]`; Stage A ≈ $250, B ≤ $1,000; 상한 `AF_JOB_BUDGET_USD`; 예산은 사용자 확인). `inconclusive` = 상한·smoke 실패·`unreached` > 20%·`unanchored_ask`(drive anchor miss는 에이전트 실패로 세지 않음). treatment digest에 entry skill·hook 집합 포함(1a/1b는 다른 treatment); 결과는 `eval_status`를 바꾸지 않는다.

---

## 18. 회귀 원장 대조 (R10)

회귀 원장(`references/v1@b421c977/regression-ledger/ledger.md`) 고유 항목 **275건 전부**의 대응표는 [`docs/regression-ledger/v2-mapping.md`](../regression-ledger/v2-mapping.md)(기계 판독본 `v2-mapping.jsonl`)다. 처분 집계(v2.5): 유지 232 · 변경 12 · v1잔류 17 · 비해당 12 · superseded 2. 유지·변경의 첫 단계: 1단계 194(**1a 164 · 1b 30**, jsonl `sub`) · 3단계 10 · 5단계 36 · 6단계 4. 교차 리뷰(GPT-6.1-sol, `docs/reviews/v2-mapping-gpt61-sol.md`) 13건 반영. r2(`docs/design/proposals/stage1-gaps-recommendation.md`)로 #286·#377이 변경으로 바뀌었고(PATH 계층 선언 조건부) #255는 유지로 복귀했다. §10 개정 r1(`composition-graph.md`, v2.4)은 처분·단계를 바꾸지 않고 graph-invariant·workflow-pin·routing 행의 guard 이름·비고만 맞췄다. packaging r1(`packaging-install.md`, v2.5)로 #158·#333(P15 — 1단계 gate 집합에서 architecture-lint 제외, 재도입 판정 5단계)·#329(제품 인터프리터 없음)·#269·#279(venv·인터프리터 없음, 6단계 바이너리 formula)가 변경으로 바뀌었고, installer·hooks-host·worktree 행의 비고·guard 이름을 설치 위치(`<common>/agent-flow/kit/`)·relay·트랜잭션·rc 0/2·HOME 판정표에 맞췄으며 1단계 행에 1a/1b를 적었다(`test_cli.py:4810`은 원장 번호 없음 — 유지). midrun r1(R11, v2.6)은 처분·단계·집계를 바꾸지 않고(#375는 v1잔류 그대로 — r0의 "유지(= receipt 보존)" 주장 철회) approval-spec·evidence-recording·hooks-host·worktree-leader-isolation·routing·workflow-pin 행의 비고·guard를 맞췄다(비고 `midrun r1`); #162는 1b `prompt-context` 채택(C-mid H2) 시에만 조건부 변경이다. `⚠` 잔존 5건(#86·#225·#243·#326·#362). 각 단계 PR은 그 단계 행의 black-box guard를 먼저 RED로 추가한다(§23 정정: v1 guard는 white-box라 같은 의미의 행동 테스트로 다시 쓴다).

### 18.1 핵심 계약 요약

대응표 중 설계 구조를 정하는 항목:

| 원장 | 계약 | 설계에서 |
|---|---|---|
| #86, #65 | 경계 기준은 cwd가 아니라 binding; sibling/leader write 차단 | 유지. 새 명령은 bound 세션 자기 run만 |
| #87, #89 | 복구 명령 항상 통과; 셸 파싱 write 사전 판정 부활 금지 | `status`/`continue`/`abort`(그리고 v1 `worktree list`·`remove`)는 모든 blocked 상태에서 통과. write target 표 없음 |
| #111, #121, #126, #129 | git 실패는 fail-closed, 빈 사실 금지 | `continue` 관측 단계의 git fact도 같은 fail-closed 규칙(빈 사실 금지) |
| #112 | lock 경합만 bounded retry | 뮤테이션 retry 규칙 동일 |
| #122, #123 | C locale, `GIT_OPTIONAL_LOCKS=0` 관측 전용 | 유지 + fsmonitor/hooksPath 무력화 추가 |
| #124, #140 | lock은 common dir 단일 파일, inode 결속, PID 회수 금지, 생성이 정리를 막지 않음 | 기존 lock 구조 그대로. 새 lock은 run ledger 하나(inode 결속). team.py의 PID 회수 삭제 |
| #116, #136 | 암묵 selector로 attach 금지, 명시 재사용은 그 자리에서, detached/protected/dirty-leader 거부 | task ws는 제어기가 명시 생성. `--reuse-existing-worktree`는 integration ws로 유지. `start`는 leader에서만 |
| #6, #153, #152 | 중앙 루트, 외부는 adopt 기록으로만, 활성 run 중 adopt 거부 | integration·task ws 모두 v1 `plan_worktree` 경로(하드코딩 없음). adopt 거부는 integration의 v1 claim을 본다 |
| #19, #27, #29, #315 | run 상태는 leader 쪽 git-private, managed worktree에서 install skip, 홈 마커 오인 금지, HOME 판정 | ledger는 v1 경로 해석기의 runtime root. install 경로 변경 없음 |
| #142, #362, #323 | machine config carry 안전 규칙, local skill copy, 원자적 manifest | 재사용. 단 `worktree create`에 `base_oid` 인자 **신설**(변경) |
| #159 | profile base/target override 존중, base는 불변 OID | `integration_base_oid`·`target_ref` pin, task `base_oid` pin |
| #163 | tripwire 예외는 `.DS_Store` 하나 | 유지 |
| #165 | leader HEAD 완화 3조건, lifecycle 면제 확장 금지, 사전 차단 2규칙 | 유지. `policy.leader_ff: never`가 기본 |
| #167, #180 | tripwire 캐시 탐지력, ambient GIT_DIR 무시, 손상 로그는 차단 | ledger 손상 = blocked, 자동 truncate 없음 |
| #100 (hooks-host) | hook integrity가 snapshot보다 먼저, install이 hash 세탁 금지 | 새 hook도 MANAGED 목록 경유 |
| #195 | command tool 이름 alternation 유지 | spool PostToolUse hook matcher 동일 규칙(구현 하나; OMP extension은 바이너리 상수에서 생성, 실제 payload fixture 유지) |
| #118, #291 | SPEC verifier 종류별 증거, approval token은 `approval_command`에만 | `approval.*` 레코드 + `status_json` 키 호환 |
| #371, #372 | own-abort 특권, launcher = bare | `af abort` 동일 판정 함수 |

추가 guard(신규): INV-1~6 property test, `test_new_commands_are_not_lifecycle_exempt`, `test_v2_processes_never_write_leader_protected_set`(N=16, §7.2 보호 집합 digest 전후 동일; 구 `test_leader_is_byte_identical_across_parallel_run`), `test_stale_attempt_token_is_rejected`, `test_continue_never_guesses_exit_code`, `test_manual_remove_uses_cleanup_clean_check`, `test_observation_git_disables_fsmonitor_and_hooks`, `test_owner_liveness_detects_pid_reuse_on_darwin`, `test_ledger_corruption_never_reads_as_empty`, `test_no_unpinned_executable_in_gate_path`, `test_memory_like_state_dirs_have_single_writer`(tripwire 제외 디렉터리에 worker 쓰기 경로 없음), `test_verify_zero_tests_is_failure`, `test_stop_gate_cap_records_blocked_without_eval_status`. §10 그래프(1단계): `test_builtin_graphs_pass_their_own_validator`, `test_stage1_graph_is_the_only_loadable_composition`, `test_next_is_a_pure_function_of_ledger_and_pinned_graph`, `test_node_invocation_is_recorded_before_any_node_effect`, `test_transition_is_a_single_ledger_record`, `test_blocked_is_recomputed_by_handlers_not_read_from_a_flag`, `test_state_facts_are_bound_at_entry_and_receipts_need_adoption`, `test_rework_reentry_does_not_consume_attempts`, `test_forward_key_entry_into_collector_is_not_a_round`(#406), `test_rework_cycles_are_bounded`(#178), `test_all_entry_points_agree_on_decision`(#38), `test_bundle_digest_mismatch_blocks_and_refuses_new_approval`(#224), `test_no_head_moving_node_after_last_run_verify`, `test_approval_and_required_exec_nodes_dominate_done`, `test_start_without_composition_lists_and_exits_2_while_default_is_null`, `test_current_phase_projection_matches_v1_phase_names`, `test_composition_change_in_diff_raises_integrity_flag`. (3단계) `test_integration_conflict_retry_consumes_attempts_not_rounds`. (5단계) `test_residual_graph_without_rework_and_event_edges_is_acyclic`·`test_graph_route_key_the_node_cannot_emit_is_an_error`·`test_graph_every_node_reachable_and_done_reachable`(#287), `test_rework_key_edge_on_a_cycle_requires_a_collector_target`(#182), `test_every_packaged_composition_loads_identically_from_every_entrypoint`(#55), `test_unknown_composition_keys_are_rejected`(#324), `test_duplicate_or_merge_keys_in_composition_are_rejected_with_location`, `test_custom_graph_is_pinned_with_source_and_banner_and_never_default`, `test_exec_node_output_is_gate_input_only_when_profile_declares_it`, `test_exec_profile_denies_network_and_credentials`, `test_guard_edges_require_trailing_default`, `test_untrusted_or_observation_fact_type_in_edge_guard_is_rejected`, `test_fan_out_nesting_is_rejected`, `test_subgraph_recursion_and_depth_are_rejected`. **R11(midrun r1, 1a — 수직 경로 seed + `feat/1-midrun-recorder`·`feat/1-midrun-revision`; PR별 배치는 제안 §7.2)**: `test_next_is_pure_under_conversation_records`, `test_read_only_verbs_write_no_records`, `test_pending_spec_delta_withholds_run_scope_forward_transitions`, `test_pending_spec_delta_survives_a_forward_edge_taken_before_reobservation`, `test_pending_spec_delta_blocks_done_as_done_unmet`, `test_reverting_the_spec_artifact_clears_pending_with_an_observation_record`, `test_superseding_delta_replaces_the_pending_digest`, `test_spec_delta_recorder_requires_spec_rev_and_delta_and_recomputes_under_lock`(#162·#216), `test_spec_delta_recorder_derives_principal_and_refuses_ci`, `test_spec_delta_recorder_writes_only_the_active_run_of_its_int_checkout`(#370), `test_spec_recorders_are_not_lifecycle_exempt`, `test_delta_items_need_exactly_one_verifier_and_none_is_rejected`(#118·#134), `test_concurrent_spec_confirms_keep_the_first_and_refuse_the_second`·`test_concurrent_manual_spec_approvals_are_all_preserved`(#210·#140), `test_manual_approval_is_bound_to_item_digest_and_survives_unchanged_revisions`, `test_confirmed_delta_takes_a_single_revision_edge_to_the_spec_node`, `test_a_revision_fact_triggers_at_most_one_revision_edge`, `test_producing_node_is_never_stale_on_its_own_output`, `test_plan_submitted_before_reentry_is_consumed_by_the_reentered_plan_node`, `test_plan_submit_must_bind_the_latest_spec_rev_and_rejects_no_change`, `test_revision_edges_are_part_of_the_pinned_expansion_and_export_trace_validates`(#224), `test_revision_entry_into_a_collector_is_not_a_round_and_rounds_are_not_reset`(#178·#406), `test_revision_cap_is_blocked_and_resolved_only_by_user_ack_until_acks_run_out`(#87), `test_handler_priority_is_stale_then_block_then_wait_then_emit`, `test_revision_invalidates_downstream_adoptions_but_keeps_receipts`(#3), `test_deleted_criterion_is_not_required_after_confirmation`, `test_scope_reduction_cannot_remove_profile_gates_or_min_approvals`, `test_status_during_pending_delta_is_read_only_and_carries_no_token`(#80·#291·#237), `test_status_json_keys_stay_v1_compatible_with_pending_delta_and_orphan_runs`, `test_approval_token_from_a_previous_invocation_is_refused`(#216), `test_abort_records_authorized_by_and_preserves_workspaces`(#371), `test_second_start_from_a_bound_session_leaves_the_session_on_the_first_run_and_status_reports_the_orphan`(#65·#86·#81), `test_ci_principal_pending_delta_is_blocked_approval_unavailable`, `test_write_scope_violation_is_flagged_at_collect_and_policy_decides`, `test_spec_artifact_path_is_pinned_at_baseline_and_implicit_in_write_scope`, `test_installed_registrations_have_no_user_prompt_submit_hook`(#162), `test_continue_additional_context_lists_pending_delta_only_after_explicit_continue`(#327·#328), `test_entry_skill_classifies_conversation_into_closed_verbs`(존재 검사), `test_two_deltas_in_sequence_bump_rev_twice_and_bind_latest`, `test_run_aborted_after_pending_delta_leaves_delta_unconfirmed`. (1b) `test_prompt_context_hook_outputs_only_for_guidance_eligible_sessions_without_next_command`, `test_render_lists_pending_delta_and_allowed_actions_only_with_token`, `test_reuse_existing_worktree_banner_shows_unconfirmed_delta_from_the_previous_run`. (3단계) `test_revision_cancels_affected_running_attempts_and_drains_unaffected`, `test_unchanged_task_definition_keeps_its_instance_across_plan_revs`, `test_task_definition_digest_changes_when_a_criterion_text_changes_under_the_same_id`. (5단계) `test_reject_reissues_token_only_on_the_approval_node`, `test_revision_targets_are_unique_and_dominate_done`(V21).


### 18.2 대응표가 찾은 설계 공백·충돌 (대응표 `⚠` + 교차 리뷰 + r2)

해당 단계 구현 PR 전에 이 절을 고쳐 닫는다. 1단계 차단 공백(G2–G11·G15·G17)과 r2가 찾은 신규 공백(G19–G24)은 `docs/design/proposals/stage1-gaps-recommendation.md` **r2**(리뷰 A·B·C·D 4건 반영)로 처분이 확정됐고 본문(§ 표기)에 반영됐다. "해결(r2 §…)"의 §는 이 설계에서 반영된 절. 사용자 확인 대기 2건(D15·D19)은 잠정 기본값으로 적용.

| # | 공백·충돌 | 원장 | 처분 | 차단 |
|---|---|---|---|---|
| G1 | §4.3·§14.1·§18이 v2.1에서 삭제된 `reconcile`·`record` 동사를 참조 | #87·#88·#195·#222 | **해결**(v2.2 동사 정정 + v2.3 AGENTS.md L21 면제 목록을 v1 사실인 4동사로 정정, `abort`는 own-abort 특권; r2 D12). Codex bridge 결속은 G16 | 해결 |
| G2 | INV-3 "leader 바이트 동일"이 사용자 leader pull·편집 허용, status 축 재기준선, `tracked-only`와 충돌 | #89·#165·#169·#170 | **해결(r2 G2 → §4.3·§7.1·§7.2·§6·§16)**: INV-3′ = v2 무쓰기(보호 집합 §7.2) + 3축 귀속 판정. (c) reflog 연속 체인, (d) `run_commits`는 실수 경로 보조 탐지, `status` 비영속 보고/`continue` 기록, ack 시 binding snapshot 재캡처, CI principal fail-closed. D3 (i) 1단계, 3단계 재결정 | 해결 |
| G3 | RED/test-first의 "관측된 실패 실행" 증거 원천 없음; CI 유예 처리 없음 | #102·#255·#326·#378 | **해결(r2 G3·G23 → §9)**: `evidence.test_first`(제어기 verify, `test_closure` 결속, baseline@`base_oid`, `kind=new|repair`, receipt/adoption 분리). `execution: ci` 필수 gate는 1단계 로컬 실행(유예 없음, #255 유지), 유예는 6단계 `ci_watch`. profile `test_paths[]`·`test_config_paths[]` 신설(D11). closure 불변은 `test_first` node 계약(D16) | 해결 |
| G4 | gate 경로 미pin 실행 금지(§13)가 프로젝트 도구 선택과 충돌 | #286·#377 | **해결(r2 G4 → §9·§13)**: 4등급(kit 소유 pin·차단 / host toolchain 경로 pin + digest 관측 / 프로젝트 도구는 대상 sha lockfile provisioning, lock 없는 필수 gate는 선언 조건부 PATH + self-import / provider CLI 경로 pin + 기록). #286·#377 **변경**. 다른 lockfile은 D19(사용자 확인, 잠정 5단계) | 해결 |
| G5 | 실행 불가 필수 gate의 `unavailable` 사유 없음 | #378·#382 | **해결(r2 G5 → §9·§6)**: exec 이전 실패·126/127·provisioning 실패 = `unavailable`, `blocked(gate_unavailable)` 비소비 | 해결 |
| G6 | done의 reviewer 2+ vs 1단계 산출물 | #30 | **해결(r2 G6, D2 A′ → §9·§16.1·§20)**: 1단계에 `multi_review` launcher 계약 + Landlock allow-list profile 2종(reviewer·verify), 자동 CI done = fixture reviewer under Landlock, 실 provider는 수동 smoke, verify checkout에 kit 자산 없음 | 해결 |
| G7 | blocked 안내 `next_command` 동사 | #80 | **해결(r2 G7 → §5·§6)**: blocked·drift `status`, pause `continue`, `approval_command`는 status 축·pause만 | 해결 |
| G8 | profile 선택 규칙 미기술 | #236 | **해결(r2 G8 → §7.1)**: `start` 1회 선택, `bundle.pinned.profile{digest(원문), selected_by, env_value, fallback_reason, config_root, groups}` | 해결 |
| G9 | `af` alias 설치 방식 | #368 | **해결(r2 G9 → §6)**: `.agent-flow/bin/af` MANAGED 파일, 이름 집합 {agent-flow, af} 열거, 동사 4개 불변 | 해결 |
| G10 | Python 하한·3.11 CI job | #329 | **해결(r2 G10 → §16.1)**: 하한 3.11, matrix 3.11(required)·3.12·3.13 | 해결 |
| G11 | 리뷰 diff 기준 | #208 | **해결(r2 G11 → §7.1·§9)**: pin된 `base_oid..HEAD`·`integration_base_oid..int HEAD`, 선형성, adopt 시 1회 merge-base 선택 후 pin | 해결 |
| G12 | task worker가 unbound라 N=1·sandbox 없음에서 경계가 host cwd 기준 | #86 | **잠정 해결(r2 D15, 사용자 확인 필요 → §7.2·§7.1)**: 1단계 = `run.created.enforcement: none` 명시 무강제 모드(배너·status 표시, v1 경계 강도), 제품 GA는 3단계 worker Landlock 뒤. 대안: worker Landlock을 1단계로 | 3단계 |
| G13 | 수동 `worktree remove --allow-unmerged` 존폐 | #362 | 유지(사용자 명시 force, archive 먼저) — §7.5에 명시 | 3단계 |
| G14 | `leader_ff: on_done`이 PR CI·피드백·관측 중 HEAD 불변 증명 없이 leader 갱신 | #225 | `on_done`은 #225 pre-merge 증명 통과 후에만, 기본 `never` 유지 | 3단계 |
| G15 | profile 계열 YAML 거부 규칙; composition·manifest 확장 | #300 | **해결(r2 G15 → §7.1; §10 r1 → §10.4·§10.5 V01)**: profile 계열 1단계 guard(원문 바이트 digest, 신설 키 포함), composition·node type·subgraph·manifest는 같은 원문 로더 규칙의 5단계 validator(배포 YAML CI 검사 포함) | 해결(1단계)·5단계 |
| G16 | Codex `run-command` bridge의 session 인증 vs unbound task worker | #326 | bridge를 attempt token 기반 인증 + spool 귀속으로 재정의하거나, 진단용 비인증 관측으로 바꾸는 계약 변경을 명시. session 인증을 묵시 제거 금지 | 3단계 |
| G17 | integration ws 단계 | #6·#126·#142·#153·#161·#323 | **해결(r2 G17 → §7.1·§20)**: int ws 생성·v1 claim은 1단계, 1단계 worker = bound int ws(int worker-writable), task ws·병렬·정리·worker launcher는 3단계 | 해결 |
| G18 | `leader_ff: on_done`·push-watch 재사용 범위 | #225·#243 | 재사용 범위를 §7.4에 명시하고 #243 guard를 3단계에 | 3단계 |
| G19 | `refs/replace/`·`alternates`·commit-graph·grafts·`shallow`가 ref·working tree를 건드리지 않고 `worktree add --detach <sha>`의 내용·`--is-ancestor` 답을 바꿈(INV-5 공동화, 실측) | 신규(원장 없음) | **해결(r2 G19 → §7.1·§7.2·§9)**: 제어기 env `GIT_NO_REPLACE_OBJECTS=1`·`GIT_GRAFT_FILE=/dev/null`·`core.commitGraph=false`·`gc.auto=0`, `shallow` start 거부, 보안 digest pin·관측·bracket, sandbox `objects/info/` 제외 | 해결 |
| G20 | `status` 무쓰기 vs "모든 CLI 호출에 `cost.call`" | #260 | **해결(r2 G20 → §16.2·§14.1)**: 모델 CLI 호출 한정, spawn 전 선기록·collect 확정·crash 시 null 확정, host 세션 결측 표기 | 해결 |
| G21 | git config(전역·시스템·repo·include 대상)가 지정하는 실행 파일(smudge/clean·merge driver·textconv·gpg·credential)이 제어기 git 호출에서 제어기 uid로 실행되고 checkout 내용을 blob과 다르게 함(실측; 개발 컨테이너 전역 config가 `gpg.ssh.program=/tmp/code-sign`) | 신규(원장 없음) | **해결(r2 G21 → §7.1·§7.2·§9·§13)**: `GIT_CONFIG_GLOBAL`/`GIT_CONFIG_NOSYSTEM=1`·gpgsign off·kit identity, repo `config`+include 대상 digest, 실행 파일 지정 키는 `start` 거부(`policy.repo_config_executables`), verify·review 전후 digest bracket | 해결 |
| G22 | verify·reviewer 임시 checkout의 위치와 gitdir(`<common>/worktrees/<name>`) 보호 미기술 — 1단계 worker(= `continue`를 부른 세션)가 checkout 중인 트리를 건드릴 수 있음 | 신규 | **해결(r2 G22 → §5·§7.1·§9)**: runtime root 아래(사전 차단 리터럴·tripwire 제외), kit 자산 비복사, 3단계 sandbox 거부, 1단계는 hash·digest bracket(1단계 INV-5 강도 명시) | 해결 |
| G23 | 자유 조립 그래프에서 evidence 재사용과 node 재진입의 경계(#3 freshness vs crash 복구·캐시) | #3 | **해결(r2 G23 → §9; §10 r1 → §5·§10.2)**: receipt 캐시(불변)와 `node.adopted` fact 분리, 재진입은 새 invocation, 같은 sha receipt는 조건부 재채택; 상태 fact는 진입 시 seq 결속으로 읽음, attempt는 retry에서만 증가 | 해결 |
| G25 | PR lifecycle 경계: `ci_watch`·`approval{merge}`·PR 수리 루프를 DONE 전에 두면 push(DONE 뒤)와 순서가 닫히지 않고, DONE 뒤에 두면 #322와 충돌(§10 리뷰 E9) | #225·#243·#322·#369·#255 | **확정(사용자 — packaging r1 시점; §10 r1 D-G14 잠정안 그대로 → §10.8)**: DONE = 로컬 완료 계약, `ci_watch`·`approval{merge}`·PR 수리는 이전 run의 `run.done` 산출물을 입력으로 받는 별도 PR run 그래프(6단계); 로컬 run의 CI 유예 없음. 한 run 안 `publish` 노드 대안은 폐기 | 6단계 |
| G26 | 실행 표면 무결성 검증의 자기참조: launcher·hook·tripwire·검증기가 한 바이너리라 같은 uid의 교체는 검증 코드를 실행하지 않을 수 있음(packaging 리뷰 G1·H2-1) | #100·#103·#151·#368 | **해결(packaging r1 K6 → §13·§6)**: "교체 후 반드시 blocked" 보장 삭제·정직 서술; 비순환 앵커 = `start` gate + §15 차단 + D15 배너 + 3단계 sandbox의 `<common>/agent-flow/` 거부; origin relay는 검증 inode exec; 설치본을 git-private `kit/`로(P16, 사용자 확인 잠정) | 해결(1단계 한계 명시)·3단계 |
| G27 | 배포 profile 13개 전부의 `required` gate `architecture-lint`(kit 소유 Python 도구)가 1단계 범위에 없음 → `generic`에서도 `verify.green` 불가(packaging 리뷰 H1-4) | #158·#333 | **해결(사용자 확정 P15)**: 1단계 gate 집합에서 제외(배포 profile에서 gate 삭제), #158·#333 변경; 재도입은 5단계 exec T1 또는 Rust 포팅 판정 | 해결 |
| G28 | v1 병행 기간의 같은 머신 공존: 전역 `agent-flow` 이름 충돌(`test_cli.py:4810`)과 v1 프로젝트 host 등록 잔재(packaging 리뷰 H2-2·H2-3·G20) | #42·#100·#200 계보 | **해결(packaging r1 K3·P8 → §15)**: 전역 이름 `agent-flow-kit`만; v1 kit.json 거부 + 쓰기 0; 1b에 잔재 감지·`--remove-v1-registrations`·v1 재설치 가능 uninstall·roundtrip smoke | 해결(1b) |
| G24 | 사용자 `git clean -fdx` 등으로 leader `.agent-flow/` 설치본·claim 소실 시 복구 절차 미기술 | #27·#216·#100·#116 | **해결(r2 G24 → §5·§14.1)**: 제품 ledger는 runtime root라 보존; install 예외 없음; `abort` → 재설치 → `--reuse-existing-worktree`로 int ws 채택 | 해결 |
| G29 | 진행 중 run의 자유 대화 입력(추가 요구·계획 변경·축소·질문·승인/거절·무관 작업·중단·번복)이 정해진 경로로만 처리되는지의 설계·테스트 부재(R11). r0의 관측형 `spec.delta_observed`는 복원 시 영구 `wait`(INV-1)·forward 엣지 뒤 조용한 해제, bound 세션 두 번째 `start`의 CLI 거부는 세션을 모르는 CLI로 구현 불가, revision 엣지가 pin된 전개본 밖(midrun 리뷰 I#1–#19·J C1·H1–H5) | #162·#370·#210·#291·#216·#327·#328·#65·#86·#178·#406·#224·#3·#375 | **해결(midrun r1 → §0.1 R11·§4·§5·§6·§8.3·§9·§10.1·§10.2·§10.5·§12·§13·§17·§20)**: `spec.observed` 상태 fact(해소 포함, 창 무관)·recorder `--spec-rev`/`--delta` 필수·lock 안 재계산·principal 유도·int cwd만·`spec approve` item digest 결속, 로더 생성 revision 의사 엣지 pin·소비 입력 기준 staleness·우선순위·`max_revisions` ack형·no_change 거부, D-R5 = linked cwd rc 2 + hook 재bind 거부 + `status` 고아 보고(세 번째 사전 차단 규칙 없음), `--reject` 5단계, C-mid 턴 경계 삽입·적응 사전등록. #375는 v1잔류 그대로. 사용자 확인 잠정: D-R3(`max_revisions: 3`·`max_revision_acks: 2`)·D-R13 예산·D-R14(artifact를 int 브랜치에 커밋) | 해결(1a 2 PR)·1b 조건부·3·5 |

---

## 19. 테스트 전략 (I10)

| 층 | 내용 |
|---|---|
| 단위 | `next()` 순수성·결정성(property, 100 replay), validator 거부 사례, ledger hash chain, token fencing |
| 장애 주입 | 14.1 행렬 각 행을 fixture로. 제어기 kill at seq N, worker kill, 디스크 full(tmpfs quota), git lock 점유 |
| 동시성 | N=16·32 task worktree 동시 생성·커밋·merge, leader digest 불변, hook p95 |
| 설치 | install 트랜잭션 fixture(중단 세대·재개·활성 run 거부·managed worktree rc 0/2·v1 거부·실행 자산 불일치 중단)·`install-smoke`(tarball → `install.sh` → install → `status` rc 0 → 위반 0)·1b `v1-roundtrip`·npm wrapper fail-closed |
| guard 언어 | pytest black-box(CLI·파일·종료 코드; 구현 언어와 독립, §23 정정). Rust unit·proptest는 보조이며 원장 대응 guard로 기록하지 않는다. INV-2 property는 `af next --ledger --policy` 100회 subprocess |
| harness smoke | L1 arm prepare/drive/score 1회, `-p`에서 SessionStart hook 동작 확인 |
| host 시나리오(수동, R11) | C-mid(`evals/midrun/`, §17): `claude -p --max-turns N`으로 턴을 끊고 ledger 조건 뒤 `--resume`로 후속 발화 삽입(턴 경계만), ledger·git·transcript·behavioral oracle의 기계 판정(LLM judge 없음), drive = 스크립트 사용자(anchor 기반 긍정, `harness` principal), 스크립트 agent로 판정기 자체 검증, `AF_JOB_BUDGET_USD`·수동 트리거 |
| 회귀 | 18절 guard 전부 + 원장 선택 절차(verification-policy) |

---

## 20. 롤아웃

| 단계 | 산출물 | 종료 조건 |
|---|---|---|
| 0 | v1 버그 3건(`agent-flow#469` 수동 remove ignored, `#470` fsmonitor/hooksPath, `#471` OMP 매핑). comment-checker 옵션 4(`#472`)는 **원장 #39 계약 변경**이므로 0단계에서 빼고 #409 종료 후 | 기존 테스트 통과 |
| 1a | **수직 경로(packaging r1 K12)**: Rust workspace scaffold + pytest black-box harness + CI(`rust`·`build-linux-x64`·pytest 3.11/3.12/3.13·`landlock`·`install-smoke`) + Release(tarball·`SHA256SUMS`·`install.sh`, linux-x64-musl 1타깃) + `install` 핵심(대상 판정·lease·durable active 판정·journal·바이너리 사본 `<common>/agent-flow/kit/`·symlink·kit.json schema 2·receipt 비교·Claude 등록·entry 링크·exclude·gitconfig·toolchain/provider pin·`--ci`) + origin relay·복구 동사 + hook 5종(guard 2·bind·tripwire·spool) + hook integrity(P17 포함) + profiles 내장 카탈로그·#300 거부·`test_paths`(architecture-lint 없음, P15) + skills 최소(entry + `core-stage1` 참조) + compositions 내장 + ledger + `continue/status/verify-done` + reserve-then-spawn + spool + INV 1–6 + cost ledger(§16.2 생명주기) + **integration ws 생성·v1 형식 claim**(중앙 루트 #6·#153·#161, 상태 루트 P5·legacy 열거, fail-closed 조회 #126, 원자적 manifest #323, machine config copy #142, `--reuse-existing-worktree` #116; r2 G17) + **worker = bound int ws 단일 세션**(int 브랜치 worker-writable, OS 강제 없음 — `enforcement: none` 명시 모드, D15 잠정) + `start` 1회 pin(profile·보안 digest·거부 조건, §7.1) + 제어기 git env·보안 digest 축(§7.2) + `evidence.verify`(대상 sha provisioning·unavailable·bracket)·`evidence.test_first`·`execution: ci` 로컬 실행(§9) + **`multi_review` launcher 계약 + Landlock reviewer/verify profile 2종**(D2 A′) + 3축 leader drift·`status`/`continue` 경계(§6·§7.2) + profile 계열 YAML 거부(G15) + **그래프 해석기 최소 범위**(§10: 내장 `core-stage1@1`만 로드, 핸들러 dispatch·key당 단일 엣지·collector round·fuel·`@blocked`, 레코드 `node.entered`·`edge.taken`·`node.adopted`, `bundle.pinned.graph`, 입력 결속, phase 투영, `start --composition` 필수(`default = null`), 내장 그래프 validator는 kit CI 자체 검사). 제품에서는 v1 runner와 병행(프로젝트 단위, 새 clone cohort) + **R11 진행 중 run 대화 입력(midrun r1 D-R21)**: 수직 경로 9 PR(`scaffold → ledger-core → install-min → boundary-hooks → profile-yaml → start-ws → verify-evidence → review-landlock → cost-graph`)에 seed(ledger-core: 레코드 스키마·대화 레코드 fixture INV 재생; install-min: `UserPromptSubmit` 부재 guard·entry skill 규칙; boundary-hooks: recorder 비면제·`--worktree`/`--run-dir` 분류·int cwd·D-R5 고아 보고·`continue` 뒤에만 additionalContext; start-ws: `.agent-flow/spec.md` pin·`run.aborted{authorized_by}`; verify-evidence: `write_scope_violation`; cost-graph: 로더 revision 의사 엣지·V04/V07/V14·`plan.rejected{stale_spec_rev\|no_change}`·fuel 110) + 뒤따르는 2 PR **`feat/1-midrun-recorder`**(`spec.observed`·`wait(spec_delta_pending)`·`done_unmet{spec_delta_unconfirmed}`·`spec confirm`/`spec approve`·`status.detail`·CI principal·삭제 criterion)·**`feat/1-midrun-revision`**(`stale`·`revision` 엣지·우선순위·`max_revisions` ack형·attempt 회전·adoption 무효/receipt 유지 + C-mid 골격 `evals/midrun/`) — 1a 종료 조건은 수직 경로로 충족되고 R11 2 PR은 그 뒤 | INV 테스트, §18 `1a` guard 이관(r2·§10 guard 목록 포함), **Linux x86_64: `install.sh` 설치본에서 Landlock backend로 done 도달(fixture reviewer)** / backend 없음: `blocked(review_unavailable)` exit 2가 결정적. 실 provider done은 수동 smoke(§16.1). 2단계 측정은 1a 종료 뒤 시작 가능 |
| 1b | 1a가 쓰지 않는 1단계 표면: Codex·OMP 등록 + OMP extension 생성((i) 생성 실행 자산 digest) + hook 3종(comment-checker·stop-gate·session-render) + prune·backups 복구·`--force-managed`·`--migrate-root-context` + `uninstall`(`--purge-state`, "v1 재설치 가능" 종료 조건) + v1 등록 잔재 감지·`--remove-v1-registrations` + stale 경고·`doctor` + npm wrapper `agent-flow-kit@2` + 플랫폼 패키지(lifecycle script 0) + linux-arm64·darwin-arm64(미서명) 빌드 + `af export`(§16.1) + skills `skills.install` 전체 + R11: `session-render`에 pending delta·허용 동작(C-mid S14 strata), **`prompt-context`(UserPromptSubmit, Claude만; C-mid H2 통과 시에만 — 출력은 `guidance_eligible` 세션·`next_command` 제외, 채택 시 #162 guard를 provenance hook 부재로 좁히고 PR 본문 `#162 — 변경`)**, `--reuse-existing-worktree` 미확정 delta 배너, C-mid Stage A 측정(`-p` hook·`--max-turns` smoke 뒤) | §18 `1b` guard 이관, `install-smoke-npm`·`v1-roundtrip` smoke, 3 host 등록 integrity 동형(#295) |
| 2 | L1-min·L1-crit arm 사전등록·측정 | S/거짓 완료/비용 vs V |
| 3 | task ws(`base_oid`)·`refs/heads/af/<run>/<task>/`·int 브랜치 제어기 전용·sandbox ref 허용 집합·**worker Landlock profile**·제어기 소유 gitdir 거부(G22)·worker launcher·`run-tasks`·병렬·v2 정리 계약 + 그래프 `fan_out`·`integrate`(retry class)·task scope·`task-core@1`·`core-v2@1`(candidate). D3(강제 모드 status 축)·G12·G16 재결정 + R11: `cancel --task\|--all`(비면제)·`policy.revision.running: cancel\|drain`·부분 무효화(`def_digest`에 criterion 내용 digest)·사용자 세션의 delta 작성 위치(D-R6 재결정)·C-mid Codex strata·S10/S18(3) | N=16 동시성, hook p95 |
| 4 | L2 harness 확장 + arm(`core-v2@1` treatment digest 사전등록) | 측정 |
| 5 | composition registry·schema·validator(V01–V20)·`exec` + exec profile·subgraph·params·`when`(§10.9)·`custom`·`composition` CLI·YAML 호환 로더(fallback 없음), `enabled.json`·`eval_status.json` + R11: `continue --reject <token>`(`approval` kind와 함께)·V21(revision target 유일·지배)·C-mid S06/S07 strata | #409 결과로 enabled 결정(`default`는 판정 전 `null`) |
| 6 | D-G14 결정 → PR run(`ci_watch`·`approval{merge}`·`ci_fix`) → `default`·`full-feature` 재작성 → YAML·marker·runner cursor 제거 migration | 168 gate·parity 이관 완료 후 |

### 20.1 저장소·브랜치 정책
- v2는 **별도 저장소 `chonamdoo/agentFlow`(private)** 에서 개발한다. v1(`agent-flow`)은 #409 실험이 끝날 때까지 변경하지 않는다(0단계 버그 4건만 v1에 PR).
- v2 저장소는 처음부터 v1 코드를 복사하지 않는다. 재사용 모듈(`host_write_boundary`, `worktree_isolation`, `worktrees` cleanup, `multi_review` launcher, hook 3종)은 **계약 테스트를 먼저 옮기고** 통과하는 범위만 가져온다. 회귀 원장 §18의 guard가 그 계약 테스트다.
- L1/L2 arm 코드(`evals/arm_compare.py` 확장)는 v1 experiment branch에 붙여야 한다. 시점은 웹 체인 B·C·S\* 2단계 7칸이 끝난 뒤, 남은 칸은 `--kit <commit>`으로 고정한 뒤.
- 브랜치: `main`(보호), `feat/<stage>-<slug>`, PR 필수, CI(INV property test + guard) 통과 필수.

---

## 21. 미해결·미검증
- `-p` 모드에서 SessionStart/PreCompact hook 실행 여부, 중첩 `claude -p` 권한, Bash 최대 timeout.
- Linux Landlock: v1 #443은 merged이나 기준 커밋 밖(코드 복사 금지라 재작성). 개발 컨테이너 실측 ABI 7·`unshare -r/-rm` 가능(r2). 미검증: GitHub `ubuntu-24.04` runner의 ABI(kernel 6.8 → ABI 4 `[추정]`), write_scope를 glob 단위로 표현 가능한지(allow-list라 디렉터리 단위; 3단계), uv provisioning이 verify profile 안에서 `UV_PYTHON_DOWNLOADS=never`로 충분한지(`UV_PYTHON_INSTALL_DIR` `[추정]`).
- Codex headless hook 실행, #15538(resume 새 thread) 재발 여부.
- hook index 경로의 실제 지연(N=32).
- 비용: L1 ≈ V+α `[추정]`, L2 N=3 $8–12 `[추정]`.
- packaging r1 `[추정]`: 제품 바이너리 크기 3–8MB(hook stub 실측: musl static stripped 505KB), macOS 최소 버전·ad-hoc 서명의 MDM 수용·공증 비용(P4), darwin `fexecve` 부재의 relay TOCTOU 창, `aarch64` 교차 빌드 도구, GitHub artifact attestation 번들 형식, npm 이름 `agent-flow-kit`·플랫폼 패키지 가용성, Landlock ABI ≥ 2 하한, `yaml-rust2`/`saphyr`의 #300 위치 진단(개발 PR `feat/1-profile-yaml`에서 fixture로 확정), 1a Rust 구현 속도(첫 PR들에서 실측·기록).
- 2단계 누락의 원인(v1 신규/v0 회귀/명세 밖) — 설계가 아니라 측정이 답한다.
- R11(midrun r1 §13): `claude -p`의 UserPromptSubmit 실행·payload(`session_id`·`transcript_path`·`prompt`), `--max-turns`+`--resume` 호환·같은 세션 동시 resume(미정의), Bash 환경의 세션 id env 부재(argv `--host-session-id`만), `turn_ref` 획득 경로(1단계 null), v1 hook 재bind 거부의 v2 재현(1a boundary-hooks fixture에서 확정), PreCompact 결정적 트리거(없으면 S14 `inconclusive`), C-mid 비용·검정력·anchor 휴리스틱 정밀도, `write_scope: **` 빈도, `wait` 체류의 사용자 체감 — 전부 `[추정]`/측정.
- §10 그래프: exec profile의 네트워크 차단(Landlock + `unshare -n`, seatbelt `(deny network*)`)이 (iii) 프로젝트 도구 provisioning과 양립하는지 `[추정]`(5단계 capability probe); `fuel_bound` 공식의 타이트함(property test); 5단계 `when` 술어의 실제 요구 사례(§10.9); D-G14 PR lifecycle 경계(사용자 확인).
- moru-core: 테스트 315개·watchdog·VibeGuard·Spill은 실행하지 않음. 실행한 것은 `/tmp` 안의 순수 함수 호출(validate_tests 위조 입력, registry 정규화, `local_context_kind`, `agent_experience_eval.py`)뿐. VibeGuard 판정기 내부(LLM 여부)는 저장소 밖이라 미확인.

---

## 22. 외부 참고: taehwandev/moru-core 평가 (ce3dd56c, 2026-10-27)

에픽 §4와 같은 잣대(참고할 점 / 확인해야 할 한계)로 4개 독립 리뷰(Opus 5.5 ×2, GPT-6.1-sol ×2; runtime·knowledge 슬라이스)를 돌렸다. README 수치(−94% 등)는 저장소 안 데이터로 재현되지 않아 근거로 쓰지 않는다. 코드 인용은 리뷰 원문(`/tmp/af468/moru_*.md`) 참조.

| moru-core 기능 | 참고할 점 | 확인해야 할 한계 | v2 반영 | 판정 |
|---|---|---|---|---|
| 2단계 claim(reserve → lock 밖 drift 캡처 → generation CAS commit) | 결정-append 사이 race를 막는 구조. owner는 (pid,start_token) | checkpoint CAS ≠ worker attempt token; scheduler `transition_task`에 expected attempt 없음 | §5 `append(expected_prev_hash)`, §4.2 | **차용(구조)** |
| drift 신호 분류(head/project_worktree/rules_worktree/required_docs/pending mutation/unmeasured) | `unmeasured`를 "변경 없음"과 구분 | 같은 세션 stopped run은 일부 drift 허용 | §4.2·§7.2 drift 분류(`continue` 관측) | **차용** |
| packet 저장 primitive(`O_NOFOLLOW` dir fd, `O_EXCL` tmp, file+dir fsync, 0600) | 권한·symlink·내구성 처리 | registry·ledger는 fsync 없음; 위치가 checkout 안 | §5 | **차용(primitive)**, 위치 불채택 |
| 관측형 verify(선기록 FAIL, 실행 0건 실패, 전후 입력 불변) | 자기 신고를 막는 세 조건 | dir·pattern·timeout을 호출자가 선택, Python unittest만 | §9 `evidence.verify` 조건 1–4 | **차용(조건)** |
| bounded handoff packet(24KiB, 닫힌 스키마, "verification·authority 비상속") | 세션 간 전달 계약 | 내용은 에이전트 prose | §8.3 스키마 | **차용(개념)** |
| review reuse 키(checker digest·rules digest·python 버전·limits) | 캐시 키에 toolchain 포함 | — | §9 verify 캐시 키 | 개념 |
| delegation plan glob overlap fail-closed | write_scope 교차 검사 알고리즘 | 런타임 강제 없음, keyword trigger | §10 validator | 개념 |
| 고정 enum 차단 사유 카운터(내용 없음, 7일/3회 노출, rate limit) | redaction보다 강한 내용-없는 관측, false block 원천 | 머신 단위 집계 | §12 | **차용** |
| 평가 산출물에 엔진·fixture sha256 + `--engine-root` 비교 | 재현성 | synthetic n=13, held-out 없음 | §11 | **차용** |
| vendored 도구 sha256 검증 후 실행(Wikimap) | 공급망 pin | VibeGuard는 반대로 `npx @latest` | §13 | **차용**(Wikimap 방식만) |
| 스킬 카드 anatomy(use_when/skip_when/stop_if/verification/report), 노드 `requires/refines/verified_by` 고아·순환 검사 | 사람이 검토할 절차 계약 | `requires`는 문서 의존이지 evidence 요구가 아님; attach·produces·eval 상태 없음 | §10.4 manifest `skip_when`·`requires_docs` 분리 | 개념 |
| release notes "Not in this release" 절 | 추가했다 제거한 기능 기록 | — | §15 | 개념 |
| project-memory(expiry·applies_when·replaces·retire) | 만료 필수, 출처 blob 고정, "참고일 뿐 권위 아님" 머리말 | 저장 즉시 active, approve는 no-op, actor 없음, 비밀 검사 없음, 키가 경로 해시(#140 위반), closeout에 `memory_decision` 강제 | §0.3 | **불채택**(#316) |
| lesson 승격 `337→10→6` | — | 같은 run의 receipt 하나로 inbox 이동; `accepted` 상태를 쓰는 코드 없음; README 외 근거 없음 | — | **불채택** |
| prose gate validator(`tests` SUCCESS) | — | 실측: `"I did not run anything; tests 0 failures"` 통과 | 원칙 1 | **불채택** |
| Stop gate 1회 차단 + `.finished` mtime 마커 | 편집 후 재무장 | 1회 후 허용, 예외 시 allow, mtime 위조 가능 | §17 L1 (f) | **불채택**(반례) |
| Bash 파싱 publication admission(4,639줄 command-effect 분류기) | — | 회귀 원장 #87·#165가 금지한 write-target 표 | §7.2 | **불채택** |
| scheduler/dispatch(capacity 3, `tasks[-200:]` truncation, timeout·pgid·token 없음) | — | kill -9 후 고아 worker가 계속 씀, 12h 시간 기반 강제 실패, macOS start token `''` | §6·§14 반례 | **불채택** |
| VibeGuard gate(`npx @latest`, `Overall:` 텍스트 파싱, `--allow-vibeguard-review <reason>` 우회) | adapter 분리 개념 | 버전 pin 없음, 에이전트 사유로 통과, 판정기 내부 미공개 | §13 | **불채택** |
| Wikimap 라우팅 | zero-LLM 검색 | moru 안에서도 analysis 경로에만 사용; 검색이 root 아래 `.wikimap/index.db`를 씀(INV-3 위반) | §11 (`evals/skill_routing.py` 유지) | **불채택** |
| 실시간 공유 root(`~/.moru/core`) + repo-local 산문 우선 | portable pointer, 중복 규칙 금지 | 진행 중 run의 규칙이 바뀜; "26 repo 즉시 적용" | §16 | **불채택** |
| capability policy(`network: deny` 등 선언) | 선언 구조 | 측정·강제 없음, 실제 사용 필드 1개; 미지원 `ask`를 allow로 강등 | §8.2 | 반례 |

회귀 위험으로 확인된 것(차용 금지 근거): 사전 차단 3번째 규칙·command-effect 분류기(#87·#165), checkpoint 선행을 복구 명령 조건으로(#89), 경로 해시 identity(#140), checkout 내부 상태·`trust_level` override(#27·#152), hook 예외 시 allow(#100·#180), `--force` remove·`discard_ignored`(§7.5).

---

## 23. 설계 v2 적대적 리뷰 1라운드 반영 기록 (agentFlow#1)

리뷰 4건(Opus 5.5 ×2, GPT-6.1-sol ×2; state·workspace 슬라이스), 원장·guard 인덱스를 입력으로. 원문 `docs/reviews/design-v2-*.md`.

### 반영(설계 변경)
| 지적 | 원장/근거 | 변경 § |
|---|---|---|
| `reconcile`은 lifecycle 면제 밖이라 drift 상태에서 막히고, 면제에 넣으면 #165 위반 → 교착 | #87·#89·#165 | §4.1·§6: 관측은 `status`(읽기 전용), 기록+전진은 `continue`. `reconcile` 동사 삭제 |
| `af`가 별도 바이너리면 lifecycle 인식·own-abort·harness 접두어 전부 깨짐 | #372, `arm_compare.py:2617,278` | §6: `af` = 설치 launcher alias |
| task ws에서 abort하면 형제·integration까지 종료(특권 확대) | #371 | §6: run abort는 leader/integration에서만, task ws는 attempt cancel |
| token이 결정적이라 spawn 전 append 순서에서 fencing 깨짐 | 리뷰 D1 ×4 | §4.2·§8.1: `attempt.reserved{nonce}` CAS 후 spawn, token에 nonce |
| hook은 sandbox 안이라 state root에 쓸 수 없고, bearer token은 agent가 읽어 `exit_code=0` 위조 가능 | #102·#326·#181, 리뷰 D2·D4 | §6·§9: `record` 삭제, worktree spool(untrusted), `evidence.command`는 gate 입력 아님 |
| 활성 run 판정 단일 원천: int만 claim, task는 unbound | #65·#86·#152, `select_checkout` | §7.1: 채택. `connect→bound` 삭제 |
| `plan_worktree`는 base를 profile로 고정 → int HEAD base 인자 없음; 충돌 시 재base는 #142 위반 | #159·#142 | §7.1·§7.4: `base_oid` 인자 신설, 충돌은 gen+1 새 ws |
| sandbox ref 허용 "own branch+objects"로는 `git add`부터 실패; Landlock은 디렉터리 단위 | `providers/subprocess.py:966-1001`, 리뷰 D5 | §7.2: worktree gitdir + `refs/heads/af/<run>/<task>/` 디렉터리 |
| lock (a) create/remove/integrate 통합은 #140 퇴행; "한 flock" 서술 오류 | #140 | §7.3: 기존 구조 유지, 새 lock은 ledger만 |
| v1 cleanup 트랜잭션은 checkout당 run 1개·leader HEAD 증명 전제 → task ws 영구 잔류 | #91·#126·#129·#140·#211·#293 | §7.5: v2 정리 계약 신설(int 브랜치 OID 증명) |
| hooksPath/fsmonitor는 뮤테이션 쪽도 필요(제어기가 worker 코드 실행) | 리뷰 D3·L12 | §7.2·§9: 뮤테이션에도 적용, verify는 sandbox 안에서 |
| 활성 run 중 install 허용은 hook·launcher가 bundle 밖이라 INV-2 깨짐 | #216·#226·#368 | §15: 차단 복원 |
| bundle 불일치를 drift로 계속 진행 | #224·#265 | §4.2: `blocked(bundle_invalid)`, 새 승인 금지 |
| kit digest를 drift 대상에 넣으면 업그레이드마다 전 run blocked; 상위 schema 1건으로 영구 blocked | 리뷰 D11 | §5·§13: run 시작 schema 고정, kit digest 제외 |
| review cap 도달이 done 통과로 뒤집힘; 2+ approve 삭제 | #178·#25·#28·#30 | §4.1·§9: cap=차단, approve 필수 |
| SPEC verifier 종류(`test:`/`symbol:`/`manual`) 소실 | #118·#134 | §9: `evidence.spec` 신설 |
| 초기 SPEC에 사람 승인 요구는 #162 위반; `actor.kind` 자기 신고 | #162·#370 | §4.1·§13: baseline 무승인, `authorized_by`/`recorded_by` 분리 |
| `status_json` 키가 v1과 다름(`run.status`, `worktree`), 줄 머리·selector 누락 | #291·#290·#216 | §5: v1 emitter 바이트 호환 |
| Stop hook은 `EVAL-STATUS`를 못 바꿈; L1 (c)(d)(e)(f) 무의미/불가; ledger 미사용 | `arm_compare.py:2066`, 리뷰 D6·D13 | §17: L1-min·L1-crit로 재정의 |
| "YAML 1:1 변환" 불가(phase 24·routes 11) | 리뷰 D8 | §10.7(v2.1 §10.2): 철회, B/C/D는 v1 |
| `maintainer/`는 비배포라 validator가 eval_status를 못 읽음; `compositions/` digest root 밖 | #230·#317·#339, 리뷰 D12 | §10.6(v2.1 §10.3)·§11: 배포 자산으로 이동, "코드 변경 없음" 철회 |
| SessionStart render가 reviewer 세션에 author 산출물 주입 | #232·#344 | §8.3: token 없으면 빈 출력 |
| Stop hook 시간 상한과 verify 재실행 충돌 | #228 | §9: verify는 `continue`에서 |
| 상태 기계 간선 누락(blocked 진입/abort/conflict), plan_rev 상한, null 비용 | 리뷰 D3·D4 | §4.1·§14.2 |
| `~/.agent-flow` 하드코딩, HOME 판정 없음 | #27·#315 | §5·§16 |
| "API 키 비전달" 주장 틀림 | 리뷰 D10 | §13: 철회 |
| comment-checker 옵션 4는 버그가 아니라 #39 계약 변경 | #39 | §20: 0단계에서 제외 |
| N>1·enforcement 없음에서 탐지도 없음 | #197·#91 | §7.2: 기본 거부 |
| `--no-approval`로 agent가 SPEC 건너뜀 | 리뷰 D10 | §6·§16: CI principal만 |
| host_connection 카드를 gate로 재사용하면 #295 위반 | #295 | §8.2: 별도 probe |

### 명시적 기각(이유)
- "reconcile 항상 통과" — 복구 동사를 늘리지 않는다. `continue`로 흡수.
- 호출 단위 `tree_hash_before/after` — 병렬 도구 호출에서 교차. 턴 단위로.
- 활성 run 중 install 완화 — hook/launcher가 bundle 밖.
- `eval_status`를 `maintainer/`에 — 설치본이 못 읽음.
- L1 (e)(f) Stop hook 구현 — harness 파서가 최종 메시지를 읽음.
- `evidence.command`를 gate에 — 위조 가능.

### 남은 것(2라운드 또는 구현에서 확정)
- ~~§18 커버리지~~ → 전수 대응표 `docs/regression-ledger/v2-mapping.md`로 완료(§18). 남은 설계 공백은 §18.2. 원문: 원장 고유 항목 275 중 인용 ~40. installer(35)·gates(26)·skills-prompt(19)·review-independence(10)·workflow-pin(3)·evidence-recording(4)·hooks-host 미인용 13건·cleanup-archive(#110·#211)·#39·#228·#293·#314·#315를 1단계 구현 전에 항목별 대응표로 확장(agentFlow#2 선행 조건).
- guard가 white-box(`W._cleanup_lease`, `_LIFECYCLE_COMMANDS` 직접 참조)라 v1 모듈 구조 없이는 통과 불가 → v2 guard는 행동(black-box)으로 다시 쓴다. "계약 테스트를 먼저 옮긴다"는 "같은 의미의 black-box 테스트를 먼저 쓴다"로 정정.
- 미검증: Claude `-p` Stop/SessionStart hook 동작, Bash timeout, Codex headless hook, seatbelt `.lock` rename. (r2로 해소: Landlock 실측 ABI 7; reflog 없는 ref 갱신·shallow `--is-ancestor`는 `start`가 `logAllRefUpdates=false`·`shallow`를 거부해 전제에서 제거.)

---

## 24. §10 조립형 composition graph 개정 반영 기록 (r1, v2.4)

적대적 리뷰 2건(E = GPT-6.1-sol 13건 + 부기 2건, F = Fable 5.1 critical 1·high 6·medium 11·low 10 + 빠진 결정 5건; 원문 `docs/reviews/composition-graph-r0-*.md`)을 원문 guard·YAML·정본 줄로 재검증해 처분했다(`docs/design/proposals/composition-graph.md` r1 §15). 수용한 설계 변경: `edge.taken` 단일 전이 레코드(E4), fact 3부류·진입 시 입력 결속(E1), 엣지 class `retry`·V07 = 잔여 DAG(E2·E3·F C1·M2), `verify` emits `green·fail·error`·`invalid`는 내부 blocked(F C1·M7), attempt는 retry만·review 내부 counter 삭제(F H6·M5), `approval`·필수 exec는 `done` 지배자·신선도·`done_unmet`(F H1·M3), exec profile(E5·E6), `default = null`·treatment digest·`--allow-candidate` 삭제(E7·E8·F H5·M6·M9), `composition_changed` integrity flag·출처 기록(F H2·M11), blocked = 핸들러 재계산·사유별 해소 표(F H4), approval timeout 없음(F M10), v1 자동 fallback 삭제(E12), 1단계 범위 축소(E13·F M8), `when` 술어 5단계 이연(E10·F M1·L6·§3-1), 내장 그래프 재작성 + 자체 validator 손 검증(제안 §2.6). 기각·부분 기각: E13 "손으로 짠 상태 기계 뒤 교체"(두 번 짓는 비용; 범위 축소는 수용), F H3의 "v1은 명시 route면 key 무관 산입"을 v2 규칙으로 옮기는 것(v2는 forward key 진입 비산입 — v1 fallthrough 대응; 문장·guard 이름 정정은 수용), F M9 "candidate는 harness principal만"(1~4단계 custom 경로 부재; 플래그 삭제는 수용), F H1의 다중집합 등가 형식(지배자 규칙으로 대체). 사용자 확인 필요: D-G14(PR lifecycle 경계, 잠정 별도 PR run). AGENTS.md는 수정하지 않았다(정면 충돌 문구 없음).

---

## 25. 구현 언어·배포 채널·설치 레이아웃 결정 반영 기록 (packaging r1, v2.5)

적대적 리뷰 2건(G = GPT-6.1-sol critical 1·high 14·medium 7 + 결정표, H = Fable 5.1 high 5·medium 12·low 9 + 빠진 결정 7건; 원문 `docs/reviews/packaging-install-r0-*.md`)을 원문 guard·profile·v1 테스트 줄·외부 문서(Claude Code hooks/setup, Codex README)·이 컨테이너 실측(hook 모양 병렬 기동, `current_exe` hardlink, musl static 크기, crate 소스)으로 재검증해 처분했다(`docs/design/proposals/packaging-install.md` r1 §13). 사용자 확정: **P15**(architecture-lint 1단계 제외 — #158·#333 변경), **G25**(PR lifecycle = 별도 PR run). 수용한 설계 변경: Rust 단일 static 바이너리 + pytest black-box guard(K1; L1 기동은 보조 근거로 하향 — hook 병렬 실행 실측), canonical GitHub Release + `install.sh` primary·npm 1b 보조(K2; "host → Node 필수" 철회), 전역 이름 `agent-flow-kit`(K3; v1 `agent-flow`와 충돌 방지, `test_cli.py:4810` 유지), 설치본을 git-private `<common>/agent-flow/kit/`로(K4 P16 잠정) + 작업 트리 symlink, launcher = 바이너리·realpath bare 판정·검증 inode exec·origin 복구 동사(K5), 자기 검증 비진정성 명시·보장 문구 삭제(K6 P3 기각), kit.json schema 2(`artifact_digest`·`host_registrations`·`toolchain.python`·`generation`, K7), install 트랜잭션(journal·durable active 판정·lock 비삭제·실행 자산 규칙, K8), 4등급 (ii) 예외 삭제·python 경로 pin 유지(K9), `af-core` IO 금지를 clippy/deny로(K10), parity 행동 fixture 유지(K11), 1단계 1a/1b 분할 + 에픽 대응(K12), managed worktree rc 0/2(G16), P5 상태 루트 신설 명시·HOME/XDG 판정표·archive 목적지, P12 기각(비git install 거부), P17(registered checkout 등록 integrity 1a), CI 예제 `$RUNNER_TEMP`, hook 명령 shell-quote. 기각·부분 기각: G1의 "신뢰된 외부 진입점"(1단계 D15 아래 같은 uid 검증자는 전부 자기참조 — 정직 서술·P16·3단계로 대체), G14·G15의 "하이브리드 재비교·수직 경로 결과로 Rust 재판정"(사용자 Rust 확정 범위; 1a L7 실측은 기록만), H §5 "darwin 빌드를 1a에"(1b로). 사용자 확인 필요(잠정 기본값 적용): P16(설치본 위치 (B)), P5(상태 루트 기본값 이동), P4(macOS 공증 시점), P14(YAML crate는 개발 PR fixture로 확정). AGENTS.md는 환경 줄과 4등급 줄만 수정했다.

---

## 26. R11 진행 중 run 대화 입력 처리 반영 기록 (midrun r1, v2.6)

적대적 리뷰 2건(I = GPT-6.1-sol 19건 + D-R 판정표, J = Fable 5.1 critical 1·high 5·medium 11·low 7 + 빠진 결정 D-R14–D-R19; 원문 `docs/reviews/midrun-conversation-r0-*.md`)을 원장·v1 guard·hook 원문(`test_design_ledger.py:154-262,420-440`·`test_custom_skill_install.py:2792-2823`·`test_host_protection_matrix.py:259-330`·`test_host_write_boundary.py:238-248,1810-1816,2750-2775`·`test_approval_status.py:70-86`·`bind-host-worktree.py:55-75`·`ledger.md` #162·#370·#178·#224·#216·#291·#327·#328·#65·#86·#375)과 정본 v2.5·packaging r1·composition-graph r1 줄로 재검증해 처분했다(`docs/design/proposals/midrun-conversation.md` r1 §14). 사용자 체감(반영 누락·확인 마찰·영구 대기)을 최우선 기준으로 두었다. 수용한 설계 변경: `spec.observed`를 항상 기록되는 run 수준 상태 fact로(해소 1건, 창 무관 — J C1·H1·I#1의 영구 wait 결함), recorder `--spec-rev`·`--delta` 필수 + lock 안 재계산 + 동시 confirm 둘째 거부(I#2·J M11·L4), `authorized_by.kind` CLI principal 유도(J M1), recorder cwd = bound int ws만·`spec approve` item digest 결속·동시 승인 보존(I#7·#210), 소비 입력 기준 staleness·`plan` 핸들러 소비 규칙·`spec.baselined{cause: revision}`(I#3·J M8), 로더 생성 revision 의사 엣지 pin·V03/V04/V07/V14 확장·fuel 110(I#4·J H4), `max_revisions` 재평가형(ack, `max_revision_acks` 하드캡 — J M4), `def_digest`에 criterion 내용 digest(I#6), D-R5 CLI 거부 철회 → linked cwd rc 2 + hook 재bind 거부 + `status` 고아 보고(J H2), `--reject` 5단계·1a 거절은 작업 지시/복원/abort(J M2·I#8), 1b `prompt-context`는 `guidance_eligible` 세션만·`next_command` 제외(J H5·I#19), `session-render` 1b 정정·PR 배치 D-R21(J M6·M10·I#17), C-mid 턴 경계 삽입 `--max-turns`+`--resume`(J H3·I#9)·허용 결과 집합/behavioral oracle/표시–확정 일치(I#11·J M9)·2단계 적응 사전등록(I#12·J M3)·strata 분리(I#10)·마찰 지표·1항목 delta 흡수(I#14), "그물 4겹" → 기계 탐지 2층 + 유도 2지점(I#13·J M5), #375 동치 주장 철회(I#16), spec artifact 위치 D-R14(J M7), INV-4 host attempt 부기(J L1), `wait` status 표현·items redaction·재사용 ws 배너·guard 개명(J L2–L7). **기각**: 턴 중간 삽입 모드(I#9 일부 — host 기제·사용자 UX에 없음), pending 계산 비용 통제 별도 설계(I#18 일부 — 파일 1개 diff), 비재개 세션에 상태만 주입(I#19 대안 — 출력 0이 #327과 동형), `af spec edit`(J M7 대안 — K3 artifact-diff 모델 파괴), 무관 작업의 현재 run 포함 허용(I#14 일부 — 조용한 포함 0), `max_revisions` 상한 계열(r0 D-R3 — 사용자 결정을 실패로 셈), H2 단일 임계·고정 n(r0 D-R13). **사용자 확인 필요(잠정 기본값 적용)**: D-R3(`max_revisions: 3`·`max_revision_acks: 2`), D-R13 C-mid 예산(Stage A ≈ $250·B ≤ $1,000 `[추정]`), D-R14(spec artifact를 int 브랜치에 커밋 — PR에 포함). AGENTS.md는 INV-4 줄의 괄호 부기만 수정했다.
