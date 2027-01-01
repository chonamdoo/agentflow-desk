# 적대적 리뷰 — Slice W (§7–§9, §13–§14, §16, §18–§20)

## 1. 핵심 판정

- **Request Changes.** v1의 격리·정리·binding은 모두 "run 1개 ↔ checkout 1개 ↔ `<common>/agent-flow/worktrees/<name>/.agent-flow/runs/*/active`"를 전제로 합니다. v2는 run 1개가 N+1개 worktree를 갖고, ledger를 HOME state root에 둡니다. 그래서 다음 셋 중 하나가 반드시 깨집니다.
  - host 경계와 binding
  - harness `select_checkout`
  - cleanup 트랜잭션
- §18은 이 충돌을 표시하지 않고 "유지"로 적었습니다. 재사용한다는 v1 함수 일부는 v2가 요구하는 인자를 받지 못합니다(base 지정, cleanup 소유자).

## 2. 원장 충돌 표

| # | sev | 원장 | 계약 요지 | 설계 §(주장) | 깨지는 방식(근거) | guard | 대안 |
|---|---|---|---|---|---|---|---|
| L1 | critical | #65·#86·#87(+#152 adopt 거부) | 활성 run 중 leader·sibling 쓰기 차단, identity가 없으면 fail-closed, 경계 기준은 binding | §5 :159 ledger는 state root. §7.1 :202 int가 "유일한 run-state worktree". §8.1 connect→bound | ① v1 경계는 v1 active claim과 meta `checkout_identity=worktree:<name>`만 활성으로 봅니다(`host_write_boundary.py:1282-1336, 1144-1157`). claim이 없으면 survey가 비고(`:1101-1102`) `host_write_boundary_violation`이 즉시 None을 돌려줍니다(`:634-637`). 경계가 통째로 꺼집니다. ② claim을 int에만 두면 binding은 status가 가리킨 active worktree 하나에만 붙습니다(`:557-562`). task worker는 unbound가 되고, tripwire는 건너뜁니다(`worktree-tripwire.py:65-66`). 그러면 §8.1 bound가 불가능합니다. ③ claim을 task마다 두면 `runner_worktrees`가 N+1이 되어 harness error가 납니다(`/tmp/af468/arm/arm_compare.py:1355-1384`). adopt 거부·install 차단(`installation.…
| L2 | high | #140 | 한 checkout의 생성이 다른 checkout의 정리를 막지 않음, lease는 inode에 결속 | §7.3 :215 "현행: 생성·삭제·run 시작이 한 flock" → (a) create/remove/integrate를 repo lock 하나로 | 현행 서술이 사실과 다릅니다. 생성은 `worktree-create.lock`입니다(`worktree_isolation.py:2454`). 정리는 checkout별 inode-bound lease입니다(`worktrees.py:2792-2799, 2853-2862`; `worktree_isolation.py:571-605`). (a)를 적용하면 #140이 없앤 양방향 기아가 돌아옵니다. 또 `_cross_process_lock`은 inode 결속이 없습니다(`:2490-2491`). §18 :415의 "같은 규약" 주장과도 맞지 않습니다 | `tests/test_worktree_cleanup.py::test_creating_one_checkout_does_not_block_retiring_another`(:791), `::test_cleanup_completes_while_another_checkout_holds_a_provider_lease`(:449) | (a)를 기각합니다. 새로 만드는 lock은 run ledger 하나만 두고 `exclusive_file_lease`를 씁니다 |
| L3 | critical | #91·#126·#211(+#140 journal identity) | 미머지·미커밋 checkout은 정리 금지, journal은 run identity에 결속, abort는 단조 | §7.5 :228 "조건은 기존 cleanup 트랜잭션 그대로" | v1 트랜잭션은 checkout당 run 하나를 요구합니다. meta `checkout_identity`와 `run_dir.parent==runtime_root/.agent-flow/runs`를 확인하고(`worktrees.py:1420-1497`), 소유 run이 "유일한 exact active run"이면서 `cleanup_pending` 상태여야 합니다(`:1950-1973`). v2의 task ws에는 이런 run이 없습니다. `af gc`는 run이 끝난 뒤에 돌기 때문에 진입 자체가 불가능합니다. 수동 경로의 통합 증명은 "tip ⊆ **leader HEAD**"입니다(`worktree_isolation.py:1341-1388`). `leader_ff: never`(기본·CI·harness)에서는 영구히 거짓이라 task ws가 쌓이기만 합니다 | `tests/test_worktree_isolation.py::test_remove_refuses_unmerged_and_preserves`(:490), `tests/test_worktree_cleanup.py::test_cleanup_resume_rejects_journal_replayed_into_recreated…
| L4 | high | #159·#142 | profile base/target를 생성·cleanup·runner에 그대로 씀, base는 기록된 커밋 | §7.1 :203 "기존 `worktree create` 재사용 + base=int HEAD", §7.4 :223 "충돌 시 base 갱신(attempt+1)" | `plan_worktree`는 base를 항상 `_default_base_ref`(profile)로 고정합니다(`worktrees.py:180-197, 3144-3147`). int HEAD를 넘길 인자가 없습니다. 충돌 뒤 "base 갱신"은 둘 중 하나입니다. 기록된 base_oid를 바꾸면 guard 위반이고, ws를 다시 만들면 §3 "task당 1개"와 충돌합니다. int ws의 base는 정의되지 않았습니다 | `tests/test_worktree_base_commit.py::test_profile_declared_base_wins_over_the_name_list`(:105), `::test_base_commit_survives_the_base_branch_moving_on`(:63) | int ws는 profile base를 씁니다. task ws에는 `base_oid` 인자를 신설합니다. 충돌하면 새 ws_id를 쓰고 옛 ws는 보존합니다 |
| L5 | high | #116·#136·#152 | linked worktree에서 시작한 run은 새 worktree·브랜치를 몰래 만들지 않음, dirty leader 거부 | §7.1 :201-204 int와 task를 항상 생성, leader = "사용자 checkout" | v1은 "세 번째 checkout이 생기면 안 된다"를 고정합니다(`test_runner_smoke.py:2178`). dirty leader 거부도 고정합니다(:2195). 설계에는 adopt된 cwd에서 `af start`할 때의 동작과 dirty leader 처리가 없습니다 | `tests/test_runner_smoke.py::test_run_in_an_adopted_linked_worktree_stays_in_place`(:2178), `::test_worktree_attach_keeps_the_dirty_leader_guard`(:2195) | `af start`는 common dir의 main worktree에서만 허용합니다. linked·adopted cwd에서는 rc 2를 냅니다. dirty leader는 `--allow-dirty`를 명시할 때만 진행합니다 |
| L6 | high | #29(+#6·#153) | 홈 marker와 중앙 루트를 프로젝트 루트로 오인하지 않음 | §7.1 :202-203 `~/.agent-flow/worktrees/…` 하드코딩, §16 :376 `~/.agent-flow/state` | v1 중앙 루트는 `$XDG_STATE_HOME`을 먼저 씁니다(`worktrees.py:3864-3870`). `managed_worktree_context`는 `.agent-flow` marker에 대해 HOME을 예외로 두지 않습니다(`:3938-3968`). /tmp에서 함수를 복사해 실행했습니다. XDG가 설정되면 `~/.agent-flow/worktrees/repo-abc/int-run1`이 `(HOME,'repo-abc')`로 해석되고, 미설정이면 None입니다. `<repo_id>`도 v1 `_repository_worktree_id`(`:4009-4015`)와 정의가 다릅니다 | `tests/test_cli.py::CliTest::test_python_does_not_treat_user_central_worktrees_as_project_markers`(:9518) | 경로는 `managed_worktrees_root()`로만 만듭니다. state root도 XDG→HOME 순서를 따릅니다 |
| L7 | high | #124·#19·#27 | lock과 상태는 어디서 잡든 같은 자리(common dir에서 유도) | §3·§5 :159 state root는 HOME 또는 `AGENT_FLOW_STATE_ROOT`인데 괄호에는 "(git common dir 쪽)" | v1 상태와 lock은 `--git-common-dir`에서 유도합니다(`run_storage.py:23-37`, `worktree_isolation.py:2473-2486`). v2는 HOME과 env에 의존합니다. harness sandbox의 HOME은 `/root`입니다(`arm_compare.py:2392`). 제어기와 worker hook의 env가 다르면 index·ledger·lock이 서로 다른 파일이 됩니다. §5 문장 자체도 앞뒤가 맞지 않습니다 | `tests/test_isolation_fail_closed.py::test_leader_and_linked_worktree_share_one_lock_file`(:198), `::test_lock_refuses_to_guess_its_path_in_a_git_repo`(:184), `tests/test_cli.py::CliTest::test_python_cli_status_from_managed_worktree_uses_parent_runtime`(:3364) | 활성 state(ledger·index·lock)는 `<common>/agent-flow/v2/`에 둡니다. HOME에는 archive만 남깁니다 |
| L8 | high | #87·#89·#165·#222·#371·#372 | 복구 명령은 항상 통과, 면제는 4개로 고정, own-abort는 설치 launcher 정확 경로만 | §6 :193-194 reconcile·abort는 "항상 통과", §18 :411·:427 "동일 판정 함수" | lifecycle 인식은 argv[0] ∈ {agent-flow, agent-flow-kit} 또는 설치 launcher일 때만입니다(`host_write_boundary.py:2536-2539`). own-abort는 `<leader>/.agent-flow/bin/agent-flow`와 정확히 같아야 합니다(`:818`). `af`는 둘 다 아니므로 drift 상태에서 복구 명령이 막힙니다. `af`를 면제에 넣으면 guard가 실패합니다. `reconcile`은 kill과 재배정을 하는 mutating 명령이라 #165가 철회한 면제 확대와 같습니다. #371은 "worktree 안의 abort는 그 worktree의 run만 닫는다"인데, v2에서는 task worker 하나가 run 전체를 끝냅니다 | `tests/test_host_write_boundary.py::test_lifecycle_exemption_stays_narrow`(:2284), `::test_recovery_command_passes_in_every_blocked_state`(:2316), `tests/test_bound_abort_recovery.py::test_packaged_c…
| L9 | high | #103·#102 | 관측 hook은 PostToolUse에만, 항상 exit 0 | §9 :263 `tree_hash_before/after`와 턴 귀속 | before 값은 PreToolUse 없이는 얻을 수 없습니다. 관측 hook을 PreToolUse에 두는 것은 integrity 위반입니다(`test_hook_integrity.py:363-384`). `worker.turn_*`는 §5 타입 집합(:166)에 없습니다. untracked를 포함한 tree hash는 임시 index에 객체를 쓰는 뮤테이션이라, #123의 관측/뮤테이션 구분이 모호하고 비용은 O(repo)입니다 | `tests/test_hook_integrity.py::test_observation_hook_on_pretooluse_is_detected`(:363), `tests/test_record_command_run_hook.py::test_hook_never_blocks_on_garbage_input`(:148) | 호출 단위 tree hash를 삭제합니다. `worker.exited` 뒤 제어기가 한 번 계산합니다 |
| L10 | high | #146·#142 | setup에 `run_npm_install`을 노출하지 않음, 선언된 config를 복사 | §9 :264 verify는 `worktree add --detach` 임시 checkout에서 실행 | clean checkout에는 의존성과 gitignored machine config가 없습니다. 그대로면 verify가 거짓 차단을 내고, 설치 단계를 넣으면 #146이 지운 "패키지 스크립트 실행"이 gate 경로로 돌아옵니다 | `tests/test_worktree_setup_actions.py::test_npm_install_is_not_an_available_action`(:210), `tests/test_worktree_post_create_setup.py::test_declared_machine_config_is_copied_into_the_worktree`(:50) | verify checkout도 create setup(#142·#362)을 거칩니다. profile이 선언한 고정 bootstrap만 sandbox 안에서 실행합니다 |
| L11 | medium | #180 | ambient `GIT_DIR`·`GIT_WORK_TREE` 무시 | §7.2 :210, §9 hook의 git 호출 | 설계는 fsmonitor와 hooksPath만 추가합니다. 변수 9개 제거(`record-command-run.py:41-53`)는 언급이 없습니다. tree hash는 `GIT_INDEX_FILE`을 일부러 쓰기 때문에 sanitize 순서가 중요합니다 | `tests/test_io_safety_boundaries.py::test_ambient_git_env_cannot_redirect_changed_files`(:105) | 모든 git 호출을 `git_safe` 하나로 거치게 하고, 오염된 env 케이스를 guard에 추가합니다 |
| L12 | medium | #123·#122 | `GIT_OPTIONAL_LOCKS=0`은 관측에만, 뮤테이션에는 붙이지 않음 | §7.2 :210 "관측용 git 호출 전부"에 hooksPath=/dev/null | 관측 명령(status·rev-parse)은 원래 hook을 실행하지 않으므로 사실상 no-op입니다. 실제 위험은 제어기 뮤테이션입니다. int의 `merge --no-ff`(pre-merge-commit·post-merge)와 `worktree add`(post-checkout)가 hook을 실행합니다. repo가 `core.hooksPath=.husky`처럼 추적 경로를 쓰면 worker가 바꾼 hook이 sandbox 밖에서 실행됩니다 [추정: git 동작]. 반대로 뮤테이션에서도 hook을 끄면 사용자의 서명·secret scan 정책을 우회합니다 | `tests/test_isolation_fail_closed.py::test_observation_disables_optional_locks_and_mutation_does_not`(:147) | 뮤테이션의 hook 정책을 명시하고 별도 guard를 둡니다 |
| L13 | medium | #197·#91·#314 | host 설정 dir 쓰기를 HOME·leader·worktree 세 곳에서 거부, worker 쓰기는 자기 worktree에만 | §7.2 :208 sandbox가 없으면 "사후 탐지(tripwire)만", §10.1 :293 `require_write_enforcement:false` 기본, §16.1 :381 Landlock 1순위 | Linux backend는 기준 커밋에 없습니다(설계 :208이 스스로 인정). tripwire는 leader만 보고 unbound/sibling은 보지 않습니다(`worktree-tripwire.py:65-71`, `AGENTS.md:39`). 기본 CI 구성에서는 #197·#91이 탐지도 차단도 없이 빠집니다 | `tests/test_isolation_fail_closed.py::test_provider_sandbox_writes_only_to_the_verified_worktree`(:518), `tests/test_worktree_isolation.py::test_e2e_team_run_next_confines_worker_writes_and_git`(:723) | N>1이고 enforcement가 없으면 기본으로 거부합니다. 문구는 "leader만 탐지"로 정정합니다 |
| L14 | medium | #226·#368 | install과 run은 실제 lock으로 상호배제, launcher 갱신은 active run 종료 뒤 | §15 :368 bundle 사본이 있으면 install 허용 | hook은 bundle이 아니라 leader 설치본에서 실행됩니다(`guard-host-worktree.sh:12-21`). 진행 중 run의 hook 코드가 바뀝니다 | `tests/test_worktree_isolation.py::test_inherited_lease_refuses_a_descriptor_that_holds_no_lease`(:249) | hook·launcher까지 bundle에 넣거나, 완화를 철회합니다 |
| L15 | medium | #39 | 실제 소스의 저가치 주석은 모든 host payload에서 계속 차단 | §20 :450 0단계 "comment-checker 옵션 4"를 버그로 분류 | 옵션 4는 hook 퇴역입니다. 즉 #39 계약 변경이고, #409 B/C arm의 kit hook 집합도 바꿉니다. §18에 #39 행이 없습니다 | `tests/test_comment_checker.py::test_blocks_java_low_value_comment`(:65) | 0단계에서 빼고, 원장 변경으로 승인받아 #409 종료 뒤 진행합니다 |
| L16 | medium | #203·#87 | hook 판정기 예외는 exit 0(데드락 방지) | §7.3 :216 index fallback은 "fail-closed", §22 "hook 예외 시 allow는 회귀 위험" | v1 guard는 판정기가 예외를 내면 exit 0입니다(`guard-host-worktree.sh:52-57`). 설계의 "fail-closed"는 hook 층에서 성립하지 않습니다. 내용이 낡았지만 형식은 유효한 index(생성 직후 사망, v1 runner 병행)는 fallback 조건에 걸리지 않습니다. 그러면 등록된 checkout이 보호 목록에서 빠집니다(현행은 `list_registered_worktrees`, `:1104-1109`) | `tests/test_host_write_boundary.py::test_shell_path_candidates_come_from_path_text_not_shell_syntax`(:974) | index는 active 캐시로만 씁니다. 등록 집합은 항상 git 등록부에서 읽습니다 |
| L17 | low | #295 | host 연결 카드는 표시만 하고 run 허용을 바꾸지 않음 | §8.2 :252 capability가 없으면 해당 host를 worker로 쓰지 않음 | `host_connection.py:175`에 "이 표시는 run을 막지 않습니다"라고 적혀 있습니다. 같은 probe를 gate로 재사용하면 계약이 바뀝니다 | `tests/test_host_connection_status.py::test_status_keeps_its_exit_code_and_one_status_line_on_hostile_diagnostic_input`(:161) | worker capability probe를 status 카드와 분리합니다 |

