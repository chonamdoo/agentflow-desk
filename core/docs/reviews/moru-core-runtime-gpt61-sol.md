# Slice M–R: moru-core runtime 메커니즘 검토

## 1. 핵심 판정

moru-core는 **R2·R3·R9, I7·I11의 부분 구현 참고자료**다. 중간 checkpoint, 소유권 CAS, drift 분류, 재사용 입력 식별은 실제 코드가 있다.
그러나 **v2의 결정론적 제어기·단일 writer·attempt fencing·leader 불변·독립 완료 검증을 대체하지 못한다**. 특히 테스트 gate는 관측 실행과 자기신고가 공존한다.
따라서 runtime 전체 채택보다 **복구 프로토콜과 bounded handoff를 선별 차용**하는 것이 타당하다. 아래 근거는 모두 정적 소스 열람이며, 실행 검증은 하지 않았다.

이하 `scripts/`, `tests/`, `common/`, `templates/`, `.agents/` 경로는 `/tmp/af468/moru-core` 기준이다. `AF:`는 `/tmp/af468/repo` 기준이다. `[추정][INFERENCE]`는 소스에서 도출했으나 재현하지 않은 결과다.

## 2. 기능 대조표

| moru-core 기능 | 근거(file:line) | 참고할 점 | 확인해야 할 한계 | 매핑되는 v2 요구 | 채택 권고 |
|---|---|---|---|---|---|
| **Continuation 영속화** | `scripts/agent_continuation_store.py:37-40,84-109,244-299` | `.moru/runs/<run_id>/continuation.json`을 임시 파일→file fsync→rename으로 교체한다. POSIX에서는 no-follow 디렉터리 FD, private mode를 사용한다. | snapshot이지 이력 원장이 아니다. directory fsync 오류는 무시한다. registry·baseline·packet 전체의 원자적 commit도 아니다. | R2, R9, I7 | **차용**: 저장 절차만 |
| **중간 checkpoint·재개 위치** | `scripts/agent_continuation_checkpoint.py:66-166,225-241,296-358` | `initial/pre_mutation/post_mutation/decision/lifecycle/stop/reconcile` 경계를 지원한다. 첫 미완료 gate는 packet 문구가 아니라 route와 gate ledger에서 재계산한다. | checkpoint phase와 bounded work 설명은 여전히 agent 입력을 포함한다. v2의 event replay와 순수 `next()` 구현은 아니다. | R1–R3, I10 | **차용**: 사실/표시 상태 분리 |
| **Claim·generation CAS** | `scripts/agent_continuation_claim.py:88-139,167-239`; `scripts/agent_continuation_checkpoint.py:296-345` | 짧은 lock 아래 예약→lock 밖 drift 측정→lock 아래 예약 일치 확인 방식이다. checkpoint 쓰기도 owner·resume generation·packet generation을 재검사한다. | 제어기 단일 writer가 아니라 여러 hook 프로세스의 직렬화다. checkpoint CAS를 worker attempt token과 동일시하면 안 된다. | R2, R9, I7 | **차용**: 2단계 claim 구조 |
| **Drift·미완료 mutation 처리** | `scripts/agent_continuation_drift.py:72-168`; `scripts/agent_continuation_claim.py:203-239,256-274` | HEAD·project/rules worktree·required docs·pending mutation을 분리한다. unresolved mutation은 단순 성공으로 복구하지 않는다. | 같은 세션의 stopped run은 일부 drift를 허용하며 verification 요약을 비운다. 이는 이전 gate 증거 전부를 무효화하는 것과 다르다. | R2, R3, I7 | **개념만**: v2 fact로 재표현 |
| **Execution capsule** | `scripts/agent_execution_capsule.py:32-85`; `scripts/agent_execution_capsule_validation.py:38-100`; `scripts/agent_execution_capsule_state.py:251-285` | route·request·preflight·required docs·Git 상태·ledger hash를 묶는다. worker가 startup을 재사용할 조건이 구조화되어 있다. | gate binding fingerprint에서는 mutable worktree·ledger가 의도적으로 제외된다. capsule binding 자체는 완료 대상 tree 증명이 아니다. | R2, R4, I3, I11 | **차용**: immutable handoff manifest |
| **Passed-test 재사용** | `scripts/agent_gate_reuse.py:32-49,77-136,148-162`; `scripts/agent_evidence_inputs.py:37-102` | 기본 키는 project/rules 경로·session·두 tree의 HEAD/fingerprint다. 선택적 `input_paths`는 파일 경로·mode·SHA 또는 symlink target을 해시한다. | dependency 목록은 agent 선언이다. toolchain·환경·외부 입력의 동일성은 `reuse_reason` 확인에 의존한다. 성공 원천의 진실성을 hash가 보장하지 않는다. | R7, R9, I3 | **개념만**: controller cache로 재설계 |
| **관측형 unittest verify** | `scripts/agent_verification_hook.py:27-78,90-139`; `scripts/agent-hook.py:1988-1994` | 실행 전에 기존 성공을 FAIL로 덮고, exit 0·실제 성공·tests>0·입력 불변을 확인한다. terminal 출력만으로 pass를 만들지 않는다. | directory·filename pattern·timeout을 caller가 선택한다. 임의 프로젝트의 고정 acceptance suite를 강제하는 장치는 아니다. manual tests gate도 별도로 존재한다. | R3, R7, R9 | **차용**: receipt 검증 방식만 |
| **Finish gate** | `scripts/agent_finish_check_steps.py:148-192`; `scripts/agent_finish_final_checks.py:29-153`; `scripts/agent-hook.py:909-1005` | route gate 누락·내용 검증·review attestation·workflow validate·diff hygiene·VibeGuard 결과를 합친다. 성공 시 wrapper가 registry를 completed로 바꾼다. | 일반 tests 증거가 실제 실행 receipt여야 하는 것은 아니다. VibeGuard non-Ready는 사유 flag로 수용 가능하다. 독립 controller가 committed SHA에서 재실행하지 않는다. | R3, R7, R9 | **개념만** |
| **“300줄 제한”** | `scripts/agent_review_structure.py:21-42,1041-1095,1118-1134`; `scripts/agent-hook.py:1882-1908` | 실제로는 신규 source 파일 500줄, 변경 파일 review-pressure 300줄, 파일별 추가 300줄, block 120줄의 서로 다른 규칙이다. | 테스트 파일 budget은 3배이며 block 검사는 제외된다. 기존 oversized block은 비증가 시 경고다. caller가 limit 옵션을 바꿀 수 있다. 보편적 300줄 완료 불변식이 아니다. | R7 | **불채택**: 고정 core gate로는 부적합 |
| **Delegation·실제 worktree** | `scripts/agent_delegation_plan.py:109-189,226-255`; `scripts/workflow_dispatch_cli.py:30-94`; `scripts/agent_worktree_session.py:74-148` | owned/forbidden scope·acceptance·integration owner를 검사한다. isolation을 선언한 CLI dispatch는 실제 detached linked worktree를 생성하며 실패 시 shared checkout으로 돌아가지 않는다. | isolation은 선택적이다. overlap 허용은 두 worker의 선언을 근거로 한다. scope별 OS 쓰기 강제나 수십 worker 감독까지 증명하지 않는다. | R4, I5 | **차용**: plan validation 일부 |
| **통합·정리** | `scripts/agent_worktree_integration.py:54-72,129-180`; `scripts/claude_pretool_worktree_integration.py:231-285` | worker의 미커밋 변경과 lead의 materialized bytes가 같은지 확인한 뒤 정리한다. 별도로 finished worktree의 exact clean HEAD에 대한 ff admission이 있다. | 자동 DAG merge 제어기가 아니다. lead에 결과를 누가 반영하는지는 parent 책임이다. ff admission도 worker별 finish와 agent 실행에 의존한다. | R4, R10 | **개념만** |
| **Mailbox** | `scripts/agent_mailbox_store.py:58-115,177-209`; `scripts/agent_mailbox_delivery.py:29-31,78-164` | 제한된 JSON message·TTL·message ID·lease·delivery acknowledgement를 구현한다. prompt 전달과 Stop/다음 prompt ACK를 분리한다. | exactly-once 실행이나 task 완료 증명이 아니다. ACK는 전달 확인이다. 내용은 untrusted context이며 별도 authorization 없이는 실행 권한이 없다. | R2, R4, I3, I5 | **차용**: 전달 프로토콜 |
| **Watchdog·stale recovery** | `scripts/agent-os-watchdog.py:19-41`; `scripts/agent_os_maintenance.py:48-116`; `scripts/agent_run_registry.py:1039-1064,1339-1386` | 기본 1회, bounded cycle이다. owner death·heartbeat age를 보고 run/task를 회수하고 bounded retry·retention을 수행한다. | worker 종료를 확인하는 supervisor가 아니다. task recovery는 PID 없이 시간으로 판정한다. live-looking run도 grace ceiling 이후 회수될 수 있다. | R2, R9, I5, I7 | **개념만** |
| **Claude/Codex/AGY 대응** | `scripts/agent_runtime_session.py:44-52,86-122`; `scripts/codex_pretool_gate.py:1-12`; `scripts/agent_capability_policy.py:13-75`; `common/skills/agent-operating-skill/references/runtime-collaboration.md:23,89-106` | session identity 정규화, 공통 PreTool 정책 재사용, 작업 종류별 sandbox profile, host별 역할 매핑이 있다. | capability profile은 host의 hook/exit-code 관측 능력 표가 아니다. AGY는 일부 수동 절차이며, 공통 command runner는 host hook exit-code 결손을 해결하지 않는다. | I2, I11 | **개념만** |

