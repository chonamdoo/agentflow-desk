# 회귀 원장 → v2 대응표 (설계 §18 전수)

기준: `references/v1@b421c977/regression-ledger/ledger.md` 고유 항목 275건 전부. 설계 정본 `docs/design/agent-flow-v2-design.md` §18이 이 표를 인용한다. 기계 판독본은 [`v2-mapping.jsonl`](v2-mapping.jsonl)(같은 내용, `ledger_line`은 원장 줄 번호).

## 읽는 법

- **처분**: `유지`(v2 표면에 계약이 그대로 걸림 → 해당 단계 구현 전에 black-box guard를 먼저 쓴다) · `변경`(v2가 의도적으로 바꿈, 비고에 사유) · `v1잔류`(v1 runner/YAML/publication 전용 표면, B/C/D arm은 v1 그대로 — 6단계 migration에서 재판정) · `비해당`(v1 eval 도구·문서 문구 전용) · `superseded`(원장 안에서 이미 대체됨).
- **단계**: 그 표면이 v2에 처음 생기는 롤아웃 단계(§20). 1단계 PR은 단계 1인 `유지`·`변경` 행의 guard를 RED로 먼저 추가한다.
- **v2 guard**: 제안 이름이다. v1 guard는 white-box라 그대로 옮기지 않고 같은 의미의 행동(CLI·파일·종료 코드) 테스트로 다시 쓴다(§23). 원문 assertion은 `guards-index.md`에서 찾는다.
- `graph-invariant` 비고: 조립형 composition graph(§10 — 모델 §10.1·루프 상한 §10.2·validator §10.5)가 일반 성질로 지켜야 하는 계약. 내장 그래프에 대한 검사는 1단계 kit CI 자체 검사, 임의 그래프 검증은 5단계.
- `⚠` 표시는 설계 공백·충돌(§18.2에 모아 처분)이다.

## 집계

| 처분 | 건수 |
|---|---|
| 유지 | 237 |
| 변경 | 7 |
| v1잔류 | 17 |
| 비해당 | 12 |
| superseded | 2 |

| 단계(유지·변경) | 건수 |
|---|---|
| 1 | 194 |
| 3 | 10 |
| 5 | 36 |
| 6 | 4 |

설계 공백·충돌 표시: 5건. 교차 리뷰: [`docs/reviews/v2-mapping-gpt61-sol.md`](../reviews/v2-mapping-gpt61-sol.md) 13건 반영(비고 `Codex 리뷰 #N`).

