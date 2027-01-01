## 1. 핵심 판정

**Request Changes.** §18의 “유지”는 계약 보존을 입증하지 못한다. 특히 **integration 단일 run-state와 task별 binding·cleanup 재사용**, **worker 커밋 권한**, **공유 refs 불변식**이 충돌한다.  
v2에서 보완된 daemon 제거·고정 verify·수동 remove 공통 판정은 재지적하지 않았다. 아래는 남은 명세 충돌이며, 실행 시 결과를 확인하지 못한 부분은 `[추정]`으로 표시했다.

**인용 약어:** `D` = `docs/design/agent-flow-v2-design.md`, `L` = `references/v1@b421c977/regression-ledger/ledger.md`, `T` = `references/v1@b421c977/tests/`, `V` = `/tmp/af468/repo/src/agent_flow/`, `H` = `/tmp/af468/arm/arm_compare.py`. guard의 `tests/...::test_...`는 원장의 node id다.

## 2. 원장 충돌 표

| 원장 #N | 계약 요지 | 설계 § | 깨지는 방식 | guard | 대안 |
|---|---|---|---|---|---|
| **#65·#86·#152** | 세션은 검증된 자기 checkout에 결속된다. cwd나 경로 모양으로 인가하지 않는다. | **§7.1·§8.1·§18 — high** | integration만 run-state를 가지는데 worker는 task checkout에서 첫 status로 binding한다(`D:202,239`). v1 binding은 status가 가리킨 **active run의 checkout 하나**를 찾으며, metadata의 `checkout_identity`·`registration_identity`까지 검증한다(`V/core/host_write_boundary.py:520-626,1095-1177`). integration에 binding하면 task 쓰기가 밖으로 판정되고, task에 binding하려면 현재 설계에 없는 task activation 모델이 필요하다. “자기 run만”은 “자기 task checkout만”을 대체하지 못한다. | `tests/test_host_protection_matrix.py::test_binding_records_the_session_for_every_host` — `T/test_host_protection_matrix.py:239-257`; `tests/test_command_runner.py::test_runner_rejects_an_unbound_or_mismatched_active_session` — `T/test_command_runner.py:213-255` | submis…
| **#116·#136·#152** | 명시적으로 재사용한 linked checkout에서는 그대로 실행한다. task 문자열로 남의 checkout에 붙지 않는다. | **§7.1·§18 — high** | “run 시작 시 integration 생성”과 “selector 없음”(`D:202,416`)은 암묵 attach 방지만 해결한다. **기존 checkout의 명시 재사용 계약은 빠졌다.** v1은 adopted checkout에서 `--reuse-existing-worktree`를 실행하면 세 번째 checkout을 만들지 않는다고 단언한다. 새 integration을 항상 만드는 정책은 이 계약을 변경한다. | `tests/test_runner_smoke.py::test_run_reuses_current_worktree_only_with_explicit_consent` — `T/test_runner_smoke.py:1458-1479`; `tests/test_runner_smoke.py::test_run_in_an_adopted_linked_worktree_stays_in_place` — `:2178-2192`; `tests/test_runner_smoke.py::test_implicit_task_selector_never_attaches_to_a_registered_worktree` — `:2218-2231` | 명시적으로 선택한 기존 checkout을 integration으로 사용할 경로를 남긴다. detached/protected/dir…
| **#159·#142** | profile의 base와 target을 각각 적용하고, 실제 분기점은 불변 OID로 기록한다. 없는 base는 거부한다. | **§7.1·§18 — high** | §18은 **integration target pin만** 답한다(`D:420`). 하지만 task의 base를 integration HEAD로 정했을 뿐, 최초 integration을 profile base의 어느 OID에서 만들지 정의하지 않았다(`D:203`). target이 `develop`이라고 해서 `main`에서 시작한 잘못된 코드를 고칠 수는 없다. “integration HEAD”와 “merge-base 앵커”도 같은 개념이 아니다. | `tests/test_worktree_base_commit.py::test_profile_declared_base_wins_over_the_name_list` — `T/test_worktree_base_commit.py:105-129`; `tests/test_worktree_base_commit.py::test_missing_declared_base_is_rejected` — `:188-198`; `tests/test_worktree_base_commit.py::test_base_commit_survives_the_base_branch_moving_on` — `:63-81` | `integration_base_oid`, task 생성 시 `base_oid`, 최종 `target_ref`를 별도 pin한다. 재…
| **#91·#197** | 쓰기 worker는 자기 linked checkout 안에서 실제로 편집·커밋할 수 있고, host 설정은 보호된다. | **§7.2 — high** | “자기 branch와 objects만”(`D:209`)으로는 커밋 경로가 완성되지 않는다. v1은 **worktree 전용 gitdir의 index·HEAD**, shared branch ref·reflog를 위해 `gitdir`, `objects`, `refs`, `logs`를 연다(`V/providers/subprocess.py:968-1001`). 자기 ref의 `.lock`과 갱신에 필요한 경로도 명세에 없다. `[추정]` 문언 그대로 축소하면 `git add`부터 실패한다. | `tests/test_isolation_fail_closed.py::test_provider_sandbox_writes_only_to_the_verified_worktree` — `T/test_isolation_fail_closed.py:523-603`의 writable 양성 단언 | worktree 전용 metadata와 자기 branch/ref-log/lock의 **정확한 허용 집합**을 정의한다. 단, v1의 광범위 refs 허용을 그대로 유지하라는 뜻은 아니다. commit을 controller로 옮기는 방식도 가능하지만 별도 계약 변경이다. |
| **#65·#86·#126·#152·#165** | 인가는 binding·등록·채택 증명에 기반한다. 판정 실패는 빈 상태가 아니며 사전 shell 차단은 두 규칙이다. | **§7.3·§14.1 — high** | index는 `ws.allocated/released` 때만 갱신하고, **부재·버전 불일치만** fallback한다(`D:216`). 올바른 버전의 stale index, ledger append 후 index 교체 전 crash, 같은 경로의 재등록, 두 run의 동시 replace는 처리하지 않는다. v1 survey는 매번 active claim과 등록 identity를 교차 검증한다(`V/core/host_write_boundary.py:1095-1177`). `[추정]` stale 빈 index를 신뢰하면 active 보호가 사라지고, 반대로 손상 자체를 새 shell 거부 조건으로 삼으면 복구를 막는다. | `tests/test_host_write_boundary.py::test_active_run_in_external_worktree_is_not_trusted` — `T/test_host_write_boundary.py:1490` 부근; `tests/test_host_write_boundary.py::test_pre_block_surface_stays_two_rules` — `:2240` 이후; `tests/test_worktree_cleanup_key.py::test_registered_listing_failure_is_…
| **#124·#140·#226** | 같은 lock domain은 어느 checkout에서도 같은 파일을 잡고, lease는 검증한 inode에 결속된다. | **§7.3·§18 — high** | **lock 분리 자체가 #124 위반은 아니다.** 실제 guard도 같은 `worker-claim.lock`의 경로 일치를 검사한다. 문제는 “repo create/remove/integrate, run append, task 없음”(`D:215`)과 “모두 같은 규약”(`D:415`) 사이에 checkout activation·retirement lease와 lock 순서가 없다는 점이다. v1은 checkout shared/exclusive lease와 run-start exclusion을 별도로 쓴다(`V/core/worktrees.py:2792-2913`). 이를 run flock으로 대체하면 #140을 보존하지 못한다. | `tests/test_isolation_fail_closed.py::test_leader_and_linked_worktree_share_one_lock_file` — `T/test_isolation_fail_closed.py:198-211`; `tests/test_worktree_isolation.py::test_file_lease_rejects_path_inode_replacement_after_open` — `T/test_worktree_isolation.py:193-218` | lock별 보호 대상·획득 순서·inod…
| **#91·#140·#211·#293** | cleanup journal은 run·checkout·registration에 결속되고 archive는 봉인된다. 실패·중단 후 재개가 가능해야 한다. | **§7.5 — high** | “기존 cleanup 트랜잭션 그대로”(`D:228`)는 단일 integration run-state와 맞지 않는다. v1 함수는 `run_dir`의 checkout identity·registration·runtime parent가 **삭제할 checkout과 일치**해야 한다(`V/core/worktrees.py:1386-1488`). integration run으로 task를 지우면 거부되고, task마다 v1 run-state를 만들면 “유일 run-state”가 깨진다. 활성 공용 ledger를 task 정리 때 봉인하는 것도 불가능하다. | `tests/test_worktree_cleanup.py::test_cleanup_resume_rejects_journal_replayed_into_recreated_repository` — `T/test_worktree_cleanup.py:1251-1293`; `tests/test_worktree_cleanup.py::test_blocked_cleanup_leaves_the_archived_run_resumable` — `:2375-2404` | task retirement journal과 run archive를 분리한다. task별 `(run, task, attempt,…
| **#91·#126·#129·#142·#159** | 삭제 직전 clean·등록·통합 대상·branch 소유권을 다시 증명한다. 실패 자동 정리에는 kill-switch가 적용된다. | **§7.5·§18 — high** | “evidenced + merged + `worker.exited` 존재”(`D:228`)만으로는 부족하다. v1은 삭제 직전 target을 refresh하고 integration proof를 재검증하며 branch 삭제도 CAS한다(`V/core/worktrees.py:2024-2098,2472-2543`). **task→integration 통합**과 **integration→profile target 통합**은 다르다. 또한 어느 attempt의 exited인지, 이후 재실행이 있는지, 실패 자동 정리와 명시 remove의 kill-switch 차이를 정의하지 않았다. | `tests/test_worktree_cleanup.py::test_cleanup_completes_while_another_checkout_holds_a_provider_lease` — `T/test_worktree_cleanup.py:445-472`; `tests/test_worktree_cleanup_killswitch.py::test_failed_run_cleanup_is_skipped_when_the_kill_switch_is_set` — `T/test_worktree_cleanup_killswitch.py:29-46` | 두 종류의 통합 증명을…
| **#112·#111·#121** | lock 경합에 한해서 **관측 전체**를 bounded retry한다. 정상 빈 stdout·증명된 non-repo와 관측 실패를 구분한다. | **§14.1·§18 — high** | §14.1은 관측에는 optional-lock 억제만 쓰고, retry는 mutation에 배치한다(`D:356,412`). **optional locks를 끄는 것은 관측 오류 재시도를 대체하지 않는다.** v1 guard는 경합 시 HEAD까지 다시 찍는 전체 snapshot 재시도를 명시한다. mutation replay는 부분 효과가 있을 수 있으므로 같은 계약도 아니다. `_git_fact` 재사용만으로 repo-state 분류까지 보존됐다고 할 수 없다. | `tests/test_worktree_isolation.py::test_tripwire_retries_transient_git_lock_contention` — `T/test_worktree_isolation.py:3072-3100`; `tests/test_worktree_isolation.py::test_tripwire_retry_predicate_only_fires_on_lock_contention` — `:3166-3180`; `tests/test_isolation_fail_closed.py::test_repo_ancestor_blocks_the_non_repo_downgrade` — `T/test_isolation_fail_closed.py:104-111`…
| **#89·#165** | 사람이 같은 branch에서 정상 fast-forward한 leader는 worker를 멈추지 않는다. | **§7.2·§18 — high** | INV-3은 run 내내 leader tree와 **refs의 바이트 동일**을 요구하고 refs 전체 digest를 추가한다(`D:150,210`). 이는 §18의 “HEAD 완화 3조건 유지”(`D:422`)와 모순이다. task branch 생성·커밋부터 common refs를 정상적으로 바꾸며, 사용자 pull도 바이트 동일성을 깨뜨린다. | `tests/test_host_write_boundary.py::test_a_normal_leader_pull_does_not_stop_the_worker` — `T/test_host_write_boundary.py:2086-2114`; `tests/test_worktree_isolation.py::test_tripwire_accepts_a_same_branch_advance_the_leader_recorded` — `T/test_worktree_isolation.py:1509` | “worker가 leader를 변경하지 않는다”와 “공유 metadata 전체가 불변이다”를 분리한다. controller가 허가한 task/integration ref 변화와 v1의 사용자 fast-forward 귀속 판정을 반영한다. |
| **#195·#196·#180·#326·#328·#330** | 정확한 host/tool·checkout·run·실행 결과를 보존한다. runner 관측은 정확한 argv·실행 전 baseline을 가진다. | **§8.2·§9·§18 — high** | state root로 저장 위치를 옮기는 것만으로 관측 진실성이 생기지 않는다. §9의 턴 단위 tree 귀속(`D:263`)은 **명령 실행 전 baseline**을 대체할 수 없다. v1은 post-hook baseline이 종료 후 값이라는 한계를 명시하고, `run-command`만 실행 전 값을 보장한다. #195 guard는 현재 `exec` 자체를 검사하지 않아 “matcher 동일”만으로 해당 열린 이슈 해결도 입증하지 못한다. | `tests/test_command_runner.py::test_runner_records_the_exact_argv_and_pre_execution_baseline` — `T/test_command_runner.py:94-114`; `tests/test_record_command_run_hook.py::test_hook_accepts_host_specific_command_tool_names` — `T/test_record_command_run_hook.py:120-124`; `tests/test_io_safety_boundaries.py::test_ambient_git_env_cannot_redirect_changed_files` — `T/test_io…
| **#286·#377** | project gate는 checkout의 locked 환경·`.venv`·명시 명령을 존중한다. | **§13·§9 — high** | §13의 “gate 경로 PATH 탐색 binary 금지”(`D:339`)는 의도적으로 바뀐 #286 계약과 충돌한다. v1은 환경이 없으면 선언된 PATH tool을 유지하고, 명시 `poetry`·`uv`·custom Python 명령도 보존한다. clean verify checkout에는 원래 checkout의 `.venv`·machine config도 자동으로 생기지 않는다. | `tests/test_python_gate_environment.py::test_python_without_project_environment_keeps_declared_path_tools` — `T/test_python_gate_environment.py:68-69`; `tests/test_python_gate_environment.py::test_explicit_python_gate_command_is_preserved` — `:65-66`; `tests/test_python_gate_environment.py::test_runner_uses_checkout_environment_with_leader_profile_declarations` — `:103-133` | trusted kit 실행기 pin과 project toolchain 해석을 구분한다. 프로젝트 환경을 안전하게 준비한 뒤 **해석된 실…