## 3. v2 설계와의 충돌·보완

### 3.1 상태 전이는 일부 사실 기반이지만, v2의 결정론과는 다르다

가장 유용한 구현은 `first_unfinished_checkpoint()`다. packet의 `first_unfinished`를 권위로 삼지 않고, bound route의 gate 순서와 ledger의 최신 SUCCESS를 다시 읽는다. 에이전트가 “다음은 review”라고 적어 이전 실패를 넘기는 구조는 아니다. v2 §4–§6에서도 **resume 표시값은 projection이고, 진행 위치는 authoritative events에서 재계산한다**는 구분을 더 명시할 가치가 있다.  
근거: `scripts/agent_continuation_checkpoint.py:225-241`.

그러나 그 gate에 들어가는 사실의 품질은 균일하지 않다. 일반 tests validator는 테스트 관련 문구와 명령/수치의 존재를 검사한다. “실행 사실”을 직접 관측하지 않으며, 설명된 skip도 허용한다. `gate-batch`에서 hook-owned로 제외하는 gate는 `review hook`뿐이다. 따라서 **schema-valid tests SUCCESS와 observed tests SUCCESS가 같은 완료 경로에 합류한다**.  
근거: `scripts/agent_finish_gate_doc_test_validators.py:155-240`; `scripts/agent_hook_gate_records.py:51,346-364,523-592`.

