## 1. 핵심 판정

- moru-core의 runtime 계층은 R2·I7·I11과 v2 §5·§8.3·§9의 **세부 구현**에 참고할 만하다. 대상은 claim generation CAS, drift 신호 분류, fd 기반 원자 쓰기, pre/post mutation bracket, verify 실행 조건이다.
- 완료 판정, 테스트 재사용, 병렬, watchdog은 다르다. 이 넷은 에이전트가 쓸 수 있는 `<project>/.moru/` JSON과 prose 매칭에 기대고, v2 원칙 1(fact로 전이)·2(단일 writer)·4(leader 읽기 전용)와 충돌한다.
- 권고: 메커니즘 차용 4건, 개념만 7건, 나머지는 불채택.

## 2. 질문별 답과 기능 대조표

### 2.1 질문별 답 (요약)

**Continuation/checkpoint**
- 상태는 모두 `<project>/.moru/` 아래에 있다(`support/global_state.py:254-255`, git-ignored).
- 파일 구성:
  - `run-registry.json`: 가변 JSON, flock 아래 read-modify-write(`agent_state_lock.py:20-45`)
  - `runs/<id>/continuation.json`: 24KiB 닫힌 스키마 스냅샷(`agent_continuation_packet.py:40-43`)
  - `gate-evidence.json`: entries 배열을 통째로 다시 씀(`agent_gate_evidence.py:235-283`)
  - `events.json`: 최근 500개만 다시 씀(`agent_ipc.py:18-19,67`)
- hash chain은 없다. `prev_hash|hmac`를 grep하면 worker 토큰 비교(`agent_worker_evidence.py:81,102`)만 나온다.
- fencing: packet을 쓸 때마다 (owner pid+start_token, `resume_generation`, packet `generation`) 세 값을 CAS로 비교한다(`agent_continuation_checkpoint.py:296-340`).
- claim은 2단계다. 먼저 reserve(`agent_continuation_claim.py:88-136`), lock 밖에서 drift를 캡처한 뒤 commit CAS(`:167-239`)로 확정한다. 거부되면 generation을 원래대로 돌린다(`:198-224`).
- process kill 뒤 살아남는 것: packet(fsync file+dir, `agent_continuation_store.py:266,286,297`)뿐이다. registry·ledger·scheduler는 `atomic_write_json`을 쓰는데 fsync가 없다(`agent_execution_capsule_state.py:292-321`).
- 실행으로 확인한 문제 2건:
  - 손상된 registry나 schema 99 registry를 읽으면 `{'runs': []}`가 나온다(`agent_run_registry.py:1385-1398`). 다음 쓰기에서 run 전체가 사라진다.
  - macOS에서 `_process_start_token`이 `''`를 돌려준다(`agent_run_owner.py:236-246`). 그래서 PID 재사용을 탐지하지 못한다.
- stale 판정(`agent_run_registry.py:1039-1064`):
  - 소유자 사망이 증명되면 즉시 free.
  - 살아 있는 소유자라도 `3600×12 = 43200s(12h)`가 지나면 시간만으로 강제 실패시킨다(`agent_run_owner.py:24`).

**테스트 재사용**
- 키는 gate entry의 `reuse_snapshot`이다(`agent_gate_reuse.py:148-162`). 내용은 둘 중 하나다.
  - project·rules의 (HEAD, `worktree_fingerprint`) + session
  - 에이전트가 선언한 `input_paths`의 내용 해시(`agent_evidence_inputs.py`)
- 재사용은 같은 runtime session 안에서만 된다(`agent_gate_reuse.py:100`).
- **snapshot은 테스트를 돌린 시점이 아니라 기록 시점에 writer가 계산한다**(`:43-48`). gate-batch로 기록한 `tests` SUCCESS에도 붙는다. 이 SUCCESS의 `source`는 자유 문자열이고(`agent_hook_gate_records.py:437`) 판정에 쓰이지 않는다.
- toolchain 일치 여부는 `reuse_reason` prose로만 주장한다(`agent_gate_reuse.py:85`).
- 결론: 위조 가능하다. v2 §9가 요구하는 "제어기가 커밋된 sha를 재실행"과 무관하다.