## 3. 설계 내부 결함 표

| # | sev | 설계 § | 주장 | 반박 근거 | 대안 |
|---|---|---|---|---|---|
| D1 | critical | §3 :110, §6 :193, §14.1 :351 | `token=HMAC(secret,task,attempt)`로 fencing | token이 결정적이고 `worker.started`는 spawn 뒤에 append됩니다. 그 사이에 제어기가 죽으면 ledger에 없는 고아 worker가 유효 token을 쥔 채 남습니다. 재시작한 제어기는 INV-2에 따라 같은 attempt를 다시 spawn하므로 같은 token이 둘이 됩니다. INV-4가 깨지고, reconcile은 pid를 몰라 고아를 찾지 못합니다 | `worker.starting(nonce)`를 먼저 기록하고 token에 nonce를 넣습니다 |
| D2 | high | §13 :339, §1 :47 | "token은 단일 사용", hook 기록은 gate 입력 | hook은 attempt 동안 `af record`를 여러 번 부릅니다. token은 env로 전달되므로 같은 UID의 agent가 읽어 `exit_code=0`을 위조할 수 있습니다. hash chain에는 비밀이 없어 다시 이어 붙이면 됩니다. harness에서는 project와 HOME이 rw입니다(`arm_compare.py:2380, 2392`) | `evidence.command`를 gate 입력에서 뺍니다. gate는 verify 재실행만 씁니다 |
| D3 | high | §9 :264, §7.4 :223 vs §13 :339 | run secret은 읽기 차단, ledger는 worker write scope 밖 | 제어기가 worker가 쓴 테스트·스크립트·hook을 sandbox 밖에서 실행합니다(verify, merge/checkout hook). verify 한 번으로 §13 주장이 전부 무력화됩니다 | verify를 같은 sandbox profile 안에서 실행합니다 |
| D4 | high | §2, §6 :192 | hook→`af record`→단일 writer | provider sandbox는 checkout·gitdir·scratch 밖 쓰기를 모두 막습니다(`providers/subprocess.py:942-975`). hook이 ledger에 쓸 수 없고, daemon이 없으니 IPC로 받을 상대도 없습니다. 또 §12의 "관측 기록 실패는 Decision 불변"과 §14.1의 "append 실패 → `blocked(io)`"가 서로 모순입니다 | `run-tasks`가 run별 socket을 엽니다. hook은 socket에만 쓰고 항상 exit 0입니다 |
| D5 | high | §7.2 :209 | 자기 ref와 objects만 허용, `packed-refs` 금지 | (a) per-worktree gitdir(index·HEAD·logs/HEAD)과 `logs/refs/heads/<b>`가 빠져 있어 `git add`부터 실패합니다. v1 주석 `subprocess.py:966-975`가 바로 이 증상을 적어 두었습니다. (b) Landlock은 `MAKE_REG`·`REMOVE_FILE`을 디렉터리와 그 하위 전체에만 줍니다. `<b>.lock`을 만들 권한을 주면 `refs/heads/` 전체가 열립니다. layer 안에서는 rule이 합집합이라 하위 경로만 read를 막을 수도 없습니다([docs.kernel.org/userspace-api/landlock.html](https://docs.kernel.org/userspace-api/landlock.html)). (c) reftable 저장소에는 ref 파일이 없습니다. (d) stash·tag·notes가 실패한다는 점이 명시돼 있지 않습니다 | ref를 `refs/heads/af/<run>/<task>/head`처럼 task 전용 디렉터리에 둡니다. reftable과 `worktreeConfig`는 감지해서 거부합니다 |
| D6 | medium | §7.4 vs §7.2 | 충돌 시 task를 재작업 | 재작업하려면 worker가 int를 자기 브랜치에 merge해야 하는데, §7.2는 worker의 merge를 금지합니다 | 제어기가 새 ws를 int HEAD에서 만듭니다 |
| D7 | medium | §7.5 vs §7.3 :219 | 디스크 상한 | 정리할 때 ignored 파일까지 검사합니다(`worktrees.py:2126-2176`). `--force`가 금지돼 있어 빌드 산출물이 있는 ws는 영구히 남습니다. int ws와 verify용 임시 ws의 정리 규칙도 없습니다 | 소유 증명된 산출물은 archive 뒤 삭제하는 경로를 둡니다 |
| D8 | medium | §17·§6 | turn 안에서 `run-tasks --until-idle` 실행 | Bash tool timeout(§21 미검증)을 넘기면 감독 프로세스만 죽습니다. `start_new_session` worker는 유효 token을 쥔 채 계속 돕니다 | harness에서는 detach 금지, 또는 상한을 timeout보다 작게 둡니다 |
| D9 | medium | §14.1 :351-353 | 장애 행렬 | "pid 부재 → attempt+1"은 §4.2의 "HEAD/diff 대조 후 판정"과 모순입니다. "index 파싱 실패 → 해당 run만 격리"라고 했지만 index는 repo 단위입니다. ledger가 손상되면 `af abort`가 `run.aborted`를 append할 수 없어, 통과하더라도 완료하지 못합니다(#211) | 행을 §4.2와 일치하게 다시 씁니다 |
| D10 | medium | §16.1 :383 | API 키는 worker에 넘기지 않고 launcher로 감쌈 | `claude_usage`는 PATH 앞에 놓인 usage 기록 wrapper일 뿐입니다(`arm_compare.py:35-37`). harness는 키를 그대로 넘깁니다(:216). §13의 "PATH 탐색 binary 금지"와도 충돌합니다 | 주장을 삭제하거나, 키 broker를 설계합니다 |
| D11 | medium | §16.1 :382 | CI checkout이 leader 역할 | CI checkout은 보통 shallow이고 detached입니다. v1은 이때 attach를 rc 2로 거부하고(#116), 없는 base를 거부하며(#159), shallow에서는 `--is-ancestor` 증명이 실패할 수 있습니다 [추정] | CI 전제 조건(fetch-depth, 브랜치)을 명시합니다 |
| D12 | low | §5 :166, §3, INV-5 | 타입·식별자 정의 | `integration.conflict`, `ws.released`, `evidence.integrity`, `worker.turn_*`, `cost.call`이 타입 집합에 없습니다. 명령표에 `af next`가 없습니다. "registration identity"는 v1에서 worktree 단위 개념입니다(`worktree_isolation.py:2836-2880`). INV-5는 tree hash와 commit sha를 비교합니다 | 정의를 정리합니다 |
| D13 | low | §7.3 / 1라운드 F6 | `max_parallel`은 run 단위 | v1 provider lease는 repo 전역 slot입니다(`worktree_isolation.py:140-150`). `team run-next` 경로와 `run-tasks`가 함께 남습니다 | 상한을 repo 단위로 옮기고 team은 cutover합니다 |
| D14 | low | §20.1 :460 | v1 코드는 복사하지 않고 계약 테스트만 옮김 | guard가 white-box입니다(`W._cleanup_lease`, `boundary._LIFECYCLE_COMMANDS`를 직접 참조). 모듈 구조를 복사하지 않으면 테스트가 통과할 수 없습니다 | 행동(black-box) guard로 다시 씁니다 |

## 4. §18 대응표 감사

**누락된 원장 항목(담당 영역)**
- **worktree-leader-isolation** 32건 중 5건이 빠졌습니다.
  - #91: §7.5의 핵심 근거
  - #97
  - #125: tree hash 계산 시 읽기 불가 파일 처리
  - #128: 같은 common-dir임을 증명한 뒤에만 제거
  - #144
- **hooks-host** 15건 중 13건이 빠졌습니다. 이 slice와 직접 관련된 것은 다음과 같습니다.
  - #197, #81, #88, #146, #164, #169, #177: `af record` launcher 관련
  - #103: L9
  - #203: L16
  - #39: L15
- **cleanup-archive**: #110(leader는 대상 불가, 소유 증거 없는 브랜치 보존), #211(abort 단조) 둘 다 빠졌습니다.
- **installer**에서 빠진 관련 항목:
  - #15(managed worktree는 leader 설치본 사용), #42, #64, #155, #226, #368, #270
  - #228: Stop hook 시간 상한과 L1 Stop gate의 verify 재실행이 충돌. guard `test_stop_guidance_times_out_and_kills_stalled_git_helper`(`test_host_write_boundary.py:630`)
- **evidence-recording**은 4건 모두 빠졌습니다.
  - #196: §9의 `exit_code|null`과 일치하지만 표에 없음
  - #210: CAS와 동시 승인 보존
  - #14: `af export`의 절대경로
  - #277
- **그 밖에**: #293(수동 remove는 archive를 먼저 남김. F4 수정 시 보존 필요), #314·#315(sandbox의 `.agent-flow` 거부, HOME 판정).

**잘못된 "유지" 표시**
- :410 #86·#65 — binding 모델이 run 1개 ↔ N+1 worktree를 표현하지 못합니다(L1).
- :411 #87·#89 — `af`는 인식되지 않고, reconcile을 면제하면 #165를 위반합니다(L8).
- :413 #112 — #112는 tripwire **관측**의 재시도 계약입니다. 설계 문장은 관측 쪽 재시도를 지웁니다. guard `test_tripwire_retries_transient_git_lock_contention`(`test_worktree_isolation.py:3072`).
- :414 #122·#123 — 뮤테이션 쪽 hook 정책이 비어 있습니다(L12).
- :415 #124·#140 — lock이 env에 의존하고, (a) 안이 #140을 퇴행시킵니다(L2, L7).
- :416 #116·#136 — adopted·dirty leader 경우가 빠졌습니다(L5).
- :417 #6·#153·#152 — 경로 하드코딩, `repo_id`가 다름, adopt 거부가 v2 run을 보지 못함(L1, L6).
- :418 #19·#27·#29 — "install 경로 변경 없음"이라 적었지만 §15가 install을 바꿉니다. HOME state는 "leader 쪽 runtime"이 아닙니다(L7, L14).
- #142 — create 경로가 int base를 받지 못합니다(L4).
- #159 — cleanup target이 바뀝니다(L3).
- #167·#180 — ambient `GIT_DIR` 부분이 빠졌습니다(L11).
- :427 #371·#372 — own-abort 판정은 정확 경로를 요구하고 per-worktree 범위가 사라집니다(L8).

**1라운드 지적 반영 상태**
- F4·F5는 반영됐습니다.
- F2(fsmonitor)는 관측 쪽만 반영됐습니다. 뮤테이션 쪽 hook 경로가 남아 있습니다(L12).
- F6(team run-next)은 반영되지 않았습니다.
- "packed-refs/reftable 한계"는 해소됐다고 주장하지만, seatbelt + files backend 조합에서만 부분적으로 성립합니다(D5).

## 5. 우선순위

**반드시 고칠 것**
1. 활성 run 판정의 단일 원천을 정합니다(L1). int만 v1 claim을 갖고 task는 unbound로 두는 안을 명시하고, harness 불변식 guard를 둡니다.
2. 정리 소유 모델을 새로 정의하고(L3), §7.3의 lock 분리 서술을 정정합니다(L2).
3. token에 nonce를 넣고, `af record` 전송 경로를 정하고, `evidence.command`를 gate에서 뺍니다(D1, D4, D2).
4. 제어기가 worker 코드를 sandbox 밖에서 실행하는 경로를 막습니다: verify, merge hook(D3, L12).
5. 경로와 state는 v1 함수로 해석합니다: XDG, common dir(L6, L7).
6. `af` 명령 인식, reconcile, abort 범위를 정합니다(L8).
7. sandbox의 ref 권한 명세를 backend별 실현 가능성 기준으로 다시 씁니다(D5).
8. task ws base 인자를 추가하고 충돌 시 처리를 정합니다(L4, D6).

**명시적 기각 후보**
- §7.3 (a) create와 remove를 같은 repo lock으로 묶는 안
- 호출 단위 `tree_hash_before/after`
- reconcile의 "항상 통과"
- §15의 active run 중 install 허용
- 0단계의 "comment-checker 옵션 4"(버그가 아니라 #39 계약 변경)
- "API 키를 worker에 전달하지 않음" 주장
- `~/.agent-flow/…` 경로 하드코딩

**§20.1 관련: #409 종료 전에 v1 변경을 강제하는 항목**
- 0단계에 #39 계약 변경이 섞여 있습니다.
- 1단계 "기존 runner와 병행"은 v1의 active 판정(경계·install·adopt)이 v2 run을 보도록 고치거나, v2가 v1 형식 claim을 쓰도록 해야 성립합니다. 어느 쪽인지 정해져 있지 않습니다.
- L2에는 `runner_worktrees`·`select_checkout` 정의 변경이 필요합니다. 이것은 공유 채점 코드입니다.

## 6. 미검증
- 실제로 실행한 것은 하나뿐입니다. v1 `managed_worktree_context` 등 함수 원문을 /tmp에 복사해 XDG를 켜고 끈 두 경우를 돌렸습니다(L6). v1 테스트와 빌드는 실행하지 않았습니다.
- `select_checkout`은 기준 커밋이 아니라 `/tmp/af468/arm/arm_compare.py`(실험 branch 사본)에서 읽었습니다.
- 아래 git 동작은 코드와 지식에 근거한 [추정]이며 재현하지 않았습니다.
  - reflog를 쓰지 못하면 ref 갱신이 실패하는지
  - loose ref를 갱신할 때 `packed-refs`를 건드리지 않는지
  - `git status`가 clean filter를 실행하는지
  - 추적 경로 hooksPath의 hook이 merge·worktree add에서 실행되는지
  - seatbelt literal rule로 `.lock` rename이 허용되는지
- 다음 CLI 동작은 측정하지 않았습니다: Claude `-p`의 턴 경계 hook, Bash tool 최대 timeout, `--safe-mode`가 hook을 끄는지, Codex headless hook.
- Landlock 관련 판단은 커널 문서 근거이며 실제 커널에서 시험하지 않았습니다.

[Some lines truncated to 768 chars. Use agent://V2WorkspaceOpus:raw:15-15 to read line 15 whole; cut lines run to line 22, each read the same way]