v2에서는 이 두 종류를 합치면 안 된다. agent의 check 설명은 routing/advisory로 보존하되, 완료 gate에는 profile/case가 고정한 실행의 controller receipt만 들어가야 한다. moru-core의 optional `verify`는 좋은 receipt 예제지만, 그 존재만으로 manual gate를 관측형으로 승격시킬 수는 없다.

### 3.2 Single writer는 “parent owns ledger”라는 계약과 다르다

moru-core는 project→registry→ledger 순서의 lock을 구현한다. owner 검사와 쓰기를 같은 transaction에 넣어, 검사 직후 다른 프로세스가 run을 바꾸는 race를 줄였다. 이는 단순 정책 문구가 아닌 실제 상호배제다.  
근거: `scripts/agent_run_registry.py:618-702`.

반면 저장 형식은 JSON object 전체 교체다. gate record마다 `prev_hash`를 연결하지 않고, preflight SHA·route fingerprint·entries를 보관한다. 불일치 시 새 ledger를 만드는 경로도 있다. 따라서 **협조하는 여러 writer의 직렬화는 있으나, v2 INV-6의 append-only hash chain은 없다**.  
근거: `scripts/agent_gate_evidence.py:235-285,934-962`; `scripts/agent_execution_capsule_state.py:287-318`.

또한 checkpoint의 owner/generation fencing과 scheduler attempt fencing은 별개다. scheduler의 `transition_task(project, task_id, state)`는 expected attempt나 token을 받지 않는다. `[추정][INFERENCE]` 오래된 worker 실행이 늦게 종료하면, 재배정된 task 상태를 이전 실행이 덮을 수 있다. v2 INV-4의 “이전 token 폐기+프로세스 종료 확인”을 대체할 수 없다.  
근거: `scripts/agent_scheduler.py:117-137,195-218,251-280`; `scripts/workflow_dispatch_launch.py:255-290`.

### 3.3 Test reuse의 키와 권위는 분리해서 평가해야 한다

“코드 파일이 안 바뀌면 테스트를 재사용한다”는 설명은 구현을 지나치게 단순화한다.