**Finish gate**
- 막는 요소: route gate 증거, capsule binding, `workflow validate`(rules repo), `git diff --check`, VibeGuard(`agent_finish_final_checks.py:29-136`).
- `tests` gate는 phrase와 정규식 매칭이다. 코드 주석이 직접 "This gate cannot run the project's suite"라고 쓴다(`agent_finish_gate_doc_test_validators.py:165,197-228`). 실행 결과:
  - `"I did not run anything; tests 0 failures"` → 통과
  - `"integration test exit 0"` → 통과
- "300줄"의 실체는 파일당 추가 300줄과 신규 파일 500줄 hard limit이다(`agent_review_structure.py:21-24,1067-1080`).
- VibeGuard는 `npx --yes @taehwandev/vibeguard@latest`로 돌고(`agent_command_runtime.py:61-72`), `--allow-vibeguard-review <reason>`로 우회된다(`agent_finish_final_checks.py:125-131`).
- 검증 명령은 에이전트가 고른다. `agent-hook verify`의 dir과 pattern도 에이전트 선택이다(`agent_verification_hook.py:84-99`).
- 완료 선언 경로: 에이전트가 finish를 실행하면 `.finished` 마커가 생기고, Stop gate는 그 mtime만 비교한다(`claude_stop_gate.py:215-252`).
- Stop gate는 편집 묶음당 **1회만** 막는다. `stop_hook_active`면 허용하고(`:337`), 예외가 나도 허용한다(`:359`).

**Delegation/병렬**
- delegation plan은 에이전트가 쓴 JSON을 정적으로 검증할 뿐이다(`agent_delegation_plan.py:107-196`). `owned_scope`를 런타임에 강제하는 코드는 없다(grep 결과 이 파일과 `agent_gate_evidence.py`만 나옴).
- worktree는 `git worktree add --detach`로 fail-closed 생성한다(`agent_worktree_session.py:70-147`).
- **merge·통합 로직은 0건이다.** dispatch 계열에서 `merge|cherry-pick`을 grep해도 프롬프트 문구만 나온다. 통합은 parent LLM이 한다.
- scheduler:
  - capacity는 최대 3(`agent_scheduler.py:27-32`).
  - `tasks[-200:]`로 잘라 running task까지 버린다(`:65`).
- CLI dispatch는 Codex만 지원한다(`workflow_dispatch.py:56-67`). Claude/AGY는 native subagent를 쓰라는 문서 지시뿐이다.

**Watchdog/복구**
- one-pass 실행을 launchd/cron이 호출한다(`agent-os-watchdog.py:19-41`).
- task stale 판정은 timestamp만 본다(`agent_scheduler.py:253-286`). 프로세스 kill 코드는 verify hook에만 있다(`agent_verification_hook.py:166`).
- worker는 `subprocess.run`으로 띄우며 timeout·`start_new_session`·pid 기록이 모두 없다(`workflow_dispatch_launch.py:117-127`).
- dispatcher가 kill -9되면: codex 고아 프로세스는 계속 쓰고, 3600s 뒤 task가 failed → requeue된다. task 토큰이 없어 fencing도 없다.
- host 에이전트가 Edit 도중 kill -9되면: pending mutation이 남는다. 같은 세션의 stopped run이 아니면 `reconcile_required`가 된다(`agent_continuation_claim.py:263-276`). 다른 세션은 reconcile할 수 없어 cancel만 남는다(`agent_continuation_checkpoint.py:212-217`).

**Multi-CLI**
- 세션 identity는 env var로 정한다: `CLAUDE_CODE_SESSION_ID`, `CODEX_THREAD_ID`, `ANTIGRAVITY_CONVERSATION_ID`(`agent_runtime_session.py:43-122`).
- Codex는 같은 pretool gate를 env로 재사용한다(`codex_pretool_gate.py`). 차이를 흡수하는 방식은 Codex에서 `ask`를 `allow`로 강등하는 것이다(`claude_pretool_gate.py:508,553,591`).
- continuation bracket은 Claude의 `Edit|Write|MultiEdit|NotebookEdit`에만 적용된다(`support/claude_setup.py:34,112`; `claude_pretool_gate.py:1716-1727`).
- Codex hook은 UserPromptSubmit/PreToolUse/Stop뿐이다(`support/codex_setup.py:28-130`).
- capability catalog는 세 runtime 모두 True로 하드코딩돼 있다(`agent_os_api.py:47-58`).