**#122·#123 관련 판정:** `GIT_OPTIONAL_LOCKS=0`을 mutation에도 붙이라는 수정은 회귀다. 반면 fsmonitor/hooks 차단은 별도 문제다. `worktree add`는 `post-checkout`, merge는 `pre-merge-commit`·`commit-msg`를 실행할 수 있으므로, 관측만 보호하면 controller mutation의 실행 표면이 남는다. 자동 관리 mutation에서는 부작용 정책을 명시해야 한다. 사용자 hook을 전역 삭제·설정 변경으로 끄지는 말아야 한다. 근거: `T/test_isolation_fail_closed.py:147-163`, [Git hooks 공식 계약](https://git-scm.com/docs/githooks#_post_checkout), `D:210,223`.

## 3. 설계 내부 결함 표

| 심각도 / 설계 § | 주장 | 반박 근거·실패 시나리오 | 대안 |
|---|---|---|---|
| **high / §7.2** | 자기 branch만 쓰게 열면 커밋 외 ref 조작은 controller만 가능하다. | filesystem 권한은 **같은 ref에 대한 commit과 `update-ref`를 구분하지 않는다**. objects 쓰기도 객체 추가 전용이 아니라 기존 객체 변경·삭제 권한을 포함할 수 있다(`D:209`; `V/providers/subprocess.py:988-1001`). `[추정]` 자신의 ref를 임의 이동하거나 shared objects를 훼손하는 worker는 이 선언으로 막히지 않는다. | 보장을 “허용된 ref 경로 밖 쓰기 방지”로 좁히거나, ref/object 게시를 trusted controller가 수행한다. shell 명령 분류기를 세 번째 pre-block으로 추가하지 않는다. |
| **medium / §7.2·§7.3** | `packed-refs` 쓰기를 금지하면서 일반 linked-worktree 커밋을 지원한다. | **일반 커밋마다 packed-refs 쓰기가 필요한 것은 아니다.** 따라서 금지 자체를 불가능하다고 단정할 수 없다. 다만 loose-ref lock/rename, controller의 pack/prune 동시 실행, 다른 ref backend에 대한 지원 경계가 없다(`D:209,217`). `gc.auto=0`도 명시 gc·다른 프로세스 maintenance 전체를 통제하지 않는다. [공식 worktree 문서](https://git-scm.com/docs/git-worktree#_details)는 refs의 공유와 private gitdir를 구분한다. | 지원 ref backend를 먼저 선언하고, worker가 필요한 loose-ref transaction만 열거나 게시를 controller로 옮긴다. maintenance와 활성 worker의 조율도 정의한다. |
| **high / §6·§9·§13** | sandbox 안 hook이 `af record`로 sandbox 밖 ledger에 append한다. | `af record`를 worker의 자식 CLI로 실행하면 같은 sandbox 제한을 받는다. v1은 provider 실행 전체를 `sandbox-exec`로 감싸며 state-root 쓰기 허용은 없다(`V/providers/subprocess.py:118-145,892-965`). `[추정]` 그대로 재사용하면 record도 쓰지 못한다. 반대로 worker에 ledger 쓰기를 열면 단일 writer·위조 방지가 깨진다(`D:186,263,339`). | foreground supervisor의 IPC 수신부처럼 **sandbox 밖 trusted writer**와 전달 프로토콜을 명시한다. token 소지만으로 hook-origin 사실을 증명하지 말고 receipt·호출 identity를 검증한다. |
| **high / §3·§9·§13** | attempt token은 HMAC(task, attempt)이면서 단일 사용이다. | 같은 attempt가 여러 command·tree·handoff fact를 제출해야 하는데 token은 하나다(`D:110,263,339`). 첫 record가 소비하면 나머지는 거부되고, 재사용을 허용하면 “단일 사용”이 거짓이다. timeout 후 재시도와 record 재전송의 멱등성도 정의되지 않았다. | attempt fencing credential과 fact별 nonce/idempotency key를 분리한다. 같은 command receipt 재전송은 중복 append하지 않고, 이전 attempt credential은 거부한다. |
| **high / §9·§19** | 턴 단위 hash로 병렬 도구의 코드 버전을 귀속한다. | 정의된 record 타입에는 `worker.turn_started/ended`가 없고(`D:166`), 제공 host capability에도 턴 경계·tool-call ID·native subagent 종료 경계가 없다(`D:245-252,263`). 같은 턴에서 테스트와 편집이 겹치면 턴 끝 hash가 **실제로 테스트한 코드**를 뜻하지 않는다. `tree_hash`가 Git tree OID인지 commit SHA인지도 INV-5와 §9 사이에서 섞인다(`D:152,264-265`). | command receipt에 실행 전 input digest와 정확한 identity를 남긴다. 최종 gate는 불변 checkout 재실행으로 판단한다. commit OID·tree OID·workspace digest를 서로 다른 필드로 정의한다. |
| **high / §14.1** | append 전후 crash를 멱등 재실행으로 복구한다. | 행렬에는 **외부 효과 후 receipt append 전** crash가 없다(`D:350-352`). worktree/worker가 이미 생겼는데 레코드가 없을 수 있다. 또 `ws.allocated` 후 경로 부재를 재생성하면 `ws_id`의 inode·등록 identity가 달라진다(`D:111,352`). 이전 generation의 evidence·journal을 그대로 연결하면 #140의 의도가 깨진다. | intent→외부 효과→verified receipt 단계를 구분한다. 미확정 효과는 등록부·프로세스 identity로 reconcile하고, 재생성은 새 workspace generation으로 기록한다. |
| **high / §6·§7.5·§14.1** | SIGKILL 후 attempt+1, exited 기록으로 cleanup을 허용한다. | §4.3은 다음 attempt 전 종료 확인을 요구하지만 행렬은 kill 요청 다음에 attempt+1로 넘어간다(`D:151,354`). leader PID 소멸과 전체 pgid 종료는 다르다. 재부팅·controller crash로 `worker.exited`가 영원히 없으면 §7.5의 삭제 조건도 풀리지 않는다(`D:228,355`). | “종료 요청”과 “전체 writer 종료 확인”을 분리한다. reap 불명은 unknown 유지, 다음 attempt·삭제 금지로 둔다. 재부팅 후에는 boot identity를 포함한 종료 증명을 새 fact로 기록한다. |
| **high / §9·§13·§16.1** | credential은 worker에 새지 않고 controller verify는 안전하다. | read-only credential mount는 **읽기 유출을 막지 않는다**(`D:337`). v1 provider는 인증 사본을 private scratch에 준비하는 패턴이지 secret broker가 아니다(`V/providers/subprocess.py:95-145`). 또한 clean checkout은 권한 격리가 아니다. `[추정]` controller 권한으로 project verify를 실행하면 테스트 코드가 controller secret·ledger에 접근할 경로가 생긴다(`D:264,383`). | credential 비노출을 요구하면 별도 broker와 worker·verify용 sandbox를 정의한다. 그렇지 않으면 “CLI worker에는 인증을 제공하되 기록·산출물 유출을 제한한다”로 위협 모델을 정직하게 수정한다. |
| **medium / §16** | 제시한 CI 세 명령으로 done까지 실행한다. | `start`는 run을 만들고, `run-tasks`는 ready task를 실행하며, `verify-done`은 매핑을 계산한다. 승인·plan 제출·integration을 누가 진행하는지 이 명령열에 없다(`D:181-187,377`). “0=done”을 모든 명령에 적용하면 start의 정상 성공과 충돌한다. | 무인 controller loop를 명시하거나 필요한 전이 명령을 포함한다. 명령 성공 exit와 run terminal exit를 분리한다. |
| **medium / §7.3·§14.2·§16.2** | 수십 task·다중 run에서 자원·비용 상한을 지킨다. | 포트 풀은 **run 범위**, state는 사용자/repo 범위인데 실제 포트·디스크·job budget은 공유된다(`D:218-219,376,384`). `[추정]` 두 run의 포트 할당 충돌과 동시 모델 호출의 budget 초과를 막을 예약·정산 규칙이 없다. cost가 종료 후 관측되거나 `null`일 때 admission을 어떻게 결정하는지도 빠졌다(`D:389-392`). | 호스트 포트 reservation과 job-level 예산 예약을 원자적으로 관리한다. 미가격·미관측 호출의 admission 정책과 병렬 실행의 최대 초과 허용을 선언한다. |
| **medium / §19·§20.1** | v1은 #409 종료까지 동결하면서 L1/L2를 측정한다. | `D:459`의 동결에는 main/kit/harness 구분이 없지만 `:461`은 종료 전 experiment branch의 `arm_compare.py` 확장을 요구한다. **experiment branch 변경 자체는 main 동결과 양립 가능하다.** 다만 `--kit` pin은 shared selector·drive·score 변경까지 고정하지 않는다(`H:1364-1384,3033-3068`). | 동결 대상을 v1 shipped main으로 명확히 하고, 허용한 0단계 PR·실험 harness 변경을 별도 적는다. 기존 arm은 kit뿐 아니라 harness/evaluator SHA도 pin한다. |

## 4. §18 대응표 감사

### 4.1 기본 다섯 영역의 누락

§18 본문에서 인용한 번호 집합과 원장 기본 topic을 실제 집합 차이로 계산했다. **누락은 총 59항목**이다. 모든 누락이 곧 회귀라는 뜻은 아니지만, 항목별로 `유지 / 의도적 변경 / 비적용 / superseded / guard 공백`을 판정하지 않고 §18만 계약 테스트로 삼아서는 안 된다(`D:406,442,460`).

| 영역 | 누락된 원장 항목 | 근거 |
|---|---|---|
| `worktree-leader-isolation` — **5** | **#125, #91, #97, #128, #144** | `L:69-102`. 읽기 불가 sentinel, 탐지 전용 tripwire, 삭제 증명, 안정 slug/명시 selector의 구분이 빠졌다. |
| `hooks-host` — **13** | **#197, #39, #44, #52, #54, #81, #88, #103, #146, #164, #169, #177, #203** | `L:104-120`. host 설정 보호, 관측 hook 비차단·placement, portable launcher, parser 실패 처리 등이 새 launcher·hook의 직접 영향 범위다. |
| `cleanup-archive` — **2** | **#110, #211** | `L:122-125`. raw worktree의 명시 제거·비소유 branch 보존과 봉인 archive/단조 abort 재개가 누락됐다. |
| `evidence-recording` — **4** | **#196, #14, #210, #277** | `L:43-48`. exit null, 상대 경로, concurrent 승인·stale transition, 테스트별 출력 귀속이 빠졌다. |
| `installer` — **35** | **#106, #107, #108, #12, #15, #16, #22, #42, #43, #64, #69, #71, #73, #80, #83, #95, #98, #101, #147, #155, #156, #157, #168, #172, #176, #181, #184, #187, #226, #228, #242, #266, #269, #270, #279** | `L:175-211`. 일부는 비적용일 수 있지만, 새 설치기·hook·launcher·bundle 경로를 도입하므로 “설치 경로 변경 없음” 한 줄로 대체할 수 없다. |

### 4.2 뒤에 보충된 계보도 빠졌다

특히 이 slice에 직접 필요한 것은 **#293·#295·#314, #319–#321, #326–#330, #335·#342·#344·#354, #368·#370·#373·#375, #286·#377·#378·#382·#406**이다. 각각 archive 실패 보존, host 연결 진단, 설치 탐색·symlink 보호, 명령 추출, runner 관측, receipt, launcher origin, evidence 시간창·환경 계약에 해당한다(`L:249-253,308-319,330-342,375-437`). #362·#323을 추가하면서 이 계보를 생략한 것은 “최신 원장 반영”으로 볼 수 없다.

### 4.3 잘못됐거나 과장된 “유지”

- **#112:** 관측 snapshot retry가 mutation retry로 바뀌었다. 동일 계약이 아니다.
- **#124·#140:** lock 경로 일치, inode lease, journal identity를 한 문장으로 합쳤다. 서로 다른 증명이다.
- **#116·#136:** 암묵 attach 금지와 명시 재사용 지원을 혼동했다.
- **#159:** target pin만으로 base override를 보존했다고 표시했다.
- **#165:** 전체 refs 불변식과 정상 leader fast-forward 허용을 동시에 주장한다.
- **#180:** “손상 로그는 차단”은 과도한 요약이다. v1 command evidence reader는 손상 행을 건너뛰면서 유효 행을 보존한다(`T/test_io_safety_boundaries.py:68-85`). 새 authoritative ledger의 손상 차단과 구 관측 미러의 내성을 구분해야 한다.
- **#295:** worker capability 미충족 시 해당 worker를 거부하는 새 정책과, status 연결 카드가 **run 허용을 바꾸지 않는** 기존 계약을 분리해야 한다. `T/test_host_connection_status.py:113-158`은 `blocks_run is False`와 `status_json` 단일 출력을 직접 단언한다.

## 5. 우선순위

### 반드시 고칠 것

1. **identity부터 재설계:** 단일 submission worktree와 task별 실행 권한·retirement identity를 분리한다. 이 결정 없이 binding·run-command·cleanup 이식은 진행할 수 없다.
2. **실제 Git 쓰기 transaction 명세:** index/HEAD/ref/log/lock, shared metadata의 허용 변화, maintenance, mutation hook 정책을 함께 정의한다.
3. **trusted evidence 경로 확정:** sandbox 밖 writer, runner-owned receipt, fact nonce와 attempt fencing, 정확한 baseline을 하나의 프로토콜로 만든다.
4. **장애 행렬 확대:** 효과 후 append 전 crash, stale index, 재등록 inode, kill 후 잔존 자식, archive 후 abort를 포함한다.
5. **§19를 원장 의미로 보강:** N=32 정상 동시 커밋뿐 아니라 adopted checkout, `develop` base, packed refs, 두 run 동시 index 갱신, ambient Git env, signal/null, 손상 행, failed-cleanup kill-switch, archive replay를 고정한다.

### 명시적 기각 후보

- **전체 shared refs 바이트 불변** — linked-worktree 병렬 모델과 양립하지 않는다.
- **attempt token 단일 사용** — fact별 멱등 키와 분리하지 않으면 정상 관측을 막는다.
- **PATH gate 일괄 금지** — #286의 승인된 project-environment 계약을 철회하려는 것인지 결정해야 한다.
- **“기존 cleanup 그대로”** — 현재 run 소유 모델과 맞지 않는다. 보존할 불변식을 명시하고 task retirement로 이관해야 한다.
- **명시 기존 checkout 재사용 제거** — 원장 회귀 금지 범위에서 조용히 삭제할 수 없다.

## 6. 미검증

- 저장소 수정·git 상태 변경·설치·build/test·모델 호출·인증 API 호출은 하지 않았다. 수행한 실행은 **원장 번호 집합 차이 계산**뿐이다.
- seatbelt/Landlock의 실제 권한 적용, headless hook·턴 경계, packed-ref/backend별 커밋, process-group 종료, N=32 지연은 실행 검증하지 않았다.
- 지정된 기준 저장소와 추가 검색 경로에서 `claude_usage.py` 구현을 확보하지 못했다. 따라서 그것이 API-key 비노출 broker라는 §16.1의 근거는 확인되지 않았다.
- 위 보고서의 “불일치”는 읽은 설계·assertion·v1 소스 사이의 정적 판정이다. 실제 우회·데이터 손실을 재현했다고 주장하지 않는다.

[Some lines truncated to 768 chars. Use agent://V2WorkspaceSol:raw:12-12 to read line 12 whole; cut lines run to line 23, each read the same way]