- 기본 schema 1 snapshot은 **project와 rules의 HEAD·worktree fingerprint 및 session**을 묶는다. 코드 확장자만 비교하는 방식이 아니다.
- schema 2의 `input_paths`는 선언한 project 파일을 content hash하고, rules에서는 Git이 나열한 non-ignored 파일 전체를 hash한다.
- 빈 목록은 파일 0개가 아니라 전체 non-ignored 파일을 뜻한다. 반대로 작은 non-empty 목록은 그 파일들만 대상으로 한다.
- cross-run reuse는 같은 runtime session·등록된 source run·최신 SUCCESS·입력 snapshot 일치를 요구한다. review·authority·외부 작업 gate는 재사용 대상에서 제외한다.  
근거: `scripts/agent_gate_reuse.py:18,77-136,148-162`; `scripts/agent_evidence_inputs.py:37-89`.

유용한 부분은 **입력 동등성과 재사용 승인 절차를 따로 둔 것**이다. 한계는 입력 목록의 완전성과 성공 원천이다. agent가 import된 설정이나 test helper를 목록에서 빼면 hash가 그 의존성을 알아서 발견하지 않는다. toolchain·external inputs도 자동 식별하지 않는다. `[추정][INFERENCE]` 이 경우 bytes equality가 맞아도 테스트 의미는 달라질 수 있다.

추가로 `EvidenceInputs.valid_record()`는 schema 1에 대해 현재 입력을 다시 확인하지 않고 true를 반환한다. cross-run admission에서는 별도 snapshot 비교가 있지만, 이를 “finish가 모든 과거 성공의 freshness를 검사한다”로 일반화하면 안 된다.  
근거: `scripts/agent_evidence_inputs.py:92-102`; `scripts/agent_gate_evidence.py:534-542`.

`agent_directory_fingerprint.py`는 capsule의 **non-Git root 지원**이다. `.moru`, `node_modules`, root `local`, `.log` 등을 제외하므로 Git committed-tree hash와 같은 의미가 아니다. v2 §9의 controller 재실행을 대체하는 identity로 채택하지 말아야 한다.  
근거: `scripts/agent_directory_fingerprint.py:19-38,41-61,123-139`; `scripts/agent_execution_capsule_state.py:165-203`.

### 3.4 Finish가 끝내는 것과 사용자의 작업이 끝나는 것은 다르다

정상 finish는 required gates를 검사하고 final checks 이후 review attestation을 다시 확인한다. 마지막 검사 도중 tree가 달라졌는데 최초 review SUCCESS가 남는 문제를 막는 재검증은 참고할 만하다.  
근거: `scripts/agent-finish-check.py:474-515,549-581`.

다만 완료 선언 주체는 parent가 호출한 `finish_hook`이다. lower-level check의 exit 0을 받아 registry를 completed로 변경하며, 이 transition 실패의 일부 예외는 삼킨다. v2처럼 독립 제어기가 committed SHA의 clean checkout에서 고정 verify를 실행해 DONE을 유일하게 선언하는 구조는 아니다.  
근거: `scripts/agent-hook.py:932-971,1527-1540`.

Stop과 완료를 분리한 점은 보완 가치가 있다. lifecycle v2의 turn boundary는 run을 interrupted/blocked로 남기고 finish receipt를 만들지 않는다. **사용자에게 질문하거나 세션이 멈춘 사실을 task completion으로 해석하지 않는다.**  
근거: `scripts/agent_run_interruption.py:21-78,126-164`; `scripts/codex_stop_gate.py:90-123`.

### 3.5 메모리 엔진 대신 bounded contract만 차용할 수 있다

packet은 24 KiB, prose는 4 KiB로 제한하고 unknown field·상위 schema를 거부한다. evidence reference는 최대 4개이며 optional freshness 검사는 실제 파일 hash만 확인한다. `verified`라는 과거 평가가 현재 유효성이나 실행 권한을 주지 않는다는 구분도 명확하다.  
근거: `scripts/agent_continuation_packet.py:40-83,96-123`; `scripts/agent_continuation_fields.py:27`; `scripts/agent_evidence_references.py:16-19,143-149`.