### 2.2 기능 대조표

| moru-core 기능 | 근거 | 참고할 점 | 확인해야 할 한계 | v2 요구 | 권고 |
|---|---|---|---|---|---|
| 2-phase resume claim + generation CAS | `agent_continuation_claim.py:88-136,167-239` | 긴 관측은 lock 밖, commit만 CAS. 거부 시 generation 원복으로 evidence 바인딩 보존 | registry가 가변 JSON이고 손상되면 빈 목록 | §5, §6, INV-4, R2 | **차용(패턴)** |
| packet 3중 fencing | `agent_continuation_checkpoint.py:273-340` | owner·resume_generation·packet generation 동시 비교 | owner가 env/프로세스 트리 기반 | §4.2 token fencing | **차용(개념 결합)** |
| drift 신호 분류 + 검증 무효화 | `agent_continuation_claim.py:20-43,206`; `agent_continuation_drift.py` | `head/project_worktree/rules_worktree/required_docs/pending_mutation/unmeasured` 구분. clean이 아니면 verification [] | 같은 세션만 수용 | §4.2 reconcile, INV-5, R3 | **차용(분류표)** |
| owner liveness | `agent_run_owner.py:24,138-158,236-246`; `agent_run_registry.py:1039-1064` | launcher-anchored owner. 사망은 증명으로만 인정 | macOS start token `''`(실측). 12h 시간 기반 강제 실패 | §6, §14.1 | 개념만 + 반례 |
| packet 저장 primitive | `agent_continuation_store.py:61-80,232-297` | `O_NOFOLLOW` dir fd, `O_EXCL` tmp, file+dir fsync, 0600, `git check-ignore`로 local-only 증명 | 위치가 checkout 안 | §5 쓰기 | **차용(primitive)**, 위치 불채택 |
| pre/post mutation bracket | `agent_continuation_checkpoint.py:53,421-470`; `agent_continuation_mutation_state.py:214-264` | 선언 밖 변경 탐지. 병렬 도구 호출은 60s 안이면 병합 | Claude Edit만 해당, Bash 제외. post는 block하지 않음 | §9 tree_hash before/after | 개념만 |
| gate 재사용(`reuse_from`) | `agent_gate_reuse.py:33-50,77-136,148-162` | provenance 기록, 출처 run·session·ledger 동일성 검사 | 기록 시점 snapshot, `input_paths` 에이전트 선언, toolchain 빠짐 | §9 | **불채택** |
| `agent-hook verify` | `agent_verification_hook.py:27-79`; `agent_unittest_result.py:46-66` | 실행 전 FAIL 선기록, before/after 입력 불변, `executed>0` | Python unittest만, dir·pattern 에이전트 선택, 작업 트리에서 실행, receipt를 같은 프로세스가 씀 | §9 evidence.verify | **차용(세 조건)** |
| prose gate validator | `agent_finish_gate_doc_test_validators.py:155-228` | — | 실측 위조 통과 | 원칙 1 | 불채택 |
| finish/Stop gate | `agent-finish-check.py:517-614`; `claude_stop_gate.py:205-345` | close보다 늦은 edit이면 다시 무장 | 1회 block, 마커 mtime 위조 가능, 예외 시 허용 | §17 L1 Stop | 개념(재무장)만 |
| review reuse 키 | `agent_review_reuse.py:284-346` | checker 코드 digest·rules digest·python 버전·limits 포함 | — | §9 캐시, §11 | 개념만 |
| delegation plan | `agent_delegation_plan.py:85-104,236-257` | glob overlap fail-closed 알고리즘 | 런타임 강제 없음, keyword trigger(`PARALLEL_SIGNALS`) | §10 plan validator, R4 | 개념만 |
| worker worktree | `agent_worktree_session.py:70-200` | add fail-closed, unsettled run이 있으면 remove 거부 | merge 없음, `--force` 옵션 있음, hooksPath 무력화 없음 | §7 | 개념만 |
| dispatch/scheduler | `workflow_dispatch_launch.py:84-276`; `agent_scheduler.py:65,253-286` | heartbeat thread, bounded retry | timeout·pgid·pid·token 없음 | §6, §8.1, §14 | 불채택 |
| worker reservation token | `agent_worker_evidence.py:44-105` | 단일 사용, rename으로 소비 | 평문 토큰이 에이전트 읽기 범위 안 | §3 token, §13 | 개념(단일 사용) |
| watchdog/retention | `agent_os_maintenance.py:47-117`; `agent_run_registry.py:906-1007` | prune 전에 settle, live-owner 30분 보호 | kill 없음 | §5 retention, §14 | 개념만 |
| handoff 의미 계약 | `agent_continuation_packet.py:43-80`; `runtime-lifecycle.md:41-49` | objective/non_goals/decisions(status)/criteria≤8, "verification·authority 비상속" | 내용은 에이전트 prose | §8.3 handoff.written, R2 | **개념 차용** |
| runtime/capability | `agent_os_api.py:47-58`; `claude_pretool_gate.py:508,553,591` | — | 측정 없는 하드코딩, 미지원 기능을 allow로 강등 | I11 §8.2 | 불채택(반례) |
| mailbox | `agent_mailbox_store.py:40-100`; `runtime-collaboration.md:23-60` | 메시지는 권한이 아님 | sender를 스스로 선언 | 없음 | 불채택 |