## worktree-leader-isolation (43)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#6](../../references/v1@b421c977/regression-ledger/ledger.md#L82) | agent-flow worktree는 관리 루트에만 생성, leader 부모에 형제 폴더를 늘리지 않음 | 유지 | 1 | §7.1·§18 | `tests/test_worktree.py::test_workspaces_land_in_central_root_not_leader_parent` | integration·task ws 모두 plan_worktree 중앙 루트 1단계: start가 integration ws를 만듦(§6) — 생성 안전 계약 적용, task ws 확장만 3단계. Codex 리뷰 #5 |
| [#15](../../references/v1@b421c977/regression-ledger/ledger.md#L181) | managed worktree의 install/run은 설치본·run 상태 미생성, leader 설치본 사용·없으면 차단 | 유지 | 1 | §7.1·§13·§15 | `tests/test_install.py::test_install_inside_managed_worktree_uses_leader_install_or_blocks` | integration ws(1단계)·task ws(3단계) 모두 적용 |
| [#19](../../references/v1@b421c977/regression-ledger/ledger.md#L83) | 프로젝트 내 .codex worktree run은 leader 설치본·leader 쪽 runtime 상태 사용 | 유지 | 1 | §5·§16·§18 | `tests/test_install.py::test_run_from_codex_worktree_uses_leader_install_and_runtime_root` |  |
| [#27](../../references/v1@b421c977/regression-ledger/ledger.md#L84) | run 상태·manifest는 checkout 밖 git-private, managed ws install은 skip | 유지 | 1 | §5·§18 | `tests/test_ledger.py::test_run_state_is_outside_the_checkout ; tests/test_install.py::test_install_in_managed_worktree_writes_nothing` | harness arm의 project .agent-flow 매핑(§5)은 leader 쪽이라 예외(일회용 checkout). r2 G24: 제품 ledger는 runtime root라 사용자 git clean으로 소실되지 않음; 임시 checkout도 runtime root 아래(G22) |
| [#29](../../references/v1@b421c977/regression-ledger/ledger.md#L85) | 홈 worktree 마커는 프로젝트 루트 아님, leader는 common dir, 외부 install은 leader 안 덮음 | 유지 | 1 | §16·§18 | `tests/test_install.py::test_home_worktree_markers_are_not_project_roots` |  |
| [#65](../../references/v1@b421c977/regression-ledger/ledger.md#L86) | active run 중 자기 worktree만 쓰기, leader/sibling 차단, identity 없으면 차단 | 유지 | 1 | §7.1·§7.2·§18 | `tests/test_boundary.py::test_bound_session_cannot_write_sibling_or_leader ; tests/test_boundary.py::test_reads_and_quoted_paths_stay_allowed` | task worker는 unbound 규칙 적용(#86 note 참고) |
| [#73](../../references/v1@b421c977/regression-ledger/ledger.md#L189) | 차단 메시지의 복구 명령은 그 경계 밖에서 실행 가능, worktree 안 catalog 수리 금지 | 유지 | 1 | §5·§6 | `tests/test_cli_lifecycle.py::test_blocked_guidance_command_is_runnable_where_it_points` | next_command의 --worktree selector(§5)가 같은 계약을 진다 |
| [#80](../../references/v1@b421c977/regression-ledger/ledger.md#L190) | 복구 안내 명령은 run 상태를 바꾸지 않는 read-only, Node/Python resolver 입력 동일 | 유지 | 1 | §6 | `tests/test_cli_lifecycle.py::test_drift_refresh_guidance_points_to_read_only_status` | r2 G7(§5·§6): blocked·drift next_command = `af status`(읽기 전용, 관측 fact 기록 없음), pause는 `continue`; approval_command는 status 축 drift·pause에서만 |
| [#86](../../references/v1@b421c977/regression-ledger/ledger.md#L71) | bound 세션은 cwd가 leader여도 leader 쓰기 차단; 경계 기준은 cwd 아닌 binding | 유지 | 1 | §7.1·§7.2·§18 | `tests/test_boundary.py::test_bound_session_cannot_write_sibling_or_leader` | ⚠ 1단계는 worker = bound int ws(r2 G17)라 해소. 3단계 unbound task worker는 G12 — r2 D15 잠정: `run.created.enforcement` fact + 명시 무강제 모드(사용자 확인 필요). N>1 sandbox 기본 거부 유지 |
| [#87](../../references/v1@b421c977/regression-ledger/ledger.md#L72) | 복구 명령(status/abort/worktree list/remove)은 항상 통과, 셸 파싱 write 판정 금지 | 유지 | 1 | §4.1·§6·§7.2·§18 | `tests/test_cli_lifecycle.py::test_recovery_command_passes_in_every_blocked_state` | G1 해결: §4.3·§14.1·§18 동사 정정(v2.2) + AGENTS.md L21 면제 4동사·abort 특권 정정(v2.3, r2 D12). worktree list/remove 통과는 §6 blocked 사유 집합에 기재 |
| [#89](../../references/v1@b421c977/regression-ledger/ledger.md#L87) | 경계 위반 감지가 풀 수 없는 마커로 resume·복구를 막지 않음, 정상 leader pull로 worker 안 멈춤 | 유지 | 1 | §4.1·§4.3·§6 | `tests/test_cli_lifecycle.py::test_recovery_command_passes_in_every_blocked_state ; tests/test_boundary.py::test_normal_leader_pull_does_not_stop_worker` | r2 G2: INV-3′ = v2 무쓰기(§7.2 보호 집합) + 3축 귀속 판정. 정상 pull은 (a)–(d) 통과, attempt 중 drift는 attempt 비소비, 모든 blocked에서 복구 명령 통과(§6) |
| [#91](../../references/v1@b421c977/regression-ledger/ledger.md#L88) | worker 쓰기·git discovery는 자기 worktree만, 미증명 시 중단, 미머지·미커밋 보존 | 유지 | 3 | §7.2·§7.5 | `tests/test_worktree.py::test_worker_writes_and_git_discovery_confined_to_own_workspace ; tests/test_cleanup.py::test_unmerged_or_uncommitted_workspace_is_never_removed` |  |
| [#97](../../references/v1@b421c977/regression-ledger/ledger.md#L89) | tripwire는 leader 변형 없는 탐지 전용, skill 해석은 Python 단일·위임 실패 fail-closed | 유지 | 1 | §4.3·§10.4 | `tests/test_hooks.py::test_tripwire_never_mutates_leader` | skill 해석·record-skill-read hook 부분은 stage 5(§10.4 그대로 둠) |
| [#111](../../references/v1@b421c977/regression-ledger/ledger.md#L73) | git 무응답(timeout·spawn 실패·non-zero)은 빈 사실 금지·fail closed, 빈 stdout 허용 | 유지 | 1 | §4.2·§7.2·§18 | `tests/test_worktree.py::test_git_failure_is_fail_closed_not_an_empty_fact` | continue의 관측 fact·drift_unmeasured(§4.2)가 같은 규칙. non-git disarm·detached 빈 stdout 유지 |
| [#112](../../references/v1@b421c977/regression-ledger/ledger.md#L74) | lock 경합만 스냅샷 단위 bounded retry; 비경합 오류·실제 leader diff는 재시도 안 함 | 유지 | 1 | §7.2·§14.1·§18 | `tests/test_worktree.py::test_only_lock_contention_is_retried_per_snapshot` |  |
| [#116](../../references/v1@b421c977/regression-ledger/ledger.md#L75) | linked worktree run은 새 worktree 몰래 생성 금지, detached·protected rc 2 | 유지 | 1 | §7.1·§18 | `tests/test_cli_lifecycle.py::test_start_from_linked_worktree_reuses_only_with_explicit_flag` | start는 leader만, --reuse-existing-worktree는 integration ws로 유지. 비소유 checkout 정리 금지는 3단계 §7.5. r2 G24: `.agent-flow/` 소실 후 abort→재설치→새 run이 이 플래그로 int ws 채택 |
| [#121](../../references/v1@b421c977/regression-ledger/ledger.md#L76) | non-repo 판정은 상위에 .git 부재 증명시만, 그 외 git 실패는 unknown(무장해제 금지) | 유지 | 1 | §7.2·§18 | `tests/test_worktree.py::test_non_repo_requires_filesystem_proof_else_unknown` |  |
| [#122](../../references/v1@b421c977/regression-ledger/ledger.md#L77) | agent-flow가 읽는 git 출력은 C 로케일 고정, 그 로케일은 worker env로 새지 않음 | 유지 | 1 | §7.2·§13·§18 | `tests/test_worktree.py::test_git_observation_locale_is_pinned_and_not_leaked_to_workers` |  |
| [#123](../../references/v1@b421c977/regression-ledger/ledger.md#L78) | 관측 git은 GIT_OPTIONAL_LOCKS=0, 뮤테이션에는 절대 붙이지 않음 | 유지 | 1 | §7.2·§18 | `tests/test_worktree.py::test_observation_disables_optional_locks_and_mutation_does_not` | v2는 fsmonitor·hooksPath 무력화를 관측·뮤테이션 모두에 추가(§7.2) |
| [#124](../../references/v1@b421c977/regression-ledger/ledger.md#L79) | cross-process lock은 어디서 잡든 같은 파일, common dir 해석 실패는 다른 경로로 접지 않음 | 유지 | 1 | §5·§7.3·§18 | `tests/test_ledger.py::test_lock_path_is_one_file_and_never_guessed` | run ledger flock도 같은 규약(PID 회수 금지) |
| [#125](../../references/v1@b421c977/regression-ledger/ledger.md#L80) | 읽기 불가 파일은 빈 값 아닌 안정 sentinel, skip 대상과 구분·오탐 없음 | 유지 | 1 | §4.3·§18 | `tests/test_hooks.py::test_tripwire_unreadable_file_uses_stable_sentinel` | INV-3 guard인 기존 tripwire 재사용 범위 |
| [#126](../../references/v1@b421c977/regression-ledger/ledger.md#L81) | 파괴·판정 경로의 worktree 조회 실패는 빈 목록 강등 금지(raise), leader 미증명 시 제거 안 함 | 유지 | 1 | §7.5·§18 | `tests/test_cleanup.py::test_listing_failure_never_degrades_to_empty_and_blocks_removal` | 1단계: start가 integration ws를 만듦(§6) — 생성 안전 계약 적용, task ws 확장만 3단계. Codex 리뷰 #5 |
| [#128](../../references/v1@b421c977/regression-ledger/ledger.md#L90) | git 실패 fail-closed·lock 경합만 재시도, common dir 증명 뒤 제거, installed_at 보존 | 유지 | 1 | §7.2·§7.5·§15 | `tests/test_worktree.py::test_git_failure_is_fail_closed_not_an_empty_fact ; tests/test_install.py::test_installed_at_is_first_install_time` | eval layer-boundary oracle guard 부분은 v1 eval 도구 전용이라 비해당 |
| [#129](../../references/v1@b421c977/regression-ledger/ledger.md#L91) | .git 있으면 non-repo 금지, 관측 실패 빈값 강등 금지, 조회·제거는 git 등록부 경로로 판정 | 유지 | 1 | §7.2·§7.5·§18 | `tests/test_cleanup.py::test_lookup_and_removal_use_git_registry_path_not_normalized_name` | fail-closed 관측은 1단계, 등록부 기반 정리 키는 3단계 |
| [#136](../../references/v1@b421c977/regression-ledger/ledger.md#L92) | 암묵 selector는 attach 금지, 명시 attach는 detached·protected·dirty leader 거부 | 유지 | 1 | §5·§7.1·§18 | `tests/test_cli_lifecycle.py::test_implicit_selector_never_attaches_registered_worktree` | task ws는 제어기 명시 생성. 런타임 상태는 쓴 키로 삭제(3단계 정리) |
| [#140](../../references/v1@b421c977/regression-ledger/ledger.md#L93) | lease는 inode 결속·교체 시 fail-closed, 생성이 정리 안 막음, journal은 생성 저장소만 replay | 유지 | 1 | §3·§5·§7.3·§7.5 | `tests/test_ledger.py::test_lease_rejects_inode_or_parent_swap ; tests/test_cleanup.py::test_cleanup_proceeds_while_another_checkout_holds_a_lease` | SPEC 승인 비유실·registration_identity 비유도(§3)·lifecycle lookalike 불신 포함. cleanup 부분은 3단계 |
| [#142](../../references/v1@b421c977/regression-ledger/ledger.md#L94) | machine config carry 안전 규칙·copy 경계; base 앵커는 merge-base 커밋 | 유지 | 1 | §7.1·§18 | `tests/test_worktree.py::test_machine_config_copy_never_overwrites_or_escapes ; tests/test_worktree.py::test_base_oid_survives_base_branch_moving` | worktree create에 base_oid 인자 신설(§18 변경). kill-switch는 실패 run 자동 정리에만 — §7.5에 미기재 1단계: start가 integration ws를 만듦(§6) — 생성 안전 계약 적용, task ws 확장만 3단계. Codex 리뷰 #5 base 의미는 변경: task base_oid = 생성 시 integration HEAD(§7.1, #159). 복사 안전성만 유지 |
| [#144](../../references/v1@b421c977/regression-ledger/ledger.md#L95) | 버려진 낱말 있으면 slug 경고, 위임은 셸 미경유·실패가 run 안 막음, 같은 task slug 안정 | 변경 | 3 | §7.1 | `tests/test_worktree.py::test_workspace_names_are_derived_from_ids_and_stable` | v2 ws 이름은 int-<run>/t-<run>-<task>-<gen>으로 task 문구 slug를 쓰지 않음. 수동 v1 worktree create 경로만 잔류 |
| [#152](../../references/v1@b421c977/regression-ledger/ledger.md#L96) | 경로·등록만으로 checkout 신뢰 금지, 채택 기록은 worker 쓰기 불가, 활성 run 중 adopt 거부 | 유지 | 1 | §7.1·§18 | `tests/test_boundary.py::test_adoption_is_refused_while_a_run_is_active ; tests/test_install.py::test_linked_worktree_install_without_leader_install_is_blocked` | adopt 거부는 integration ws의 v1 claim을 봄. hook 스크립트 checkout 복사 금지 포함 |
| [#153](../../references/v1@b421c977/regression-ledger/ledger.md#L97) | 새 worktree는 leader 폴더 안 금지(중앙 루트), 외부 layout은 채택 기록으로만, 옛 layout 계속 열거 | 유지 | 1 | §7.1·§18 | `tests/test_worktree.py::test_external_layout_requires_adoption_record_and_old_layouts_enumerated` | 형제 폴더 layout은 중앙 루트로 대체됨(원장 계보), 열거·정리 호환은 유지 1단계: start가 integration ws를 만듦(§6) — 생성 안전 계약 적용, task ws 확장만 3단계. Codex 리뷰 #5 |
| [#159](../../references/v1@b421c977/regression-ledger/ledger.md#L98) | profile base·target을 생성·정리·runner에 반영, 미반영 키·없는 base 거부 | 유지 | 1 | §7.1·§18 | `tests/test_cli_lifecycle.py::test_start_pins_profile_base_oid_and_rejects_missing_base` | run.created에 integration_base_oid·target_ref pin. cleanup 대상 판정은 3단계 |
| [#161](../../references/v1@b421c977/regression-ledger/ledger.md#L283) | 새 checkout 중앙 상태 루트, 경로 모양만으로 소유 인정 금지, symlink·공유쓰기 거부 | 유지 | 1 | §7.1 | `tests/test_worktree.py::test_creation_refuses_symlinked_or_shared_write_state_root` | 외부 layout은 adopt 후 attach(#152) 1단계: start가 integration ws를 만듦(§6) — 생성 안전 계약 적용, task ws 확장만 3단계. Codex 리뷰 #5 |
| [#163](../../references/v1@b421c977/regression-ledger/ledger.md#L99) | tripwire 예외는 .DS_Store 하나, 그 밖 tracked/untracked 쓰기·실행 표면 변경은 발화 | 유지 | 1 | §4.3·§18 | `tests/test_hooks.py::test_tripwire_exempts_only_ds_store` |  |
| [#165](../../references/v1@b421c977/regression-ledger/ledger.md#L17) | leader HEAD 완화는 3조건(같은 브랜치·조상·reflog)만; 면제 확장 금지; 사전 차단 2규칙 | 유지 | 1 | §4.3·§6·§7.2 | `tests/test_boundary.py::test_normal_leader_pull_does_not_stop_the_worker` | r2 G2(§4.3·§7.2): 3조건 유지 + (c)는 leader reflog 연속 체인 해석(두 관측 사이 다중 pull 허용), (d) run_commits는 실수 경로 보조 탐지(면제 축소, 보안 경계 아님). HEAD 축 승인 불가. 면제 동사 4개·사전 차단 2규칙 불변 |
| [#167](../../references/v1@b421c977/regression-ledger/ledger.md#L101) | tripwire 캐시는 탐지력 유지(mtime 복원·타 device 불신), backfill은 소유 checkout만 | 유지 | 1 | §4.3·§7.1·§18 | `tests/test_hooks.py::test_tripwire_stamp_cache_never_reduces_detection` | backfill은 3단계. OMP in-session reviewer 비광고는 review 영역(§9)으로 유지 |
| [#180](../../references/v1@b421c977/regression-ledger/ledger.md#L20) | ambient GIT_DIR 무시, 손상 로그·결과는 진단 차단, 손상 cursor fail-open 금지 | 유지 | 1 | §4.2·§5·§14.1·§7.5 | `tests/test_worktree.py::test_ambient_git_env_cannot_redirect_observation` | drift 수용 경로는 superseded by #224(pin 정의로만 재개=§4.2 bundle_invalid). 손상은 test_ledger_corruption_never_reads_as_empty |
| [#218](../../references/v1@b421c977/regression-ledger/ledger.md#L287) | status 경로 표시는 read-only, 무효 대상 생성·복원 금지, legacy·memory 폴더 선생성 금지 | 유지 | 1 | §6·§0.3 | `tests/test_cli_lifecycle.py::test_status_never_creates_or_restores_a_checkout` | memory 디렉터리는 tripwire 제외 유지(test_memory_like_state_dirs_have_single_writer). r2 G7·G22: status는 ledger·claim·checkout 쓰기 없음, 임시 checkout은 runtime root 아래(tripwire 제외 디렉터리) |
| [#226](../../references/v1@b421c977/regression-ledger/ledger.md#L205) | 복구 백업은 판정한 inode만, symlink/FIFO 교체 거부, 상속 lease는 실제 잠긴 fd만 인정 | 유지 | 1 | §15·§5 | `tests/test_install.py::test_recovery_snapshot_binds_the_judged_inode_and_lease_needs_a_held_fd` | install↔run 상호배제(§15)의 전제; pid 회수 금지 #124 |
| [#314](../../references/v1@b421c977/regression-ledger/ledger.md#L253) | sandbox는 checkout .agent-flow 쓰기 차단, install root 탐색은 Python·OMP 동일 경계 | 유지 | 1 | §7.2·§13·§16 | `tests/test_install.py::test_install_root_resolution_matches_omp_and_stops_at_boundaries ; tests/test_boundary.py::test_provider_sandbox_denies_checkout_agent_flow_dir` | sandbox 부분은 3단계(worker). 1단계 verify profile은 allow-list라 `<checkout>/.agent-flow` 거부는 verify checkout에 kit 자산을 복사하지 않는 것으로 성립(r2 G6·§7.1). v2 spool은 .agent-flow-scratch라 차단 대상과 별개 |
| [#315](../../references/v1@b421c977/regression-ledger/ledger.md#L259) | HOME을 정할 수 없으면 install root None, run 시작 검사가 설치본 확인 전 정지 | 유지 | 1 | §16 | `tests/test_install.py::test_run_start_refuses_when_home_cannot_be_determined` | 원장 알려진 빈틈(XDG_STATE_HOME 부재 traceback 등)도 v2에서 같은 정지로 닫아야 함 |
| [#321](../../references/v1@b421c977/regression-ledger/ledger.md#L310) | provider write sandbox는 host 설정 symlink 이름과 resolved target 모두 보호 | 유지 | 1 | §7.2·§13 | `tests/test_boundary.py::test_provider_sandbox_protects_host_symlink_names_and_targets` | Landlock은 inode 기준이라 symlink 이름·target 자연 충족; 구현 guard로 rename/unlink·symlink·미존재 경로를 실제 subprocess에서 검증(r2 G6). 1단계: 제어기 verify·reviewer가 sandbox 안에서 실행(§9). Codex 리뷰 #6 |
| [#323](../../references/v1@b421c977/regression-ledger/ledger.md#L312) | manifest 게시 실패 시 기존 ownership·base 보존, 부분 쓰기가 소유 정보 손상 안 함 | 유지 | 1 | §5·§7.1·§18 | `tests/test_worktree.py::test_manifest_publish_failure_preserves_ownership_and_base` | 1단계: start가 integration ws를 만듦(§6) — 생성 안전 계약 적용, task ws 확장만 3단계. Codex 리뷰 #5 |
| [#362](../../references/v1@b421c977/regression-ledger/ledger.md#L359) | local skill 사본은 create·재사용·adopt에 전달(.env·symlink 제외), 정상 사본은 정리 허용 | 유지 | 3 | §7.1·§7.5 | `tests/test_cleanup.py::test_local_skill_copy_reaches_checkout_without_secrets_and_does_not_block_cleanup` | ⚠ 설계 미기재: 수동 --allow-unmerged force 삭제 계약의 존폐. §7.5는 수동 remove도 같은 판정(미머지 보존) |

## hooks-host (28)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#39](../../references/v1@b421c977/regression-ledger/ledger.md#L109) | 생성 artifact·git 내부·메모리 경로는 comment-checker 제외, 실제 소스 저가치 주석은 전 host 차단 | 유지 | 1 | §13·§20 | `tests/test_hooks.py::test_comment_checker_skips_generated_paths_but_blocks_low_value_source_comment` | 설치 hook으로 유지. 옵션 4(#472)는 #409 뒤 계약 변경(§20). spool `.agent-flow-scratch/`도 제외 대상 |
| [#42](../../references/v1@b421c977/regression-ledger/ledger.md#L184) | managed hook은 cwd 독립 명령으로 host별 1회 등록, 사용자 custom hook 보존 | 유지 | 1 | §13 | `tests/test_hooks.py::test_managed_hooks_register_once_cwd_independent_and_keep_custom_hooks` | 신규 spool PostToolUse·SessionStart render hook도 동일 규칙 |
| [#44](../../references/v1@b421c977/regression-ledger/ledger.md#L110) | custom hook 신뢰 등록 금지, 실제 HOME Codex 설정 불변, broad trust·trusted_hash 금지 | 유지 | 1 | §13 | `tests/test_install.py::test_installer_never_adds_broad_codex_trust_or_trusted_hash` | installer 전반 재사용(§13) |
| [#52](../../references/v1@b421c977/regression-ledger/ledger.md#L111) | OMP hook은 root context를 보이게·반복 주입 금지; hidden 주입 방식도 제거됨 | superseded | — | — | — | by #54 (root-context 주입 자체를 제거, 계보 '대체·역전된 계약') |
| [#54](../../references/v1@b421c977/regression-ledger/ledger.md#L112) | OMP context hook은 root context 주입 금지, 자기 잔여 메시지만 제거, 사용자 메시지 보존 | 유지 | 1 | §13·§8.3 | `tests/test_install.py::test_omp_context_hook_injects_nothing_and_removes_only_its_residue` | §8.3 render 재주입을 OMP context hook에 얹지 않는다(root context 주입과 구분) |
| [#64](../../references/v1@b421c977/regression-ledger/ledger.md#L186) | 손상 kit metadata·미검증 skill·실행 파일 fail-closed, gate --root는 인가 루트만 | 유지 | 1 | §13 | `tests/test_hooks.py::test_gate_rejects_project_without_valid_kit_metadata` | §13 sha256 pin 원칙과 일치 |
| [#81](../../references/v1@b421c977/regression-ledger/ledger.md#L113) | 도구 선언 cwd·가상 쓰기 대상으로 경계 우회 불가, run 시작 실패 시 binding·active 표식 잔류 금지 | 유지 | 1 | §7.2·§7.1 | `tests/test_cli_lifecycle.py::test_failed_start_leaves_no_claim_or_binding` | v2 `af start` 실패 시 integration ws의 v1 claim·ws 잔류 금지까지 포함. 가상 쓰기 대상 guard도 이관 |
| [#88](../../references/v1@b421c977/regression-ledger/ledger.md#L18) | 명령별 쓰기 추측·launcher trust·풀 수 없는 마커 금지; tripwire는 탐지 전용 | 유지 | 1 | §1·§6·§7.2 | `tests/test_boundary.py::test_recovery_command_passes_in_every_blocked_state` | G1 해결(r2 D12): 복구 명령 집합 = status/continue/abort + v1 worktree list/remove, 모든 blocked 사유에서 통과(§6). Node/Python hook parity 포함 |
| [#100](../../references/v1@b421c977/regression-ledger/ledger.md#L106) | hook 무결성 gate는 leader snapshot 전, install hash 세탁 금지, tripwire 탐지 전용 | 유지 | 1 | §13·§15·§4.3 | `tests/test_hooks.py::test_hook_integrity_violation_is_judged_before_leader_snapshot` | 새 hook(spool·SessionStart render)도 MANAGED 목록 경유. marker·prompt honesty guard는 v1잔류(6단계) |
| [#103](../../references/v1@b421c977/regression-ledger/ledger.md#L115) | hook 무결성은 기록과 다르면 위반·자동 복구 없음, 관측 hook은 PostToolUse만, 복구 명령 항상 통과 | 유지 | 1 | §13·§6·§1 | `tests/test_hooks.py::test_recovery_commands_survive_a_hook_integrity_violation` | nonce 불일치 gate 결과 비green → attempt token fencing(§4.2)로 대응. marker 관련 guard는 v1잔류 |
| [#146](../../references/v1@b421c977/regression-ledger/ledger.md#L116) | 셸 쓰기 범위 사전 추측 가드 부활 금지, tripwire는 leader만, symlink node_modules는 논리 경로 | 유지 | 1 | §7.2 | `tests/test_boundary.py::test_tripwire_watches_only_the_leader_and_resolves_symlinked_node_modules` | run_npm_install 미노출·`Why:` 한 줄 비은폐(comment-checker)도 유지 |
| [#160](../../references/v1@b421c977/regression-ledger/ledger.md#L16) | OMP Bash 결과는 명시적 성공만 exit 0; running·timeout은 성공 아님 | 유지 | 1 | §8.2·§9 | `tests/test_hooks.py::test_omp_bash_result_maps_to_exit_zero_only_on_explicit_success` | before_agent_start 승인 turn 라우팅은 superseded by #162. spool exit_code는 불명확 시 null |
| [#169](../../references/v1@b421c977/regression-ledger/ledger.md#L118) | 보호 브랜치 판정은 선언 cwd 사용하되 leader 복귀 형태 차단, drift 재기준선은 status 축만 | 유지 | 1 | §7.2·§4.2·§4.3 | `tests/test_hooks.py::test_protected_branch_guard_blocks_paths_back_to_the_leader` | r2 G2·G7: status 축 ack = `continue --approve`, token은 `leader.observed{observation_seq, report_digest}`에 결속(보고된 상태만 재기준선), `authorized_by` 사람; ack 시 1단계 binding `leader_snapshot` 재캡처; worker 거부는 best-effort. HEAD 축 승인 금지 유지 |
| [#177](../../references/v1@b421c977/regression-ledger/ledger.md#L119) | hook은 portable launcher와 pin된 격리 인터프리터로만 실행, 하드코딩 경로·PATH 의존 금지 | 유지 | 1 | §13 | `tests/test_hooks.py::test_managed_hooks_route_through_portable_launcher` | test_no_unpinned_executable_in_gate_path(§18)와 같은 원칙 |
| [#195](../../references/v1@b421c977/regression-ledger/ledger.md#L107) | hook matcher·command tool 목록은 host 셸 tool 이름 전부 포함, 정확 일치 alternation만 | 유지 | 1 | §6·§13 | `tests/test_hooks.py::test_hook_accepts_host_specific_command_tool_names` | G1 해결: spool PostToolUse hook matcher가 대상(§6·§18.1). Python/JS parity 유지 |
| [#197](../../references/v1@b421c977/regression-ledger/ledger.md#L108) | host 설정 디렉터리는 HOME·leader·worktree 모두 provider 쓰기 거부, 등록 파일 목록 불변 | 유지 | 1 | §7.2·§13 | `tests/test_boundary.py::test_worker_sandbox_denies_host_config_dirs_under_home_leader_and_worktree` | Landlock·seatbelt worker sandbox 둘 다 적용(.devin 포함). 1단계: reviewer·verify Landlock profile(allow-list, HOME 비허용 + provider state home을 run scratch로, r2 G6). Codex 리뷰 #6 |
| [#203](../../references/v1@b421c977/regression-ledger/ledger.md#L120) | fd 리다이렉션 문법은 경로 후보 아님, 닫히지 않은 인용은 판정 불가, hook은 예외로 죽지 않음 | 유지 | 1 | §7.2 | `tests/test_boundary.py::test_shell_path_candidates_come_from_path_words_not_shell_syntax` | hook 판정기 예외 exit 0 원칙(§7.2)과 일치 |
| [#215](../../references/v1@b421c977/regression-ledger/ledger.md#L298) | prose 정책은 gate 아님; 3번째 사전 차단·write-target 표·test bypass 추가 금지 | 유지 | 1 | §7.2·§6 | `tests/test_boundary.py::test_pre_block_surface_stays_two_rules` | lifecycle 명령 installer repair 금지, unknown ownership byte-exact 보존 |
| [#228](../../references/v1@b421c977/regression-ledger/ledger.md#L206) | 신규 설치 root 미변경, migration bytes 보존, Stop hook 시간 상한, plugin 자동등록 금지 | 유지 | 1 | §9·§13 | `tests/test_stop_gate.py::test_stop_gate_respects_time_cap_and_discards_partial_output` | Stop hook은 ledger fact만 읽음(§9); install 부분은 test_install.py 동명 guard |
| [#270](../../references/v1@b421c977/regression-ledger/ledger.md#L210) | install은 tracked .gitignore 미수정, guard는 사전 판정·tripwire만, 사후 재판정 금지 | 유지 | 1 | §7.2 | `tests/test_boundary.py::test_finished_command_is_not_rejudged_by_its_own_state` | base 경고는 base·exit code 불변(§7.1); comment-checker guard는 #39 축 |
| [#295](../../references/v1@b421c977/regression-ledger/ledger.md#L251) | host 연결 카드는 표시만·run 허용 불변, host 설정 읽기 전용, 위조 설치가 leader guard 해제 불가 | 유지 | 1 | §8.2 | `tests/test_hooks.py::test_host_connection_card_is_display_only_and_keeps_status_exit_code` | §8.2 worker capability probe와 별도 유지. 3 host 보호 행렬(pre-block·tripwire·binding) 동일 |
| [#318](../../references/v1@b421c977/regression-ledger/ledger.md#L307) | 일반 숫자 429를 rate limit으로 분류 금지, 실제 진단만 식별, provenance 위반은 그대로 유지 | 유지 | 1 | §9 | `tests/test_review.py::test_rate_limit_classifier_requires_diagnostic_context` | multi_review launcher 재사용. review_unavailable 판정 분류에 영향 |
| [#319](../../references/v1@b421c977/regression-ledger/ledger.md#L308) | payload 명령 키가 여럿이어도 선언 우선순위로 같은 명령 추출, PYTHONHASHSEED 무관 | 유지 | 1 | §7.2·§4.3 | `tests/test_hooks.py::test_command_key_priority_is_independent_of_hash_seed` |  |
| [#327](../../references/v1@b421c977/regression-ledger/ledger.md#L316) | Codex continue guidance는 일치하는 일회성 runner receipt로만 열림, 위조·재사용·만료 거부 | 유지 | 1 | §6·§8.2 | `tests/test_hooks.py::test_codex_continue_guidance_requires_a_matching_runner_receipt` | receipt 없어도 continue 자체는 정상 실행. Claude·OMP exit code 경로 유지 |
| [#328](../../references/v1@b421c977/regression-ledger/ledger.md#L317) | 연결 카드는 그 host로 표시된 기록만 실행 관측으로 셈, recorder는 정확한 --host만 관리 hook 인정 | 유지 | 1 | §8.2·§9 | `tests/test_hooks.py::test_execution_is_attributed_only_to_its_explicit_host` | spool 레코드에 host 표기. binding host 보충 시 기존 guidance·scope 보존 |
| [#371](../../references/v1@b421c977/regression-ledger/ledger.md#L391) | bound 자기 abort는 drift 전 허용, bare abort 특권 없음, worktree abort는 자기 run만 | 유지 | 1 | §6 | `tests/test_cli_lifecycle.py::test_bound_own_abort_recovers_only_its_run_and_task_ws_abort_cancels_attempt` | §6: run abort는 leader/integration만, task ws는 attempt cancel. argparse 축약 거절·새 pre-block 금지 |
| [#372](../../references/v1@b421c977/regression-ledger/ledger.md#L396) | 설치 launcher는 bare agent-flow보다 엄격히 판정되지 않음, 명령 자리 밖 launcher는 R1 | 유지 | 1 | §6 | `tests/test_boundary.py::test_installed_launcher_is_never_judged_stricter_than_the_bare_name` | r2 G9: `af` 이름 집합 {agent-flow, af} 열거, 동사 4개 불변, 이름 충돌 위험 수용. linked worktree CLI의 다른 checkout 선택 금지 유지 |
| [#373](../../references/v1@b421c977/regression-ledger/ledger.md#L400) | 확장·인용·리다이렉션 대상 낱말은 예약어 아님, glob 괄호·;; 뒤 case 패턴은 명령 자리 아님 | 유지 | 1 | §7.2 | `tests/test_boundary.py::test_only_literal_words_are_read_as_shell_keywords` | 두 pre-block·네 lifecycle 면제 불변 |

## approval-spec (10)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#118](../../references/v1@b421c977/regression-ledger/ledger.md#L60) | SPEC 미충족은 verdict 무관 완료 차단, 종류별 증거만 인정, 비어있지 않은 task의 none 거부 | 유지 | 1 | §9·§4.1 | `tests/test_evidence.py::test_spec_evidence_requires_kind_specific_proof_and_rejects_none` | test:는 제어기 재실행 JUnit/TAP 동명 테스트로 강화. #286: uv run pytest 인식·python -c/echo/수집 비승격은 라우팅용 명령 분류에 유지 |
| [#134](../../references/v1@b421c977/regression-ledger/ledger.md#L63) | SPEC 증거 미충족이면 approve여도 완료 불가, 종류별 증거만 충족, 원장 어긋나면 fail-closed | 유지 | 1 | §9·§4.1·§5 | `tests/test_evidence.py::test_unmet_spec_blocks_done_despite_reviewer_approvals` | capture 뒤 task 교체·원장 변조는 ledger hash chain 불일치→blocked(ledger_corrupt). fence 안 spec-items 비기록 유지 |
| [#137](../../references/v1@b421c977/regression-ledger/ledger.md#L64) | 래퍼가 모르는 명령은 stdin과 함께 Python CLI로 전달, help만 실행은 승인 증거·위반 아님 | 유지 | 1 | §6 | `tests/test_install.py::test_launcher_forwards_unknown_commands_and_stdin_to_python_cli` | v2 새 동사(plan submit·run-tasks 등)가 Node 래퍼를 거쳐 Python CLI에 닿아야 함 |
| [#151](../../references/v1@b421c977/regression-ledger/ledger.md#L65) | launcher는 실행 시 env로 인터프리터 교체 불가, 내용·인터프리터 교체는 무결성 gate가 탐지 | 유지 | 1 | §13·§15 | `tests/test_install.py::test_launcher_ignores_env_interpreter_and_detects_replacement` | kit 등록 파일은 cleanup 비차단·사용자 수정본 차단은 v2 정리 계약(3단계)에 적용. 채팅 승인 hook 부활 금지 |
| [#162](../../references/v1@b421c977/regression-ledger/ledger.md#L284) | 초기 SPEC 무승인 baseline, delta만 대화 승인 뒤 run-local confirm; 변조 거부 | 유지 | 1 | §9·§13·§4.1 | `tests/test_approval.py::test_initial_spec_is_baselined_without_separate_confirmation` | 미표시 design value 묵시 승인 거부, 은퇴 human-provenance hook 복원 금지 |
| [#222](../../references/v1@b421c977/regression-ledger/ledger.md#L61) | 승인 밖 행동 변경(새 거부·호환 축소·API/schema)은 사전 사용자 승인; 사전 차단은 2규칙 | 유지 | 1 | §6·§7.2 | `tests/test_boundary.py::test_pre_block_surface_stays_two_rules` | G1 해결(r2 D12): AGENTS.md L21 면제 4동사로 정정. v1 4개 면제 초과 사전 승인 요구는 plan/spec 승인 경로(§9 spec.delta_confirmed)로 대응, shell 차단 규칙 추가 금지. Codex 리뷰 #9 |
| [#290](../../references/v1@b421c977/regression-ledger/ledger.md#L24) | merge 승인 추가 시도 토큰은 표시 artifact 결속, next_command에 --approve 금지 | 유지 | 1 | §5·§7.4 | `tests/test_approval.py::test_next_command_never_carries_the_approve_token` | pr-watch merged 경로는 v1잔류(6, PR run — D-G14 잠정). 완료 도달·재작업 상한은 graph-invariant(§10.2·§10.5) |
| [#291](../../references/v1@b421c977/regression-ledger/ledger.md#L67) | 토큰은 approval_command에만, next_command 실행은 같은 pause 유지, 표시 artifact만 승인 | 유지 | 1 | §5·§6 | `tests/test_approval.py::test_next_command_can_approve_only_the_displayed_artifact` | §5 status_json v1 바이트 호환·token을 (run, step attempt, artifact digest)에 결속. binding은 줄 머리 next_command:만 |
| [#294](../../references/v1@b421c977/regression-ledger/ledger.md#L250) | merge-approval은 표시 artifact 승인까지 merge 전 정지, default는 GitHub 승인 요구 | v1잔류 | 6 | §7.4·§10.8 | `6단계 이관 시 tests/test_composition.py::test_merge_approval_node_pauses_until_displayed_artifact_is_approved` | v1 full-feature YAML·publication 표면. GitHub APPROVED 무조건 요구는 2026-10-18 조건부 readiness로 변경(계보); 6단계 PR run(D-G14 잠정, 사용자 확인 필요) |
| [#322](../../references/v1@b421c977/regression-ledger/ledger.md#L311) | merge 뒤 manual SPEC 승인은 live HEAD 일치 시만, CI 승인이 완료 run을 되돌리지 않음 | v1잔류 | 6 | §7.4·§10.8 | `6단계 이관 시 tests/test_approval.py::test_postmerge_manual_approval_requires_live_matching_publication` | publication·pr-watch는 v1 표면. v2 DONE 후 push-watch 이관 시 재판정; 6단계 PR run(D-G14 잠정, 사용자 확인 필요) |

## evidence-recording (21)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#14](../../references/v1@b421c977/regression-ledger/ledger.md#L46) | gate 출력·추적 artifact·문서에 로컬 절대 경로 금지, repo 상대 경로로 기록 | 유지 | 1 | §9·§16.1 | `tests/test_evidence.py::test_gate_output_and_export_paths_are_repo_relative` | 설계 미명시. evidence.verify 출력·`af export` 아티팩트에 적용(외부 worktree 경로 예외 유지) |
| [#196](../../references/v1@b421c977/regression-ledger/ledger.md#L45) | exit code 미수신은 0이 아닌 null로 기록; Devin 성공 신호는 DEVIN_PROJECT_DIR 아래서만 | 유지 | 1 | §6·§9 | `tests/test_hooks.py::test_spool_missing_exit_code_is_null_not_zero` | spool hook·evidence.command `exit_code\|null`. red-observed gate 부분은 tdd modifier(5단계)에서 재판정, #326 참조 |
| [#205](../../references/v1@b421c977/regression-ledger/ledger.md#L387) | feedback-only gate 생략은 seam·강제 둘 다 있을 때만, RED/GREEN은 정확 명령·실제 exit | v1잔류 | 6 | §9·§10.8 | `6단계 이관 시 tests/test_composition.py::test_feedback_only_skip_requires_seam_and_feedback_enforcement` | diagnosing-bugs·bugfix YAML 전용. v2는 evidence.command가 gate 아님—이관 시 제어기 재실행 기준 |
| [#210](../../references/v1@b421c977/regression-ledger/ledger.md#L47) | 동시 manual SPEC 승인 모두 보존, 낡은 전이 커밋 금지, push-watch 재생, OMP WAL 포함 | 유지 | 1 | §5·§9 | `tests/test_ledger.py::test_concurrent_spec_approvals_are_both_preserved_and_stale_append_is_rejected` | v2는 approval.spec_item append + expected_prev_hash CAS로 표면 보유. push-watch 재생·OMP WAL 스냅샷은 v1잔류(6단계) |
| [#262](../../references/v1@b421c977/regression-ledger/ledger.md#L338) | min_trials는 scenario별 객체로 판정·오류 보고, --review-trials는 review만 줄임 | v1잔류 | 6 | §15 | `6단계 이관 시 tests/test_composition.py::test_release_gate_trials_are_required_per_combination` | v1 168 unit 릴리스 gate(phase_eval_compare). §15 composition 기준 이관 때 재판정 |
| [#277](../../references/v1@b421c977/regression-ledger/ledger.md#L48) | eval 리뷰 증거 테스트 명령은 테스트별 파일 귀속 출력(--reporter expanded) 유지 | v1잔류 | 6 | §15 | `6단계 이관 시 tests/test_composition.py::test_release_eval_test_commands_keep_named_test_reporter` | v1 phase_eval 사례 명령. 168 gate 이관(§15) 때 재판정. v2 kind=test 이름 귀속은 #118에서 처분 |
| [#326](../../references/v1@b421c977/regression-ledger/ledger.md#L315) | exit 없는 host 관측·자기신고로 red/feedback 증거 통과 금지, run-command 실제 결과 요구 | 변경 | 1 | §6·§8.2·§9 | `tests/test_evidence.py::test_host_observation_without_exit_code_never_satisfies_a_gate` | ⚠ gate는 제어기 verify만. RED 원천은 r2 G3(`evidence.test_first`)로 해결. Codex bridge의 session 결속 인증 vs unbound worker 충돌은 G16(3단계) 잔존. Codex 리뷰 #11·#12 |
| [#330](../../references/v1@b421c977/regression-ledger/ledger.md#L319) | 관측 hook 설치 탐색은 git·HOME 경계 준수, linked worktree는 HOME 아닌 leader 설치본만 인정 | 유지 | 1 | §13 | `tests/test_install.py::test_linked_worktree_hooks_resolve_only_the_leader_install` | task·integration ws의 spool hook이 leader 설치본에서 실행(§13)되는 전제 |
| [#355](../../references/v1@b421c977/regression-ledger/ledger.md#L346) | eval author는 lifecycle 미실행, sandbox 완화 금지, skill 읽기 자기신고 불인정, 자손 정리 | v1잔류 | 6 | §15·§11 | `6단계 이관 시 tests/test_composition.py::test_release_eval_keeps_sandboxes_and_reaps_owned_processes` | v1 phase_eval 표면. reviewer read-only sandbox는 §9 multi_review로 유지 |
| [#358](../../references/v1@b421c977/regression-ledger/ledger.md#L351) | 릴리스 기록은 같은 실행 168행·지문·호출 대조 보존, expected=null·n/a를 분모에 안 넣음 | v1잔류 | 6 | §15 | `6단계 이관 시 tests/test_composition.py::test_release_gate_record_keeps_same_run_rows_and_fingerprints` | v1 릴리스 gate 기록. v2 cost null 원칙(§16.2)과 동형 |
| [#366](../../references/v1@b421c977/regression-ledger/ledger.md#L371) | v0.3.16 기록은 같은 실행 168시행·지문 보존, 중단 시행 섞기 금지, null·n/a 분모 제외 | v1잔류 | 6 | §15 | `6단계 이관 시 tests/test_composition.py::test_release_gate_record_keeps_same_run_rows_and_fingerprints` | v1 릴리스 gate 기록 전용 |
| [#368](../../references/v1@b421c977/regression-ledger/ledger.md#L375) | launcher install은 신뢰 kit origin 위임, digest·Python pin 보존, 갱신은 run 종료 후 | 유지 | 1 | §6·§13·§15 | `tests/test_hooks.py::test_replaced_launcher_content_is_detected` | r2 G9(§6): `af` = `.agent-flow/bin/af` MANAGED launcher 파일(kit.json digest·interpreter pin), 이름 집합 {agent-flow, af} 열거. host toolchain은 경로 pin + digest 관측(launcher Python만 integrity, G4 (ii)) |
| [#370](../../references/v1@b421c977/regression-ledger/ledger.md#L392) | selector 대소문자 보존, spec approve/confirm은 자기 checkout active run에만 기록 | 유지 | 1 | §9·§13·§6 | `tests/test_approval.py::test_spec_recorder_writes_only_the_active_run_of_its_checkout` | 규칙은 cli._foreign_checkout_target(bare·사람 호출 포함). kind=test 동명 매칭도 대소문자 보존 |
| [#374](../../references/v1@b421c977/regression-ledger/ledger.md#L404) | v0.3.18 기록은 같은 실행 168 unit·지문 보존, 실패 기록 삭제·혼합 금지, 기록 커밋에만 태그 | v1잔류 | 6 | §15 | `6단계 이관 시 tests/test_composition.py::test_release_gate_record_keeps_same_run_rows_and_fingerprints` | v1 릴리스 gate 기록 전용 |
| [#375](../../references/v1@b421c977/regression-ledger/ledger.md#L408) | 규범 scope 재진입만 RED 시간창·기준선 보존, 실제 전이는 초기화, 검사 단계는 읽기 전용 | v1잔류 | 6 | §10 | `6단계 이관 시 tests/test_composition.py::test_norm_reentry_keeps_red_window_but_requires_fresh_approval` | v1 runner phase 시간창 표면. 검사 읽기 전용·commit 게시 원칙은 v2 `next`·`status` 무쓰기(§6)로 유지 |
| [#376](../../references/v1@b421c977/regression-ledger/ledger.md#L414) | v0.3.19 기록은 같은 실행 168행·지문 보존, 설치 timeout은 invalid, 재시행·완화로 통과 금지 | v1잔류 | 6 | §15 | `6단계 이관 시 tests/test_composition.py::test_release_gate_record_keeps_same_run_rows_and_fingerprints` | v1 릴리스 gate 기록 전용 |
| [#378](../../references/v1@b421c977/regression-ledger/ledger.md#L420) | qa phase는 관측된 exit 0 명령 없이 자기 green으로 전진 금지, blocked·판독불가는 run 정지 | 변경 | 1 | §9·§17 | `tests/test_stop_gate.py::test_self_reported_green_without_controller_verify_never_advances` | hook 관측 exit0 → 제어기가 커밋 sha clean checkout에서 verify 재실행으로 대체. `unavailable` 경로 없음 |
| [#380](../../references/v1@b421c977/regression-ledger/ledger.md#L423) | 재사용 기록은 2회 앵커 통과 시만, 편집 행은 verify 거부, fail-fast는 판정 확정 시만 | v1잔류 | 6 | §15 | `6단계 이관 시 tests/test_composition.py::test_reused_release_row_that_was_edited_is_rejected` | v1 릴리스 gate 재사용·fail-fast 도구 |
| [#381](../../references/v1@b421c977/regression-ledger/ledger.md#L426) | commerce 사례는 168 행렬 밖, autoresearch는 통과 수 증가 시만 유지, 보관 원자료 경로·비밀 제거 | 비해당 | — | — | — | 릴리스 행렬 밖 v1 eval 사례·autoresearch 도구 전용. v2 스킬 평가는 §11 경로 |
| [#387](../../references/v1@b421c977/regression-ledger/ledger.md#L439) | phase 미지정 사례는 기존 동작·프롬프트 바이트 동일, redflow RED 인정 조건, AST 단언 판독 | 비해당 | — | — | — | 릴리스 행렬(168) 밖 v1 eval 사례 전용 |
| [#397](../../references/v1@b421c977/regression-ledger/ledger.md#L440) | UI 과제에 상표·실제 상품·원본 캡처 금지, 기준 클론 전검사 통과, step 종류·옵션 일치 | 비해당 | — | — | — | v1 실전 UI eval 과제 전용, v2 하네스·제품 표면 없음 |

## gates (37)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#1](../../references/v1@b421c977/regression-ledger/ledger.md#L152) | phase 진입 전 쓰인 artifact는 stale로 무효; 재설치는 미편집 관리 파일 갱신 | 유지 | 1 | §4.2·§15 | `tests/test_install.py::test_reinstall_updates_unedited_managed_files` | stale artifact는 v2에서 attempt token·tree_hash(INV-5)로 대응; marker 판정은 v1 |
| [#3](../../references/v1@b421c977/regression-ledger/ledger.md#L153) | 루프 재진입 시 이전 라운드 artifact 무효, 새로 쓴 것만 gate 통과 | 유지 | 1 | §4.2·§4.3 | `tests/test_evidence.py::test_reentered_step_ignores_previous_attempt_evidence` | 새 attempt는 이전 token 폐기·fencing, plan_rev 변경은 downstream 무효화. r2 G23(§9): 이전 라운드 adoption 무효, receipt는 sha 결속 캐시로 남아 조건부 재채택; §10.2: 상태 fact는 진입 시 seq 결속, receipt는 현 invocation adoption으로만, attempt는 retry에서만 증가 |
| [#5](../../references/v1@b421c977/regression-ledger/ledger.md#L154) | DDD 리뷰는 섹션 누락·service-layer 우회 승인 금지; non-git phase skip | 유지 | 5 | §10.4·§11 | `tests/test_review.py::test_ddd_review_blocks_missing_sections_and_service_layer_refactor` | 승인 방어는 유지(architecture 라우팅·리뷰). v1 phase·marker·non-git skip 표현만 v1잔류. Codex 리뷰 #1 |
| [#34](../../references/v1@b421c977/regression-ledger/ledger.md#L155) | 코드블록 안 marker 예시는 미산입; fail marker는 approve verdict보다 우선 | 유지 | 1 | §9 | `tests/test_review.py::test_fail_marker_overrides_approve_and_fenced_examples_ignored` | v2 review verdict 파싱도 같은 규칙(v1 review_evidence 스키마 유지) |
| [#48](../../references/v1@b421c977/regression-ledger/ledger.md#L156) | 설치 gate는 설치 런타임·worktree cwd로 실행, 절대경로 미기록, suffix는 segment 경계 | 유지 | 1 | §9·§13 | `tests/test_stop_gate.py::test_verify_runs_installed_gate_rooted_at_checkout` | architecture-lint 도구 자체는 v1 그대로 gate로 실행 |
| [#56](../../references/v1@b421c977/regression-ledger/ledger.md#L157) | worktree gate·검사는 대상 worktree를 루트로 검사 | 유지 | 1 | §9 | `tests/test_stop_gate.py::test_verify_runs_installed_gate_rooted_at_checkout` | 대상 = 커밋 sha의 clean checkout. context-docs gate는 #59로 제거됨(부활 금지) |
| [#57](../../references/v1@b421c977/regression-ledger/ledger.md#L158) | profile gate 명령은 설치 managed .agent-flow 경로로 해석, 프로젝트 scripts/ 의존 금지 | 유지 | 1 | §13 | `tests/test_stop_gate.py::test_profile_gate_resolves_to_installed_kit_path` |  |
| [#66](../../references/v1@b421c977/regression-ledger/ledger.md#L159) | 다른 fingerprint gate 결과 합산을 full 통과로 보지 않음; 단일 full 결과로 판정 | 유지 | 1 | §9 | `tests/test_stop_gate.py::test_verify_results_with_different_fingerprints_are_not_combined` | §9 캐시 키(sha·argv·toolchain·env·profile)로 결속, integration verify 무캐시 |
| [#102](../../references/v1@b421c977/regression-ledger/ledger.md#L148) | 주장자가 쓴 gate 결과·마커는 green 증거 불가; 관측 hook은 항상 exit 0; RED는 관측 실패 요구 | 유지 | 1 | §6·§9·§7.2 | `tests/test_evidence.py::test_agent_written_gate_result_never_routes_green` | r2 G3(§9): RED·GREEN은 제어기 verify의 `evidence.test_first`(test_closure 결속, baseline@base_oid). hook spool은 라우팅 힌트(red_candidate) |
| [#119](../../references/v1@b421c977/regression-ledger/ledger.md#L149) | gate relay 상한은 예산 이상 유한값; timeout gate는 optional도 green 아닌 error | 유지 | 1 | §9 | `tests/test_stop_gate.py::test_verify_timeout_is_failure_not_green` | §9 조건(4) timeout=실패. Node relay·nonce 전달은 v1 표면; v2는 attempt·nonce로 결속 |
| [#127](../../references/v1@b421c977/regression-ledger/ledger.md#L160) | relay 상한은 gate 예산보다 크고 유한; timeout은 error; 결과는 runner가 읽는 run_dir | 유지 | 1 | §9 | `tests/test_stop_gate.py::test_verify_timeout_is_failure_not_green` | 결과 위치는 ledger evidence.verify. Node relay는 v1 표면 |
| [#130](../../references/v1@b421c977/regression-ledger/ledger.md#L150) | profile gate phase는 파싱·필터·미지 값 거부; QA green은 --phase all 결과만 | 유지 | 1 | §9 | `tests/test_stop_gate.py::test_unknown_gate_phase_is_rejected_and_partial_phase_never_passes` | §9 verify 재실행 gate 집합은 all phase여야 함(설계 미명시); §10.1 verify kind는 profile gates 전부 고정(부분집합 선택 불가) |
| [#131](../../references/v1@b421c977/regression-ledger/ledger.md#L151) | gate 결과 stdout/stderr의 로컬 절대경로는 상대화 | 유지 | 1 | §9·§12 | `tests/test_evidence.py::test_verify_output_paths_are_checkout_relative` | check-context-docs gate는 retired(#58/#59), 되살리지 않음 |
| [#132](../../references/v1@b421c977/regression-ledger/ledger.md#L161) | profile gate phase 선언은 파싱·필터에 쓰이고 미지 phase 거부 | 유지 | 1 | §9 | `tests/test_stop_gate.py::test_unknown_gate_phase_is_rejected_and_partial_phase_never_passes` | QA 통과는 --phase all(#138) |
| [#133](../../references/v1@b421c977/regression-ledger/ledger.md#L162) | gate artifact 절대경로 제거; ignored 판정 불가 시 fail-closed 전수 검사 | 유지 | 1 | §9·§14.1 | `tests/test_evidence.py::test_verify_output_paths_are_checkout_relative` | git 응답 불가는 빈 사실 금지(#111 계열) |
| [#138](../../references/v1@b421c977/regression-ledger/ledger.md#L163) | QA green은 --phase all만, 기록 없는 구버전은 비차단; Py/Node 동일; JS git env 제거 | 유지 | 1 | §9·§7.2·§15 | `tests/test_stop_gate.py::test_partial_gate_phase_never_routes_green` | 구버전 결과 호환·Node parity는 v1잔류. stale install 경고는 installer 유지 |
| [#149](../../references/v1@b421c977/regression-ledger/ledger.md#L164) | forbidden 토큰 단어 경계·camelCase 유지·İ 안전; presentation skill required | 유지 | 5 | §10.4 | `tests/test_skills.py::test_presentation_skill_activates_on_presentation_change` | architecture-lint 내부는 v1 도구 그대로 gate로 실행 |
| [#158](../../references/v1@b421c977/regression-ledger/ledger.md#L165) | architecture-lint는 주석·문자열 무시; JS 진입점 resolver 하나; worktrees 컨테이너 설치 금지 | 유지 | 1 | §13·§15 | `tests/test_install.py::test_worktrees_container_is_not_an_install_target` | lint 내부 규칙은 v1 도구 그대로 |
| [#170](../../references/v1@b421c977/regression-ledger/ledger.md#L166) | tracked-only는 ignored만 좁히고 추적 경로 유출은 차단; 선언 위치·범위 일치 | 유지 | 1 | §4.3·§7.2·§18 | `tests/test_boundary.py::test_tracked_writes_still_block_under_narrow_sweep` | r2 G2: status 축 규칙 그대로(tracked-only는 ignored만 좁힘). `start`가 ignored 임계 초과 시 tracked-only 권고 배너(기본값 불변). D3 (i) 1단계, 3단계 착수 시 재결정 |
| [#193](../../references/v1@b421c977/regression-ledger/ledger.md#L28) | 모델 작성·선배치 gate 결과는 입력 아님, cap 막힌 gate 전진 금지, 선언 timeout 우선 | 유지 | 1 | §9 | `tests/test_evidence.py::test_model_authored_gate_result_is_never_gate_input` | android test gate는 profile verify 목록에 유지(삭제 시 assembleDebug가 test evidence로 인정) |
| [#255](../../references/v1@b421c977/regression-ledger/ledger.md#L168) | CI 유예는 behavior-preserving implement+회귀 테스트+필수 check만; RED-first 유지 | 유지 | 1 | §9·§10.8 | `tests/test_stop_gate.py::test_ci_only_required_gate_runs_locally_in_stage1_and_is_never_deferred ; tests/test_stop_gate.py::test_self_declared_behavior_preserving_never_skips_test_first` | r2 D4=(iii)·D6: 1단계는 `execution: ci` 필수 gate를 verify checkout에서 로컬 실행(유예 경로 없음 → 유예 조건은 공허하게 참, RED-first·로컬 gate 유지, 배포 python profile이 1단계에서 시작 가능). ci_check 상관·유예는 6단계 ci_watch `evidence.ci`(behavior-preserving은 approval.change_kind 또는 profile 선언, 자기 선언 금지). Codex 리뷰 #10; CI 유예는 그래프 param이 아니라 policy ci_deferral(§10.8), 6단계 PR run(D-G14 잠정) |
| [#260](../../references/v1@b421c977/regression-ledger/ledger.md#L169) | provider 오류·미관측 usage를 정상·0으로 집계 금지; release gate 재검증 | 유지 | 1 | §16.2·§12 | `tests/test_cost.py::test_unobserved_usage_is_null_not_zero` | release gate export·kit 지문 검증은 v1 evals 전용. r2 G20(§16.2): cost.call은 spawn 전 선기록·collect 확정, crash 시 usd=null·status=unobserved 확정, host 세션 결측 표기 |
| [#261](../../references/v1@b421c977/regression-ledger/ledger.md#L170) | inline-code 정규화는 actionable finding만; 읽기 증거 누락으로 floor 회피 불가 | 비해당 | — | — | — | v1 릴리스 eval 채점 도구 전용, v2 측정은 #409 harness |
| [#263](../../references/v1@b421c977/regression-ledger/ledger.md#L171) | 결함 credit은 case·response 지문에 묶인 독립 원인 판정만; 자기 판정 재사용 금지 | 비해당 | — | — | — | v1 릴리스 eval review 채점 전용. v2 리뷰 독립성은 §9 별도 항목에서 처분 |
| [#264](../../references/v1@b421c977/regression-ledger/ledger.md#L172) | fixture 보정은 evals/ 안에서, 생산 보호·oracle·threshold 완화 금지 | 비해당 | — | — | — | v1 eval fixture 전용 |
| [#272](../../references/v1@b421c977/regression-ledger/ledger.md#L173) | author fixture에만 승인된 local 계약; review fixture는 pending 유지 | 비해당 | — | — | — | v1 eval fixture 전용 |
| [#286](../../references/v1@b421c977/regression-ledger/ledger.md#L413) | Python gate 도구는 uv.lock→.venv→선언 PATH 순 선택; 명시 argv 미변환 | 변경 | 1 | §9·§13 | `tests/test_stop_gate.py::test_project_tool_runs_in_checkout_environment ; tests/test_stop_gate.py::test_no_lock_required_gate_needs_profile_declaration_and_self_import` | r2 G4(§9·§13): 환경은 대상 sha에서 provisioning(uv.lock@sha → uv sync --frozen, leader 환경 미사용); checkout `.venv` 계층은 clean checkout에서 공집합; PATH 계층은 필수 gate에서 profile provision/packages[] 선언 조건부 + self-import, 선택 gate는 허용; 명시 argv 미변환 유지. 다른 lockfile은 D19(사용자 확인, 잠정 5단계) |
| [#300](../../references/v1@b421c977/regression-ledger/ledger.md#L252) | profile YAML 중복 키·비문자열 키·merge는 파일·줄·키 오류로 중단, 배포 YAML CI 검사 | 유지 | 1 | §7.1·§10.4 | `tests/test_composition.py::test_yaml_with_duplicate_or_merge_keys_is_rejected_with_location` | r2 G15(§7.1): profile 계열 1단계 guard, bundle.pinned.profile.digest는 원문 바이트, 신설 키(test_paths·test_config_paths·provision·packages)도 같은 거부 규칙; composition·manifest는 5단계 validator. Codex 리뷰 #7; composition·node type·subgraph·manifest·배포 YAML CI 검사도 같은 원문 로더(§10.4) |
| [#320](../../references/v1@b421c977/regression-ledger/ledger.md#L309) | gate runtime은 설치 탐색 경계 밖(조상·HOME·worker 사본) 불사용; plan별 선택 | 유지 | 1 | §13·§15 | `tests/test_stop_gate.py::test_gate_runtime_never_resolves_from_worker_copy_or_ancestor` | hook·launcher·gate는 leader 설치본에서 실행 |
| [#325](../../references/v1@b421c977/regression-ledger/ledger.md#L314) | gate mapping은 지원 7개 키 밖이면 경로·키 담은 ValueError; 비문자 키도 | 유지 | 1 | §9 | `tests/test_stop_gate.py::test_gate_mapping_rejects_unknown_keys` |  |
| [#331](../../references/v1@b421c977/regression-ledger/ledger.md#L320) | phase-budget-compare는 측정 성공 base 없으면 통과 금지, exit 1 | 비해당 | — | — | — | v1 PR CI eval 도구 전용. v2 측정 판정은 #409 harness·inconclusive 상태 |
| [#332](../../references/v1@b421c977/regression-ledger/ledger.md#L321) | GitHub action·reusable workflow 참조는 40자리 commit SHA pin | 유지 | 1 | §13·§20.1 | `tests/test_ci_policy.py::test_repository_actions_use_full_commit_shas` | v2 저장소 CI에도 적용(공급망 pin) |
| [#333](../../references/v1@b421c977/regression-ledger/ledger.md#L322) | kit architecture-lint gate는 python -P로 실행, checkout 심은 패키지 차단 | 유지 | 1 | §9·§13 | `tests/test_stop_gate.py::test_kit_gate_ignores_package_planted_in_checkout` | worker 코드가 제어기 권한으로 실행되지 않게(리뷰 D3) |
| [#356](../../references/v1@b421c977/regression-ledger/ledger.md#L347) | Python src/api inbound-adapter role; lint n/a·오류를 PASS로 세지 않음 | 유지 | 5 | §10.4 | `tests/test_skills.py::test_inbound_adapter_role_selects_architecture_skill` | n/a≠PASS는 §9(테스트 0건=실패)와 정합. eval export 부분은 v1 evals 전용 |
| [#369](../../references/v1@b421c977/regression-ledger/ledger.md#L383) | reviewDecision 빈/null만 merge-approval 진입 허용; 버전 표기 일치 | v1잔류 | 6 | §7.4·§10.8 | `tests/test_composition.py::test_merge_entry_requires_review_readiness (6단계 이관 시)` | pr-watch·merge-approval은 v1 publication 표면; 6단계 PR run(D-G14 잠정, 사용자 확인 필요) |
| [#377](../../references/v1@b421c977/regression-ledger/ledger.md#L419) | #286 gate 환경 계약 준수; wheel에 진입 스킬 포함; 막힌 측정 기록 보존 | 변경 | 1 | §13·§15 | `tests/test_install.py::test_wheel_contains_entry_skill` | #286 계보(r2 G4 변경 내용을 따름). wheel 진입 스킬·막힌 측정 기록 보존은 유지 |
| [#382](../../references/v1@b421c977/regression-ledger/ledger.md#L421) | 실행 불가 필수 gate는 unavailable→blocked, fix-loop 금지; optional은 무영향 | 유지 | 1 | §9·§4.1 | `tests/test_stop_gate.py::test_unavailable_required_gate_blocks_without_consuming_attempt` | r2 G5(§9): unavailable = exec 이전 실패·exit 126/127·provisioning 실패(uv sync·self-import); timeout은 error; 필수 → blocked(gate_unavailable) attempt·round 비소비, 선택 → 무영향 |

## routing (17)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#31](../../references/v1@b421c977/regression-ledger/ledger.md#L34) | 외부 git/gh 명령 timeout 시 자손 프로세스까지 종료; 정규화 artifact 경로 공유 | 유지 | 1 | §6·§8.1 | `tests/test_cli_lifecycle.py::test_command_timeout_kills_descendant_processes` | timeout→pgid 종료로 대응. artifact 경로 정규화·DDD 검증은 v1 runner 표면(6단계 이관 판정) |
| [#38](../../references/v1@b421c977/regression-ledger/ledger.md#L35) | 모든 진입점이 같은 workflow에 같은 route·gate 판정; artifact는 run 상대 경로 | 유지 | 1 | §1·§4.3·§6·§10.1 | `tests/test_composition.py::test_all_entry_points_agree_on_decision` | graph-invariant: status/continue/next가 같은 next()(§10 그래프 해석기)를 쓰고 blocked는 핸들러 재계산이라 진입점 간 예외 처리 차이가 없음(INV-2). 1단계: 진입점(status·continue·next) 판정 일치·cap 도달 blocked(내장 core-stage1). 임의 그래프 검증(V01–V20 전체)은 5단계. phase artifact 경로는 v1 runner. Codex 리뷰 #4 |
| [#69](../../references/v1@b421c977/regression-ledger/ledger.md#L187) | 자체 저작 skill은 bundled 설치, profile이 없는 외부 skill 이름을 required로 참조 금지 | 유지 | 5 | §10.4·§11 | `tests/test_skills.py::test_profile_never_requires_an_external_skill_name` |  |
| [#71](../../references/v1@b421c977/regression-ledger/ledger.md#L188) | 미pin 외부 skill로 install 전체 차단 금지, 설치된 bundled route는 catalog 무관 활성 | 유지 | 5 | §10.4·§11 | `tests/test_skills.py::test_unpinned_external_skill_is_skipped_and_bundled_routes_stay_active` | 미pin skill은 제외만(실행 아님) — §13 pin 원칙과 양립 |
| [#178](../../references/v1@b421c977/regression-ledger/ledger.md#L36) | 모든 rejection collector는 target별 3라운드에서 차단; pr-watch 루프 제외 | 유지 | 1 | §4.1·§9·§10.2 | `tests/test_composition.py::test_rework_cycles_are_bounded` | graph-invariant(§10.2): collector `rounds_max`(target별, 리셋 없음) 도달=blocked — from kind별 review_cap·plan_revs_exhausted·rework_cap; attempt 상한은 invocation 안 retry만(attempt_cap)이라 rework 3라운드를 자르지 않음; `review` 내부 verdict counter 없음. 옛 정수 카운터 이관은 v1잔류. 1단계: 진입점 판정 일치·cap 도달 blocked. Codex 리뷰 #4 |
| [#227](../../references/v1@b421c977/regression-ledger/ledger.md#L37) | 폼 선택 스킬은 명시 의도로만 활성; TanStack Form은 React Web에서만 | 유지 | 5 | §10.4 | `tests/test_skills.py::test_tanstack_form_routes_only_for_react_web_intent` | profile 라우팅은 §10.4대로 그대로 둠(validator 밖) |
| [#238](../../references/v1@b421c977/regression-ledger/ledger.md#L38) | status·완료 판정은 runner와 같은 런타임 profile; fallback이 선택·복구 혼동 금지 | 유지 | 1 | §5·§13·§4.3 | `tests/test_cli_lifecycle.py::test_status_and_continue_use_the_pinned_profile` | v2는 start 시 profile digest pin(bundle.pinned), env는 start에서만 읽음(INV-1). 손상 profile은 빈 값 금지 |
| [#258](../../references/v1@b421c977/regression-ledger/ledger.md#L39) | Clean roles는 Clean envelope만; 커밋 변경도 라우팅; 리뷰 skill 증거는 기록된 전달 | 유지 | 5 | §10.4·§9 | `tests/test_skills.py::test_path_routing_includes_committed_changes_since_base` | diff 범위는 base_oid..HEAD. 자기신고 아닌 runner 기록 전달만 증거(AGENTS 자기 신고 금지) |
| [#273](../../references/v1@b421c977/regression-ledger/ledger.md#L40) | 구현 단계는 계획 파일 경로로 skill 요구; runner·gate·status 같은 planned scope | 유지 | 5 | §10.4 | `tests/test_skills.py::test_planned_paths_require_skills_before_files_exist` | §10.4가 #273 라우팅 유지 명시. planned scope는 pin된 정의에서 |
| [#287](../../references/v1@b421c977/regression-ledger/ledger.md#L41) | route key는 parser 출력과 일치, 전 phase 도달·완료 도달, 재작업 순환 상한 | 유지 | 5 | §10.2·§10.5 | `tests/test_composition.py::test_residual_graph_without_rework_and_event_edges_is_acyclic ; tests/test_composition.py::test_graph_route_key_the_node_cannot_emit_is_an_error ; tests/test_composition.py::test_graph_every_node_reachable_and_done_reachable` | graph-invariant: V03(낼 수 없는 key는 오류)·V05(전 노드 도달·done 도달)·V07(전개 그래프 − rework·retry·event 엣지 = DAG, v1 `_uncapped_cycle_phases`와 같은 형식). pr-watch 예외 = `ci_watch`의 `comments·ci-failed` event 엣지만(6단계 PR run). 내장 그래프는 1단계 kit CI가 자체 검사(test_builtin_graphs_pass_their_own_validator) |
| [#292](../../references/v1@b421c977/regression-ledger/ledger.md#L248) | domain-grill 결정 출처 재사용·Decision Sources marker·pause_after 확인 | v1잔류 | 6 | §10.8·§15 | `tests/test_composition.py::test_pause_node_does_not_create_skip_route (6단계 이관 시)` | v1 YAML phase·marker. cursor 손상 정지는 v2 test_ledger_corruption_never_reads_as_empty가 대응; 6단계 PR run의 approval 노드(D-G14 잠정, V20 지배자) |
| [#324](../../references/v1@b421c977/regression-ledger/ledger.md#L313) | 배포 workflow YAML 최상위 키는 loader가 아는 키만 | 유지 | 5 | §10.4·§10.5 | `tests/test_composition.py::test_unknown_composition_keys_are_rejected` | composition 스키마 strict 검증(V01)으로 대응. v1 YAML 자체는 6단계까지 v1 |
| [#392](../../references/v1@b421c977/regression-ledger/ledger.md#L430) | 한글 term은 조사·활용 앞에서만 일치, 다른 낱말 일부 불일치 | 유지 | 5 | §10.4·§11 | `tests/test_skills.py::test_korean_terms_match_before_particles_only` |  |
| [#393](../../references/v1@b421c977/regression-ledger/ledger.md#L431) | heldout 사례 삭제 금지; 조정에 쓴 묶음은 held-out 근거 불산입 | 유지 | 5 | §11 | `tests/test_skills.py::test_tuning_cases_are_not_counted_as_heldout` | evals/skill_routing.py 평가 경로(§11) 계약 |
| [#394](../../references/v1@b421c977/regression-ledger/ledger.md#L438) | #396 보호 표현 유지; 블라인드 판정 묶음은 term 미열람 작성자, 재사용 금지 | 유지 | 5 | §10.4·§11 | `tests/test_skills.py::test_auth_review_skill_needs_auth_work_not_signed_in_audience` |  |
| [#396](../../references/v1@b421c977/regression-ledger/ledger.md#L432) | 대상 사용자만 말하는 단어를 auth 리뷰 단독 term으로 넣지 않음 | 유지 | 5 | §10.4 | `tests/test_skills.py::test_auth_review_skill_needs_auth_work_not_signed_in_audience` |  |
| [#406](../../references/v1@b421c977/regression-ledger/ledger.md#L437) | route 없는 순차 이동은 fix 라운드 아님, 명시 route만 셈; sandbox 없으면 리뷰어 불가 | 유지 | 1 | §10.2·§7.2·§9 | `tests/test_composition.py::test_forward_key_entry_into_collector_is_not_a_round` | graph-invariant(§10.2): forward key로 collector에 들어가는 진입은 round 비산입(v1 fallthrough `none`의 대응), rework key 진입은 `when` 유무·key 무관 산입(F13). F1 sandbox 없음 리뷰어 불가는 유지 — 1단계 Linux Landlock 최소 profile(r2 D2 A′), backend 없음 → launchable 빈 목록 + blocked(review_unavailable) + 배너; F9 slug 규칙은 task ws 이름 t-<run>-<task>-<gen>로 변경. Codex 리뷰 #6 |

## review-independence (11)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#25](../../references/v1@b421c977/regression-ledger/ledger.md#L275) | 독립 reviewer 2+ 유효 증거 없이 승인 금지, 중복·Overall 자기주장으로 수 채움 금지 | 유지 | 1 | §4.1·§9 | `tests/test_review.py::test_done_requires_two_independent_reviewer_approvals` | next()의 done 조건(review.approved 2+). 고정 Codex 2개·본문 파싱 승인은 superseded; done 전제는 kind 고정(§10.5 V10), run scope review는 done 지배자 |
| [#28](../../references/v1@b421c977/regression-ledger/ledger.md#L136) | 승인은 실제 독립 reviewer 증거로만; 본문 자기주장·코드펜스 verdict 불인정 | 유지 | 1 | §9·§4.1 | `tests/test_review.py::test_verdict_parser_ignores_code_fences_and_body_prose` |  |
| [#30](../../references/v1@b421c977/regression-ledger/ledger.md#L137) | multi/final review 승인에 독립 reviewer verdict 2개 이상 필요 | 유지 | 1 | §4.1·§9·§20 | `tests/test_review.py::test_done_requires_two_independent_approvals` | r2 G6(D2 A′, §9·§20): 1단계에 multi_review launcher 계약 + Landlock reviewer/verify profile 2종; 자동 CI done 경로는 Landlock 아래 fixture reviewer(정상 verdict subprocess), 실 provider 2+ done은 수동 smoke; §10.5 V10 min_approvals<2 선언 거부 |
| [#33](../../references/v1@b421c977/regression-ledger/ledger.md#L138) | stub/fallback 산출물은 완료·승인 불가·blocked 유지, timeout 리뷰 pgid 종료 | 유지 | 1 | §9·§6 | `tests/test_review.py::test_stub_reviewer_output_never_counts_as_approval` | v1 완료 마커 대신 v2는 evidence.review 부재로 표현 |
| [#179](../../references/v1@b421c977/regression-ledger/ledger.md#L139) | 잘못된 reviewer pool 전체 확장 금지, timeout 시 pgid 정리, 손상 settings 보존 | 유지 | 1 | §9·§13·§15 | `tests/test_review.py::test_invalid_reviewer_pool_does_not_expand_to_all_providers` | pgid 정리·출력 상한은 test_review, settings 보존은 test_install.py::test_installer_preserves_malformed_hook_settings |
| [#186](../../references/v1@b421c977/regression-ledger/ledger.md#L140) | 출력 한계 초과 표시가 returncode·timed_out 판정을 덮지 않음 | 유지 | 1 | §9·§8.1 | `tests/test_review.py::test_output_limit_does_not_override_exit_status_or_timeout` | v1 guard 없음 — v2에서 신규 작성 |
| [#208](../../references/v1@b421c977/regression-ledger/ledger.md#L141) | 리뷰 diff 기준은 upstream 포함 후보 중 가장 descendant merge-base | 변경 | 1 | §7.1·§9 | `tests/test_review.py::test_review_diff_base_is_pinned_base_oid_not_stale_local_base` | r2 G11(§7.1·§9): 새 int ws는 profile base OID; `--reuse-existing-worktree` 채택 시에만 v1 규칙(upstream 포함 후보 중 가장 descendant merge-base)을 start에서 1회 적용해 OID·base_selected_by pin. 이후 live 재해석 없음 |
| [#209](../../references/v1@b421c977/regression-ledger/ledger.md#L142) | reviewer skill은 그 host 기준 해석, argv·artifact·digest 일치, 부재는 degraded | 유지 | 1 | §9·§11 | `tests/test_review.py::test_reviewer_prompt_resolves_skills_against_its_own_host` | skill 부재는 coverage gap(degraded), request-changes 아님 |
| [#244](../../references/v1@b421c977/regression-ledger/ledger.md#L135) | 취소 리뷰 결과는 전 reviewer 종료 확인 뒤 -interrupted로만 보존, 승인 근거 아님 | 유지 | 1 | §9·§8.1 | `tests/test_review.py::test_interrupted_review_preserves_results_only_after_all_reviewers_exit` | 서브에이전트 read-only 지시는 권한 아님 — 쓰기 귀속은 §9 부모 attempt, 강제는 sandbox |
| [#246](../../references/v1@b421c977/regression-ledger/ledger.md#L143) | 취소 시 보존은 전 pgid 종료 확인 때만, 승인 근거 아님, 정상 artifact 복원, 원래 취소 유지 | 유지 | 1 | §9·§8.1 | `tests/test_review.py::test_interrupted_review_preserves_results_only_after_all_reviewers_exit` | #244와 같은 계약; Ctrl-C KeyboardInterrupt 보존 포함 |
| [#282](../../references/v1@b421c977/regression-ledger/ledger.md#L144) | 배포 profile은 reviewer model·effort 미고정, local override만, 재설치 시 보존 | 유지 | 1 | §13·§15 | `tests/test_install.py::test_reinstall_preserves_local_reviewer_policy_without_shipped_pin` | v1 guard 없음 |

## skills-prompt (43)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#18](../../references/v1@b421c977/regression-ledger/ledger.md#L219) | 진입 지침은 status/next_command 기준, 관측 실패 없이 install 재실행 유도 금지 | 유지 | 1 | §5·§2·§15 | `tests/test_skills.py::test_entry_skill_follows_next_command_without_reinstall_advice` | §10.6 stale 경고도 관측 사실 기반이어야 하며 활성 run 중엔 install 차단(§15) |
| [#20](../../references/v1@b421c977/regression-ledger/ledger.md#L220) | 각 profile은 branching·PR target 선언, prompt가 유지, ignore 규칙 중복 추가 금지 | 유지 | 1 | §7.1·§15 | `tests/test_install.py::test_every_profile_declares_branching_contract_and_ignore_rules_once` | v2는 pr.target_branch를 run.created target_ref로 pin |
| [#23](../../references/v1@b421c977/regression-ledger/ledger.md#L292) | local/host skill 선택 소비·부재 공개 유지, 정적 vendor search_paths 복원 금지 | 유지 | 5 | §10.4 | `tests/test_skills.py::test_absent_required_skill_is_named_not_hidden` |  |
| [#26](../../references/v1@b421c977/regression-ledger/ledger.md#L276) | concise 전달은 코드·경로·verdict:·status:·next_command 의미 보존 | 유지 | 5 | §10.4·§5 | `tests/test_skills.py::test_concise_output_rule_preserves_parser_markers` | root 규칙 은퇴는 skill 삭제·marker 번역 근거 아님 |
| [#47](../../references/v1@b421c977/regression-ledger/ledger.md#L278) | profile union·dependency closure를 runner·prompt·routing이 같은 범위로 소비 | 유지 | 5 | §10.4 | `tests/test_skills.py::test_profile_union_routes_identically_across_prompt_and_gate` | 무관 플랫폼 skill required 금지, 부재를 none으로 숨김 금지. 옛 즉시 request-changes는 superseded |
| [#49](../../references/v1@b421c977/regression-ledger/ledger.md#L279) | shipped skill dependency(domain-modeling 등) 소비 유지, 중복 노출 복원 금지 | 유지 | 5 | §11 | `tests/test_skills.py::test_shipped_skill_dependencies_are_declared_in_frontmatter` | PR 본문 숫자는 frozen invariant 아님 |
| [#51](../../references/v1@b421c977/regression-ledger/ledger.md#L281) | local skill은 live 선언으로 소비, 파일 부재에도 계약 보존, catalog만으로 required 금지 | 유지 | 5 | §10.4 | `tests/test_skills.py::test_local_skill_activates_only_on_matching_declaration` | read 관측 부재 영구 차단은 superseded. 자기신고는 skill 게이트용, 완료 증거 아님 |
| [#95](../../references/v1@b421c977/regression-ledger/ledger.md#L192) | profile 필터는 bundled만, local·project skill은 재설치 후에도 설치·링크 유지 | 유지 | 1 | §10.4 | `tests/test_install.py::test_filtered_reinstall_keeps_local_and_project_skills` | §10.4 local skill 배치만으로 활성 유지 |
| [#96](../../references/v1@b421c977/regression-ledger/ledger.md#L221) | build/test/lint 명령은 활성 profile gate·프로젝트 설정에서 해석, 임의 대체 금지 | 유지 | 1 | §9 | `tests/test_evidence.py::test_verify_commands_come_from_pinned_profile_gates_only` |  |
| [#98](../../references/v1@b421c977/regression-ledger/ledger.md#L193) | Android profile install은 android-sdui-architecture 포함, 다른 profile 미설치 | 유지 | 1 | §11 | `tests/test_install.py::test_sdui_skill_installs_only_for_android_profile` |  |
| [#101](../../references/v1@b421c977/regression-ledger/ledger.md#L194) | 설치 skill 사본과 번들 정본은 단일 원천, fresh install에 user-modified 거짓 경고 금지 | 유지 | 1 | §11 | `tests/test_skills.py::test_installed_skill_bytes_come_from_the_bundled_source` |  |
| [#108](../../references/v1@b421c977/regression-ledger/ledger.md#L179) | workflow skill 본문을 JS installer가 재생성해 bundled SKILL.md와 두 원천 만들지 않음 | 유지 | 1 | §11·§10.4 | `tests/test_skills.py::test_installed_skill_bytes_come_from_the_bundled_source` | §10.4 bundle 복사·§11 manifest.yaml도 같은 단일 원천에서 |
| [#109](../../references/v1@b421c977/regression-ledger/ledger.md#L215) | local-skills/<name>/SKILL.md는 frontmatter 없어도 배치만으로 활성 | 유지 | 5 | §10.4 | `tests/test_skills.py::test_project_local_skill_activates_by_placement_without_frontmatter` |  |
| [#135](../../references/v1@b421c977/regression-ledger/ledger.md#L222) | selector 없는 group 비활성, 비활성 profile skill 미라우팅, 병합은 양쪽 보존 | 유지 | 5 | §10.4 | `tests/test_skills.py::test_selectorless_group_never_activates_and_inactive_profile_never_routes` | 부재 routed skill을 none으로 덮기 금지 포함 |
| [#148](../../references/v1@b421c977/regression-ledger/ledger.md#L223) | workflowPhases 없는 외부 skill은 카탈로그만, required 아님; 재설치가 hook digest 일치 | 유지 | 1 | §10.4·§13 | `tests/test_install.py::test_plain_install_refreshes_managed_hook_to_recorded_digest` | 카탈로그·required 부분은 5단계 test_skills.py::test_external_skill_without_phases_is_cataloged_not_required |
| [#150](../../references/v1@b421c977/regression-ledger/ledger.md#L224) | 모든 install 이름은 한 축 이상으로 도달 가능, group 보존, 구 키 거부, doctor 비중단 | 유지 | 5 | §10.4·§11 | `tests/test_skills.py::test_every_install_name_is_activation_reachable` | 깨진 composition 하나가 skills doctor를 죽이지 않음도 포함 |
| [#156](../../references/v1@b421c977/regression-ledger/ledger.md#L197) | 사용자 편집 skill 덮지 않음, 오라클 있는 파일만 갱신, 백업이 profile prune 막지 않음 | 유지 | 1 | §11·§15 | `tests/test_install.py::test_reinstall_upgrades_untouched_skill_and_keeps_user_edit` |  |
| [#166](../../references/v1@b421c977/regression-ledger/ledger.md#L225) | JS·Python이 같은 SKILL.md metadata를 한 파서로 읽음, external required 바이트 예산 | 유지 | 1 | §11·§13 | `tests/test_install.py::test_js_and_python_read_identical_skill_metadata` | 의존성 표 부활 금지·예산(profile 선언 제외)은 5단계 test_skills.py |
| [#168](../../references/v1@b421c977/regression-ledger/ledger.md#L199) | root 안내·인덱스 자동 생성은 retired, 재설치가 사용자 root bytes 오염 금지 | 유지 | 1 | §2·§20.1 | `tests/test_install.py::test_install_preserves_root_context_bytes` | root 재생성 의무 복원 금지(retired 부분은 유지 대상 아님) |
| [#171](../../references/v1@b421c977/regression-ledger/ledger.md#L226) | bootstrap 블록 정본 템플릿 한 벌, label별 템플릿·skill index 요약 금지 | 유지 | 1 | §15 | `tests/test_install.py::test_bootstrap_block_has_single_template_and_no_skill_index` | 두 루트 파일 동일 블록 부분은 #172가 되돌림(superseded) |
| [#172](../../references/v1@b421c977/regression-ledger/ledger.md#L200) | 불명 receipt면 root 쓰기 중단·보고, tracked .gitignore 미기록, 새 checkout 선전달 | 유지 | 1 | §7.1·§20.1 | `tests/test_install.py::test_unreadable_receipt_stops_root_write_and_reports` | root pointer/index 생성은 retired |
| [#174](../../references/v1@b421c977/regression-ledger/ledger.md#L227) | 배포 profile 간 다른 어휘로 같은 domain id 공유 금지, 라우팅은 순서 무관 | 유지 | 5 | §10.4·§4.3 | `tests/test_skills.py::test_external_routing_is_profile_order_independent` |  |
| [#175](../../references/v1@b421c977/regression-ledger/ledger.md#L265) | 사용자·소유 불명 root 블록 덮기·세탁 금지, 제어문자·외부 symlink 경로 instruction 주입 금지 | 유지 | 1 | §8.3·§20.1 | `tests/test_install.py::test_install_never_injects_adversarial_or_external_doc_paths` | root index 생성은 retired; 비주입 불변식은 render(§8.3)에도 적용 |
| [#182](../../references/v1@b421c977/regression-ledger/ledger.md#L228) | rejection route 있으면 fix collector 비지 않음, union required 보존, 언어 무관 | 유지 | 5 | §10.2·§10.5·§4.1 | `tests/test_composition.py::test_rework_key_edge_on_a_cycle_requires_a_collector_target` | graph-invariant: 순환 위의 rework key 엣지는 target이 `collector: true`여야 함(V07이 이름으로 보고), 순환 밖 rework key 엣지(`verify.fail → @blocked` 등)는 허용. 형제 checkout 로그 비귀속은 1단계 test_evidence.py(spool은 ws 단위) |
| [#188](../../references/v1@b421c977/regression-ledger/ledger.md#L229) | 미등록 lore·memory CLI 안내 금지, install·init·handoff가 memory 디렉터리 생성 금지 | 유지 | 1 | §0.3·§8.3·§18 | `tests/test_install.py::test_install_never_creates_memory_dir_and_preserves_legacy_memory` | 기존 memory 파일·tripwire legacy 제외 보존; AGENTS 메모리 엔진 금지와 일치 |
| [#220](../../references/v1@b421c977/regression-ledger/ledger.md#L230) | 현지화 호출어는 profile task_terms로만, 단계·플랫폼 경계 유지, 부재 시 scope 보존 | 유지 | 5 | §10.4 | `tests/test_skills.py::test_localized_aliases_respect_phase_and_platform_boundaries` | v2는 bundle 사본이 있어 설치본 파일 부재와 무관 |
| [#232](../../references/v1@b421c977/regression-ledger/ledger.md#L216) | Codex reviewer 프로젝트 문서·skill 목록 자동주입 차단; artifact·provenance·schema 유지 | 유지 | 1 | §9·§11 | `tests/test_review.py::test_codex_reviewer_disables_checkout_project_instructions` | skill-noop 정확 줄 anchor 검사는 §11 평가 경로로 5단계 tests/test_skills.py에서 유지 |
| [#234](../../references/v1@b421c977/regression-ledger/ledger.md#L231) | --validate는 무호출·무과금·무기록, 진단 기록 실패는 리뷰 결과·routing 불변 | 유지 | 1 | §12·§9 | `tests/test_review.py::test_metrics_failure_preserves_review_result_and_cancellation` | §12 관측 기록 실패는 Decision 불변과 같은 계약; 취소 예외 삼킴 금지 |
| [#236](../../references/v1@b421c977/regression-ledger/ledger.md#L217) | runner·status·완료 판정·gate가 AGENT_FLOW_PROFILE 우선 단일 profile 선택 공유 | 변경 | 1 | §4.3·§13·§10.4 | `tests/test_cli_lifecycle.py::test_status_and_verify_done_use_the_profile_pinned_at_start` | r2 G8(§7.1): start에서 v1 규칙으로 1회 선택 → bundle.pinned.profile{digest(원문 바이트), selected_by: env\|explicit\|auto, env_value, fallback_reason, config_root, groups[]}; 이후 env 재해석 없음(INV-1) |
| [#247](../../references/v1@b421c977/regression-ledger/ledger.md#L218) | skill-noop은 어휘 인용 아닌 결함 탐지를 세고, arm별 편향 경고는 판정 불변 | 유지 | 5 | §11 | `tests/test_skills.py::test_skill_noop_counts_defect_detection_not_pattern_vocabulary` | v1 guard는 tests/ 밖(run.test.mjs) |
| [#251](../../references/v1@b421c977/regression-ledger/ledger.md#L232) | skill-noop --rescore·--validate 무CLI·무쓰기, hash 불일치 run 거절, #207 불변식 | 유지 | 5 | §11 | `tests/test_skills.py::test_skill_noop_rescore_rejects_hash_mismatch_without_cli_or_writes` | v1 guard는 tests/ 밖(run.test.mjs) |
| [#275](../../references/v1@b421c977/regression-ledger/ledger.md#L233) | author 메타 축소에도 필수 선택·본문 읽기·alias·provenance 유지, reviewer 바이트 불변 | 유지 | 5 | §10.4·§9 | `tests/test_skills.py::test_author_read_plan_keeps_aliases_digest_and_reviewer_bytes` | completion marker 유지 부분은 v2 비해당(마커는 증거 아님, AGENTS) |
| [#334](../../references/v1@b421c977/regression-ledger/ledger.md#L323) | host memory·팀 규칙 승격 지침 추가(#340에서 rollback) | superseded | — | — | — | by #340 |
| [#340](../../references/v1@b421c977/regression-ledger/ledger.md#L325) | #334 rollback 유지, CLAUDE.md는 AGENTS.md pointer, 손편집 블록 재설치 보존 | 유지 | 1 | §15·§0.3 | `tests/test_install.py::test_root_claude_md_is_pointer_and_hand_edit_survives_reinstall` | rollback을 모델 준수 입증으로 주장 금지 |
| [#344](../../references/v1@b421c977/regression-ledger/ledger.md#L333) | Codex reviewer는 checkout 문서·skill 지시 자동주입 차단, 나머지 유지 | 유지 | 1 | §9·§8.3 | `tests/test_review.py::test_codex_reviewer_disables_checkout_project_instructions` | #232와 같은 guard; 최소 reviewer 수·verdict 집계 유지 |
| [#354](../../references/v1@b421c977/regression-ledger/ledger.md#L342) | bundled host skill은 Codex 암묵 카탈로그 제외, 링크·copy가 정책 전달, 팀 정책 보존 | 유지 | 1 | §11·§13 | `tests/test_install.py::test_bundled_host_skills_are_explicit_only_in_codex` |  |
| [#365](../../references/v1@b421c977/regression-ledger/ledger.md#L367) | resolved read plan 재사용, fallback·degraded 보존, filtered를 full로 안 셈 | 유지 | 5 | §10.4·§11 | `tests/test_skills.py::test_filtered_catalog_never_counts_as_full_index` | 빈/손상 stream 성공 보고 금지; 집중 평가를 릴리스 게이트로 보고 금지 |
| [#379](../../references/v1@b421c977/regression-ledger/ledger.md#L422) | skill-routing CI는 base 통과 사례 head 실패·미측정 시 실패, 사례 id 비배포 | 유지 | 5 | §11 | `tests/test_skills.py::test_skill_routing_regression_fails_on_head_fail_or_unmeasured` | claim_audit fenced 예시·미관측 읽기 규칙 포함; §10.6 배포 eval_status에 사례 id 금지 |
| [#384](../../references/v1@b421c977/regression-ledger/ledger.md#L425) | qa 스킬 frontmatter 규칙, 평가 자료는 설치 스킬 밖, qa 단계 필수, 상충 status는 없음 | 유지 | 5 | §11 | `tests/test_skills.py::test_qa_node_requires_qa_skill_and_eval_material_is_not_shipped` |  |
| [#385](../../references/v1@b421c977/regression-ledger/ledger.md#L424) | author 필수 tdd·codebase-design을 multi/final reviewer에도 전달 | 유지 | 5 | §9·§10.4 | `tests/test_review.py::test_reviewers_receive_author_required_tdd_and_codebase_design` | v1 guard는 evals/phase_budget_compare.py(테스트 아님) |
| [#386](../../references/v1@b421c977/regression-ledger/ledger.md#L428) | 계획 결정 규칙은 slice plan 지시 시만, 확정 Spec Item만 우선, test-first는 실패 테스트로 | 유지 | 5 | §10.4 | `tests/test_skills.py::test_plan_decision_rule_applies_only_when_prompt_points_to_slice_plan` | v1 guard는 커밋만 |
| [#389](../../references/v1@b421c977/regression-ledger/ledger.md#L427) | 관점 템플릿은 판정 줄 한 번만 요구, 다중 판정 줄 무효 parser 완화 금지 | 유지 | 1 | §9 | `tests/test_review.py::test_multiple_verdict_lines_invalidate_review_output` | v1 guard 없음(improvement-history만) |
| [#401](../../references/v1@b421c977/regression-ledger/ledger.md#L433) | inline body skill은 provenance 절대경로 유지, Read 줄 skill만 중복 제거 | 유지 | 5 | §9·§10.4 | `tests/test_review.py::test_inline_body_skill_keeps_provenance_path_for_reviewers` |  |

## installer (27)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#10](../../references/v1@b421c977/regression-ledger/ledger.md#L272) | Android plugin 있는 Gradle만 Android profile; Graphify 자동 설치 복원 금지 | 유지 | 1 | §10.4 | `tests/test_install.py::test_detect_profile_android_only_with_android_plugin` |  |
| [#11](../../references/v1@b421c977/regression-ledger/ledger.md#L273) | 기본 Graphify 설치·host 등록·초기 graph 생성은 retired, 복원 금지 | 유지 | 1 | §13 | `tests/test_install.py::test_install_never_installs_or_registers_graphify` | 복원 금지 계약; v1 guard 없음 |
| [#12](../../references/v1@b421c977/regression-ledger/ledger.md#L180) | 이미 설치된 전역 도구·skill 재사용, 호스트별 중복 사본 재생성 금지 | 유지 | 1 | §20.1 | `tests/test_install.py::test_reinstall_does_not_duplicate_host_skill_copies` | Graphify 자체는 은퇴(복원 금지); 일반 중복 금지 계약만 유지 |
| [#16](../../references/v1@b421c977/regression-ledger/ledger.md#L182) | run install alias는 install로 동작하고 --root 등 인자를 버리지 않음 | 유지 | 1 | §6 | `tests/test_install.py::test_run_install_alias_keeps_root_option` | `run`은 v2 lifecycle 동사 호환 유지(§6) |
| [#17](../../references/v1@b421c977/regression-ledger/ledger.md#L274) | Codex reviewer 자산 전달 유지, 누락·빈 code-reviewer.md는 정상 설치 아님 | 유지 | 1 | §13·§9 | `tests/test_install.py::test_missing_or_empty_codex_reviewer_agent_fails_install_check` | v1 guard는 Node assertInstalled |
| [#22](../../references/v1@b421c977/regression-ledger/ledger.md#L183) | 생성 산출물 ignore 패턴은 루트 고정, 대소문자 무시 FS에서 source 메타 숨김 금지 | 유지 | 1 | §7.1 | `tests/test_install.py::test_generated_ignore_patterns_are_root_anchored` | task ws info/exclude 재사용(§7.1)에도 적용 |
| [#24](../../references/v1@b421c977/regression-ledger/ledger.md#L293) | lifecycle와 Context Economy 구분, 사용자 bytes·import 보존, 옛 순서 복원 금지 | 유지 | 1 | §13 | `tests/test_install.py::test_root_migration_preserves_user_bytes_and_imports` | owned index 유지 기대는 retired |
| [#43](../../references/v1@b421c977/regression-ledger/ledger.md#L185) | managed 사본 정리는 git 추적 소스를 지우지 않음(self-install·worktree kit 포함) | 유지 | 1 | §20.1 | `tests/test_install.py::test_prune_keeps_git_tracked_sources` |  |
| [#83](../../references/v1@b421c977/regression-ledger/ledger.md#L191) | install이 다시 쓰는 관리 파일은 kit 저장소 미추적, 재설치가 tracked tree 오염 금지 | 유지 | 1 | §15 | `tests/test_install.py::test_reinstall_leaves_tracked_tree_clean` |  |
| [#106](../../references/v1@b421c977/regression-ledger/ledger.md#L177) | install·--force-managed는 custom workflow 무손실, prune은 동일 백업 디스크 기록 후에만 | 유지 | 1 | §15·§20.1 | `tests/test_install.py::test_prune_never_removes_before_identical_backup_is_on_disk` | 사용자 조립 composition(레고식)에도 같은 무손실 규칙 적용 |
| [#107](../../references/v1@b421c977/regression-ledger/ledger.md#L178) | 재설치·--force-managed·hooks toggle에서 installed_at 보존, updated_at만 갱신 | 유지 | 1 | §15·§20.1 | `tests/test_install.py::test_reinstall_keeps_installed_at_and_bumps_updated_at` |  |
| [#147](../../references/v1@b421c977/regression-ledger/ledger.md#L195) | runtime profile 카탈로그 비축소·generic 상시, prune은 custom 보존·수정본 무백업 삭제 금지 | 유지 | 1 | §20.1 | `tests/test_install.py::test_install_keeps_full_runtime_profile_catalog_and_custom_profiles` | '감지 profile 항상 설치'는 원장에서 역전됨; 현 계약만 유지 |
| [#155](../../references/v1@b421c977/regression-ledger/ledger.md#L196) | --root는 모든 진입점에서 그 경로 설치 또는 실패, cwd로 조용히 접힘 금지 | 유지 | 1 | §20.1 | `tests/test_install.py::test_install_root_option_targets_that_root_or_fails` |  |
| [#157](../../references/v1@b421c977/regression-ledger/ledger.md#L198) | 기록과 다른 내용을 기록으로 세탁 금지, 사용자 편집 보존·1회 알림, 백업은 미러 트리 밖 | 유지 | 1 | §13·§15 | `tests/test_install.py::test_reinstall_never_launders_a_user_edit_into_the_record` | §13 hook integrity #100 '해시 세탁 금지'와 동일 축 |
| [#164](../../references/v1@b421c977/regression-ledger/ledger.md#L23) | hook runtime·installer를 사용자 전역 공유 runtime으로 재중앙화하지 않음 | 유지 | 1 | §13·§16 | `tests/test_install.py::test_hook_runtime_stays_repo_local_not_user_global` | v1은 guard 없는 uncovered 회귀. v2 §16 실시간 공유 root 금지와 일치 |
| [#176](../../references/v1@b421c977/regression-ledger/ledger.md#L201) | .agent-flow 안 무기록 자산은 사본 후 1회 갱신, 밖은 미변경, symlink 경유 쓰기 금지 | 유지 | 1 | §15 | `tests/test_install.py::test_unrecorded_assets_upgrade_once_inside_and_untouched_outside` |  |
| [#184](../../references/v1@b421c977/regression-ledger/ledger.md#L203) | 사용자 편집·소유 불명 bootstrap 블록 보존·미정리 사실 보고, full receipt만 legacy 정리 | 유지 | 1 | §20.1 | `tests/test_install.py::test_reinstall_preserves_root_with_unproven_ownership` | index 기반 소유 판정·root freshness는 retired |
| [#187](../../references/v1@b421c977/regression-ledger/ledger.md#L204) | install --help는 usage만 출력·무기록, 모르는 인자·값 없는 옵션은 거부 | 유지 | 1 | §20.1 | `tests/test_install.py::test_install_help_writes_nothing_and_unknown_args_are_rejected` |  |
| [#189](../../references/v1@b421c977/regression-ledger/ledger.md#L295) | docs index를 root 생성 의무로 오해 금지, 사용자 import·index 보존 | 유지 | 1 | §13 | `tests/test_install.py::test_reinstall_preserves_a_root_with_unproven_ownership` | kit-owned root index·committed freshness는 retired |
| [#201](../../references/v1@b421c977/regression-ledger/ledger.md#L285) | 명령·경로·marker 의미·Claude import·블록 밖 사용자 bytes 보존, owned index retired | 유지 | 1 | §13 | `tests/test_install.py::test_root_migration_preserves_user_bytes_and_imports` |  |
| [#231](../../references/v1@b421c977/regression-ledger/ledger.md#L289) | 이름 기반 graphify 재귀 삭제 복원 금지, 경로·이름만으로 소유 추정 삭제 금지 | 유지 | 1 | §13 | `tests/test_install.py::test_unrecorded_assets_outside_agent_flow_are_left_alone` |  |
| [#265](../../references/v1@b421c977/regression-ledger/ledger.md#L291) | upstream provenance 유지, 은퇴 companion·byte-exact 백업, 진행 run pin 교체 금지 | 유지 | 1 | §15·§10.4 | `tests/test_install.py::test_upgrade_does_not_replace_in_flight_run_pinned_definition` | upstream workflow startup 수입 금지, 사용자 root 암묵 rename 금지 |
| [#269](../../references/v1@b421c977/regression-ledger/ledger.md#L209) | brew venv는 <kit>/.venv, launcher는 keg 아닌 opt 링크(없으면 keg venv)에 고정 | 유지 | 6 | §15 | `tests/test_install.py::test_brew_launcher_pins_runtime_through_opt_link` | v2 설치본 전환(6단계)에서 formula 이관; 1단계는 v1 launcher 경유 |
| [#279](../../references/v1@b421c977/regression-ledger/ledger.md#L211) | brew launcher는 opt venv python 고정, alias는 realpath 동일 인터프리터일 때만 유지 | 유지 | 6 | §15 | `tests/test_install.py::test_brew_probe_keeps_alias_only_for_same_interpreter` | v2 설치본 전환(6단계)에서 이관 |
| [#329](../../references/v1@b421c977/regression-ledger/ledger.md#L318) | requires-python >=3.11, 3.11 미만 후보 건너뛰고 없으면 하한·시도 후보 진단 | 유지 | 1 | §16.1 | `tests/test_install.py::test_python_below_minimum_is_skipped_with_diagnostic` | r2 G10(§16.1): 런타임 하한 3.11, CI matrix 3.11(required python-minimum)·3.12·3.13, launcher·relay가 3.11 미만 후보 건너뜀 |
| [#335](../../references/v1@b421c977/regression-ledger/ledger.md#L330) | fresh install은 root 안내·index 미생성, 재설치는 receipt 일치 legacy bytes만 은퇴 | 유지 | 1 | §2·§20.1 | `tests/test_install.py::test_reinstall_removes_only_owned_root_context` | inode 은퇴 crash/retry 복구 포함 |
| [#390](../../references/v1@b421c977/regression-ledger/ledger.md#L429) | 테스트 fixture에 실제 회사·앱 이름 금지, timeout kill한 하위 프로세스는 reap 후 확인 | 유지 | 1 | §6·§14.1 | `tests/test_cli_lifecycle.py::test_worker_timeout_kills_descendants_and_waits_for_reap` | fixture 중립성은 저장소 규칙; kill 확인은 (pid,start_time)·pgid(§6) |

## installer-host (3)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#4](../../references/v1@b421c977/regression-ledger/ledger.md#L302) | 두 Node 진입점은 같은 계약·자산 소비, native skill·규칙 묵시 덮기·symlink 밖 쓰기 금지 | 유지 | 1 | §6·§20.1 | `tests/test_install.py::test_symlinked_host_skill_root_is_skipped_not_written_through` | HOME-global 복사·다중 bootstrap·root 안내는 superseded(복원 금지) |
| [#50](../../references/v1@b421c977/regression-ledger/ledger.md#L280) | 3 host native discovery 유지, OMP root 주입 금지, main skill fallback 보존 | 유지 | 1 | §13·§7.1 | `tests/test_install.py::test_omp_hook_leaves_root_context_files_alone` | managed checkout Claude entry가 main .claude/skills fallback 가림 금지는 task ws(3)에도 적용 |
| [#62](../../references/v1@b421c977/regression-ledger/ledger.md#L282) | reverted 설계(Node routing·root/index 자동·Codex broad trust 등) 복원 금지 | 유지 | 1 | §13·§5 | `tests/test_install.py::test_install_removes_broad_codex_project_trust` | v2 ledger는 591f303 execution-state-ledger 복원이 아니라 §5 근거로 신설 |

## cleanup-archive (4)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#110](../../references/v1@b421c977/regression-ledger/ledger.md#L124) | list에 보인 이름·브랜치·경로로 직접 만든 worktree 제거, leader 대상 불가, 소유 증거 없는 브랜치 보존 | 유지 | 3 | §7.5 | `tests/test_cleanup.py::test_direct_worktree_removable_by_listed_name_but_leader_never_target` | uncommitted·locked 보호 유지. 수동 remove는 archive 먼저+같은 판정(§7.5) |
| [#211](../../references/v1@b421c977/regression-ledger/ledger.md#L125) | 봉인 archive라 막힌 cleanup resume 가능, abort는 단조·소유자 결속, crash 시 abort만 재생 | 유지 | 3 | §7.5 | `tests/test_cleanup.py::test_abort_is_monotonic_and_blocked_cleanup_resumes` | §7.5가 abort 단조(#211) 유지 명시 |
| [#266](../../references/v1@b421c977/regression-ledger/ledger.md#L208) | 은퇴 트리는 패키지·설치본 복귀 금지, prune은 git 추적·git 오류 시 삭제 없이 기록 | 유지 | 1 | §20.1 | `tests/test_install.py::test_prune_keeps_tracked_files_and_defers_on_git_error` | git 실패 fail-closed(#111 계열)와 일치 |
| [#342](../../references/v1@b421c977/regression-ledger/ledger.md#L331) | 은퇴 memory reader·빈 memory 생성 부활 금지, legacy memory·사용자 bytes 보존 | 유지 | 1 | §0.3 | `tests/test_install.py::test_install_leaves_legacy_memory_untouched` | AGENTS.md 메모리 엔진 금지(#316)와 일치; tripwire snapshot 불변 |

## workflow-pin (5)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#55](../../references/v1@b421c977/regression-ledger/ledger.md#L239) | 번들 워크플로 전부가 start·status·run 공통 loader로 로드 | 유지 | 5 | §10.4·§10.6 | `tests/test_composition.py::test_every_packaged_composition_loads_identically_from_every_entrypoint` | graph-invariant: 단일 loader·단일 전개(전개본 digest pin), 진입점 간 판정 동일 |
| [#224](../../references/v1@b421c977/regression-ledger/ledger.md#L130) | run은 생성 때 pin한 workflow로만 재개, 복구 불가 run은 최신 정의 대체·새 승인 금지 | 유지 | 1 | §2·§4.2·§10.1·§10.6 | `tests/test_composition.py::test_bundle_digest_mismatch_blocks_and_refuses_new_approval` | graph-invariant. bundle.pinned.graph(원문·전개·treatment digest) 불일치→blocked(bundle_invalid), drift 수용 재기준 경로 금지, 최신 정의 fallback·v1 runner 자동 fallback 금지, 무효 pin 승인 금지. 1단계: pin 사본 재개. Codex 리뷰 #3 |
| [#237](../../references/v1@b421c977/regression-ledger/ledger.md#L129) | status는 검증된 pin·한 snapshot cursor로 판정, 무효 상태를 pre-entry로 흡수 금지·무쓰기 | 유지 | 1 | §5·§6 | `tests/test_cli_lifecycle.py::test_status_never_writes_and_invalid_state_is_not_preentry` | RunCursor 자체는 v1잔류. v2는 ledger projection이 같은 의미(손상을 빈/초기 상태로 읽지 않음) |
| [#239](../../references/v1@b421c977/regression-ledger/ledger.md#L131) | pre-entry/terminal은 한 snapshot cursor로 구분, 무효 cursor·미검증 pin은 무수정 거부 | 유지 | 1 | §5·§6 | `tests/test_cli_lifecycle.py::test_status_never_writes_and_invalid_state_is_not_preentry` | #237과 같은 계약. RunCursor는 v1잔류 |
| [#242](../../references/v1@b421c977/regression-ledger/ledger.md#L207) | install은 .agent-flow/workflows/ 미생성, 기존 사본은 --force-managed 후에도 바이트 유지 | 유지 | 1 | §10.4·§15 | `tests/test_install.py::test_install_leaves_project_workflows_untouched` | #224·#225 runner fallback 부분은 v1잔류(6단계); kit composition은 배포 자산(§10.6), 프로젝트 로컬 `.agent-flow/compositions/`는 사용자 소유(install 불간섭); worker가 바꾸면 `composition_changed` integrity flag(§9), custom start는 source 기록·digest 변경 확인(§10.4) |

## publication-merge (5)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#219](../../references/v1@b421c977/regression-ledger/ledger.md#L53) | polling·지연·replay가 CI 복구 예산 중복 소비 금지, 옛 성공이 새 실패 streak 못 지움 | v1잔류 | 6 | §7.4·§10.8 | `6단계 이관 시 tests/test_evidence.py::test_replayed_old_ci_success_cannot_clear_newer_failure_streak` | CI repair 예산은 v1 runner cursor·pr-watch 루프 전용. v2 core에 CI 복구 루프 없음, composition 이관 시 재판정 |
| [#225](../../references/v1@b421c977/regression-ledger/ledger.md#L54) | pre-merge 증거는 observer 부재·관측 중 HEAD 변경·CI 누락시 거부, 리터럴 경로 보존 | 유지 | 3 | §7.4·§9 | `tests/test_review.py::test_review_scope_preserves_literal_paths_with_quotepath_disabled ; tests/test_evidence.py::test_leader_ff_requires_ci_and_head_stable_proof` | ⚠ 설계 충돌: §7.4 leader_ff:on_done은 PR CI·피드백·HEAD 불변 pre-merge 증명 없이 leader 갱신 가능. route 우회 부분은 v1잔류; §10 r1 D-G14 잠정(PR run, DONE 경계 유지, 사용자 확인 필요) — §18.2 G25 |
| [#243](../../references/v1@b421c977/regression-ledger/ledger.md#L55) | pre-merge 관측은 ACK 피드백 존중·새 댓글은 재차단, run 상태 쓰기·lease 금지(읽기 전용) | 유지 | 3 | §7.4·§10.8 | `tests/test_evidence.py::test_premerge_observer_is_read_only_and_respects_acked_feedback` | ⚠ v2 leader_ff:on_done·push-watch 재사용(G14)에 pre-merge 관측 계약 동반. v1 route 표현만 잔류. 재사용 범위 명시 필요. Codex 리뷰 #2 |
| [#250](../../references/v1@b421c977/regression-ledger/ledger.md#L52) | 외부 merge된 merged route는 live MERGED+HEAD 일치로 통과, 위조·전진·replay 차단 | v1잔류 | 6 | §7.4·§10.8 | `6단계 이관 시 tests/test_evidence.py::test_merged_claim_requires_live_merged_pr_and_head_match` | pr-watch merged route는 v1 runner 전용(#252가 수정). §7.4 push-watch 재사용 시 '자기 주장 merged 불신' 이관 필요 |
| [#252](../../references/v1@b421c977/regression-ledger/ledger.md#L56) | merged route는 live MERGED+HEAD 일치로만 merge 생략, status: merged 주장만으론 불가 | v1잔류 | 6 | §7.4·§10.8 | `6단계 이관 시 tests/test_evidence.py::test_merged_claim_requires_live_merged_pr_and_head_match` | #250 수정 PR. v1 route 전용. 자기 신고 불신 원칙은 AGENTS.md와 일치, §7.4 push-watch 이관 시 유지 필요(#225 참고) |

## cleanup-archive/approval (1)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#293](../../references/v1@b421c977/regression-ledger/ledger.md#L26) | 수동 remove는 archive 뒤 metadata 삭제·실패 시 보존; merge 진입 readiness 조건부 | 유지 | 3 | §7.5·§7.4·§9 | `tests/test_cleanup.py::test_manual_remove_archives_before_deleting_runtime_metadata` | reviewDecision 조건부 readiness는 push-watch 재사용 시 유지(§7.4). 기존 archive 재작성 금지 |

## dev-tooling (1)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#85](../../references/v1@b421c977/regression-ledger/ledger.md#L237) | 기본 pytest 설정에 강제 병렬 기본값을 두지 않음(fork storm/OOM) | 유지 | 1 | — | `tests/test_dev_config.py::test_default_pytest_config_does_not_force_parallel` | v2 저장소 개발 설정에도 적용. 설계 범위 밖 개발 환경 계약 |

## docs (1)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#343](../../references/v1@b421c977/regression-ledger/ledger.md#L332) | ADR Status가 현재 host·reviewer 격리 차이 반영, provider 이름 일치 | 비해당 | — | — | — | ADR 문서 문구 전용, 실행 표면 없음 |

## evals (3)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#117](../../references/v1@b421c977/regression-ledger/ledger.md#L240) | host_ok=false trial은 분모 제외, 유효 trial 0이면 eval 실패 | 비해당 | — | §20.1 | — | v1 eval runner 전용. v2 승격 판정은 v1 #409 harness가 담당 |
| [#120](../../references/v1@b421c977/regression-ledger/ledger.md#L238) | layer_boundary 축소 oracle은 실측 norm 판정 재현, 재바인딩 우회 불가 | 비해당 | — | §20.1 | — | v1 evals 전용 oracle. #409 harness는 v1 experiment branch에 남음(§20.1) |
| [#276](../../references/v1@b421c977/regression-ledger/ledger.md#L242) | eval slice plan의 Files는 구체 경로로 reference 파일 집합과 일치 | 비해당 | — | — | — | v1 eval fixture 전용 계약 |

## installer/architecture (1)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#233](../../references/v1@b421c977/regression-ledger/ledger.md#L290) | project.yaml 우선·legacy 선택 이관, 기존 계약 local 채택, 미선택을 Clean으로 대체 금지 | 유지 | 1 | §10.4·§13 | `tests/test_install.py::test_install_adopts_existing_project_contract_without_clean` | 미선택 reference도 pin·tracking 검증 유지 |

## installer/cli (1)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#200](../../references/v1@b421c977/regression-ledger/ledger.md#L296) | agent-flow <dir>는 Node installer 위임, 알려진 subcommand는 디렉터리에 안 가림 | 유지 | 1 | §6 | `tests/test_cli_lifecycle.py::test_known_subcommand_is_never_shadowed_by_a_directory` | v2 새 동사(run-tasks·verify-done 등)도 known 집합에. lifecycle 명령에서 installer repair 금지 |

## installer/review (1)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#32](../../references/v1@b421c977/regression-ledger/ledger.md#L277) | 자동 clone/vendor 금지, reviewer는 자기 host 기준 skill 해석 | 유지 | 1 | §9·§13 | `tests/test_review.py::test_skill_installed_only_for_another_host_is_reported_missing` |  |

## multi-review (1)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#206](../../references/v1@b421c977/regression-ledger/ledger.md#L297) | unbound aggregate는 승인 근거 아님, 증거 decoding 오류 fail-closed, marker 승격 금지 | 유지 | 1 | §9·§10.5 | `tests/test_review.py::test_review_evidence_invalid_utf8_fails_closed` | unknown key·route target 거부는 5단계 validator(V01·V03, graph-invariant). provider 정책은 by #216 대체 |

## multi-review/approval (1)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#216](../../references/v1@b421c977/regression-ledger/ledger.md#L286) | runner만 전이 소유, token·리뷰 증거 결속, 독립 reviewer 2+, run 중 install 차단 | 유지 | 1 | §1·§5·§9·§15 | `tests/test_install.py::test_active_run_blocks_install_before_any_project_write` | next_command 승인 전달은 superseded by #291. receipt 기반 사용자 수정 보존 포함 |

## process/packaging (3)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#230](../../references/v1@b421c977/regression-ledger/ledger.md#L264) | 검증 정책 정본은 maintainer, project root 규칙만 참조·배포·복제 금지 | 유지 | 1 | §10.6 | `tests/test_install.py::test_package_excludes_maintainer_and_references` | v2에선 AGENTS.md가 project 규칙. 설치용 bootstrap·skills에 정책 복제 금지 |
| [#317](../../references/v1@b421c977/regression-ledger/ledger.md#L260) | 원장 MD 정본·전수 대조·guard 근거 기록; 정책·원장은 배포 제외 | 유지 | 1 | §10.6·§20.1 | `tests/test_install.py::test_package_excludes_maintainer_and_references` | 대조 절차는 AGENTS.md 원장 절차로 유지, 배포 제외는 black-box로 고정 |
| [#339](../../references/v1@b421c977/regression-ledger/ledger.md#L324) | maintainer 논의·raw research는 구현·승인·리뷰 근거 아님, 배포 제외 | 유지 | 1 | §10.6·§20.1 | `tests/test_install.py::test_package_excludes_maintainer_and_references` | v2의 references/ 읽기 전용 스냅샷 규칙과 같은 성질 |

## profile/worktree (1)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#154](../../references/v1@b421c977/regression-ledger/ledger.md#L294) | active profile branching/pr가 base·PR target·정리 정책 정본 | 유지 | 3 | §7.1·§7.4 | `tests/test_worktree.py::test_project_profile_override_sets_integration_base_and_target` | integration_base_oid·target_ref pin(#159). skill 산문·root 정리로 덮지 않음 |

## release (2)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#241](../../references/v1@b421c977/regression-ledger/ledger.md#L241) | archive 다운로드 인증 유지, 수동 tag ref 검사, 순서·게시 태그 불변 | 유지 | 6 | §10.6·§15 | `tests/test_release.py::test_manual_tag_is_validated_before_any_output_is_written` | v2 kit 릴리스 파이프라인은 설계에 절차 미기재; 설치본 전환(6)에서 이관. v1 guard 없음 |
| [#345](../../references/v1@b421c977/regression-ledger/ledger.md#L337) | manifest 3종 버전 일치, CI 성공≠릴리스 게이트, 통과 기록 없이 태그 거부 | 유지 | 6 | §10.6·§11 | `tests/test_release.py::test_stamper_refuses_a_version_the_tree_does_not_declare` | v2 릴리스 gate는 설계 미기재; 설치본 전환(6)에서 이관. threshold 하향 금지 |

## release/packaging (1)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#359](../../references/v1@b421c977/regression-ledger/ledger.md#L355) | 릴리스 노트는 실제 배포 기록만, evals/·maintainer/는 npm·wheel 제외 | 유지 | 1 | §10.6 | `tests/test_install.py::test_package_excludes_maintainer_and_references` | 릴리스 노트·eval README 문구는 비해당 성격, 패키지 제외만 테스트 |

## release/worktree (1)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#363](../../references/v1@b421c977/regression-ledger/ledger.md#L363) | 버전 일치, #362 local skill 복사의 비밀·symlink 제외·receipt 정리 유지 | 유지 | 3 | §7.1·§10.6 | `tests/test_worktree.py::test_local_skill_copy_excludes_secrets_and_symlinks` | 버전 parity·gate 미대체는 6단계 test_release 계약과 같음 |

## skills-prompt/architecture (1)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#223](../../references/v1@b421c977/regression-ledger/ledger.md#L288) | architecture mode는 graph·route 불변, 계약 bytes 결속, drift 시 승인 재사용 금지 | 유지 | 5 | §10.1·§4.2 | `tests/test_composition.py::test_architecture_selection_never_changes_graph_or_routes` | publication 승인≠merge 허가는 v1잔류(6). root selection 위치는 superseded by #233 |

## skills-prompt/installer (1)

| # | 계약 | 처분 | 단계 | 설계 | v2 guard | 비고 |
|---|---|---|---|---|---|---|
| [#181](../../references/v1@b421c977/regression-ledger/ledger.md#L19) | skill 읽기는 자기신고 탈출구 유지, command evidence는 관측 기반; prune은 내구 사본 뒤 | 유지 | 1 | §9·§10.4·§13 | `tests/test_install.py::test_prune_removes_only_after_durable_byte_exact_backup` | prune·scratch 정리는 1단계, skill 게이트 비대칭은 5단계. skill 자기신고는 라우팅 탈출구일 뿐 완료 증거 아님 |