이는 v2 §8.3의 handoff artifact로 충분히 차용 가능하다. 반대로 finish의 project-memory closeout과 global lesson/skill learning까지 함께 가져올 이유는 없다. 그 의존은 실제 finish 경로에 있으므로, runtime만 가져온다고 생각하고 연결하면 #316의 메모리 엔진 비범위를 침범한다.  
근거: `scripts/agent-finish-check.py:577-592`; `scripts/agent_finish_check_steps.py:118-146`; 설계 §0.3.

## 4. 회귀·보안 위험

### 4.1 사전 차단 두 규칙과 직접 충돌

moru-core PreTool gate는 workflow entry, structural proportionality, Bash read-only 증명, worktree policy를 사전 판정한다. chain·expansion·명령 종류를 해석하며 effect unresolved도 별도로 취급한다. Agent Flow에 이 guard를 통째로 이식하면 **세 번째 pre-block과 command-effect 분류기가 다시 생긴다**.  
근거: `scripts/claude_pretool_gate.py:4-30`; `scripts/claude_worktree_gate.py:441-473`; AF: `maintainer/regression-ledger/ledger.md:72,100,114,116,298`.

checkpoint의 미리쓰기 요구 역시 도구 실행을 막는 새 gate가 될 수 있다. 기존 #89가 제거한 mutation-boundary와 목적이 다르더라도, recovery까지 checkpoint 성공에 종속시키면 같은 종류의 교착을 재도입한다. 차용 범위는 controller 내부 journal이어야 한다.  
근거: `scripts/claude_continuation_hook.py:73-116`; AF: `maintainer/regression-ledger/ledger.md:87`.

### 4.2 Lifecycle exemption·leader read-only가 일치하지 않음

moru-core는 `start --project`가 protected checkout을 가리키면 거부하고 linked worktree로 다시 시작하도록 안내한다. 반면 Agent Flow의 lifecycle 네 명령은 binding 수립·복구를 위해 좁게 면제되는 계약이다. moru-core의 명령 예외 목록을 합치면 정상 start가 막히거나 새 lifecycle 면제가 늘어날 수 있다.  
근거: `scripts/claude_worktree_gate.py:464-485`; `scripts/claude_pretool_gate.py:2807-2820`; AF: `maintainer/regression-ledger/ledger.md:87,100,298`.

leader 보호도 절대적이지 않다. `MORU_ALLOW_MAIN_CHECKOUT_EDIT=1`이면 worktree denial이 해제된다. 완료 후 ff admission은 agent가 실행하는 Git 명령을 허용하는 방식이다. v2의 “controller만 integration을 쓰고 leader는 DONE 이후 단일 ff”와 권한 구조가 다르다.  
근거: `scripts/claude_worktree_gate.py:520-574`; `scripts/agent-hook.py:1008-1052`.

### 4.3 Worktree trust는 adoption·inode 결속보다 약함

실제 worker worktree의 canonical generated path·top-level·`.git` file·same common dir 검사는 존재한다. 그러나 그 검사를 통과하면 Codex argv에 exact path의 `trust_level="trusted"`를 넣는다. 이것은 Agent Flow의 worker-write 불가 adoption record나 검증 inode 결속과 같은 증거가 아니다.  
근거: `scripts/agent_worktree_identity.py:33-58,86-123`; `scripts/workflow_dispatch_handoff.py:94-106`; AF: `maintainer/regression-ledger/ledger.md:93,96`.

저장 위치도 `.moru/worktrees`로 project 내부다. 현재 v2의 사용자 state 중앙 루트 및 worker 밖 ledger 배치와 충돌하므로 layout을 그대로 가져오면 안 된다.  
근거: `scripts/agent_worktree_identity.py:21-30`; `scripts/support/global_state.py:217-218`; AF: `maintainer/regression-ledger/ledger.md:96-97`.

### 4.4 Hook integrity 실패를 흡수하는 방식은 불채택

공통 PreTool 정책의 unexpected exception은 경고 후 allow다. Codex Stop도 일반 예외에서 allow한다. hook 설정 갱신은 command 문자열·alias를 중심으로 기존 managed hook을 식별한다. 검토한 경로에서는 Agent Flow의 kit-recorded digest 비교와 같은 보장을 확인하지 못했다.  
근거: `scripts/claude_pretool_gate.py:2843-2849,3144-3154`; `scripts/codex_stop_gate.py:125-139`; `scripts/support/codex_setup.py:60-80`.

이는 “복구 명령만 항상 통과”와 다르다. **오류가 나면 일반 mutation도 통과시키는 정책**을 채택하면 #100·#103 계약에 어긋난다.  
근거: AF: `maintainer/regression-ledger/ledger.md:106,115`.

