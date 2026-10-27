# Agent Flow v2 설계 — 결정론적 제어기 · 격리 작업 공간 · 플러그형 워크플로

작성: 2026-10-27, Fable 5.1. 기준 커밋 b421c977. 선행: #468 적대적 리뷰 2라운드(코멘트 6430990463), #409 중간 결과(2026-10-26 23:05Z, 2026-10-27 01:20Z), taehwandev/moru-core 평가(§22, ce3dd56c), **설계 v2 적대적 리뷰 1라운드(agentFlow#1, `docs/reviews/design-v2-*.md`, 반영 기록 §23)**.
상태: v2.2 설계 초안(v2.1 + §18 원장 전수 대응표·설계 공백 §18.2, 삭제 동사 잔여 참조 정정 §1·§2·§4.3·§14.1). 구현·채택 확정 아님. `[추정]` = 코드·문서에서 도출했으나 실행으로 확인하지 않음.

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

1. **전이는 fact로 계산한다.** `next(ledger, policy) → Decision`은 순수 함수. 입력 중 **harness/profile이 고정한 것**(verify 명령, hidden check, hook 기록)만 gate에 쓰고, **에이전트가 선언한 것**(criteria 문구, plan)은 라우팅에만 쓴다. 리뷰 verdict는 advisory + bounded fix round. (2라운드 T3·T4·D11)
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
- Ext → Control: composition과 manifest는 run 시작 시 digest로 pin. 실행 중 교체 불가.

---

## 3. 개념 모델

