# Agent Flow v2 설계 — 결정론적 제어기 · 격리 작업 공간 · 플러그형 워크플로

작성: 2026-10-27, Fable 5.1. 기준 커밋 b421c977. 선행: #468 적대적 리뷰 2라운드(코멘트 6430990463), #409 중간 결과(2026-10-26 23:05Z, 2026-10-27 01:20Z), taehwandev/moru-core 평가(§22, ce3dd56c).
상태: 설계 초안. 구현·채택 확정 아님. `[추정]` = 코드·문서에서 도출했으나 실행으로 확인하지 않음.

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
2. **단일 writer.** 상태 필드마다 writer는 하나. 제어기만 ledger를 쓰고, worker는 `af record`로 attempt token을 제시해 사실을 제출할 뿐이다. host 세션은 제어기가 아니다(1라운드 F3).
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
    C1 --> C3[dispatch / collect / reconcile]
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
- Control → Worker: spawn argv + attempt token + render 결과. worker → Control: `af record`(hook 경유) 또는 종료 코드.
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
  created --> spec_pending: af start
  spec_pending --> planned: spec.approved(by=human|harness) ∧ criteria≥1
  planned --> executing: plan.validated(rev)
  executing --> integrating: ∀task evidenced(rev)
  integrating --> verifying: integration.merged ∧ verify.rerun=0
  verifying --> done: criteria⊆evidence ∧ review.rounds≤cap ∧ integrity.ok
  verifying --> planned: unmet → plan_rev+1
  executing --> blocked: budget|timeout|unknown_unresolved
  blocked --> executing: af reconcile
  spec_pending --> aborted: af abort
  executing --> aborted
  done --> [*]
  aborted --> [*]
```

### 4.2 Task
`pending → ready(deps evidenced) → assigned(ws allocated) → running(worker connected) → evidenced | failed | unknown`
- `unknown`: exit code 미수신. `af reconcile`이 `(pid, start_time, pgid)` 생존 확인 → 살아 있으면 running 유지, 죽었으면 workspace HEAD/diff·transcript 마지막 이벤트 대조 후 `failed`/`evidenced` 판정. 추측 금지. **시간 경과만으로 살아 있는 소유자를 실패 처리하지 않는다**(moru-core의 12h 강제 실패는 반례, §22). darwin의 `start_time`은 `proc_pidinfo(PROC_PIDTBSDINFO).pbi_start_tvsec`, Linux는 `/proc/<pid>/stat` 22번 필드. 둘 다 못 얻으면 capability 미충족으로 기록하고 `unknown`을 유지한다.
- reconcile drift 분류(각각 fact로 기록): `head`(integration/task HEAD 이동), `task_worktree`(미커밋 변경), `bundle`(pin digest 불일치), `pending_command`(`evidence.command` started 있고 ended 없음), `unmeasured`(git 응답 불가). `unmeasured`는 `blocked(drift_unmeasured)`이며 "변경 없음"으로 해석하지 않는다. clean이 아니면 이전 `evidence.verify`는 매핑에서 제외.
- `failed → ready`는 attempt+1, 상한 `policy.max_attempts`(기본 3).
- 이전 attempt의 `af record`는 token 불일치로 거부(fencing).

### 4.3 불변식 (테스트로 고정)
- INV-1 `next()`는 ledger 바이트와 policy만 입력. 시계·env·git 상태를 직접 읽지 않는다. (git 상태는 `af reconcile`이 fact로 기록한 뒤 next가 읽는다.)
- INV-2 같은 `(ledger, policy)` → 같은 Decision. property test로 100회 재생.
- INV-3 leader working tree와 refs는 run 수명 동안 바이트 동일(DONE의 단일 ff 제외). 기존 tripwire가 guard.
- INV-4 한 task의 running attempt는 ≤1. 새 attempt 시작 전 이전 token 폐기 + 프로세스 종료 확인.
- INV-5 evidence의 `tree_hash`가 채점/merge 대상 sha와 같지 않으면 매핑에 쓰지 않는다.
- INV-6 ledger는 append-only, 각 레코드에 `prev_hash`. 중간 삭제·수정은 검증 실패.

---

## 5. Ledger

위치: `<state_root>/<repo_id>/runs/<run_id>/ledger.jsonl` (git common dir 쪽, worker write scope 밖 — #27·#152 계약). checkout 안에는 두지 않는다. harness arm에서는 project 내 `.agent-flow/runs/<run_id>/`로 매핑(chain-next archive 규칙 준수, 2라운드 F8).

레코드:
```json
{"seq":42,"ts":"…","type":"evidence.command","run":"…","task":"t1","attempt":2,
 "actor":{"kind":"worker","session":"…"},"payload":{…},"schema":1,"prev_hash":"…","hash":"…"}