### 4.5 kill -9 이후 재배정이 중복 실행을 막지는 않음

checkpoint가 정상 rename된 뒤 process가 죽으면 packet은 남는다. pre-mutation 뒤 bytes가 바뀌었는데 post-mutation이 없으면 reconcile이 요구된다. 관련 실제 process-kill 테스트 코드도 있다. 다만 이번 검토에서는 실행하지 않았다.  
근거: `scripts/agent_continuation_drift.py:150-168`; `tests/test_agent_continuation_claim.py:105-143,195-221`.

반면 scheduler stale recovery는 queued/running의 timestamp만 본다. launch 경로의 worker subprocess에는 timeout·새 process group이 없고, heartbeat는 부모 thread가 갱신한다. `[추정][INFERENCE]` 부모 kill -9 후 자식이 계속 쓰는 동안 watchdog이 재시도할 가능성이 있다. `attempt` 숫자 증가만으로 이전 프로세스의 쓰기나 늦은 완료를 fence하지 못한다.  
근거: `scripts/agent_scheduler.py:251-280`; `scripts/workflow_dispatch_launch.py:115-128,208-254`.

macOS에서는 PID start token도 완전하지 않다. parent PID는 Darwin API로 찾지만 `_process_start_token()`은 `/proc`만 읽고 실패 시 빈 문자열을 반환한다. `[추정][INFERENCE]` 해당 경로는 PID 재사용을 start time으로 구별하는 v2 계약을 충족하지 못한다.  
근거: `scripts/agent_run_owner.py:165-212,233-246`.

### 4.6 정리의 통합 증명은 제한적

`finalize_worker_worktree()`는 `git diff HEAD`와 untracked 파일을 비교한다. `[추정][INFERENCE]` worker가 금지된 자체 commit을 만들면 clean diff가 되어, 그 commit이 lead에 통합됐는지를 이 함수만으로는 확인하지 못한다. 역할 문구의 “commit 금지”를 cleanup 안전 증명으로 취급해서는 안 된다.  
근거: `scripts/agent_worktree_integration.py:54-72,145-174`; `templates/codex-agents/moru_worker.toml:8-9`.

ignored 파일은 기본 보존하지만 `discard_ignored=True`로 삭제할 수 있다. Agent Flow의 archive digest·ignored ownership 증명 없이 이 옵션을 차용하면 안 된다.  
근거: `scripts/agent_worktree_integration.py:129-174`; 설계 §7.5.

### 4.7 실행·공급망 경계도 그대로 가져올 수 없음

공통 `run_command()`에는 timeout이나 env allowlist가 없다. VibeGuard binary가 없으면 `npx --yes @taehwandev/vibeguard@latest`를 실행한다. worker 환경도 `dict(os.environ)`에서 시작한다. `[추정][INFERENCE]` v2에 그대로 연결하면 검증 도구 version pin과 worker credential 최소화가 깨질 수 있다.  
근거: `scripts/agent_command_runtime.py:44-74`; `scripts/workflow_dispatch_launch.py:331-353`.

## 5. 결론: v2 설계에 추가할 항목과 명시적 기각

### 설계 문서에 추가 권고

1. **§4·§6 — claim과 attempt를 별도 모델로 정의.** 예약 generation, ownership epoch, worker attempt를 구별하고 모든 completion/heartbeat/record API에 expected attempt를 요구한다. 오래된 실행의 exit 0도 거부해야 한다. moru-core의 2단계 claim은 참고하되 scheduler transition API는 복제하지 않는다.

2. **§5·§14.1 — 다중 파일 crash cut 명시.** ledger append, workspace 생성, process spawn, receipt, projection 사이의 각 중단점을 열거한다. “JSON atomic replace”를 전체 transaction이나 power-loss durability로 기술하지 않는다. directory fsync 실패도 `blocked(io)`의 범위인지 결정해야 한다.

3. **§8.3 — bounded semantic handoff schema.** objective·non-goals·accepted decisions·remaining criteria·artifact references를 bounded record로 정의한다. superseded decision과 새 승인 범위는 분리한다. 검증·권한·이전 gate 위치는 handoff 요약에서 상속하지 않는다.