## 3. v2 설계와의 충돌·보완

### 충돌
- **C1 fact로 전이(원칙 1)**
  - `tests`, documentation, multi-agent 같은 gate가 prose 매칭이다.
  - 그 증거를 에이전트가 gate-batch로 기록한다(`agent_hook_gate_records.py:410-447`).
  - 완료를 선언하는 주체도 에이전트다.
- **C2 단일 writer(원칙 2·INV-1)**
  - registry writer가 여럿이다: 각 세션 hook, stale sweep(`agent_run_registry.py:863-897`), retention settle(`:910-950`), dispatcher heartbeat.
  - sweep은 시계를 직접 읽어 상태를 바꾼다(`:1054-1064`). INV-1 위반이다.
  - v2에서 이 판정은 `af reconcile`이 fact로 기록해야 한다.
- **C3 상태 위치(v2 §5)**
  - `.moru/`가 checkout 안에 있다.
  - Edit 차단은 Claude Edit 도구에만 있고(`claude_continuation_hook.py:99`), Bash 쓰기는 막지 않는다.
  - v2 §9가 "위조 가능"이라고 지적한 `.agent-flow/commands-run.jsonl`과 같은 구조다.
- **C4 leader/통합(원칙 4, §7.4)**
  - integration worktree와 merge 코드가 없다.
  - finish를 마친 worktree의 ff는 에이전트가 직접 git 명령을 치고 hook이 admit하는 방식이다(`claude_pretool_finished_admission.py:4-6`).