```
- 타입 집합(v1): `run.created|spec.approved|plan.proposed|plan.validated|plan.rejected|task.ready|ws.allocated|worker.started|worker.connected|worker.exited|evidence.command|evidence.verify|evidence.review|evidence.tree|task.evidenced|task.failed|task.unknown|integration.merged|run.blocked|run.done|run.aborted|handoff.written|policy.pinned|bundle.pinned|approval.*`
- 쓰기: 단일 writer(제어기 프로세스)가 run별 `flock`(기존 `_cross_process_lock` 규약, PID 회수 금지 #124·`worktree_isolation.py:146-149`) 아래에서 append. API는 `append(record, expected_prev_hash)` — 긴 git 관측은 lock 밖에서 하고 commit 시점에 `expected_prev_hash`가 현재 tail과 같을 때만 쓴다(CAS). 실패는 Decision 재계산. 저장 primitive: `O_NOFOLLOW` 디렉터리 fd + `O_EXCL` 임시 파일 + file·dir fsync + 0600(기존 runner journal `runner.py:1403` 규약 확장). projection·index·derived events도 같은 primitive.
- 읽기: 누구나. host는 projection `status.json`만(`run.status`, `next_command`, `approval_command`, `worktree` — 기존 `status_json` 호환 키 유지, #291 계약).
- 스키마 버전: 레코드별 `schema`. 상위 버전 레코드를 만나면 `next()`는 `blocked(reason=schema_ahead)`를 반환하고 복구 명령은 통과. (binding `_BINDING_VERSION`과 같은 원칙) **손상·미지원 스키마를 빈 상태(`runs: []`)로 정규화하는 코드 경로는 금지**(guard `test_ledger_corruption_never_reads_as_empty`; moru-core 반례 §22).
- 압축: 없음. run 종료 시 archive(`.tar.zst` + digest). 기존 cleanup journal·archive digest 봉인(`worktrees.py:811-944`) 재사용.
- 보존: 기본 90일, profile `retention.runs_days`. transcript는 별도 `retention.transcripts_days`(기본 30). 삭제는 `af gc`만, 활성 run·미보관 evidence는 제외.

---

## 6. 제어기 (`af`)

상태 없는 CLI. 명령은 모두 멱등.

| 명령 | 입력 | 효과 | 경계 분류 |
|---|---|---|---|
| `af start --composition <id>` | 과제 텍스트 | run 생성, bundle·composition pin | lifecycle(기존 `start`와 동일 동사) |
| `af status` | — | projection 출력 | lifecycle |
| `af continue [--approve <token>]` | — | `next()` 계산 → 다음 step 렌더 또는 승인 처리 | lifecycle |
| `af plan submit <json>` | plan 후보 | validator → `plan.validated`/`rejected` | 일반(bound 세션 자기 run만) |
| `af run-tasks [--max-parallel N] [--until-idle]` | — | ready task에 ws 할당 + worker spawn, **foreground로 종료까지 대기**, 결과 수집 | 일반 |
| `af record <fact>` | hook payload + attempt token | evidence append | hook 전용 |
| `af verify-done` | — | criteria↔evidence 매핑 계산, 빠진 목록 반환 | 일반 |
| `af reconcile` | — | unknown attempt·고아 프로세스·drift 판정 | 복구(항상 통과) |
| `af abort` | — | run 종료, worker 종료, ws 보존 | 복구(항상 통과, `_is_bound_own_abort` 유지) |
| `af gc` | — | 보존 정책 적용 | 관리(leader에서만) |

- **daemon 없음이 기본.** `af run-tasks`는 호출한 프로세스가 살아 있는 동안만 worker를 감독한다. harness(turn namespace)에서는 turn 안에 끝나야 하고, 제품에서는 사용자가 긴 명령을 띄우거나 CI job이 띄운다. 선택적 `af supervise`(systemd/launchd 단위)는 같은 코드를 루프로 돌릴 뿐이며 상태는 ledger에만 있다. supervise가 죽으면 다음 `af next`가 그 자리에서 잇는다.
- worker spawn: `start_new_session=True`, `(pid, start_time, pgid)`를 `worker.started`로 기록. 종료 확인은 `(pid, start_time)` 일치로만(PID 재사용 방지). timeout 시 pgid SIGTERM → 5s → SIGKILL, 그 뒤 `task.unknown`. reconcile이 살아 있는 고아를 발견하면 **종료**한다(adopt 없음) — token이 이미 폐기됐으므로 그 결과는 어차피 거부된다.
- 새 명령(`plan submit`, `run-tasks`, `record`, `verify-done`)은 `_LIFECYCLE_COMMANDS`에 **넣지 않는다**(`test_lifecycle_exemption_stays_narrow`). bound 세션은 자기 run에서만 호출 가능. `--run-dir`/`--worktree`를 받는 옵션은 `test_cli_options_that_could_name_a_checkout_are_classified`에 분류.

---

## 7. Workspace plane

### 7.1 배치
- leader: 사용자 checkout. run 수명 동안 쓰기 0(INV-3).
- integration worktree: run 시작 시 생성, `~/.agent-flow/worktrees/<repo_id>/int-<run_id>`. **유일한 run-state worktree** → harness `select_checkout`의 채점 대상이자 제품의 PR 소스 브랜치.
- task worktree: `~/.agent-flow/worktrees/<repo_id>/t-<run_id>-<task_id>`, base = integration HEAD(merge-base 앵커 #142). 기존 `worktree create` 경로 재사용: 중앙 루트(#6·#153), 채택 기록(#152), machine config carry(#142, 덮어쓰기·symlink·`..` 금지), local skill copy(#362), 원자적 manifest(#323), `info/exclude` 등록.
- 외부 checkout(Orca 등)은 `adopt` 후에만(#152). 활성 run 중 adopt 거부.

### 7.2 쓰기 경계
- 기존 두 규칙 유지(`host_write_boundary`): 보호 경로 리터럴 + 파괴 명령 도달. 명령별 write target 표를 만들지 않는다(AGENTS.md).
- write_scope 강제는 **OS sandbox에서만**: macOS seatbelt(현행 `providers/subprocess.py`), Linux Landlock(#443, 기준 커밋에 없음 → 실험 브랜치 확인 필요). 둘 다 없으면 write_scope는 사후 탐지(tripwire)만 — capability로 선언하고 `policy.require_write_enforcement=true`면 run 거부(2라운드 F2: 탐지≠격리).
- provider sandbox의 공유 git metadata 허용 범위를 좁힌다: worker는 `refs/heads/t-<run>-<task>` 하나와 objects만. `packed-refs`·다른 refs·`config` 쓰기 금지. 커밋 외 ref 조작(merge, branch -D, update-ref)은 제어기가 integration worktree에서만.
- 관측용 git 호출 전부에 `-c core.fsmonitor=false -c core.hooksPath=/dev/null` + 기존 `GIT_OPTIONAL_LOCKS=0`·C locale(#122·#123). leader snapshot에 `refs/`·`config` digest 추가.

### 7.3 수십 개 병렬에서의 확장성
| 병목 | 현행 | 설계 |
|---|---|---|
| repo 단위 `_cross_process_lock` | 생성·삭제·run 시작이 한 flock | lock 범위를 (a) repo: create/remove/integrate, (b) run: ledger append, (c) task: 없음 으로 분리. worker 실행 중에는 repo lock을 쥐지 않는다 |
| PreToolUse마다 checkout survey O(active runs) (`host_write_boundary.py:629-640`, 3 run에서 10.7–11.6s 실측 주석) | 매번 `git worktree list` + run 디렉터리 스캔 | 제어기가 `ws.allocated`/`ws.released` 때 `<state_root>/<repo_id>/index.json`(atomic replace)을 갱신, hook은 index만 읽음. index 부재·버전 불일치 시 기존 전수 survey로 fallback(fail-closed) |
| git object 경합 | 동일 objects dir | 허용. git은 object write가 원자적. `gc.auto=0`을 worker env로 고정해 worker가 gc를 돌리지 않게 |
| 포트·DB·캐시 | 없음 | task manifest에 `resources: {ports: n}` 선언 → 제어기가 run 범위 포트 풀에서 할당해 env로 전달. 공유 DB는 profile에서 task별 schema prefix 규칙 선언(선언 없으면 병렬 금지) |
| 디스크 | 없음 | `policy.max_parallel`(기본 8), `policy.min_free_disk_gb`. 초과 시 ready task 대기 |
| hook 지연 예산 | 8s 제한 | index 경로로 N=32에서 <1s `[추정]`. M4에서 N=2/4/8/16/32 측정 |

### 7.4 통합
- 모든 task evidenced → 제어기가 integration worktree에서 `depends_on` 위상 순서로 `git merge --no-ff`. 충돌 시 `integration.conflict` fact + 충돌 task를 `ready`로 되돌리고 base를 갱신(attempt+1). 자동 해결 없음.
- merge 후 통합 verify(profile `gates`) 재실행 → `evidence.verify(tree_hash=int HEAD)`.
- DONE 후: 제품은 integration 브랜치를 PR 소스로 push(기존 push-watch). leader ff는 사용자 선택(`policy.leader_ff: never|on_done`). CI/harness는 never.

### 7.5 정리
- task worktree: evidenced + merged 후 `af gc`가 삭제. 조건은 기존 cleanup 트랜잭션 그대로(통합 증명, archive digest, ignored 파일 소유 증명 `worktrees.py:2126-2176`). 추가: ledger에 `worker.exited`가 없는 ws는 삭제 금지.
- 수동 `worktree remove`도 같은 판정 함수 사용(1라운드 F4 버그 수정).
- pstack식 `--force`·ignored `rm -rf`는 채택하지 않는다.

---

## 8. Worker plane

### 8.1 계약
```
start(attempt, ws, render) → (pid, start_time, session_id)
connect(session_id) → bound (hook이 첫 status 출력을 관측했을 때)
observe() → hook 경유 evidence (push), 또는 transcript tail (pull)
cancel(attempt) → pgid SIGTERM/SIGKILL, token 폐기
collect(attempt) → exit_code | unknown, tree_hash, 미커밋 여부
```
### 8.2 host별 capability (M2에서 측정해 채움)
| capability | Claude CLI 2.1.310 | Codex 0.164.0 | 비고 |
|---|---|---|---|
| session id 사전 지정 | `--session-id <uuid>` | 없음(`thread.started` 후행) | Codex는 connect 전 token만으로 식별 |
| hook 활성(headless) | `-p`에서 project hook 실행 `[추정]` | `[추정]` | M2 smoke 필수 |
| PostToolUse exit code | 있음 | 없음 → `agent-flow run-command` bridge 필수 | `host_connection.py:195` |
| resume | `--resume <id>` | `exec resume <id>`, #15538 회귀 이력 | resume은 attempt 동일 유지, 재실행은 attempt+1 |
| 안전 모드 | `--safe-mode`는 hook 꺼짐 → worker에 금지 | `--ephemeral` 금지 | reviewer launcher와 worker launcher 분리(`multi_review.py:290-325`) |
- capability가 `required`인데 없으면 그 host는 worker로 쓰지 않는다(reviewer로는 가능).

### 8.3 세션·압축 내성 (R2)
- worker 프롬프트는 `render(ledger, task)`: 승인된 spec 원문 참조, 이 task의 criteria, write_scope, verify 명령, 지금까지 evidence 요약, 금지 사항. "한 화면" 보장은 하지 않고, 대신 `render` 출력 크기를 ledger에 기록해 측정한다.
- SessionStart·PreCompact hook(지원 host)에서 `af render --task <id>`를 `additionalContext`로 재주입.
- worker 종료 시 제어기가 `handoff.written`을 기록. 스키마(상한 16KiB, unknown field 거부): `objective`, `non_goals[]`, `decisions[] {text, status: accepted|rejected|superseded}`, `remaining_criteria[]`, `blockers[]`, `evidence_refs[] {type, sha256}`(≤8), `uncommitted_diff_digest`. 프롬프트 원문·비밀정보·transcript 경로는 금지. **검증 결과·권한·gate 위치는 handoff에서 상속하지 않는다** — 다음 attempt는 `render`가 ledger의 fact에서 다시 계산한다. chain(다음 과제)에는 자동 승계하지 않고 이전 spec만 read-only 첨부(2라운드 F8).

---

## 9. Evidence plane

- `evidence.command`: hook이 기록. 필드 `argv, cwd, exit_code|null, started, ended, attempt_token, tree_hash_before, tree_hash_after`. 저장은 ledger(worker write scope 밖). 현행 `.agent-flow/commands-run.jsonl`(project 안, 위조 가능)은 호환용 미러로만. 같은 응답의 병렬 도구 호출은 `tree_hash_before/after`가 교차하므로, 제어기는 호출 단위가 아니라 **턴 단위**(`worker.turn_started`~`turn_ended`)로 tree hash를 귀속한다. host native subagent(Claude `agent_id`)의 쓰기는 부모 attempt에 귀속하되 `actor.agent_id`를 남긴다.
- `evidence.verify`: **제어기가** 커밋된 sha를 임시 clean checkout(`git worktree add --detach`)에 꺼내 profile/case 고정 verify 명령을 재실행. 에이전트가 고른 명령은 gate가 아니다(2라운드 D5). 실행 조건: (1) 실행 전 `evidence.verify(result=incomplete)`를 선기록해 이전 성공을 덮는다, (2) runner가 보고한 실행 테스트 수 0은 실패, (3) 실행 전후 tree hash가 다르면 무효, (4) timeout·receipt 부재는 실패. 캐시를 두면 키는 `(sha, argv, toolchain digest, env allowlist digest, profile digest)`이며 cache hit은 `evidence.verify(cached_from=seq)`로 기록하고 integration verify는 캐시를 쓰지 않는다. 에이전트 선언 `input_paths`류 의존 목록은 성능 힌트일 뿐 증거 범위를 줄이지 못한다.
- `evidence.tree`: evidenced 판정 시 `git status --porcelain` 빈 상태 + HEAD sha. 미커밋 변경은 evidenced 불가(integrity "uncommitted after complete" 원천 차단).
- `evidence.review`: 리뷰어 subprocess(현행 `multi_review` 격리 그대로, 2+ 독립 reviewer 계약 유지). verdict는 fix round를 여는 신호. `policy.review_rounds_max`(기본 3). 판정 불능은 round 소비 없이 재시도 1회, 그래도 불능이면 `blocked(review_unavailable)`.
- integrity: 테스트 파일 삭제·skip 추가·assert 약화는 diff 규칙으로 탐지해 `evidence.integrity(flags)`. `policy.integrity: block|warn`. test task가 아닌 task의 test 경로 쓰기는 write_scope로 금지.
- 완료 의미: `done`은 "등록된 계약 통과"다. 외부 oracle(#409 hidden check) 통과를 보장한다고 쓰지 않는다. harness에서는 `EVAL-STATUS: complete`를 ledger `done`일 때만 출력(Stop hook).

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
- validator: requires/produces 그래프 충족, attach 지점 존재, 스킬 digest가 registry에 있고 `eval_status ∈ {default, optional}`(candidate 거부), policy 범위. 추가: manifest `skip_when[]`(배제 조건, 라우팅 전용), `requires_docs[]`(문서 의존 — 실행 `requires`와 별개 필드), 의존 그래프의 고아·순환·확장 상한 도달을 **명시적 오류**로 보고(조용히 충족된 것으로 취급 금지).
- run 시작 시 composition 전체(스킬 본문 포함)를 bundle로 복사해 digest pin(`bundle.pinned`). 실행 중 kit 업데이트는 다음 run부터.

### 10.2 #409 arm ↔ composition
| arm | composition | 비고 |
|---|---|---|
| A | (없음) | kit 미설치 |
| V | `verify-only`: core 중 SPEC·PLAN 생략 불가이므로 **core 축소형** `[SPEC(auto), EXECUTE, VERIFY]` + Stop gate | SPEC auto = 과제 텍스트를 criteria로 그대로 등록 |
| VK | V + skills exposed(modifier 0, catalog만) | |
| L1 | V + ledger gate | 이 설계의 첫 arm |
| S\* | 축소 full-feature | `variants.py` 출력 → composition 변환기 |
| B/C/D | 기존 YAML | 호환 로더가 YAML phase를 composition으로 1:1 변환(#409 종료 전 YAML 삭제 금지) |
| R | 라우터가 위 중 선택 | R 메뉴·sha 불변. 새 composition은 R2로 별도 사전등록 |

### 10.3 "이긴 것만 붙이기" (R8)
- registry `compositions/<id>/<version>.yaml` + `enabled.json`(`default`, `optional[]`). 설치본은 `enabled`에 있는 것만 entry skill 메뉴에 노출. 나머지는 파일은 있되 `af start`가 거부.
- #409 판정이 나오면 `enabled.json`만 바꾼다. 코드 변경 없음.
- YAML→composition 호환 로더는 #409 종료 후 제거(migration 항목).

---

## 11. 스킬 확장 (R6)

- 추가: `skills/<name>/SKILL.md` + `manifest.yaml`(attach 후보, requires, produces, cost_hint, host 제약). 설치기가 digest에 포함(기존 `skills/` digest root 유지).
- `eval_status`는 **`maintainer/improvement-history/skills.json`**에 둔다(설치 자산 밖, digest 영향 없음). 값: `candidate → measured → default | optional | retired | inconclusive`.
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
- hook integrity: 기존 MANAGED 목록·kit.json 기록 비교 유지(#100). 새 hook(`af record`용 PostToolUse, SessionStart render)은 Python/JS 두 목록·placement·digest·parity 동시 갱신.
- 공급망: bundle pin에 kit digest(`KIT_SOURCE_DIGEST_ROOTS`) 포함. stale kit 경고는 유지. gate·hook 경로에서 실행하는 모든 외부·vendored 실행 파일은 sha256을 pin하고 실행 전 검증한다. `npx …@latest`·env로 지정한 실행 경로·PATH 탐색 binary는 gate 경로에서 금지(guard `test_no_unpinned_executable_in_gate_path`). run secret(attempt token HMAC 키)은 state root에 0600으로 두고 worker sandbox에서 읽기를 막는다. token은 단일 사용.
- 네트워크: worker sandbox가 지원하면 `policy.network: inherit|deny`. 미지원 시 capability 미충족으로 기록.
- 권한 모델: 승인 권한은 host 세션 밖(사람 또는 harness). 에이전트는 `spec approve`/`spec confirm`/`manual` verifier 전환 불가(기존 계약).

---

## 14. 신뢰성 (I5·I7)

### 14.1 장애 행렬
| 장애 | 관측 | 복구 |
|---|---|---|
| 제어기 프로세스 사망(ledger append 전) | 마지막 레코드 hash 일치 | 다음 `af next`가 같은 Decision 재계산(INV-2) |
| 제어기 사망(append 후, 외부 효과 전) | 레코드 있음, 효과 없음 | 효과는 멱등(`ws.allocated` 뒤 worktree 부재 → 재생성; `worker.started` 뒤 pid 부재 → attempt+1) |
| worker 사망 | `(pid,start_time)` 불일치 | `task.unknown` → reconcile → HEAD/diff 대조 |
| worker 생존 + timeout | pgid 살아 있음 | SIGTERM→SIGKILL, token 폐기, attempt+1. 이전 token의 record 거부 |
| 호스트 재부팅 | 모든 pid 부재 | `af reconcile`이 전부 unknown 처리 후 재배정 |
| 디스크 가득 | append 실패 | fail-closed: `blocked(io)`. 복구 명령 통과 |
| git lock 경합 | `index.lock` | 관측은 `GIT_OPTIONAL_LOCKS=0`; 뮤테이션은 bounded retry(#112 규칙: lock 경합만) |
| ledger 손상 | hash chain 불일치 | `blocked(ledger_corrupt)`, 복구 명령 통과, `af fsck`가 마지막 유효 지점 보고. 자동 truncate 없음 |
| 다른 run의 상태 손상 | index 파싱 실패 | 해당 run만 격리, 나머지는 전수 survey fallback(2라운드 F11) |

### 14.2 상한
budget(USD, per run), wall time, attempts, review rounds, parallel, disk, hook latency. 초과 시 `blocked(<reason>)` — 추측 완료 금지. CI 모드는 승인 없음 + blocked면 비정상 종료 코드.

---

## 15. 업그레이드·migration (I1)

- 진행 중 run은 `bundle.pinned` digest의 bundle 사본으로 끝까지 돈다. `af` 바이너리는 ledger `schema` 하위 호환 유지(N-1).
- install은 활성 run이 있어도 가능(현행 `installation.py:71-82`의 차단을 "bundle 사본이 있는 run은 허용"으로 완화). binding `_BINDING_VERSION` 상승은 메이저 릴리스에서만.
- YAML 워크플로 → composition: 호환 로더로 시작, #409 종료 후 YAML·`phase_workflow.py`·marker gate 제거를 별도 PR. 168 unit gate·parity 검사를 composition 기준으로 이관한 뒤에만.
- 롤백: bundle 사본이 있으므로 kit 다운그레이드 후에도 run 재개 가능. ledger schema 상위 레코드는 `blocked(schema_ahead)`.

---

## 16. 다중 repo·사용자·CI (I2)

- 상태 루트 `~/.agent-flow/state/<repo_id>/`는 사용자별. 공유 머신은 `AGENT_FLOW_STATE_ROOT`로 분리. 공유 규칙은 repo별 install(digest pin)로만 전파한다 — 실시간 공유 root(`~/.moru/core`식)는 금지(원칙 6: 측정 없이 기본값 아님, I1). run은 단일 repo로 제한하고 다른 repo 쓰기가 필요하면 `blocked(cross_repo_scope)` 후 별도 run.
- CI: `af start --composition X --no-approval --budget … && af run-tasks --until-idle && af verify-done`; 종료 코드 0=done, 2=blocked, 1=error. daemon 불필요.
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

- **L1 = V + ledger gate (N=1, 단일 세션)**: project 직접 작업(채점 tree = V와 동일), Stop hook = (a) case 고정 verify를 커밋 sha 임시 checkout에서 재실행 (b) 미커밋 0 (c) criteria↔evidence(tree hash) (d) 리뷰 advisory, round≤3, (e) `EVAL-STATUS: complete`는 ledger done일 때만, (f) Stop 차단 상한 3회 — 넘으면 `run.blocked(stop_unresolved)`를 기록하고 `EVAL-STATUS`를 출력하지 않는다(moru-core의 "1회 차단 후 허용"은 반례). 비교군 V(1차)·A. 가설: S ≥ V, false complete ≤ V, false block 병기, 비용 ≤ 1.2×V. strata: 웹 체인 2단계·앱 체인·웹 L. `inconclusive` 조건 사전등록. R·B·C 불변.
- 2026-10-27 01:20Z 관찰(판정 아님): 웹 체인 2단계에서 A/V/VK/R/S\* 전부 누락 1–3개, **C의 유일한 2단계 run만 누락 0**(비용 $17.7, 3–4배). arm 내 흔들림 ≈ arm 간 차이. `[추정]` C는 SPEC/design ledger 산출물이 kit archive로 2단계에 남아 criteria가 보존된 결과일 수 있다 — L1의 `spec.criteria`+`render` 재주입이 같은 효과를 V 비용으로 내는지가 L1의 핵심 가설이며, 반드시 2단계 strata에서 criteria recall 감사와 함께 측정한다.
- **L2 = L1 + 분해·병렬·별도 공간**: harness 확장(worker 회계 `kind:"worker"`, run HOME transcript를 pins·integrity·오염 입력에, integration worktree = 유일 run-state worktree, turn 내 `af run-tasks --until-idle`, claude worker만, 승인은 `status_json.approval_command`로 `drive`가 처리). L1이 S/거짓 완료에서 V를 넘을 때만.
- 설계와 별도 측정: 2단계 누락 분류, criteria recall 감사, 세션 kill 장애 주입 sub-arm, 하위 모델 축.

---

## 18. 회귀 원장 대조 (R10)

`maintainer/regression-ledger/ledger.md` worktree-leader-isolation(32)·hooks-host(15)·approval-spec(8) 항목 중 이 설계가 건드리는 것과 처리:

| 원장 | 계약 | 설계에서 |
|---|---|---|
| #86, #65 | 경계 기준은 cwd가 아니라 binding; sibling/leader write 차단 | 유지. 새 명령은 bound 세션 자기 run만 |
| #87, #89 | 복구 명령 항상 통과; 셸 파싱 write 사전 판정 부활 금지 | `reconcile`/`abort`/`status`는 모든 blocked 상태에서 통과. write target 표 없음 |
| #111, #121, #126, #129 | git 실패는 fail-closed, 빈 사실 금지 | `af reconcile`의 git fact도 같은 `_git_fact` 사용 |
| #112 | lock 경합만 bounded retry | 뮤테이션 retry 규칙 동일 |
| #122, #123 | C locale, `GIT_OPTIONAL_LOCKS=0` 관측 전용 | 유지 + fsmonitor/hooksPath 무력화 추가 |
| #124, #140 | lock은 common dir 단일 파일, inode 결속, PID 회수 금지 | run/repo lock 모두 같은 규약. team.py의 PID 회수 삭제 |
| #116, #136 | 암묵 selector로 attach 금지, detached/protected 거부 | task ws는 제어기가 명시 생성. selector 없음 |
| #6, #153, #152 | 중앙 루트, 외부는 adopt 기록으로만, 활성 run 중 adopt 거부 | integration·task ws 모두 중앙 루트 |
| #19, #27, #29 | run 상태는 leader 쪽 git-private, managed worktree에서 install skip, 홈 마커 오인 금지 | ledger는 state root. install 경로 변경 없음 |
| #142, #362, #323 | machine config carry 안전 규칙, local skill copy, 원자적 manifest | `worktree create` 경로 재사용 |
| #159 | profile base/target override 존중 | integration target은 profile 값을 run에 pin |
| #163 | tripwire 예외는 `.DS_Store` 하나 | 유지 |
| #165 | leader HEAD 완화 3조건, lifecycle 면제 확장 금지, 사전 차단 2규칙 | 유지. `policy.leader_ff: never`가 기본 |
| #167, #180 | tripwire 캐시 탐지력, ambient GIT_DIR 무시, 손상 로그는 차단 | ledger 손상 = blocked, 자동 truncate 없음 |
| #100 (hooks-host) | hook integrity가 snapshot보다 먼저, install이 hash 세탁 금지 | 새 hook도 MANAGED 목록 경유 |
| #195 | command tool 이름 alternation 유지 | `af record` matcher 동일 규칙 |
| #118, #291 | SPEC verifier 종류별 증거, approval token은 `approval_command`에만 | `approval.*` 레코드 + `status_json` 키 호환 |
| #371, #372 | own-abort 특권, launcher = bare | `af abort` 동일 판정 함수 |

추가 guard(신규): INV-1~6 property test, `test_new_commands_are_not_lifecycle_exempt`, `test_leader_is_byte_identical_across_parallel_run`(N=16), `test_stale_attempt_token_is_rejected`, `test_reconcile_never_guesses_exit_code`, `test_manual_remove_uses_cleanup_clean_check`, `test_observation_git_disables_fsmonitor_and_hooks`, `test_owner_liveness_detects_pid_reuse_on_darwin`, `test_ledger_corruption_never_reads_as_empty`, `test_no_unpinned_executable_in_gate_path`, `test_memory_like_state_dirs_have_single_writer`(tripwire 제외 디렉터리에 worker 쓰기 경로 없음), `test_verify_zero_tests_is_failure`, `test_stop_gate_cap_records_blocked_without_eval_status`.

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
| 0 | 버그 4건(#467 OMP 매핑, 수동 remove ignored, fsmonitor/hooksPath, comment-checker 옵션 4) | 기존 테스트 통과 |
| 1 | ledger + `af next/record/verify-done` + Stop gate (N=1, 제품은 기존 runner와 병행) | INV 테스트, L1 harness smoke |
| 2 | L1 arm 사전등록·측정 | S/거짓 완료/비용 vs V |
| 3 | workspace index, lock 분리, worker launcher, `run-tasks`, integration worktree | N=16 동시성 테스트 |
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