| 개념 | 키 | 설명 |
|---|---|---|
| Repository | `repo_id` = git common dir의 registration identity(#140 계약, 유도값 금지) | 상태 루트 `~/.agent-flow/state/<repo_id>/` |
| Run | `run_id` = UUIDv7 | 사용자 요청 하나. composition·bundle digest·integration target을 pin |
| Plan revision | `(run_id, plan_rev)` 단조 증가 | 분해 결과. 변경은 새 rev + downstream 무효화 |
| Task | `(run_id, task_id)` | criteria 부분집합, write_scope, depends_on, verify 명령(profile/case 고정 목록에서 선택) |
| Attempt | `(task_id, attempt)` 단조 증가 | 한 번의 worker 실행. token = HMAC(run secret, task, attempt) |
| Workspace | `ws_id` = linked worktree의 git 등록 경로 + inode(#140) | task당 1개. integration은 run당 1개 |
| Worker session | `(attempt, host, session_id)` | CLI 프로세스. pid + start_time을 ledger에 기록 |
| Evidence | `(attempt, seq)` | command run / verify re-run / review verdict / tree hash |
| Composition | `comp_id@version` digest | core 단계 + modifiers. #409 arm과 1:1 |
| Skill | `name@sha256` | manifest(attach, requires, produces, cost_hint). eval_status는 registry 밖 |

---

## 4. 상태 모델

### 4.1 Run
```mermaid
stateDiagram-v2
  [*] --> created
  created --> spec_pending: start
  spec_pending --> planned: spec.baselined(initial, 승인 불필요 #162) ∧ criteria≥1 ∧ 각 criterion verifier 1개
  planned --> executing: plan.validated(rev)
  executing --> integrating: ∀task evidenced(rev)
  integrating --> executing: integration.conflict → 충돌 task 새 ws(base=int HEAD)
  integrating --> verifying: integration.merged ∧ verify.rerun=0
  verifying --> done: ∀criterion spec-evidence ok ∧ review.approved(2+ 독립) ∧ integrity.ok
  verifying --> planned: unmet ∧ plan_rev < max_plan_revs → plan_rev+1
  verifying --> blocked: review_cap | verify_fail | plan_revs_exhausted
  executing --> blocked: budget | budget_unknown | timeout | unknown_unresolved | schema_ahead | bundle_invalid | io
  spec_pending --> blocked
  planned --> blocked
  integrating --> blocked
  blocked --> resume_to: continue (fact 기록 후 next() 재계산, 진입 전 상태로)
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
- `blocked`는 `resume_to`(진입 전 상태)를 가진다. 출구는 `continue` 하나: 관측 fact(§4.2)를 기록한 뒤 `next()`가 재계산한다. 별도 `reconcile` 동사는 두지 않는다(§6, #87·#89·#165).
- `review_cap`에 닿으면 **차단**이다(#178). cap은 통과 조건이 아니다.
- `done`에는 독립 reviewer 2+의 approve가 필요하다(#25·#28·#30). advisory인 것은 "verdict가 fix round를 연다"는 점이지 "approve 없이 done"이 아니다.

### 4.2 Task
`pending → ready(deps evidenced) → assigned(ws allocated, attempt.reserved) → running(worker.started) → evidenced | failed | unknown`
- **reserve-then-spawn**: `attempt.reserved {task, attempt, nonce}`를 CAS로 append한 **뒤** spawn하고, token = HMAC(run_secret, task, attempt, nonce). 제어기가 spawn 직후 죽어도 재시작은 같은 nonce의 reserved 레코드를 보고 `(pid 미기록)`→unknown으로 처리하지 재spawn하지 않는다(리뷰 D1).
- `unknown`: exit code 미수신. `continue`의 관측 단계가 `(pid, start_time, pgid)` 생존 확인 → 살아 있으면 running 유지, 죽었으면 `failed` 또는 `unknown` 유지. **관측은 `evidenced`를 만들지 않는다**(#100·#103) — evidenced는 커밋 sha에 대한 제어기 verify 재실행(§9)으로만. 시간 경과만으로 살아 있는 소유자를 실패 처리하지 않는다(moru-core 반례, §22). darwin `start_time`은 `proc_pidinfo(PROC_PIDTBSDINFO).pbi_start_tvsec`, Linux는 `/proc/<pid>/stat` 22번 필드. 못 얻으면 capability 미충족으로 기록하고 `unknown` 유지.
- drift 분류(각각 fact): `head`, `task_worktree`(미커밋), `bundle`(composition·skill digest 불일치 → `blocked(bundle_invalid)`, 새 승인 금지 #224), `pending_command`, `unmeasured`(git 응답 불가 → `blocked(drift_unmeasured)`). kit 바이너리 digest는 drift 대상이 아니다(#216로 install 자체를 막는다, §15).
- `failed → ready`는 attempt+1, 상한 `policy.max_attempts`(기본 3). `verifying → planned`는 `policy.max_plan_revs`(기본 2).
- 이전 attempt의 제출은 token(nonce 포함) 불일치로 거부(fencing). 새 attempt 전 이전 pgid 종료 확인.

### 4.3 불변식 (테스트로 고정)
- INV-1 `next()`는 ledger 바이트와 policy만 입력. 시계·env·git 상태를 직접 읽지 않는다. (git 상태는 `af continue`의 관측 단계가 fact로 기록한 뒤 next가 읽는다.)
- INV-2 같은 `(ledger, policy)` → 같은 Decision. property test로 100회 재생.
- INV-3 leader working tree와 refs는 run 수명 동안 바이트 동일(DONE의 단일 ff 제외). 기존 tripwire가 guard.
- INV-4 한 task의 running attempt는 ≤1. 새 attempt 시작 전 이전 token 폐기 + 프로세스 종료 확인.
- INV-5 evidence의 `tree_hash`가 채점/merge 대상 sha와 같지 않으면 매핑에 쓰지 않는다.
- INV-6 ledger는 append-only, 각 레코드에 `prev_hash`. 중간 삭제·수정은 검증 실패.

---

## 5. Ledger

위치: v1의 경로 해석기(`managed_worktree_context`: XDG·common dir 기반, #27·#29·#315)로 얻은 **leader 쪽 runtime root** `<runtime_root>/runs/<run_id>/ledger.jsonl`. `~/.agent-flow/...` 경로를 하드코딩하지 않는다. worker write scope 밖이며 checkout 안이 아니다. harness arm에서는 project 내 `.agent-flow/runs/<run_id>/`로 매핑(chain-next archive 규칙, 2라운드 F8).

레코드:
```json
{"seq":42,"ts":"…","type":"evidence.command","run":"…","task":"t1","attempt":2,
 "actor":{"kind":"worker","session":"…"},"payload":{…},"schema":1,"prev_hash":"…","hash":"…"}
```
- 타입 집합(v1): `run.created|spec.baselined|spec.delta_confirmed|plan.proposed|plan.validated|plan.rejected|task.ready|ws.allocated|ws.released|attempt.reserved|worker.started|worker.turn_started|worker.turn_ended|worker.exited|evidence.command(untrusted)|evidence.verify|evidence.spec|evidence.review|evidence.tree|evidence.integrity|task.evidenced|task.failed|task.unknown|integration.merged|integration.conflict|run.blocked|run.done|run.aborted|handoff.written|policy.pinned|policy.override|bundle.pinned|cost.call|approval.*`. run 시작 시 `schema`를 `run.created`에 고정하고 그 run은 그 schema로만 기록한다(다운그레이드 후 재개 가능, 리뷰 D11).
- 쓰기: 단일 writer(제어기 프로세스)가 run별 `flock`(기존 `_cross_process_lock` 규약, PID 회수 금지 #124·`worktree_isolation.py:146-149`) 아래에서 append. API는 `append(record, expected_prev_hash)` — 긴 git 관측은 lock 밖에서 하고 commit 시점에 `expected_prev_hash`가 현재 tail과 같을 때만 쓴다(CAS). 실패는 Decision 재계산. 저장 primitive: `O_NOFOLLOW` 디렉터리 fd + `O_EXCL` 임시 파일 + file·dir fsync + 0600(기존 runner journal `runner.py:1403` 규약 확장). projection·index·derived events도 같은 primitive.
- 읽기: 누구나. host가 소비하는 `status_json`은 **v1 emitter 바이트 호환**이다(`workflow_status.py` 키: `status, run, task, current_phase, reason, detail, required_artifact, report, next_command, approval_command`; stdout 줄 머리 `status_json:`과 `next_command:`; `next_command`에 `--worktree` selector 포함 — #291·#290·#216, binding은 여기서만 생긴다). token은 `approval_command = next_command + ' --approve <token>'`에만 나오고, token은 `(run, step attempt, 표시 artifact digest)`에 결속되어 artifact가 바뀌면 거부된다. `run.status`·`worktree` 같은 새 키를 만들지 않는다.
- 스키마 버전: 레코드별 `schema`. 상위 버전 레코드를 만나면 `next()`는 `blocked(reason=schema_ahead)`를 반환하고 복구 명령은 통과. (binding `_BINDING_VERSION`과 같은 원칙) **손상·미지원 스키마를 빈 상태(`runs: []`)로 정규화하는 코드 경로는 금지**(guard `test_ledger_corruption_never_reads_as_empty`; moru-core 반례 §22).
- 압축: 없음. run 종료 시 archive(`.tar.zst` + digest). 기존 cleanup journal·archive digest 봉인(`worktrees.py:811-944`) 재사용.
- 보존: 기본 90일, profile `retention.runs_days`. transcript는 별도 `retention.transcripts_days`(기본 30). 삭제는 `af gc`만, 활성 run·미보관 evidence는 제외.

---

## 6. 제어기 (`af`)

`af`는 **설치 launcher `agent-flow`의 alias**(같은 실행 파일, argv[0] 인식 집합에 추가)다 — 별도 바이너리면 lifecycle 인식(`host_write_boundary.py:2536-2539`)·own-abort(`:818`)·harness 승인 접두어(`arm_compare.py:2617`)·자기 승인 정규식(`:278`)이 전부 깨진다(#372). 이하 `af` = `agent-flow`.

| 명령 | 입력 | 효과 | 경계 분류 |
|---|---|---|---|
| `start --composition <id>` | 과제 텍스트 | run 생성, integration ws 생성, bundle·composition pin | lifecycle(기존 동사) |
| `status` | — | projection 출력 **+ 읽기 전용 관측**(pid 생존, drift) — 쓰기 없음 | lifecycle |
| `continue [--approve <token>]` | — | 관측 fact 기록 → `next()` → 다음 step 렌더 / 승인 처리 / blocked 복귀. **복구 동사는 이것 하나** | lifecycle |
| `run` | — | v1 동사 유지(호환) | lifecycle |
| `abort` | — | **leader 또는 integration ws에서만** run 종료 + 전 worker 종료 + ws 보존. task ws에서 부르면 해당 attempt cancel로 한정(#371 특권 비확대) | 복구(`_is_bound_own_abort` 유지) |
| `plan submit <json>` | plan 후보 | validator → `plan.validated`/`rejected` | 일반(bound 세션 자기 run만) |
| `run-tasks [--max-parallel N] [--until-idle]` | — | ready task에 ws 할당 + attempt.reserved + spawn, **foreground 감독**, 수집 | 일반 |
| `verify-done` | — | criteria↔evidence 매핑 계산, 빠진 목록 | 일반 |
| `render --task <id>` | attempt token | `render(ledger, task)` 출력. **token 없으면 빈 출력**(reviewer 세션 주입 방지 #232) | 일반 |
| `next` | — | `continue`의 계산 부분만(dry-run, 쓰기 없음) | 일반 |
| `fsck` / `metrics` / `cost` / `export` | — | 진단·집계·아티팩트. 쓰기 없음 | 일반 |
| `gc` | — | 보존 정책 적용 | 관리(leader에서만) |
| `supervise` | — | `continue`+`run-tasks` 루프(선택, systemd/launchd) | 관리 |

- **`record` 동사는 없다.** hook은 state root에 쓸 수 없다(provider sandbox 기본 거부, `providers/subprocess.py:956-964`). hook은 worktree scratch의 **spool**(`<ws>/.agent-flow-scratch/commands.jsonl`)에 append하고 항상 exit 0. 제어기가 collect 때 spool을 읽어 `evidence.command(source=hook, trust=untrusted)`로 옮긴다. 이 레코드는 **라우팅·진단 전용**이며 gate 입력이 아니다(#102·#326·#181). gate는 §9의 제어기 관측 evidence만.
- **daemon 없음이 기본.** `run-tasks`는 호출 프로세스가 살아 있는 동안만 감독한다. harness에서는 turn 안에 끝나야 하고(상한을 Bash timeout보다 작게), 제품에서는 사용자가 긴 명령을 띄우거나 CI job이 띄운다. `supervise`가 죽으면 다음 `continue`가 잇는다.
- worker spawn: `attempt.reserved` 후 `start_new_session=True`, `(pid, start_time, pgid)`를 `worker.started`로 기록. 종료 확인은 `(pid, start_time)` 일치로만. timeout 시 pgid SIGTERM → 5s → SIGKILL → `task.unknown`. `continue`의 관측이 token 폐기된 고아를 발견하면 **종료**한다.
- 새 명령(`plan submit`, `run-tasks`, `verify-done`, `render`, `next`, `fsck`, `metrics`, `cost`, `export`, `gc`, `supervise`)은 `_LIFECYCLE_COMMANDS`에 **넣지 않는다**(`test_lifecycle_exemption_stays_narrow`). bound 세션은 자기 run에서만. checkout을 지정할 수 있는 옵션(`--run <id>` 포함)은 `test_cli_options_that_could_name_a_checkout_are_classified`에 분류하고 linked worktree 안에서는 거부(`cli._foreign_checkout_target`).
- CLI 인자(`--max-parallel`, `--budget`, `--no-approval`)와 pin된 policy가 다르면 `policy.override` fact를 남기고 **pin이 이긴다**. `--no-approval`은 TTY·host env가 없는 CI principal에서만 허용(리뷰 D10).

---

## 7. Workspace plane

### 7.1 배치
- leader: 사용자 checkout(common dir의 main worktree). run 수명 동안 쓰기 0(INV-3). `start`는 **leader에서만** 허용한다. linked·adopted cwd에서 `start`하면 rc 2 — 단, #116의 명시적 재사용(`--reuse-existing-worktree`)은 유지해 그 checkout을 integration ws로 쓴다(세 번째 checkout을 만들지 않음). dirty leader는 `--allow-dirty` 명시 시에만.
- integration worktree: run 시작 시 생성, 경로는 v1 `plan_worktree`의 중앙 루트(`managed_worktree_context`, 하드코딩 없음, #6·#153), 이름 `int-<run_id>`. base = profile 선언 base의 **불변 OID** `integration_base_oid`(#159, 없는 base 거부). **v1 형식 active claim(`.agent-flow/runs/*/active` + meta `checkout_identity`)을 가진 유일한 checkout** → v1 host 경계·install 차단·adopt 거부·harness `select_checkout`이 그대로 이 run을 "활성 run 1개"로 본다(리뷰 L1 채택안). PR 소스 브랜치.
- task worktree: 이름 `t-<run_id>-<task_id>-<gen>`, base = `base_oid`(생성 시 integration HEAD를 **pin**, 이후 int가 움직여도 불변 #142·#159). v1 `worktree create`에 `base_oid` 인자를 **신설**해야 한다(현행은 profile base 고정, `worktrees.py:180-197` — "그대로 재사용" 아님). 중앙 루트·채택 기록(#152)·machine config carry(#142)·local skill copy(#362)·원자적 manifest(#323)·`info/exclude`는 재사용. **task ws는 run-state claim을 갖지 않는다** — worker 세션은 의도적으로 **unbound**이며, unbound 규칙(등록된 checkout 전체 보호, `host_write_boundary.py:1061-1078`)이 적용된다. 충돌로 재작업할 때는 같은 ws를 재base하지 않고 `gen+1`의 새 ws를 만든다(옛 ws 보존).
- 외부 checkout(Orca 등)은 `adopt` 후에만(#152). 활성 run 중 adopt 거부.
- `run.created`에 `integration_base_oid`, `target_ref`(profile `pr.target_branch`)를 pin. task마다 `base_oid`를 `ws.allocated`에 기록.

### 7.2 쓰기 경계
- 기존 두 규칙 유지(`host_write_boundary`): 보호 경로 리터럴 + 파괴 명령 도달. 명령별 write target 표를 만들지 않는다(AGENTS.md). hook 판정기 예외는 v1처럼 exit 0(#203 데드락 방지) — "fail-closed"는 제어기 층의 성질이지 hook 층이 아니다.
- write_scope 강제는 **OS sandbox에서만**: macOS seatbelt(현행 `providers/subprocess.py`), Linux Landlock(v1 #443, 기준 커밋에 없음). 둘 다 없으면 탐지뿐이며 그 탐지도 **leader만**(tripwire; unbound·sibling은 사후 탐지 없음 `worktree-tripwire.py:65-71`). 따라서 **N>1이고 enforcement가 없으면 기본 거부**(`policy.require_write_enforcement`의 기본값은 N>1일 때 true).
- provider sandbox의 git metadata 허용 집합(backend별로 실현 가능한 형태로): worker worktree 전용 gitdir(`index`, `HEAD`, `logs/HEAD`, `ORIG_HEAD`) + `objects/` + **task 전용 ref 디렉터리** `refs/heads/af/<run>/<task>/`와 그 `logs/` — 디렉터리 단위 권한이라 Landlock에서도 표현 가능(리뷰 D5). `packed-refs`·다른 refs·`config`·`hooks/` 쓰기 금지. reftable·`extensions.worktreeConfig` 저장소는 감지해서 run 거부. stash·tag·notes는 worker에서 실패하는 것이 의도. merge·branch -D·update-ref는 제어기가 integration ws에서만.
- git 호출 env: **관측·뮤테이션 모두** `-c core.fsmonitor=false -c core.hooksPath=/dev/null`(worker 코드가 hook으로 제어기 컨텍스트에서 실행되는 경로 차단, 리뷰 D3). 관측에는 추가로 `GIT_OPTIONAL_LOCKS=0`·C locale(#122·#123); 뮤테이션에는 `GIT_OPTIONAL_LOCKS=0`을 붙이지 않는다. 관측 재시도는 lock 경합만, 스냅샷 단위(#112 유지). leader snapshot에 `refs/`·`config` digest 추가.

### 7.3 수십 개 병렬에서의 확장성
| 병목 | 현행 | 설계 |
|---|---|---|
| 생성 `worktree-create.lock`(repo) + 정리는 checkout별 inode-bound lease(#140) | 이미 분리돼 있음(설계 초안의 "한 flock" 서술은 오류) | **그대로 둔다.** 새로 추가하는 lock은 run ledger 하나(`exclusive_file_lease`, inode 결속)뿐. create/remove/integrate를 하나의 repo lock으로 묶는 안은 #140 퇴행이라 기각 |
| PreToolUse마다 checkout survey O(active runs) (`host_write_boundary.py:629-640`, 3 run에서 10.7–11.6s 실측 주석) | 매번 `git worktree list` + run 디렉터리 스캔 | 활성 run은 integration ws 1개뿐이므로 survey 비용은 N에 비례하지 않는다(task ws는 claim 없음). 등록 집합은 항상 git 등록부에서 읽는다(index 캐시는 권한 정본이 아님 — 두면 `ledger watermark`로 stale 판정, 불일치 시 survey). 목표 N=32에서 p95 < 2s, 3단계에서 측정 |
| git object 경합 | 동일 objects dir | 허용. git은 object write가 원자적. `gc.auto=0`을 worker env로 고정해 worker가 gc를 돌리지 않게 |
| 포트·DB·캐시 | 없음 | task manifest에 `resources: {ports: n}` 선언 → 제어기가 run 범위 포트 풀에서 할당해 env로 전달. 공유 DB는 profile에서 task별 schema prefix 규칙 선언(선언 없으면 병렬 금지) |
| 디스크 | 없음 | `policy.max_parallel`(기본 8), `policy.min_free_disk_gb`. 초과 시 ready task 대기 |
| hook 지연 예산 | 8s 제한 | index 경로로 N=32에서 <1s `[추정]`. M4에서 N=2/4/8/16/32 측정 |

### 7.4 통합
- 모든 task evidenced → 제어기가 integration worktree에서 `depends_on` 위상 순서로 `git merge --no-ff`(worker 브랜치 `refs/heads/af/<run>/<task>/head`). 충돌 시 `integration.conflict` fact + 충돌 task를 `ready`로 되돌리고 **새 ws(gen+1, base=int HEAD)** 에서 attempt+1(worker의 merge는 금지이므로 재작업은 제어기가 base를 바꾼 새 공간에서). 자동 해결 없음.
- merge 후 통합 verify(profile `gates`) 재실행 → `evidence.verify(tree_hash=int HEAD)`.
- DONE 후: 제품은 integration 브랜치를 PR 소스로 push(기존 push-watch). leader ff는 사용자 선택(`policy.leader_ff: never|on_done`). CI/harness는 never.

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
- worker 종료 시 제어기가 `handoff.written`을 기록. 스키마(상한 16KiB, unknown field 거부): `objective`, `non_goals[]`, `decisions[] {text, status: accepted|rejected|superseded}`, `remaining_criteria[]`, `blockers[]`, `evidence_refs[] {type, sha256}`(≤8), `uncommitted_diff_digest`. 프롬프트 원문·비밀정보·transcript 경로는 금지. **검증 결과·권한·gate 위치는 handoff에서 상속하지 않는다** — 다음 attempt는 `render`가 ledger의 fact에서 다시 계산한다. chain(다음 과제)에는 자동 승계하지 않고 이전 spec만 read-only 첨부(2라운드 F8).

---

## 9. Evidence plane

- `evidence.command(trust=untrusted)`: hook이 worktree spool에 기록하고 제어기가 collect 때 옮긴다(§6). 필드 `argv, cwd, exit_code|null, started, ended, attempt`. **gate 입력이 아니다**(#102·#326·#181). 용도: 라우팅("verify를 아예 안 돌렸다" 탐지), 진단, 비용 귀속. 현행 `.agent-flow/commands-run.jsonl`은 호환용. tree hash는 호출 단위가 아니라 **턴 단위**(`worker.turn_started/ended`)로 제어기가 계산해 귀속. host native subagent(Claude `agent_id`)의 쓰기는 부모 attempt에 귀속하되 `actor.agent_id`를 남긴다.
- `evidence.verify`(gate): **제어기가** 커밋된 sha를 임시 clean checkout(`git worktree add --detach`)에 꺼내 profile/case 고정 verify 명령을 **worker와 같은 sandbox profile 안에서** 재실행(worker가 쓴 테스트·스크립트가 제어기 권한으로 실행되지 않게, 리뷰 D3). 에이전트가 고른 명령은 gate가 아니다. 조건: (1) 실행 전 `evidence.verify(result=incomplete)` 선기록, (2) 실행 테스트 수 0은 실패, (3) 실행 전후 tree hash 동일, (4) timeout·receipt 부재는 실패. 실행 시점은 Stop hook이 아니라 **`continue`**(Stop hook 시간 상한 #228과 충돌하므로 Stop hook은 ledger fact만 읽는다). 캐시 키 `(sha, argv, toolchain digest, env allowlist digest, profile digest)`, integration verify는 캐시 없음.
- `evidence.spec`(gate, #118·#134): criterion마다 verifier **정확히 1개**. `kind=test` → 재실행 결과의 JUnit/TAP에서 **같은 이름의 테스트**가 통과했을 때만; `kind=symbol` → `base_oid..HEAD` diff에서 변경 파일의 추가 줄에 symbol·value가 있을 때만; `kind=manual` → 해당 SPEC revision에 대한 `approval.spec_item` 레코드(`authorized_by=human(chat)`, `recorded_by=agent`)가 있을 때만. `spec-items: none`은 비어 있지 않은 task에서 거부. **초기 SPEC은 별도 승인 없이 baseline**(#162), 이후 delta만 채팅 확인 → agent가 recorder 호출(`spec.delta_confirmed`). 사람이 터미널을 치게 하지 않는다.
- `evidence.tree`: evidenced 판정 시 `git status --porcelain` 빈 상태 + HEAD sha(**commit sha**; INV-5의 비교 대상). 미커밋 변경은 evidenced 불가.
- `evidence.review`: 리뷰어 subprocess(현행 `multi_review` 격리, `--safe-mode`/`--ephemeral` 유지). **done에는 독립 reviewer 2+의 approve 필요**(#25·#28·#30). request-changes는 fix round를 열고, `policy.review_rounds_max`(기본 3) 도달 시 `blocked(review_cap)`(#178). 판정 불능은 round 소비 없이 재시도 1회 → `blocked(review_unavailable)`. per-angle artifact·provenance·원문 argv 금지는 v1 `review_evidence` 스키마 유지(#180·#206·#232).
- integrity: 테스트 파일 삭제·skip 추가·assert 약화는 `base_oid..HEAD` diff 규칙으로 `evidence.integrity(flags)`. `policy.integrity: block|warn`. test task가 아닌 task의 test 경로 쓰기는 write_scope로 금지.
- 완료 의미: `done`은 "등록된 계약 통과"다. 외부 oracle(#409 hidden check) 통과를 보장한다고 쓰지 않는다. harness에서 `EVAL-STATUS`는 모델 최종 메시지에서 파싱되므로 Stop hook이 바꿀 수 없다(리뷰 D6) — §17 참조.

---

## 10. 워크플로 = Composition

### 10.1 스키마
```yaml
id: verify-ledger
version: 3
core: [SPEC, PLAN, EXECUTE, INTEGRATE, VERIFY]   # 고정. 생략 불가
modifiers:
  - skill: tdd@<sha>
    attach: EXECUTE.before_write
    requires: [task.verify]
    produces: [evidence.test_first]
  - skill: review-security@<sha>
    attach: VERIFY
    produces: [evidence.review]
policy:
  max_parallel: 8
  max_attempts: 3
  review_rounds_max: 3
  approvals: {SPEC: human|harness|none}
  leader_ff: never
  require_write_enforcement: false
  integrity: warn
```
- validator: requires/produces 그래프 충족, attach 지점 존재, 스킬 digest가 registry에 있고 `eval_status ∈ {default, optional}`(candidate 거부), policy 범위. 추가: manifest `skip_when[]`(배제 조건, 라우팅 전용), `requires_docs[]`(문서 의존 — 실행 `requires`와 별개 필드), 의존 그래프의 고아·순환·확장 상한 도달을 **명시적 오류**로 보고(조용히 충족된 것으로 취급 금지). **modifier gate와 profile 라우팅은 별개**: v1의 profile·계획 경로 기반 필수 skill 라우팅(#109·#95·#362·#135·#227·#273, local skill은 배치만으로 활성)은 그대로 두고, validator는 modifier로 *붙이는* 스킬만 본다.
- run 시작 시 composition 전체(스킬 본문 포함)를 bundle로 복사해 digest pin(`bundle.pinned`). 실행 중 kit 업데이트는 다음 run부터.

### 10.2 #409 arm ↔ composition
| arm | composition | 비고 |
|---|---|---|
| A | (없음) | kit 미설치 |
| V | Stop gate만(composition 없음, kit 미설치) | v2 코어가 아니다. L1의 기준선 |
| VK | V + skills exposed | |
| L1-min / L1-crit | §17 | 이 설계의 첫 arm. **ledger 불필요** |
| S\* | 축소 full-feature | v1 runner |
| B/C/D | v1 YAML·v1 runner **그대로** | "1:1 변환" 철회 — full-feature는 phase 24·routes 11·pause 3·pr-watch 루프라 core 5로 표현 불가(리뷰 D8). #409 종료 전까지 v1 고정 |
| R | 라우터가 위 중 선택 | R 메뉴·sha 불변. 새 composition은 R2로 별도 사전등록 |

### 10.3 "이긴 것만 붙이기" (R8)
- registry `src/agent_flow/compositions/<id>/<version>.yaml` + `enabled.json`(`default`, `optional[]`) + `eval_status.json` — **셋 다 배포 자산이며 `KIT_SOURCE_DIGEST_ROOTS`에 포함**. `maintainer/`는 배포되지 않아 설치본 validator가 읽을 수 없다(리뷰 D12). `af start`는 kit.json 기록 digest와 대조해 변조를 거부.
- #409 판정이 나오면 `enabled.json`·`eval_status.json`을 바꾸는 **kit 릴리스**로 전환한다(설치본마다 stale 경고 → 재설치). "코드 변경 없음"은 철회.
- YAML→composition 호환 로더는 #409 종료 후 제거(migration 항목).

---

## 11. 스킬 확장 (R6)

- 추가: `skills/<name>/SKILL.md` + `manifest.yaml`(attach 후보, requires, produces, cost_hint, host 제약). 설치기가 digest에 포함(기존 `skills/` digest root 유지).
- `eval_status`는 `src/agent_flow/compositions/eval_status.json`(배포 자산, §10.3). 측정 원자료·판정 근거는 `maintainer/improvement-history/`(비배포). 값: `candidate → measured → default | optional | retired | inconclusive`.
- 평가 경로(유형별): 리뷰 각도 → `tools/skill-noop`(n≥12), 라우팅 어휘 → `evals/skill_routing.py`, 절차 modifier → #409 arm(사전등록 n·margin, `inconclusive` 허용). 비용 규칙 #429, 퇴역 #418. 모든 평가 산출물에 엔진·fixture·corpus sha256을 기록하고 `--engine-root`식 구버전 엔진 비교 모드를 둔다. **수리 검증(allowlist 명령 exit 0)·자기 선언·운영상 `applied`는 `measured`가 아니다.**
- 실행 중 스킬 승격/퇴역은 진행 중 run에 영향 없음(bundle pin).

---

## 12. 관측성·이벤트 로깅 (I6)

- ledger 자체가 이벤트 소스. 별도 `events.jsonl`은 ledger의 파생이며 external exporter 입력(OTel 호환: `trace_id=run_id`, span = task/attempt/command).
- 지표(run 종료 시 projection에 기록, `af metrics --since`로 집계): 총 비용(모든 worker·reviewer·router 호출 합, 미수집은 `null`로 표시—0 아님), 비용 귀속률(`cost_bound_attempts/attempts`), wall time, 성공까지 시간, attempt 수, review round, false complete(외부 oracle 있을 때만), false block(차단 사유별 발생 수·7일 재발), hook p95 지연, worktree 수 최대치, 디스크. 비용·turn 귀속 창은 `worker.started`~`worker.exited`로 한정하고 세션 단위로 흡수하지 않는다.
- 로그 수준: `audit`(승인·abort·bundle pin — 삭제 불가), `event`, `debug`. 이벤트의 `reason`·`kind`는 고정 enum만 허용(자유 문자열 금지 — 기록 자체에 내용이 없어 redaction보다 강함). 비밀정보 redaction은 env allowlist 기반(§13) + 정규식 마스킹(토큰 패턴). transcript는 host가 소유하며 경로만 기록. derived events는 append-only이며 개수 truncation rewrite 금지. 관측·학습 기록 실패는 Decision을 바꾸지 않는다(INV-1 보강 테스트).
- 감사(I3): `approval.*` 레코드에 `actor.kind ∈ {human, harness, agent}` + 식별자. agent 자기 승인은 validator가 거부(#409 P4).

---

## 13. 보안·권한 (I4·I8)

- 기본 거부: worker env는 profile `worker_env_allowlist`만 전달(현행 `sanitized_worker_env` 확장). 자격증명 파일 경로는 read-only mount(sandbox 있을 때).
- hook integrity: 기존 MANAGED 목록·kit.json 기록 비교 유지(#100). 새 hook(spool PostToolUse, SessionStart render)은 Python/JS 두 목록·placement·digest·parity 동시 갱신. **hook·launcher는 bundle이 아니라 leader 설치본에서 실행**되므로(`guard-host-worktree.sh:12-21`) 활성 run 중 install 차단(§15)이 이들을 고정한다.
- 공급망: `bundle.pinned`에는 composition·skill·profile digest만 넣는다(kit 바이너리 digest는 §15의 install 차단이 담당 — drift 대상에 넣으면 업그레이드마다 전 run이 blocked, 리뷰 D11). gate·hook 경로의 모든 외부·vendored 실행 파일은 sha256 pin + 실행 전 검증. `npx …@latest`·env 지정 경로·PATH 탐색 binary는 gate 경로에서 금지(guard `test_no_unpinned_executable_in_gate_path`). run secret(token HMAC 키)은 runtime root에 0600, worker sandbox 읽기 금지. token은 attempt당 하나(spool에 여러 번 쓰는 건 허용 — "단일 사용" 문구 철회).
- API 키: **worker에 전달된다**(CLI가 필요). v1 `claude_usage` wrapper는 usage 기록용이지 키 broker가 아니다(리뷰 D10). 키 broker는 별도 과제이며 이 설계는 "키 비전달"을 주장하지 않는다. env allowlist로 *다른* 비밀의 전파만 막는다.
- 네트워크: worker sandbox가 지원하면 `policy.network: inherit|deny`. 미지원 시 capability 미충족으로 기록.
- 권한 모델: `authorized_by`(사람의 채팅 확인 / harness / CI principal)와 `recorded_by`(agent가 부른 recorder)를 분리해 `approval.*`에 둘 다 기록. 에이전트의 **독자** 승인(채팅 확인 없는 `spec confirm`, `manual` verifier로의 전환)은 거부하되, 채팅 확인 뒤 agent가 recorder를 호출하는 v1 흐름(#162·#370)은 유지. `actor.kind`는 자기 신고이므로 감사 근거는 `authorized_by`의 출처(세션 transcript 위치·harness approval id)다.

---

## 14. 신뢰성 (I5·I7)

### 14.1 장애 행렬
| 장애 | 관측 | 복구 |
|---|---|---|
| 제어기 프로세스 사망(ledger append 전) | 마지막 레코드 hash 일치 | 다음 `af next`가 같은 Decision 재계산(INV-2) |
| 제어기 사망(append 후, 외부 효과 전) | 레코드 있음, 효과 없음 | 효과는 멱등(`ws.allocated` 뒤 worktree 부재 → 재생성; `worker.started` 뒤 pid 부재 → attempt+1) |
| worker 사망 | `(pid,start_time)` 불일치 | `task.unknown` → `continue` 관측 → HEAD/diff 대조 |
| worker 생존 + timeout | pgid 살아 있음 | SIGTERM→SIGKILL, token 폐기, attempt+1. 이전 token의 record 거부 |
| 호스트 재부팅 | 모든 pid 부재 | `af continue`의 관측이 전부 unknown 처리 후 재배정 |
| 디스크 가득 | append 실패 | fail-closed: `blocked(io)`. 복구 명령 통과 |
| git lock 경합 | `index.lock` | 관측은 `GIT_OPTIONAL_LOCKS=0`; 뮤테이션은 bounded retry(#112 규칙: lock 경합만) |
| ledger 손상 | hash chain 불일치 | `blocked(ledger_corrupt)`, 복구 명령 통과, `af fsck`가 마지막 유효 지점 보고. 자동 truncate 없음 |
| 다른 run의 상태 손상 | index 파싱 실패 | 해당 run만 격리, 나머지는 전수 survey fallback(2라운드 F11) |

### 14.2 상한
budget(USD, per run), wall time, attempts, review rounds, parallel, disk, hook latency. 초과 시 `blocked(<reason>)` — 추측 완료 금지. CI 모드는 승인 없음 + blocked면 비정상 종료 코드.

---

## 15. 업그레이드·migration (I1)

- 진행 중 run은 `bundle.pinned` digest의 bundle 사본으로 끝까지 돈다. `af` 바이너리는 ledger `schema` 하위 호환 유지(N-1).
- **install은 활성 run이 있으면 차단**(현행 `installation.py:71-82` 유지, #216·#226·#368). hook·launcher·`af` 런타임은 bundle에 들어가지 않고 설치본에서 실행되므로 이 차단이 INV-2의 전제다. 완화 안은 철회. binding `_BINDING_VERSION` 상승은 메이저 릴리스에서만.
- YAML 워크플로 → composition: 호환 로더로 시작, #409 종료 후 YAML·`phase_workflow.py`·marker gate 제거를 별도 PR. 168 unit gate·parity 검사를 composition 기준으로 이관한 뒤에만.
- 롤백: bundle 사본이 있으므로 kit 다운그레이드 후에도 run 재개 가능. ledger schema 상위 레코드는 `blocked(schema_ahead)`.

---

## 16. 다중 repo·사용자·CI (I2)

- 상태 루트는 v1 경로 해석기(XDG·`AGENT_FLOW_STATE_ROOT`·HOME 판정 #315)를 그대로 쓴다. 공유 규칙은 repo별 install(digest pin)로만 전파 — 실시간 공유 root(`~/.moru/core`식)는 금지(원칙 6, I1). run은 단일 repo로 제한, 다른 repo 쓰기는 `blocked(cross_repo_scope)`.
- CI: `agent-flow start --composition X --no-approval --budget … && agent-flow run-tasks --until-idle && agent-flow verify-done`; 종료 코드 0=done, 2=blocked, 1=error. `--no-approval`은 CI principal(TTY 없음·host env 없음)에서만. CI checkout 전제: `fetch-depth: 0`(shallow에서는 `--is-ancestor` 증명 실패)·브랜치 checkout(detached는 #116으로 거부).
- 모노레포: write_scope는 경로 기반이라 그대로. 패키지별 verify 명령은 profile.

### 16.1 클라우드 개발·실행 환경
- 개발·CI는 Linux 컨테이너(Python 3.12, git ≥2.45, `unshare` 가능 → #409 sandbox와 동일 조건). write_scope 강제는 Landlock(#443)을 1순위 backend로 구현한다. macOS seatbelt는 로컬 개발용 2순위.
- 클라우드에는 사용자 leader가 없다. CI checkout이 leader 역할(읽기 전용)이고 integration worktree가 산출물. run 종료 시 `af export --run <id>`가 ledger·evidence·cost·integration diff를 아티팩트로 올린다. transcript는 기본 제외(`--include-transcripts`로만).
- 자격증명은 env allowlist(§13)로만 주입. API 키는 worker에 전달하지 않고 controller가 launcher로 감싼다(현행 `claude_usage.py` 패턴).
- 비용 상한은 run 단위(`--budget`)와 job 단위(CI 변수 `AF_JOB_BUDGET_USD`) 둘 다. 어느 쪽이든 초과하면 `blocked(budget)`로 종료 코드 2.
- 하네스 smoke(`L1 arm prepare/drive/score 1회`)를 CI job으로 두되 모델 호출이 있으므로 수동 트리거 + 결과 아티팩트 커밋 금지(evals 결과는 release-gates 규약처럼 별도 PR).

### 16.2 비용 측정 (모든 단계에 내장)
- 모든 CLI 호출(controller·worker·reviewer·router)은 usage wrapper를 통과하고 `cost.call` 레코드를 남긴다: `{kind, model, effort, input_tokens, cached_input, output_tokens, usd|null, attempt, started, ended}`. USD는 pin된 가격표(`pricing.json`, digest pin)로 계산하고 미가격 모델은 `null`.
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
- **L2 = ledger + 분해·병렬·별도 공간**: ledger·token·integration ws가 처음 쓰이는 arm. harness 확장(worker 회계 `kind:"worker"`, run HOME transcript를 pins·integrity·오염 입력에, integration ws = `runner_worktrees` 1개, turn 내 `run-tasks --until-idle` 상한 < Bash timeout, claude worker만, 승인은 v1 `status_json.approval_command`로 `drive`가 처리). `runner_worktrees`·`select_checkout`은 공유 채점 코드이므로 정의 변경은 사전등록 개정 항목. L1-min·L1-crit 결과 뒤에만.
- 설계와 별도 측정: 2단계 누락 분류, criteria recall 감사, 세션 kill 장애 주입 sub-arm, 하위 모델 축.

---

## 18. 회귀 원장 대조 (R10)

회귀 원장(`references/v1@b421c977/regression-ledger/ledger.md`) 고유 항목 **275건 전부**의 대응표는 [`docs/regression-ledger/v2-mapping.md`](../regression-ledger/v2-mapping.md)(기계 판독본 `v2-mapping.jsonl`)다. 처분 집계: 유지 239 · 변경 5 · v1잔류 17 · 비해당 12 · superseded 2. 유지·변경의 첫 단계: 1단계 194 · 3단계 10 · 5단계 36 · 6단계 4. 교차 리뷰(GPT-6.1-sol, `docs/reviews/v2-mapping-gpt61-sol.md`) 13건 반영. 각 단계 PR은 그 단계 행의 black-box guard를 먼저 RED로 추가한다(§23 정정: v1 guard는 white-box라 같은 의미의 행동 테스트로 다시 쓴다).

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
| #195 | command tool 이름 alternation 유지 | spool PostToolUse hook matcher 동일 규칙(Python/JS parity) |
| #118, #291 | SPEC verifier 종류별 증거, approval token은 `approval_command`에만 | `approval.*` 레코드 + `status_json` 키 호환 |
| #371, #372 | own-abort 특권, launcher = bare | `af abort` 동일 판정 함수 |

추가 guard(신규): INV-1~6 property test, `test_new_commands_are_not_lifecycle_exempt`, `test_leader_is_byte_identical_across_parallel_run`(N=16), `test_stale_attempt_token_is_rejected`, `test_continue_never_guesses_exit_code`, `test_manual_remove_uses_cleanup_clean_check`, `test_observation_git_disables_fsmonitor_and_hooks`, `test_owner_liveness_detects_pid_reuse_on_darwin`, `test_ledger_corruption_never_reads_as_empty`, `test_no_unpinned_executable_in_gate_path`, `test_memory_like_state_dirs_have_single_writer`(tripwire 제외 디렉터리에 worker 쓰기 경로 없음), `test_verify_zero_tests_is_failure`, `test_stop_gate_cap_records_blocked_without_eval_status`.


### 18.2 대응표가 찾은 설계 공백·충돌 (대응표 `⚠` 25건 + 교차 리뷰)

해당 단계 구현 PR 전에 이 절을 고쳐 닫는다. "1단계 차단"은 agentFlow#2·#3·#4 착수 전에 결정이 필요한 것.

| # | 공백·충돌 | 원장 | 처분 방향(제안, 미확정) | 차단 |
|---|---|---|---|---|
| G1 | §4.3·§14.1·§18이 v2.1에서 삭제된 `reconcile`·`record` 동사를 참조 | #87·#88·#195·#222 | **이번 개정에서 동사 참조 정정**(`continue` 관측·spool hook). AGENTS.md 면제 목록의 `reconcile`도 같은 정정 대상. Codex bridge 결속은 G16으로 분리 | 문구 해결 |
| G2 | INV-3 "leader 바이트 동일"(AGENTS.md 불변식)이 사용자 leader pull(같은 브랜치 전진)·편집 허용, status 축 재기준선, profile `tracked-only` 좁힘과 충돌 | #89·#165·#169·#170 | **사용자 결정 필요**: (a) INV-3 유지 → 사용자 leader 변경 시 run blocked(#165 퇴행), (b) INV-3를 "v2 무쓰기 + #165 귀속 판정"으로 약화 → AGENTS.md·§4.3·guard 동시 개정. 현 규칙 안에서 해결 불가 | 1단계 |
| G3 | hook spool이 gate가 아니므로(§9) RED/test-first·implement-fix의 "관측된 실패 실행" 증거 원천이 없음; CI 유예 처리 없음 | #102·#255·#326·#378 | RED도 제어기 재실행으로 관측. 인정 조건: 정상 종료(signal·timeout·실행 실패는 RED 아님), 실제 exit≠0, 같은 테스트 식별자, 실행 전 baseline, run/task/attempt 결속 — 각각 거부 guard. CI 유예는 behavior-preserving·구체 regression test·필수 CI check일 때 **로컬 실행만** 유예, 필요한 CI 증거 없으면 done 불가 | 1단계 |
| G4 | gate 경로 미pin 실행 금지(§13)가 프로젝트 테스트 도구 선택(`uv.lock`→`.venv`→PATH)과 충돌 | #286·#377 | 금지 대상은 **kit가 가져오는 실행 파일**(hook·판정기·vendored)로 한정. 프로젝트 테스트 도구는 profile 선언 + run 시작 시 resolved 경로·digest를 `policy.pinned`에 기록하고 run 중 변경은 drift | 1단계 |
| G5 | 실행 불가 필수 gate의 `unavailable` 사유가 없어 attempt·fix round를 소비 | #378·#382 | `blocked(gate_unavailable)` 추가, attempt 비소비 | 1단계 |
| G6 | done이 독립 reviewer 2+ approve를 요구(§4.1)하는데 1단계 산출물에 reviewer launcher·`evidence.review`가 없음 | #30 | 1단계 범위에 `multi_review` launcher 계약 이관 추가, 또는 1단계 done을 `verifying`에서 멈추는 것으로 명시 | 1단계 |
| G7 | blocked 안내 `next_command`가 쓰기 동사 `continue`인지 읽기 전용 `status`인지 미기술 | #80 | drift·blocked 안내는 `status`(읽기 전용), 전진은 사용자가 `continue` | 1단계 |
| G8 | profile 선택 규칙(env 우선·auto·unknown fallback·malformed 진단)이 `start` 시점에 미기술 | #236 | v1 선택 규칙을 `start`에서 1회 적용 후 `bundle.pinned`; 이후 env 재해석 없음(INV-1) | 1단계 |
| G9 | `af` alias 설치 방식과 launcher digest·MANAGED 목록 포함 미기술 | #368 | `af`를 launcher 예약어·MANAGED 목록·digest에 같이 넣고 parity 테스트 | 1단계 |
| G10 | 런타임 Python 하한(`>=3.11`)·3.11 CI job 미기술 | #329 | §16.1에 런타임 하한 3.11, 개발 3.12 병기 | 1단계 |
| G11 | 리뷰 diff 기준이 §9에 없음(v1은 후보 merge-base) | #208 | `base_oid..HEAD`(task)·`integration_base_oid..int HEAD`(run) | 1단계 |
| G12 | task worker가 unbound라 N=1·sandbox 없음에서 경계가 host cwd 기준 | #86 | N=1 무강제도 `require_write_enforcement`의 명시 opt-out 없이는 거부, 또는 tripwire 범위 명시 | 3단계 |
| G13 | 수동 `worktree remove --allow-unmerged` 존폐 | #362 | 유지(사용자 명시 force, archive 먼저) — §7.5에 명시 | 3단계 |
| G14 | `leader_ff: on_done`이 PR CI·피드백·관측 중 HEAD 불변 증명 없이 leader 갱신 | #225 | `on_done`은 #225 pre-merge 증명 통과 후에만, 기본 `never` 유지 | 3단계 |
| G15 | profile 계열 YAML(설치·배포·capability·`.local.yaml`·tripwire 선언)은 v1 거부 규칙 유지(1단계); composition·skill manifest로 확장하는 거부 규칙 미기술 | #300 | profile 계열은 1단계 guard, composition·manifest는 §10 validator에 추가(파일·줄·키 오류) | 1·5단계 |
| G16 | Codex `run-command` bridge(§8.2 필수)는 v1에서 checkout·active run에 결속된 session 인증을 요구하는데 task worker는 unbound(§7.1) | #326 | bridge를 attempt token 기반 인증 + spool 귀속으로 재정의하거나, 진단용 비인증 관측으로 바꾸는 계약 변경을 명시. session 인증을 묵시 제거 금지 | 3단계 |
| G17 | §20 표는 integration ws를 3단계에 두지만 1단계 산출물(v1 claim을 integration ws에)·§6 `start`가 이미 integration ws를 만든다 | #6·#126·#142·#153·#161·#323 | integration ws 생성은 1단계로, task ws·병렬·정리 확장만 3단계로 §20 정정 | 1단계 |
| G18 | `leader_ff: on_done`·push-watch 재사용 범위가 미기술이라 pre-merge 관측의 읽기 전용·ACK 존중·새 댓글 재차단 계약이 따라오는지 불명 | #225·#243 | 재사용 범위를 §7.4에 명시하고 #243 guard를 3단계에 | 3단계 |

---

## 19. 테스트 전략 (I10)

| 층 | 내용 |
|---|---|
| 단위 | `next()` 순수성·결정성(property, 100 replay), validator 거부 사례, ledger hash chain, token fencing |
| 장애 주입 | 14.1 행렬 각 행을 fixture로. 제어기 kill at seq N, worker kill, 디스크 full(tmpfs quota), git lock 점유 |
| 동시성 | N=16·32 task worktree 동시 생성·커밋·merge, leader digest 불변, hook p95 |
| 설치 | 기존 fixture(clean/local/pending) + 새 hook 2개 parity |
| harness smoke | L1 arm prepare/drive/score 1회, `-p`에서 SessionStart hook 동작 확인 |
| 회귀 | 18절 guard 전부 + 원장 선택 절차(verification-policy) |

---

## 20. 롤아웃

| 단계 | 산출물 | 종료 조건 |
|---|---|---|
| 0 | v1 버그 3건(`agent-flow#469` 수동 remove ignored, `#470` fsmonitor/hooksPath, `#471` OMP 매핑). comment-checker 옵션 4(`#472`)는 **원장 #39 계약 변경**이므로 0단계에서 빼고 #409 종료 후 | 기존 테스트 통과 |
| 1 | ledger + `continue/status/verify-done` + reserve-then-spawn + spool + INV 1–6 + cost ledger. 제품에서는 v1 runner와 병행하되 **v2 run은 v1 형식 claim을 integration ws에 둔다**(v1 경계·install 차단이 그대로 봄) | INV 테스트, guard 이관 |
| 2 | L1-min·L1-crit arm 사전등록·측정 | S/거짓 완료/비용 vs V |
| 3 | integration ws·task ws(`base_oid`)·sandbox ref 허용 집합·worker launcher·`run-tasks`·v2 정리 계약 | N=16 동시성, hook p95 |
| 4 | L2 harness 확장 + arm | 측정 |
| 5 | composition registry + YAML 호환 로더, `enabled.json` | #409 결과로 enabled 결정 |
| 6 | YAML·marker·runner cursor 제거 migration | 168 gate·parity 이관 완료 후 |

### 20.1 저장소·브랜치 정책
- v2는 **별도 저장소 `chonamdoo/agentFlow`(private)** 에서 개발한다. v1(`agent-flow`)은 #409 실험이 끝날 때까지 변경하지 않는다(0단계 버그 4건만 v1에 PR).
- v2 저장소는 처음부터 v1 코드를 복사하지 않는다. 재사용 모듈(`host_write_boundary`, `worktree_isolation`, `worktrees` cleanup, `multi_review` launcher, hook 3종)은 **계약 테스트를 먼저 옮기고** 통과하는 범위만 가져온다. 회귀 원장 §18의 guard가 그 계약 테스트다.
- L1/L2 arm 코드(`evals/arm_compare.py` 확장)는 v1 experiment branch에 붙여야 한다. 시점은 웹 체인 B·C·S\* 2단계 7칸이 끝난 뒤, 남은 칸은 `--kit <commit>`으로 고정한 뒤.
- 브랜치: `main`(보호), `feat/<stage>-<slug>`, PR 필수, CI(INV property test + guard) 통과 필수.

---

## 21. 미해결·미검증
- `-p` 모드에서 SessionStart/PreCompact hook 실행 여부, 중첩 `claude -p` 권한, Bash 최대 timeout.
- Linux Landlock(#443) backend가 실험 브랜치에 있는지, write_scope를 glob 단위로 표현 가능한지.
- Codex headless hook 실행, #15538(resume 새 thread) 재발 여부.
- hook index 경로의 실제 지연(N=32).
- 비용: L1 ≈ V+α `[추정]`, L2 N=3 $8–12 `[추정]`.
- 2단계 누락의 원인(v1 신규/v0 회귀/명세 밖) — 설계가 아니라 측정이 답한다.
- moru-core: 테스트 315개·watchdog·VibeGuard·Spill은 실행하지 않음. 실행한 것은 `/tmp` 안의 순수 함수 호출(validate_tests 위조 입력, registry 정규화, `local_context_kind`, `agent_experience_eval.py`)뿐. VibeGuard 판정기 내부(LLM 여부)는 저장소 밖이라 미확인.

---

## 22. 외부 참고: taehwandev/moru-core 평가 (ce3dd56c, 2026-10-27)

에픽 §4와 같은 잣대(참고할 점 / 확인해야 할 한계)로 4개 독립 리뷰(Opus 5.5 ×2, GPT-6.1-sol ×2; runtime·knowledge 슬라이스)를 돌렸다. README 수치(−94% 등)는 저장소 안 데이터로 재현되지 않아 근거로 쓰지 않는다. 코드 인용은 리뷰 원문(`/tmp/af468/moru_*.md`) 참조.

| moru-core 기능 | 참고할 점 | 확인해야 할 한계 | v2 반영 | 판정 |
|---|---|---|---|---|
| 2단계 claim(reserve → lock 밖 drift 캡처 → generation CAS commit) | 결정-append 사이 race를 막는 구조. owner는 (pid,start_token) | checkpoint CAS ≠ worker attempt token; scheduler `transition_task`에 expected attempt 없음 | §5 `append(expected_prev_hash)`, §4.2 | **차용(구조)** |
| drift 신호 분류(head/project_worktree/rules_worktree/required_docs/pending mutation/unmeasured) | `unmeasured`를 "변경 없음"과 구분 | 같은 세션 stopped run은 일부 drift 허용 | §4.2 reconcile 분류표 | **차용** |
| packet 저장 primitive(`O_NOFOLLOW` dir fd, `O_EXCL` tmp, file+dir fsync, 0600) | 권한·symlink·내구성 처리 | registry·ledger는 fsync 없음; 위치가 checkout 안 | §5 | **차용(primitive)**, 위치 불채택 |
| 관측형 verify(선기록 FAIL, 실행 0건 실패, 전후 입력 불변) | 자기 신고를 막는 세 조건 | dir·pattern·timeout을 호출자가 선택, Python unittest만 | §9 `evidence.verify` 조건 1–4 | **차용(조건)** |
| bounded handoff packet(24KiB, 닫힌 스키마, "verification·authority 비상속") | 세션 간 전달 계약 | 내용은 에이전트 prose | §8.3 스키마 | **차용(개념)** |
| review reuse 키(checker digest·rules digest·python 버전·limits) | 캐시 키에 toolchain 포함 | — | §9 verify 캐시 키 | 개념 |
| delegation plan glob overlap fail-closed | write_scope 교차 검사 알고리즘 | 런타임 강제 없음, keyword trigger | §10 validator | 개념 |
| 고정 enum 차단 사유 카운터(내용 없음, 7일/3회 노출, rate limit) | redaction보다 강한 내용-없는 관측, false block 원천 | 머신 단위 집계 | §12 | **차용** |
| 평가 산출물에 엔진·fixture sha256 + `--engine-root` 비교 | 재현성 | synthetic n=13, held-out 없음 | §11 | **차용** |
| vendored 도구 sha256 검증 후 실행(Wikimap) | 공급망 pin | VibeGuard는 반대로 `npx @latest` | §13 | **차용**(Wikimap 방식만) |
| 스킬 카드 anatomy(use_when/skip_when/stop_if/verification/report), 노드 `requires/refines/verified_by` 고아·순환 검사 | 사람이 검토할 절차 계약 | `requires`는 문서 의존이지 evidence 요구가 아님; attach·produces·eval 상태 없음 | §10.1 `skip_when`·`requires_docs` 분리 | 개념 |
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
| "YAML 1:1 변환" 불가(phase 24·routes 11) | 리뷰 D8 | §10.2: 철회, B/C/D는 v1 |
| `maintainer/`는 비배포라 validator가 eval_status를 못 읽음; `compositions/` digest root 밖 | #230·#317·#339, 리뷰 D12 | §10.3·§11: 배포 자산으로 이동, "코드 변경 없음" 철회 |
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
- 미검증: Claude `-p` Stop/SessionStart hook 동작, Bash timeout, Codex headless hook, Landlock 실측, reflog 없이 ref 갱신 가능 여부, seatbelt `.lock` rename, shallow checkout에서 `--is-ancestor`.