- **C5 메모리 엔진(#316)**
  - block lesson 기록(`agent_continuation_claim.py:78-85`), skill curation(`agent_os_maintenance.py:91-92`), `project-memory recall`(`runtime-lifecycle.md`)이 있다.
  - run 범위인 continuation packet 자체는 메모리 엔진이 아니다.
- **C6 fail-open**
  - pretool gate는 예외가 나면 allow한다(`claude_pretool_gate.py:2847`).
  - Stop gate도 예외가 나면 allow한다(`claude_stop_gate.py:359`).
  - registry가 손상되면 빈 목록으로 읽는다.

### 보완 (v2가 놓친 것)
- **S1 macOS start_time**
  - v2 §6은 `(pid,start_time)`를 쓰지만 macOS에서 그 값을 어디서 얻는지 정하지 않았다.
  - moru는 `/proc` 전용 구현이라 macOS에서 무력하다. `pbi_start_tvsec` 필드를 구조체에 정의만 해 두고 쓰지 않는다(`agent_run_owner.py:198-199`).
- **S2 결정–append 원자성**
  - `af run-tasks`와 `af reconcile`이 동시에 돌면, lock 밖에서 계산한 Decision이 이중 할당될 수 있다.
  - moru의 reserve→lock 밖 캡처→CAS 커밋 패턴으로 막을 수 있다.
- **S3 병렬 도구 호출의 tree_hash 귀속**
  - moru 주석 기록: 한 응답 안의 병렬 Edit 67건 중 37건이 거부됐다(`agent_continuation_checkpoint.py:421-434`).
  - v2의 `tree_hash_before/after`는 병렬 호출 사이에서 교차된다.
- **S4 verify 조건**: 선기록 FAIL, 수집 0건은 실패, 실행 전후 입력 불변 — 세 조건 모두 v2에 없다.
- **S5 native subagent**
  - Claude는 subagent 호출에 `agent_id`를 붙인다.
  - moru는 subagent 편집으로는 Stop gate를 무장하지 않는다(`claude_pretool_gate.py:1728-1747`).
  - v2 L1 단일 세션에서 Task subagent가 쓴 내용의 귀속 규칙이 없다.
- **S6 run secret 저장 위치**: moru 토큰은 에이전트가 읽을 수 있는 marker 파일에 있다(`agent_worker_evidence.py:44-60`). v2 §3 HMAC secret을 어디에 두고 누가 읽을 수 없는지 정해야 한다.
- **S7 Stop 재차단 정책**: moru는 1회 막은 뒤 허용한다. v2 §17 L1은 block 횟수와, 상한을 넘었을 때 ledger 상태를 정하지 않았다.

## 4. 회귀·보안 위험

1. **host_write_boundary 두 규칙(#87·#146·#215·#88)**
   - moru의 Bash 파싱은 `claude_bash_*` 12파일 + `claude_command_effect.py`, 합계 4,639줄이다(`wc -l` 실측).
   - mutating executable 목록(`claude_command_effect.py:174,203,218`)을 가진 write-target 표다.
   - 원장 `ledger.md:72,114,116,298`이 명시적으로 금지한다. publication admission을 차용하면 회귀다.
2. **lifecycle 면제·복구 명령(#87·#89, `ledger.md:72,87`)**
   - moru의 reconcile은 같은 세션, objective 기재, required_docs 불변을 요구한다(`agent_continuation_checkpoint.py:212-223`).
   - 복구 명령이 조건부로 막힌다. 차용 금지.
3. **worktree trust 모델**
   - `git worktree add`에 hooksPath·fsmonitor 무력화가 없다(`agent_worktree_session.py:113-126`). v2 §7.2와 어긋난다.
   - Codex용 `trusted_worktree` override를 준다(`workflow_dispatch_launch.py:104-115`).
   - remove에 `--force` 경로가 있다(`agent_worktree_session.py:150-200`). v2 §7.5가 기각한 방식이다.
4. **hook 무결성·공급망(#100, I8)**
   - finish 단계에서 `npx --yes …@latest`를 받아 실행한다.
   - PATH에서 찾은 `vibeguard` 출력의 `Overall:` 줄을 그대로 신뢰한다(`agent_command_runtime.py:61-103`).
   - 결정론과 digest pin 원칙을 모두 깬다.
5. **self-report를 seal로 승격(#206, `ledger.md:297`; #103 nonce)**
   - `.finished` 마커의 mtime, prose SUCCESS, worker가 보고한 `checks.exit_code`(`workflow_dispatch_handoff.py:436-466`)가 증거로 쓰인다.
6. **fail-open(#180, `ledger.md:102`)**: 위 C6과 같다. 손상이 실행이나 완료 쪽으로 열린다.
7. **I5 자원 상한**: timeout과 pgid kill이 없어 고아 worker가 생긴다. 200건 truncation은 running task까지 잃는다.
8. **identity**
   - 세션이 env var로 결정된다.
   - strict env가 없는 AGY에서는 `--runtime-session-id` CLI override가 먹힌다(`agent_runtime_session.py:87-107`) `[추정: 세션 위조 가능]`.
   - #86·#65의 binding identity와 다르다.

## 5. 결론 — v2 설계 문서 반영 항목

**추가**
- **§4.2 / §14.1**
  - darwin `start_time` 출처를 `proc_pidinfo(PROC_PIDTBSDINFO).pbi_start_tvsec`로 명시한다.
  - guard: `test_owner_liveness_detects_pid_reuse_on_darwin`.
  - 시간만으로 살아 있는 소유자를 강제 실패시키지 않는다. 판정은 reconcile이 fact로 한다.
- **§4.2 reconcile**
  - drift 신호 분류표를 넣는다: `head/integration_head/task_worktree/bundle/pending_command/unmeasured`.
  - clean이 아니면 이전 `evidence.verify`를 매핑에서 뺀다.
- **§5**
  - `append(expected_prev_hash)` CAS를 넣는다. 긴 git 관측은 lock 밖에서 하고 commit 시점에 비교한다.
  - 손상·`schema_ahead`를 빈 상태로 정규화하는 것을 금지한다(guard 테스트).
  - ledger·projection·index 모두 `O_NOFOLLOW` dir fd + `O_EXCL` tmp + file/dir fsync + 0600을 쓴다.
- **§8.3 handoff.written 필드**
  - objective, non_goals, decisions(accepted/rejected/superseded), remaining, blockers, evidence pointer(sha256)
  - 크기 상한
  - 프롬프트·비밀 금지
  - "verification·authority·gate 위치는 상속하지 않음"
- **§9 evidence.verify**
  - 실행 전 `evidence.verify(result=incomplete)`를 선기록한다.
  - runner가 보고한 실행 수가 0이면 실패다.
  - 재실행 전후 tree hash가 다르면 무효다.
  - 같은 응답의 병렬 도구 호출에 대한 tree_hash 귀속 규칙을 정한다.
  - verify 캐시를 도입한다면 키에 (sha, argv, toolchain digest, env allowlist digest)를 넣는다.
- **§8 / §17 L1**: 호스트 native subagent 호출(`agent_id`)의 attribution과 Stop gate 무장 규칙을 정한다.
- **§17 L1 Stop**: block 횟수 상한을 두고, 넘으면 `run.blocked(stop_unresolved)`를 기록한다. 이때 `EVAL-STATUS`는 출력하지 않는다.
- **§13**: run secret은 state root에 0600으로 두고 worker sandbox에서 읽기를 막는다. token은 단일 사용이다.
- **§8.2**: capability는 측정값만 쓰고 하드코딩을 금지한다. 미지원 `ask`를 allow로 강등하지 않고, deny하거나 capability 미충족으로 기록한다.
- **§6 / §14.1**: dispatcher가 죽었을 때를 대비해 `worker.started`에 pgid를 기록한다. reconcile은 살아 있는 고아를 종료하거나 adopt할지 둘 중 하나만 정한다.
- **§12**: 파생 events는 append-only로 쓰고, 개수 truncation rewrite는 금지한다.

**기각 (사유)**

| 항목 | 사유 |
|---|---|
| prose gate validator, 에이전트가 기록하는 `tests` SUCCESS | 원칙 1 |
| `reuse_from`/`input_paths` 재사용 | 위조 가능, toolchain 빠짐 |
| checkout 내부 `.moru` 상태 | §5 |
| Bash 파싱 publication admission | #87·#215 |
| VibeGuard `npx @latest` | I8·R1 |
| Stop 1회 차단 + mtime 마커 | #206 |
| scheduler/dispatch | fencing·timeout 없음 |
| mailbox·turn-end task continuation | 제어기 단일화 |
| lessons·project-memory | #316 |
| delegation plan keyword trigger | 라우팅이 아니라 gate에 prose를 씀 |

## 6. 미검증

다음은 실행이나 재현으로 확인하지 않았다.
- native subagent가 parent와 같은 owner로 parent ledger에 쓸 수 있는지 `[추정]`.
- 테스트 코드가 `sys.argv[4]` receipt를 위조할 수 있는지 `[추정]`.
- fsync 없는 `atomic_write_json`이 APFS 전원 손실에서 빈 파일을 남기는지.
- macOS PID 재사용 시나리오. start_token 빈 값만 실측했다.
- 고아 worker 시나리오. 코드 경로로만 추론했다.
- subagent만 편집한 run이 다른 경로로 finish를 강제받는지.
- `claude_pretool_protected_checkout.py`, `agent_vibeguard_cache.py` 본문은 읽지 않았다.
- moru `tests/` 315개는 실행하지 않았다. README 수치(−54.4% 등)는 검증 대상에서 제외했다.

실제로 실행한 것은 두 가지다.
- `/tmp` 안에서 `validate_tests` 6개 입력과 registry 정규화 2건을 직접 실행했다.
- 줄 수는 `wc -l`로 쟀다.