4. **§8.2·§9 — host capability와 execution receipt 분리.** `agent_command_runtime` 같은 subprocess 결과 정규화는 유용하지만, host의 PostToolUse exit-code 지원 여부는 별도 capability다. Claude/Codex/OMP 각각 hook 부재·payload 결손·session identity 부재에서 어떤 경로를 거부하는지 표로 고정한다.

5. **§9 — evidence cache key를 명세화.** command argv·runner/toolchain digest·profile digest·전체 tree hash·관련 환경·외부 freshness를 controller가 고정한다. agent `input_paths`는 성능 힌트일 뿐 완료 증거 범위를 줄이지 못하게 한다. cache hit도 기본 controller 재실행을 대체하지 않는다고 명시한다.

6. **§9 — 검증 시작 시 이전 성공 무효화.** 실행 전 `verification.started`를 남기고, timeout·receipt 부재·0개 테스트·입력 변경이면 성공이 남지 않도록 한다. 모루의 관측형 verify가 제공하는 가장 직접적인 보완이다.

7. **§7.4·§7.5 — 결과 전달과 통합 증명 분리.** bounded worker return, raw stream artifact, merge된 commit 목록, merge 후 verify를 각각 기록한다. clean worker라도 unpublished commit·unsettled run·종료 미확인 process가 있으면 삭제하지 않는다.

8. **§14 — liveness·timeout·회수의 독립 조건.** heartbeat가 없다고 dead로 판정하지 말고, `(pid,start_time,pgid)` 확인 후 종료 또는 unknown으로 남긴다. macOS start-time 획득 실패도 capability 부족으로 표시한다. grace ceiling은 실행 종료 증명이 아니다.

9. **§12·§13 — mailbox와 완료의 분리.** 도입한다면 전달 lease/ACK만 제공한다. message kind·sender·body는 승인 근거가 아니며 task enrollment에는 controller-issued binding이 필요하다. ACK·continuation 시도·worker exit를 DONE으로 승격하지 않는다.

### 명시적 기각

- **moru-core runtime 통째 채택:** v2의 state authority·workspace layout·완료 의미가 다르다.
- **자기신고 tests SUCCESS와 phrase validator를 hard gate로 사용:** 실행 provenance가 없는 성공을 허용한다.
- **“300줄 제한”을 core 완료 조건으로 사용:** 실제 구현도 단일 300줄 규칙이 아니며, caller-adjustable 구조 정책이다.
- **PreTool command-effect/read-only classifier 이식:** 두 pre-block·lifecycle exemption 회귀 계약과 충돌한다.
- **live owner의 시간 만료만으로 재배정:** 이전 worker 종료와 stale-result fencing을 증명하지 못한다.
- **project-local state·trust override·ignored discard 옵션 복제:** Agent Flow의 adoption·중앙 state·cleanup ownership 계약보다 약하다.
- **project-memory/global lesson closeout 연동:** #316 비범위를 침범하며 runtime 안정성의 필수 조건도 아니다.

## 6. 미검증

- 테스트·빌드·moru-core script·watchdog을 실행하지 않았다. process-kill, concurrent claim, zero-test, forged terminal count 테스트는 **코드 존재만 확인**했다. 근거: `tests/test_agent_continuation_claim.py:105-143,388-424`; `tests/test_agent_verification_hook.py:110-133,176-205`.
- Claude/Codex 실제 버전에서 hook matcher·Stop JSON·headless session binding이 동작하는지 확인하지 않았다. AGY 역할 매핑과 수동 mailbox 절차도 문서 계약만 확인했다.
- OS sandbox가 `.moru`·parent ledger·공유 Git refs·host 설정 쓰기를 실제로 막는지는 실행 검증하지 않았다. 환경변수 기반 worker boundary를 OS 보안 경계로 간주하지 않았다.
- 전원 장애·디스크 full·동시 rename·PID 재사용·kill -9 후 자식 생존·stale attempt의 늦은 완료 시나리오는 정적으로 도출했으며 재현하지 않았다.
- 전체 hook 공급망의 digest 관리, 모든 외부 publication 경로, 모든 native worker launcher까지 감사한 결과는 아니다. 특히 **검토한 설정 코드에 digest 검증이 안 보인다는 사실을 저장소 전체의 부재 증명으로 확대하지 않았다**.
- README의 단계 감소율·비용·성공률 숫자는 메커니즘 품질의 근거로 사용하지 않았다. 채택 판단에는 동일한 #409 harness에서 false complete·false block·복구 성공·integrity·비용을 별도로 측정해야 한다.